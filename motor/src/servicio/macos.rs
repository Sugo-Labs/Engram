//! El LaunchAgent que registraban versiones anteriores:
//! `~/Library/LaunchAgents/es.sugo.engram.plist`, con la raíz en `WorkingDirectory`. launchd
//! supervisa al demonio (`KeepAlive`), así que descargarlo lo para.
//!
//! Puerta pública: [`EntradaMac`], [`ETIQUETA`].

use super::contrato::{EntradaDeArranque, Registro};
use super::definicion::{unir, Definicion};
use super::mensaje::{Emisor, Mensaje};
use super::sistema::Sistema;
use crate::error::ErrorServicio;
use std::path::Path;

/// Etiqueta (`Label`) del LaunchAgent: identifica la entrada en launchd.
pub const ETIQUETA: &str = "es.sugo.engram";

/// El valor de la clave `WorkingDirectory` de un plist (la `<string>` que sigue a su `<key>`).
fn directorio_de_trabajo(plist: &str) -> Option<String> {
    let tras = plist.split("<key>WorkingDirectory</key>").nth(1)?;
    let valor = tras
        .split("<string>")
        .nth(1)?
        .split("</string>")
        .next()?
        .trim();
    (!valor.is_empty()).then(|| valor.to_string())
}

/// La entrada de macOS.
#[derive(Debug, Clone)]
pub struct EntradaMac {
    def: Definicion,
}

impl EntradaMac {
    /// Sobre una definición ya resuelta.
    ///
    /// # Errors
    ///
    /// [`ErrorServicio::SinDirectorioPersonal`] si no hay `home` del que cuelgue el agente.
    pub fn nueva(def: Definicion) -> Result<Self, ErrorServicio> {
        if def.home.is_none() {
            return Err(ErrorServicio::SinDirectorioPersonal);
        }
        Ok(Self { def })
    }

    fn ruta(&self) -> String {
        unir(
            self.def.home.as_deref().unwrap_or(""),
            &["Library", "LaunchAgents", &format!("{ETIQUETA}.plist")],
        )
    }

    /// `launchctl <args...>`.
    fn launchctl(sistema: &dyn Sistema, partes: &[&str]) -> super::sistema::Ejecucion {
        let args: Vec<String> = partes.iter().map(|s| s.to_string()).collect();
        sistema.ejecutar("launchctl", &args)
    }

    /// Descarga el agente con `bootout` y, si falla, con `unload` (macOS antiguo).
    ///
    /// Si las dos fallan se mira el estado real con `launchctl print` (por código de salida, no por
    /// texto, que depende del idioma): sin agente conocido no había nada que descargar; con él, que
    /// `KeepAlive` relanzaría, es un fallo.
    ///
    /// # Errors
    /// [`ErrorServicio::Comando`] si `unload` falla y el agente sigue cargado.
    fn descargar(sistema: &dyn Sistema, ruta: &str) -> Result<(), ErrorServicio> {
        // Objetivo del agente en el dominio de la sesión.
        let objetivo = format!("gui/{}/{ETIQUETA}", sistema.uid()?);
        if Self::launchctl(sistema, &["bootout", &objetivo]).ok() {
            return Ok(());
        }
        let descarga = Self::launchctl(sistema, &["unload", ruta]);
        if descarga.ok() || !Self::launchctl(sistema, &["print", &objetivo]).ok() {
            return Ok(());
        }
        Err(ErrorServicio::Comando {
            orden: "launchctl unload".to_string(),
            codigo: descarga.status,
            detalle: descarga.detalle(),
        })
    }
}

impl EntradaDeArranque for EntradaMac {
    fn definicion(&self) -> &Definicion {
        &self.def
    }

    fn plataforma(&self) -> &'static str {
        "macos"
    }

    fn consultar(&self, sistema: &dyn Sistema) -> Registro {
        let ruta = self.ruta();
        if !sistema.existe(Path::new(&ruta)) {
            return Registro::Ausente;
        }
        // La etiqueta es la misma para todas las instalaciones del usuario: su `WorkingDirectory`
        // dice de quién es. El que no se puede leer no es de nadie conocido.
        let Some(texto) = sistema.leer_fichero(Path::new(&ruta)) else {
            return Registro::SinComprobar(format!("no se pudo leer {ruta}"));
        };
        match directorio_de_trabajo(&texto).and_then(|c| self.def.raiz_ajena(&c)) {
            Some(otra) => Registro::Ajena(otra),
            None => Registro::Propia,
        }
    }

    // `bootout` descarga el agente del dominio: no mata por PID.
    fn quitar(&self, sistema: &dyn Sistema, emitir: Emisor<'_>) -> Result<(), ErrorServicio> {
        let ruta = self.ruta();
        Self::descargar(sistema, &ruta)?;
        sistema.borrar_fichero(Path::new(&ruta))?;
        emitir(Mensaje::exito(format!(
            "LaunchAgent «{ETIQUETA}» descargado y plist eliminado."
        )));
        Ok(())
    }

    fn supervisa(&self) -> bool {
        true
    }

    fn como_quitarla_a_mano(&self) -> String {
        let ruta = self.ruta();
        format!("launchctl unload «{ruta}» y borra ese fichero")
    }
}
