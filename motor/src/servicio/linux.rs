//! La unidad de usuario de systemd que registraban versiones anteriores:
//! `<XDG_CONFIG_HOME o ~/.config>/systemd/user/engram.service`, con la raíz en `WorkingDirectory=`.
//! systemd supervisa al demonio, así que quitarla lo para.
//!
//! WSL y contenedores sin systemd: `systemctl --user` falla con «Failed to connect to bus». Se
//! detecta y se da un error accionable en vez de una traza opaca.
//!
//! Puerta pública: [`EntradaLinux`], [`UNIDAD`].

use super::contrato::{EntradaDeArranque, Registro};
use super::definicion::{unir, Definicion};
use super::mensaje::{Emisor, Mensaje};
use super::sistema::Sistema;
use crate::error::ErrorServicio;
use crate::regex::Regex;
use std::path::Path;
use std::sync::OnceLock;

/// Nombre de la unidad (sin `.service`): es el que se le pasa a `systemctl`.
pub const UNIDAD: &str = "engram";

/// `connect to.*bus` sin distinguir mayúsculas: el mensaje de `systemctl --user` sin bus de usuario.
fn patron_bus() -> Option<&'static Regex> {
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    Regex::constante(&R, "connect to.*bus", "i")
}

/// El `WorkingDirectory=` de una unidad de systemd, si lo trae.
fn directorio_de_trabajo(unidad: &str) -> Option<String> {
    unidad.lines().find_map(|l| {
        let v = l.trim().strip_prefix("WorkingDirectory=")?.trim();
        // La unidad escribe `%` como `%%`: si no, una raíz con `%` se vería «ajena».
        (!v.is_empty()).then(|| v.trim_matches('"').replace("%%", "%"))
    })
}

/// La entrada de Linux.
#[derive(Debug, Clone)]
pub struct EntradaLinux {
    def: Definicion,
}

impl EntradaLinux {
    /// Sobre una definición ya resuelta.
    ///
    /// # Errors
    ///
    /// [`ErrorServicio::SinDirectorioPersonal`] si no hay `home` ni `XDG_CONFIG_HOME` de los que
    /// cuelgue la unidad.
    pub fn nueva(def: Definicion) -> Result<Self, ErrorServicio> {
        if def.home.is_none() && def.xdg_config.is_none() {
            return Err(ErrorServicio::SinDirectorioPersonal);
        }
        Ok(Self { def })
    }

    fn ruta(&self) -> String {
        let config = self
            .def
            .xdg_config
            .clone()
            .unwrap_or_else(|| unir(self.def.home.as_deref().unwrap_or(""), &[".config"]));
        unir(&config, &["systemd", "user", &format!("{UNIDAD}.service")])
    }

    /// Comprueba que `systemctl --user` es utilizable; si no, error con el remedio (típico en WSL
    /// sin systemd o en contenedores). Cualquier OTRO fallo de `--version` se ignora, como en Node.
    fn verificar_systemd(&self, sistema: &dyn Sistema) -> Result<(), ErrorServicio> {
        let r = sistema.ejecutar("systemctl", &args(&["--user", "--version"]));
        if r.no_encontrado {
            return Err(ErrorServicio::SinSystemd);
        }
        let sin_bus = !r.ok()
            && patron_bus()
                .and_then(|p| p.coincide(&r.stderr).ok())
                .unwrap_or(false);
        if sin_bus {
            return Err(ErrorServicio::SinBusDeUsuario);
        }
        Ok(())
    }
}

/// `&[&str]` a la lista de `String` que pide [`Sistema::ejecutar`].
fn args(partes: &[&str]) -> Vec<String> {
    partes.iter().map(|s| s.to_string()).collect()
}

impl EntradaDeArranque for EntradaLinux {
    fn definicion(&self) -> &Definicion {
        &self.def
    }

    fn plataforma(&self) -> &'static str {
        "linux"
    }

    fn consultar(&self, sistema: &dyn Sistema) -> Registro {
        let ruta = self.ruta();
        if !sistema.existe(Path::new(&ruta)) {
            return Registro::Ausente;
        }
        // La unidad se llama igual para todas las instalaciones del usuario: su `WorkingDirectory`
        // dice de quién es. La que no se puede leer no es de nadie conocido.
        let Some(texto) = sistema.leer_fichero(Path::new(&ruta)) else {
            return Registro::SinComprobar(format!("no se pudo leer {ruta}"));
        };
        match directorio_de_trabajo(&texto).and_then(|c| self.def.raiz_ajena(&c)) {
            Some(otra) => Registro::Ajena(otra),
            None => Registro::Propia,
        }
    }

    // `disable --now` para el demonio por SIGTERM (cierre limpio) y quita el enlace de arranque.
    fn quitar(&self, sistema: &dyn Sistema, emitir: Emisor<'_>) -> Result<(), ErrorServicio> {
        self.verificar_systemd(sistema)?;
        // Que ya no estuviera habilitada no es un fallo, así que su resultado no se mira.
        let _ = sistema.ejecutar("systemctl", &args(&["--user", "disable", "--now", UNIDAD]));
        sistema.borrar_fichero(Path::new(&self.ruta()))?;
        let _ = sistema.ejecutar("systemctl", &args(&["--user", "daemon-reload"]));
        emitir(Mensaje::exito(format!(
            "unit «{UNIDAD}.service» deshabilitada y eliminada."
        )));
        Ok(())
    }

    fn supervisa(&self) -> bool {
        true
    }

    fn como_quitarla_a_mano(&self) -> String {
        format!(
            "systemctl --user disable --now {UNIDAD} y borra {}",
            self.ruta()
        )
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn la_deteccion_del_bus_casa_como_la_expresion_de_node() {
        let p = patron_bus().unwrap();
        assert!(p
            .coincide("Failed to connect to bus: No medium found")
            .unwrap());
        assert!(p.coincide("CONNECT TO the user BUS").unwrap());
        assert!(!p.coincide("connect to\nbus").unwrap());
        assert!(!p.coincide("otro error").unwrap());
    }

    #[test]
    fn sin_home_ni_xdg_no_hay_entrada() {
        let def = Definicion {
            raiz: "/opt/engram".into(),
            home: None,
            xdg_config: None,
            log_demonio: "/opt/engram/data/daemon.log".into(),
        };
        assert_eq!(
            EntradaLinux::nueva(def).unwrap_err(),
            ErrorServicio::SinDirectorioPersonal
        );
    }
}
