//! La entrada de arranque que registraban versiones anteriores en Windows: el valor «SUGO Engram
//! Daemon» de la clave `Run` de HKCU, que ejecutaba con `wscript.exe` (a secas o por su ruta) el
//! lanzador `data\daemon-launcher.vbs`.
//!
//! El registro se BORRA con `reg delete`: argumentos fijos, sin shell, que viajan en UTF-16 hasta
//! `reg.exe`, con el desenlace leído del código de salida. Se LEE con
//! [`Sistema::leer_valor_registro`], que en producción usa la API en UTF-16: el texto de `reg
//! query` llega en la página de códigos de la consola y rompía las rutas con acentos.
//!
//! Puerta pública: [`EntradaWindows`].

use super::contrato::{EntradaDeArranque, Registro};
use super::definicion::{unir, Definicion};
use super::mensaje::{Emisor, Mensaje};
use super::sistema::{LecturaRegistro, Sistema};
use crate::error::ErrorServicio;
use crate::programas_sistema::REG;
use std::path::Path;

/// Clave `Run` por usuario (arranque al iniciar sesión SIN administrador).
pub const CLAVE_RUN: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
/// Nombre del valor dentro de `Run` (identifica nuestra entrada).
pub const NOMBRE_VALOR: &str = "SUGO Engram Daemon";
/// Nombre del lanzador oculto que se genera en `data/`.
pub const NOMBRE_VBS: &str = "daemon-launcher.vbs";

/// Ruta del lanzador oculto de `def`.
fn ruta_vbs(def: &Definicion) -> String {
    unir(&def.raiz, &["data", NOMBRE_VBS])
}

/// Rutas de Windows comparables: sin distinguir mayúsculas ni el sentido de la barra.
fn clave_de_ruta(ruta: &str) -> String {
    ruta.trim().replace('/', "\\").to_lowercase()
}

/// El lanzador que cita `dato` (lo registrado): su último texto entrecomillado, porque el programa
/// que va delante también puede llevar comillas. Sin comillas, el dato entero.
fn lanzador_citado(dato: &str) -> &str {
    dato.split('"').skip(1).step_by(2).last().unwrap_or(dato)
}

/// La raíz de la OTRA instalación si `dato` (lo registrado) no lanza `propio` (el lanzador de esta);
/// `None` si lo lanza, con el programa escrito por su nombre o por su ruta. La raíz sale del lanzador
/// citado (`<raíz>\data\daemon-launcher.vbs`); si no tiene esa forma se da tal cual.
fn instalacion_ajena(dato: &str, propio: &str) -> Option<String> {
    let lanzador = lanzador_citado(dato);
    if clave_de_ruta(lanzador) == clave_de_ruta(propio) {
        return None;
    }
    let lanzador = lanzador.replace('/', "\\");
    let sufijo = format!("\\data\\{NOMBRE_VBS}");
    let corte = lanzador.len().checked_sub(sufijo.len());
    let raiz = corte
        .filter(|&c| lanzador.is_char_boundary(c) && lanzador[c..].eq_ignore_ascii_case(&sufijo))
        .map_or(lanzador.as_str(), |c| &lanzador[..c]);
    Some(raiz.to_string())
}

/// La entrada de Windows.
#[derive(Debug, Clone)]
pub struct EntradaWindows {
    def: Definicion,
}

impl EntradaWindows {
    /// Sobre una definición ya resuelta.
    pub fn nueva(def: Definicion) -> Self {
        Self { def }
    }

    fn leer(sistema: &dyn Sistema) -> LecturaRegistro {
        sistema.leer_valor_registro(CLAVE_RUN, NOMBRE_VALOR)
    }

    /// De quién es lo que dice una lectura del valor `Run`.
    fn registro_de(&self, lectura: LecturaRegistro) -> Registro {
        match lectura {
            // La clave `Run` es global por usuario y su nombre no lleva la raíz: basta comparar el
            // lanzador que cita con el de ESTA instalación.
            LecturaRegistro::Existe(Some(dato)) => {
                match instalacion_ajena(&dato, &ruta_vbs(&self.def)) {
                    Some(raiz) => Registro::Ajena(raiz),
                    None => Registro::Propia,
                }
            }
            LecturaRegistro::Existe(None) => {
                Registro::SinComprobar(format!("el valor «{NOMBRE_VALOR}» no es de texto"))
            }
            LecturaRegistro::SinLeer(causa) => Registro::SinComprobar(format!(
                "no se pudo consultar el registro de Windows ({causa})"
            )),
            LecturaRegistro::NoExiste => Registro::Ausente,
        }
    }

    /// Borra el valor de `Run` y lo RELEE: `Ok` solo si la lectura confirma que ya no existe. El
    /// éxito de `reg delete` no basta: si el valor sigue vivo (otro proceso lo reescribe, un
    /// antivirus), borrar después el lanzador dejaría una entrada apuntando a la nada.
    fn borrar_valor_confirmado(sistema: &dyn Sistema) -> Result<(), ErrorServicio> {
        let r = sistema.ejecutar(
            REG,
            &[
                "delete".to_string(),
                CLAVE_RUN.to_string(),
                "/v".to_string(),
                NOMBRE_VALOR.to_string(),
                "/f".to_string(),
            ],
        );
        if !r.ok() {
            return Err(ErrorServicio::Comando {
                orden: "reg delete".to_string(),
                codigo: r.status,
                detalle: r.detalle(),
            });
        }
        let motivo = match Self::leer(sistema) {
            LecturaRegistro::NoExiste => return Ok(()),
            LecturaRegistro::Existe(_) => "el valor sigue presente tras borrarlo".to_string(),
            LecturaRegistro::SinLeer(causa) => {
                format!("no se pudo volver a leer el registro: {causa}")
            }
        };
        Err(ErrorServicio::BajaSinConfirmar {
            motivo,
            clave: CLAVE_RUN.to_string(),
            valor: NOMBRE_VALOR.to_string(),
        })
    }
}

