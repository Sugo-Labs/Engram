//! La entrada de arranque al iniciar sesión que registraban versiones anteriores, y su despacho por
//! sistema operativo. El motor no registra ninguna: solo la reconoce y la quita.
//!
//! El supervisor es global por usuario y el nombre de la entrada no lleva la raíz, así que la que
//! haya puede ser de otra instalación: solo se toca la que se reconoce como propia.
//!
//! Puerta pública: [`EntradaDeArranque`], [`PlataformaServicio`], [`Registro`], [`Estado`],
//! [`estado`], [`crear`].

use super::definicion::Definicion;
use super::linux::EntradaLinux;
use super::macos::EntradaMac;
use super::mensaje::{Emisor, Mensaje};
use super::sistema::Sistema;
use super::windows::EntradaWindows;
use crate::demonio::resumen_log::{resumir, FichaLog};
use crate::error::ErrorServicio;
use crate::json::Valor;
use std::path::Path;

/// Lo que hay registrado en el supervisor del sistema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Registro {
    /// Ninguna entrada.
    Ausente,
    /// La entrada de esta instalación.
    Propia,
    /// La de OTRA instalación, en la ruta que se da.
    Ajena(String),
    /// Hay algo que no se pudo leer o no se pudo consultar: no se sabe de quién es ni si existe, así
    /// que no vale como un «no» y no se toca.
    SinComprobar(String),
}

impl Registro {
    /// ¿Hay una entrada y es de ESTA instalación? Único caso en que se quita por iniciativa propia.
    pub fn es_propio(&self) -> bool {
        *self == Registro::Propia
    }
}

/// Lo que `status` averigua.
#[derive(Debug, Clone, PartialEq)]
pub struct Estado {
    /// Entrada de arranque en el supervisor.
    pub registro: Registro,
    /// `admin.status` del demonio si responde; `None` si no.
    pub demonio: Option<Valor>,
    /// Ficha del registro del demonio, que se lee SIEMPRE: con el demonio caído es la única
    /// pista de por qué (arranca oculto, sin consola).
    pub log: FichaLog,
}

/// Primero el registro, luego el demonio y por último la ficha del registro del demonio.
pub fn estado(entrada: &dyn EntradaDeArranque, sistema: &dyn Sistema) -> Estado {
    let registro = entrada.consultar(sistema);
    let demonio = sistema.consultar_demonio();
    let log = resumir(Path::new(&entrada.definicion().log_demonio));
    Estado {
        registro,
        demonio,
        log,
    }
}

/// La entrada de arranque de un sistema concreto. Solo habla con él a través de [`Sistema`].
pub trait EntradaDeArranque {
    /// Lo que se sabe de la instalación que se mira.
    fn definicion(&self) -> &Definicion;

    /// Nombre legible del sistema (`windows`, `linux`, `macos`), para el informe.
    fn plataforma(&self) -> &'static str;

    /// ¿Qué hay registrado? Cada sistema lo averigua con su consulta nativa.
    fn consultar(&self, sistema: &dyn Sistema) -> Registro;

