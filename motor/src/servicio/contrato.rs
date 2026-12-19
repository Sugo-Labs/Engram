//! El contrato común del servicio por usuario y su despacho por sistema operativo (porte de
//! `ServicioBase` y de `fabrica.js`).
//!
//! Cada sistema implementa [`Servicio`] en su módulo (`windows`, `linux`, `macos`); lo que es
//! idéntico en los tres (`parar` y `arrancar` esperan y comprueban; `reiniciar` es parar y arrancar;
//! `estado` es ¿registrado?, ¿demonio vivo? y la ficha del registro) vive aquí UNA vez como método
//! por defecto. [`crear`] es el único sitio donde se reparte por plataforma.
//!
//! Servicio SIEMPRE por usuario (sin root, `LocalSystem` ni administrador): la base y el corpus
//! son datos del usuario.
//!
//! Puerta pública: [`Servicio`], [`PlataformaServicio`], [`Registro`], [`Estado`], [`crear`].

use super::ciclo;
use super::definicion::Definicion;
use super::linux::ServicioLinux;
use super::macos::ServicioMac;
use super::mensaje::{Emisor, Mensaje};
use super::sistema::{Espera, Sistema};
use super::windows::ServicioWindows;
use crate::demonio::resumen_log::{resumir, FichaLog};
use crate::error::ErrorServicio;
use crate::json::Valor;
use std::path::Path;

/// ¿Está el servicio registrado en el supervisor del sistema? (independiente de que el demonio
/// esté corriendo ahora mismo).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registro {
    /// Registrado o no.
    pub registrado: bool,
    /// Frase para el usuario (también sale en `status --json`, campo `detail`).
    pub detalle: String,
    /// Si la entrada existe pero la dejó OTRA instalación (el supervisor es global por usuario y
    /// su nombre no incluye la raíz): la ruta de esa otra instalación. `None` si es de esta o si
    /// no se pudo saber (ante la duda se trata como propia: no se acusa a nadie sin dato).
    pub ajeno: Option<String>,
    /// `true` si la consulta al supervisor NO llegó a hacerse (no se pudo lanzar `reg`, tiempo
    /// agotado…): `registrado` y `ajeno` no dicen nada. Causa raíz: un fallo al lanzar se leía como
    /// «no hay entrada» y el relevo concluía que Node no tenía arranque automático. Quien decide
    /// algo según el registro debe tratar esto como «no se pudo comprobar», nunca como un no.
    pub sin_comprobar: bool,
}

impl Registro {
    /// El registro de una entrada que dejó OTRA instalación en `ruta`. Único dueño de la frase y
    /// de la forma `registrado + ajeno` (la usan los tres sistemas): si el texto cambiara en uno
    /// solo, `status` diría cosas distintas según el sistema.
    pub fn de_otra_instalacion(ruta: String) -> Self {
        Self {
            registrado: true,
            detalle: format!(
                "hay un servicio registrado por otra instalación (ruta {ruta}); esta instalación no ha registrado el suyo"
            ),
            ajeno: Some(ruta),
            sin_comprobar: false,
        }
    }

    /// ¿Hay un servicio registrado y es de ESTA instalación? Único dueño de esa regla: `status`
    /// (texto y JSON) la usa para no llamar «instalado» a la entrada de otra instalación.
    /// Instalar y desinstalar siguen mirando [`Registro::registrado`] (hay entrada): qué hacer con
    /// una entrada ajena es decisión del dueño del producto, no de esta consulta.
    pub fn es_propio(&self) -> bool {
        self.registrado && self.ajeno.is_none()
    }
}

/// Lo que `status` averigua.
#[derive(Debug, Clone, PartialEq)]
pub struct Estado {
    /// Registro en el supervisor.
    pub registro: Registro,
    /// `admin.status` del demonio si responde; `None` si no.
    pub demonio: Option<Valor>,
    /// Ficha del registro del demonio, que se lee SIEMPRE: con el demonio caído es la única
    /// pista de por qué (arranca oculto, sin consola).
    pub log: FichaLog,
}