impl EntradaDeArranque for EntradaWindows {
    fn definicion(&self) -> &Definicion {
        &self.def
    }

    fn plataforma(&self) -> &'static str {
        "windows"
    }

    fn consultar(&self, sistema: &dyn Sistema) -> Registro {
        self.registro_de(Self::leer(sistema))
    }

    fn quitar(&self, sistema: &dyn Sistema, emitir: Emisor<'_>) -> Result<(), ErrorServicio> {
        // La ausencia se mira ANTES de borrar: el texto de error de `reg delete` depende del idioma
        // de Windows. Sin lectura no se sabe si existe ni de quién es, así que no se toca.
        match Self::leer(sistema) {
            LecturaRegistro::SinLeer(causa) => {
                return Err(ErrorServicio::RegistroSinLeer {
                    causa,
                    clave: CLAVE_RUN.to_string(),
                    valor: NOMBRE_VALOR.to_string(),
                })
            }
            LecturaRegistro::Existe(_) => Self::borrar_valor_confirmado(sistema)?,
            LecturaRegistro::NoExiste => {}
        }
        emitir(Mensaje::exito(format!(
            "entrada de arranque «{NOMBRE_VALOR}» eliminada."
        )));
        Ok(())
    }

    fn limpiar_restos(&self, sistema: &dyn Sistema) {
        // De cortesía: sin entrada, un lanzador suelto no se ejecuta.
        let _ = sistema.borrar_fichero(Path::new(&ruta_vbs(&self.def)));
    }

    fn supervisa(&self) -> bool {
        false
    }

    fn como_quitarla_a_mano(&self) -> String {
        format!("borra el valor «{NOMBRE_VALOR}» de {CLAVE_RUN}")
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::servicio::doble::SistemaFalso;

    fn def(raiz: &str) -> Definicion {
        Definicion {
            raiz: raiz.to_string(),
            home: None,
            xdg_config: None,
            log_demonio: format!(r"{raiz}\data\daemon.log"),
        }
    }

    /// Las dos formas que escribieron las versiones anteriores son propias; la de otra carpeta,
    /// ajena, y un valor ausente, ausente. La raíz lleva espacios y acentos.
    #[test]
    fn las_dos_formas_de_la_entrada_son_propias_y_la_de_otra_no() {
        const RAIZ: &str = r"C:\Users\José Peña\AppData\Local\Engram";
        let entrada = EntradaWindows::nueva(def(RAIZ));
        let propio = ruta_vbs(&entrada.def);
        for dato in [
            format!("wscript.exe \"{propio}\""),
            format!("C:\\Windows\\System32\\wscript.exe \"{propio}\""),
            format!("\"D:\\Mi Windows\\wscript.exe\" \"{propio}\""),
        ] {
            assert_eq!(
                entrada.registro_de(LecturaRegistro::Existe(Some(dato.clone()))),
                Registro::Propia,
                "{dato}"
            );
        }
        let ajena = format!(r#"wscript.exe "D:\Otra\data\{NOMBRE_VBS}""#);
        assert_eq!(
            entrada.registro_de(LecturaRegistro::Existe(Some(ajena))),
            Registro::Ajena(r"D:\Otra".to_string())
        );
        assert_eq!(
            entrada.registro_de(LecturaRegistro::NoExiste),
            Registro::Ausente
        );
    }

    /// Un valor ilegible (o de otro tipo) no es propio: no se toca.
    #[test]
    fn lo_que_no_se_lee_no_es_propio() {
        let entrada = EntradaWindows::nueva(def(r"C:\Engram"));
        for lectura in [
            LecturaRegistro::Existe(None),
            LecturaRegistro::SinLeer("x".into()),
        ] {
            let r = entrada.registro_de(lectura);
            assert!(matches!(r, Registro::SinComprobar(_)), "{r:?}");
        }
    }

    /// Con el registro ilegible no se borra nada (ni el lanzador) y el error lo dice con la clave.
    #[test]
    fn quitar_con_el_registro_ilegible_no_miente() {
        let entrada = EntradaWindows::nueva(def(r"C:\Engram"));
        let roto = SistemaFalso::nuevo(None, Default::default()).con_reg_sin_lanzar();
        let mut avisos = Vec::new();
        let e = entrada.quitar(&roto, &mut |m| avisos.push(m)).unwrap_err();
        assert!(avisos.is_empty(), "no debe anunciar nada: {avisos:?}");
        let texto = e.to_string();
        assert!(
            texto.starts_with("No se pudo leer el registro de Windows (")
                && texto.contains("no se ha tocado la entrada de arranque")
                && texto.ends_with(&format!("{CLAVE_RUN}, valor «{NOMBRE_VALOR}».")),
            "{texto}"
        );
    }
}