    /// Quita la entrada del sistema, sea de quien sea, y nada más. Quien decide si se debe quitar es
    /// quien llama (ver [`EntradaDeArranque::quitar_si_es_propia`]).
    ///
    /// # Errors
    ///
    /// [`ErrorServicio`] si no se puede consultar el supervisor, rechaza la baja o no se puede
    /// borrar su fichero.
    fn quitar(&self, sistema: &dyn Sistema, emitir: Emisor<'_>) -> Result<(), ErrorServicio>;

    /// Borra lo que la entrada dejaba en la carpeta de la instalación. Solo con la baja confirmada:
    /// una entrada viva que apunta a un fichero borrado falla en cada inicio de sesión.
    fn limpiar_restos(&self, _sistema: &dyn Sistema) {}

    /// ¿El sistema es el padre del demonio? Entonces quitar la entrada lo para (y dejarla lo relanza
    /// al cerrarse).
    fn supervisa(&self) -> bool;

    /// Cómo quitarla a mano cuando no se ha podido.
    fn como_quitarla_a_mano(&self) -> String;

    /// Quita la entrada, con sus restos, solo si es de esta instalación; `true` si la quitó. Una
    /// entrada ajena o que no se puede leer no se toca jamás.
    ///
    /// # Errors
    ///
    /// Los de [`EntradaDeArranque::quitar`].
    fn quitar_si_es_propia(
        &self,
        sistema: &dyn Sistema,
        emitir: Emisor<'_>,
    ) -> Result<bool, ErrorServicio> {
        if !self.consultar(sistema).es_propio() {
            return Ok(false);
        }
        self.quitar(sistema, emitir)?;
        self.limpiar_restos(sistema);
        Ok(true)
    }

    /// [`EntradaDeArranque::quitar_si_es_propia`] porque el motor ya no la usa: en vez de los
    /// detalles de cada sistema dice una sola frase, y solo si había algo que quitar.
    ///
    /// # Errors
    ///
    /// Los de [`EntradaDeArranque::quitar`].
    fn retirar_obsoleta(
        &self,
        sistema: &dyn Sistema,
        emitir: Emisor<'_>,
    ) -> Result<bool, ErrorServicio> {
        let quitada = self.quitar_si_es_propia(sistema, &mut |_| {})?;
        if quitada {
            emitir(Mensaje::arranque_retirado());
        }
        Ok(quitada)
    }
}

/// De quién es la entrada que vive en el fichero `ruta` (la unidad de systemd o el plist). Su nombre
/// es el mismo para todas las instalaciones del usuario, así que lo dice la raíz que cita, que saca
/// `raiz_citada` del texto. La que no se puede leer o no cita ninguna no es de nadie conocido: puede
/// haberla escrito el usuario.
pub(super) fn registro_en_fichero(
    sistema: &dyn Sistema,
    ruta: &str,
    definicion: &Definicion,
    raiz_citada: fn(&str) -> Option<String>,
) -> Registro {
    let fichero = Path::new(ruta);
    if !sistema.existe(fichero) {
        return Registro::Ausente;
    }
    let Some(texto) = sistema.leer_fichero(fichero) else {
        return Registro::SinComprobar(format!("no se pudo leer {ruta}"));
    };
    let Some(citada) = raiz_citada(&texto) else {
        return Registro::SinComprobar(format!("{ruta} no dice de qué instalación es"));
    };
    match definicion.raiz_ajena(&citada) {
        Some(otra) => Registro::Ajena(otra),
        None => Registro::Propia,
    }
}

/// Sistemas soportados.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlataformaServicio {
    /// Clave `Run` de HKCU y lanzador VBS oculto.
    Windows,
    /// Unidad de usuario de systemd.
    Linux,
    /// LaunchAgent.
    Mac,
}

impl PlataformaServicio {
    /// El sistema en el que corre el ejecutable.
    ///
    /// # Errors
    ///
    /// [`ErrorServicio::PlataformaNoSoportada`] en cualquier sistema que no sea Windows, Linux o
    /// macOS.
    pub fn del_sistema() -> Result<Self, ErrorServicio> {
        Self::desde_nombre(std::env::consts::OS)
    }

    /// Resuelve un nombre de sistema (`windows`, `linux`, `macos`; la forma de
    /// `std::env::consts::OS`).
    ///
    /// # Errors
    ///
    /// [`ErrorServicio::PlataformaNoSoportada`] si el nombre no es `windows`, `linux` ni `macos`.
    pub fn desde_nombre(nombre: &str) -> Result<Self, ErrorServicio> {
        match nombre {
            "windows" => Ok(Self::Windows),
            "linux" => Ok(Self::Linux),
            "macos" => Ok(Self::Mac),
            otro => Err(ErrorServicio::PlataformaNoSoportada {
                plataforma: otro.to_string(),
            }),
        }
    }
}

/// Crea la entrada de `plataforma`. Es el ÚNICO despacho por sistema.
///
/// # Errors
///
/// [`ErrorServicio::SinDirectorioPersonal`] si Linux o macOS no tienen `home` en la definición (de
/// él cuelga la unidad o el agente; Windows no lo usa).
pub fn crear(
    plataforma: PlataformaServicio,
    definicion: Definicion,
) -> Result<Box<dyn EntradaDeArranque>, ErrorServicio> {
    Ok(match plataforma {
        PlataformaServicio::Windows => Box::new(EntradaWindows::nueva(definicion)),
        PlataformaServicio::Linux => Box::new(EntradaLinux::nueva(definicion)?),
        PlataformaServicio::Mac => Box::new(EntradaMac::nueva(definicion)?),
    })
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn los_nombres_de_sistema_se_resuelven_y_el_resto_se_rechaza() {
        assert_eq!(
            PlataformaServicio::desde_nombre("windows"),
            Ok(PlataformaServicio::Windows)
        );
        assert_eq!(
            PlataformaServicio::desde_nombre("macos"),
            Ok(PlataformaServicio::Mac)
        );
        assert!(matches!(
            PlataformaServicio::desde_nombre("freebsd"),
            Err(ErrorServicio::PlataformaNoSoportada { .. })
        ));
    }
}