/// Servicio de arranque del demonio en un sistema concreto.
///
/// Las operaciones solo hablan con el sistema a través de [`Sistema`] y cuentan lo que hacen por
/// el [`Emisor`]; los artefactos que generan se calculan aparte y sin tocar nada.
pub trait Servicio {
    /// Lo que se calculó para este servicio.
    fn definicion(&self) -> &Definicion;

    /// Nombre legible del sistema (`windows`, `linux`, `macos`), para el informe.
    fn plataforma(&self) -> &'static str;

    /// Registra el servicio en el supervisor.
    ///
    /// # Errors
    ///
    /// [`ErrorServicio`] si el supervisor rechaza el registro o no se puede escribir su artefacto
    /// (unidad, agente o lanzador).
    fn instalar(&self, sistema: &dyn Sistema, emitir: Emisor<'_>) -> Result<(), ErrorServicio>;

    /// Lo elimina del supervisor y detiene el demonio vivo; en Windows, si no responde al apagado
    /// limpio, lo mata por PID (es la orden explícita `servicio uninstall`).
    ///
    /// # Errors
    ///
    /// [`ErrorServicio`] si el supervisor rechaza la baja o no se puede borrar su artefacto.
    fn desinstalar(&self, sistema: &dyn Sistema, emitir: Emisor<'_>) -> Result<(), ErrorServicio>;

    /// Quita SOLO la entrada de arranque: no para el demonio ni lo mata jamás (ni por PID ni por
    /// nombre). Es lo que usa el desinstalador del producto, que ya lo paró por su cauce limpio y
    /// comprueba después si sigue vivo: [`Servicio::desinstalar`] puede matarlo, y un cliente que
    /// lo relanzó entre la parada y la retirada habría muerto terminado por PID sin aviso.
    ///
    /// # Errors
    ///
    /// [`ErrorServicio`] si no se puede borrar la entrada de arranque.
    fn quitar_entrada(
        &self,
        sistema: &dyn Sistema,
        emitir: Emisor<'_>,
    ) -> Result<(), ErrorServicio>;

    /// PIDE el arranque por el mecanismo del sistema, sin esperar a que el demonio responda: lo
    /// que pasa a continuación (comprobarlo) es de [`Servicio::arrancar`]. Devuelve el mensaje de
    /// éxito, que solo se dice si el demonio llega a responder.
    ///
    /// # Errors
    ///
    /// [`ErrorServicio`] si el supervisor rechaza la orden o no está disponible.
    fn pedir_arranque(&self, sistema: &dyn Sistema) -> Result<Mensaje, ErrorServicio>;

    /// PIDE la detención por el cauce de cada sistema (limpio si se puede), sin esperar a que el
    /// demonio haya salido: eso es de [`Servicio::parar`]. Devuelve el mensaje que resume lo
    /// pedido, que solo se dice una vez confirmada la salida.
    ///
    /// # Errors
    ///
    /// [`ErrorServicio`] si el supervisor rechaza la orden o no está disponible.
    fn pedir_parada(&self, sistema: &dyn Sistema) -> Result<Mensaje, ErrorServicio>;

    /// Arranca el demonio y COMPRUEBA, con tope, que responde por su tubería antes de decir que está
    /// lanzado. Común a los tres sistemas ([`ciclo::arrancar_comprobado`]).
    ///
    /// # Errors
    ///
    /// Los de [`pedir_arranque`](Servicio::pedir_arranque);
    /// [`ErrorServicio::DemonioNoResponde`] si no contesta a tiempo.
    fn arrancar(&self, sistema: &dyn Sistema, emitir: Emisor<'_>) -> Result<(), ErrorServicio> {
        let m = ciclo::arrancar_comprobado(sistema, Espera::ARRANQUE, &mut || {
            self.pedir_arranque(sistema)
        })?;
        emitir(m);
        Ok(())
    }

    /// Detiene el demonio y ESPERA, con tope, a que haya salido de verdad (tubería muda y proceso
    /// terminado) antes de decir que está apagado. Común a los tres sistemas
    /// ([`ciclo::parar_de_verdad`]); la espera no mata al que aceptó el cierre y tarda.
    ///
    /// # Errors
    ///
    /// Los de [`pedir_parada`](Servicio::pedir_parada);
    /// [`ErrorServicio::DemonioNoSalio`] si sigue vivo al vencer el tope.
    fn parar(&self, sistema: &dyn Sistema, emitir: Emisor<'_>) -> Result<(), ErrorServicio> {
        let m =
            ciclo::parar_de_verdad(sistema, Espera::PARADA, &mut || self.pedir_parada(sistema))?;
        emitir(m);
        Ok(())
    }

    /// ¿Registrado? Cada sistema lo averigua con su consulta nativa.
    fn esta_registrado(&self, sistema: &dyn Sistema) -> Registro;

    /// Línea que `status` añade al final del informe humano (nunca al JSON). Solo Linux la usa.
    fn recordatorio_estado(&self) -> Option<&'static str> {
        None
    }

    /// Registra el servicio SOLO si no hay entrada ajena. Es lo que ejecuta `engram servicio
    /// install`.
    ///
    /// Causa raíz: el supervisor es global por usuario y el nombre de la entrada no lleva la raíz,
    /// así que `instalar` sobrescribía en silencio la de otra instalación (la de Node, por
    /// ejemplo). Sustituirla es una decisión del usuario que solo toma el relevo, que lo anuncia, y
    /// por eso llama a [`Servicio::instalar`] directamente.
    ///
    /// # Errors
    /// [`ErrorServicio::EntradaAjena`] si la entrada registrada es de otra instalación; si no, los
    /// de [`Servicio::instalar`].
    fn registrar_propio(
        &self,
        sistema: &dyn Sistema,
        emitir: Emisor<'_>,
    ) -> Result<(), ErrorServicio> {
        self.negarse_si_es_ajena(sistema)?;
        self.instalar(sistema, emitir)
    }

    /// Retira el servicio SOLO si la entrada es de esta instalación (ver
    /// [`Servicio::registrar_propio`]): desinstalar borraba la entrada de arranque de otra
    /// instalación y paraba su demonio.
    ///
    /// # Errors
    /// [`ErrorServicio::EntradaAjena`] si la entrada registrada es de otra instalación; si no, los
    /// de [`Servicio::desinstalar`].
    fn retirar_propio(
        &self,
        sistema: &dyn Sistema,
        emitir: Emisor<'_>,
    ) -> Result<(), ErrorServicio> {
        self.negarse_si_es_ajena(sistema)?;
        self.desinstalar(sistema, emitir)
    }

    /// Como [`Servicio::retirar_propio`] pero con [`Servicio::quitar_entrada`]: sin tocar el demonio.
    ///
    /// # Errors
    /// [`ErrorServicio::EntradaAjena`] si la entrada registrada es de otra instalación; si no, los
    /// de [`Servicio::quitar_entrada`].
    fn retirar_entrada_propia(
        &self,
        sistema: &dyn Sistema,
        emitir: Emisor<'_>,
    ) -> Result<(), ErrorServicio> {
        self.negarse_si_es_ajena(sistema)?;
        self.quitar_entrada(sistema, emitir)
    }

    /// Única comprobación de «¿la entrada registrada es mía?» de las órdenes que mutan.
    ///
    /// # Errors
    /// [`ErrorServicio::EntradaAjena`] con la raíz de la otra instalación.
    fn negarse_si_es_ajena(&self, sistema: &dyn Sistema) -> Result<(), ErrorServicio> {
        match self.esta_registrado(sistema).ajeno {
            Some(ruta) => Err(ErrorServicio::EntradaAjena { ruta }),
            None => Ok(()),
        }
    }

    /// Autorreparación: retira una entrada de arranque PROPIA que quedó rota, es decir, que apunta
    /// al lanzador de esta instalación cuando ese fichero ya no existe.
    ///
    /// Causa raíz: con el valor de `Run` vivo y el lanzador borrado, Windows Script Host muestra un
    /// aviso («no se encuentra el archivo de comandos») en cada inicio de sesión. Quitar la entrada
    /// rota es lo único que lo calla y no pierde nada: sin lanzador no arrancaba nada. Se avisa de
    /// cómo volver a registrarla (`engram servicio install`).
    ///
    /// No toca nada en los demás casos: sin entrada, entrada de OTRA instalación (jamás se retira),
    /// lanzador presente o registro ilegible (sin lectura no se sabe de quién es). Por defecto no
    /// hace nada: solo Windows tiene un estado equivalente evidente (en systemd y launchd una unidad
    /// o un agente con binario ausente falla en silencio, sin diálogo, y decidir si es «rota» o un
    /// binario aún por instalar no es evidente). Es de MEJOR ESFUERZO para quien la llama: un fallo
    /// no debe abortar el arranque, la instalación ni la actualización.
    ///
    /// # Errors
    ///
    /// [`ErrorServicio`] si no se puede borrar la entrada rota o no se puede confirmar su baja.
    fn sanear_entrada_huerfana(
        &self,
        _sistema: &dyn Sistema,
        _emitir: Emisor<'_>,
    ) -> Result<(), ErrorServicio> {
        Ok(())
    }

    /// `restart` = `stop` y luego `start`, cada uno con su comprobación: no se lanza el nuevo hasta
    /// que el viejo ha salido de verdad, ni se dice «lanzado» hasta que responde. Común a los tres
    /// sistemas.
    ///
    /// # Errors
    ///
    /// Los de [`parar`](Servicio::parar) y [`arrancar`](Servicio::arrancar).
    fn reiniciar(&self, sistema: &dyn Sistema, emitir: Emisor<'_>) -> Result<(), ErrorServicio> {
        self.parar(sistema, emitir)?;
        self.arrancar(sistema, emitir)
    }

    /// Estado: primero el registro, luego el demonio, por último la ficha del registro (el orden
    /// de `ServicioBase.status`).
    fn estado(&self, sistema: &dyn Sistema) -> Estado {
        let registro = self.esta_registrado(sistema);
        let demonio = sistema.consultar_demonio();
        let log = resumir(Path::new(&self.definicion().log_demonio));
        Estado {
            registro,
            demonio,
            log,
        }
    }
}

/// Sistemas con servicio de arranque por usuario.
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
    /// macOS (los servicios de usuario solo existen en esos tres).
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

/// Crea el servicio de `plataforma`. Es el ÚNICO despacho por sistema.
///
/// # Errors
///
/// [`ErrorServicio::SinDirectorioPersonal`] si Linux o macOS no tienen `home` en la definición (de
/// él cuelga la unidad o el agente; Windows no lo usa).
pub fn crear(
    plataforma: PlataformaServicio,
    definicion: Definicion,
) -> Result<Box<dyn Servicio>, ErrorServicio> {
    Ok(match plataforma {
        PlataformaServicio::Windows => Box::new(ServicioWindows::nuevo(definicion)),
        PlataformaServicio::Linux => Box::new(ServicioLinux::nuevo(definicion)?),
        PlataformaServicio::Mac => Box::new(ServicioMac::nuevo(definicion)?),
    })
}

/// Escribe `contenido` en `ruta` creando antes su carpeta (Linux y macOS: ni `~/.config/systemd/user`
/// ni `~/Library/LaunchAgents` tienen por qué existir). Con `modo`, el fichero queda con ese modo
/// exacto de Unix; sin él, con los permisos normales del sistema.
pub(super) fn escribir_con_carpetas(
    sistema: &dyn Sistema,
    ruta: &Path,
    contenido: &str,
    modo: Option<u32>,
) -> Result<(), ErrorServicio> {
    if let Some(carpeta) = ruta.parent() {
        sistema.crear_carpetas(carpeta)?;
    }
    match modo {
        Some(m) => sistema.escribir_fichero_con_modo(ruta, contenido, m),
        None => sistema.escribir_fichero(ruta, contenido),
    }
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
