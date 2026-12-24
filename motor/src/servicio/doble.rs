//! Doble de pruebas del [`Sistema`]: anota lo que se le pide y contesta como se le configure, sin
//! tocar el registro, la unidad de systemd ni el demonio reales. Lo comparten las pruebas del relevo
//! y de la desinstalación (una sola copia: dos dobles habrían divergido al cambiar el contrato).
//!
//! Solo existe en pruebas.

use super::sistema::{Cerrojo, Ejecucion, Espera, Sistema};
use crate::error::ErrorServicio;
use crate::json::{Objeto, Valor};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;

/// Sistema falso: contesta `reg query` con la entrada de `entrada` (la ruta de un lanzador
/// `daemon-launcher.vbs`; `None` = sin entrada registrada) y simula un demonio que se deja o no
/// cerrar.
pub(crate) struct SistemaFalso {
    entrada: Option<String>,
    notas: Rc<RefCell<Vec<String>>>,
    /// ¿Responde ahora un demonio?
    pub(crate) demonio_vivo: Cell<bool>,
    /// ¿Obedece al apagado limpio?
    pub(crate) obedece: bool,
    /// Demonio que ya no atiende el apagado limpio y expone su PID: el que relanzó un cliente.
    pub(crate) terco: Cell<bool>,
    /// PID que declara el demonio terco.
    pub(crate) pid: Cell<u32>,
    /// Un cliente relanza el demonio en cuanto se consulta el registro tras haberlo apagado.
    relanza: bool,
    /// `reg` no llega a ejecutarse (sin código de salida), como con una carpeta de trabajo inexistente.
    reg_sin_lanzar: bool,
    apagado: Cell<bool>,
    /// Hubo un `reg delete`: desde entonces el valor ya no existe, como en el registro de verdad
    /// (el servicio relee tras borrar y solo da la baja por buena si ya no está).
    borrado: Cell<bool>,
    /// `systemctl` no puede hablar con el bus de usuario (contenedores, sesiones ssh mínimas).
    sin_bus: bool,
    /// Texto de la unidad de systemd que ya hay en disco (la de otra instalación), si la hay.
    unidad: Option<String>,
    /// Sesiones de clientes que dice tener el demonio vivo en su `admin.status` (0: sin el campo).
    sesiones: u64,
    /// Carpeta de datos cuyo cerrojo de instalación se mira al apagar el demonio (ver [`SistemaFalso::vigilando_cerrojo`]).
    cerrojo_a_vigilar: Option<std::path::PathBuf>,
    /// Hubo un borrado de fichero: desde entonces la unidad ya no existe.
    fichero_borrado: Cell<bool>,
    /// Versión que declara el demonio vivo.
    version: Cell<&'static str>,
    /// Versión del que se lance por la tubería; `None` = lanzarlo falla.
    al_lanzar: Option<&'static str>,
}

impl SistemaFalso {
    /// Sin demonio vivo.
    pub(crate) fn nuevo(entrada: Option<String>, notas: Rc<RefCell<Vec<String>>>) -> Self {
        Self {
            entrada,
            notas,
            demonio_vivo: Cell::new(false),
            obedece: true,
            terco: Cell::new(false),
            pid: Cell::new(4242),
            relanza: false,
            reg_sin_lanzar: false,
            apagado: Cell::new(false),
            borrado: Cell::new(false),
            sin_bus: false,
            unidad: None,
            sesiones: 0,
            cerrojo_a_vigilar: None,
            fichero_borrado: Cell::new(false),
            version: Cell::new("0.0.0"),
            al_lanzar: None,
        }
    }

    /// Un cliente relanza el demonio (terco, con PID) tras el apagado limpio, en cuanto se mira el
    /// registro de arranque: la ventana entre la parada y la retirada de la entrada.
    pub(crate) fn con_relanzado_tras_apagar(mut self) -> Self {
        self.relanza = true;
        self
    }

    /// `reg query` no llega a lanzarse.
    pub(crate) fn con_reg_sin_lanzar(mut self) -> Self {
        self.reg_sin_lanzar = true;
        self
    }

    /// Con la unidad (o el plist) `texto` en disco: un demonio que systemd o launchd supervisan, que
    /// se para al quitar la entrada.
    pub(crate) fn con_unidad(mut self, texto: String) -> Self {
        self.unidad = Some(texto);
        self
    }

    /// Linux sin bus de usuario de systemd, con la unidad `unidad` ya escrita por otra instalación:
    /// `systemctl` falla con «Failed to connect to bus» y la unidad se puede leer.
    pub(crate) fn con_unidad_y_sin_bus(mut self, unidad: String) -> Self {
        self.sin_bus = true;
        self.unidad = Some(unidad);
        self
    }

    /// Al apagar el demonio anota `cerrojo true|false` según el cerrojo de la instalación de
    /// `datos` esté tomado en ese instante: así una prueba ve que quien para el demonio ya lo tenía.
    pub(crate) fn vigilando_cerrojo(mut self, datos: std::path::PathBuf) -> Self {
        self.cerrojo_a_vigilar = Some(datos);
        self
    }

    /// El demonio vivo dice tener `n` sesiones de clientes conectadas.
    pub(crate) fn con_sesiones(mut self, n: u64) -> Self {
        self.sesiones = n;
        self
    }

    /// El demonio vivo declara `viva` y el que se lance por la tubería, `nueva` (`None`: no arranca).
    pub(crate) fn con_versiones(mut self, viva: &'static str, nueva: Option<&'static str>) -> Self {
        self.version = Cell::new(viva);
        self.al_lanzar = nueva;
        self
    }

    /// Con un demonio que responde y que obedece (o no) al apagado limpio.
    pub(crate) fn con_demonio(mut self, obedece: bool) -> Self {
        self.demonio_vivo = Cell::new(true);
        self.obedece = obedece;
        self
    }
}

impl Sistema for SistemaFalso {
    fn ejecutar(&self, programa: &str, args: &[String]) -> Ejecucion {
        self.notas
            .borrow_mut()
            .push(format!("{programa} {}", args.join(" ")));
        if programa == "systemctl" && self.sin_bus {
            return Ejecucion {
                status: Some(1),
                stderr: "Failed to connect to bus: No medium found".to_string(),
                ..Ejecucion::default()
            };
        }
        if programa == "reg" && args.first().map(String::as_str) == Some("query") {
            if self.relanza && self.apagado.get() {
                self.demonio_vivo.set(true);
                self.terco.set(true);
            }
            if self.borrado.get() {
                return Ejecucion {
                    status: Some(1),
                    ..Ejecucion::default()
                };
            }
            if self.reg_sin_lanzar {
                return Ejecucion::default();
            }
            return match &self.entrada {
                Some(vbs) => Ejecucion {
                    status: Some(0),
                    stdout: format!(
                        "\r\n    SUGO Engram Daemon    REG_SZ    wscript.exe \"{vbs}\"\r\n"
                    ),
                    ..Ejecucion::default()
                },
                None => Ejecucion {
                    status: Some(1),
                    ..Ejecucion::default()
                },
            };
        }
        if programa == "reg" && args.first().map(String::as_str) == Some("delete") {
            self.borrado.set(true);
        }
        // Quitar la entrada de un demonio supervisado lo para.
        if self.unidad.is_some() && args.iter().any(|a| a == "disable" || a == "bootout") {
            self.demonio_vivo.set(false);
        }
        Ejecucion {
            status: Some(0),
            ..Ejecucion::default()
        }
    }
    fn borrar_fichero(&self, ruta: &Path) -> Result<(), ErrorServicio> {
        self.notas
            .borrow_mut()
            .push(format!("borrar {}", ruta.display()));
        self.fichero_borrado.set(true);
        Ok(())
    }
    fn leer_fichero(&self, _r: &Path) -> Option<String> {
        self.unidad.clone()
    }
    fn existe(&self, _r: &Path) -> bool {
        !self.fichero_borrado.get()
    }
    fn uid(&self) -> Result<u32, ErrorServicio> {
        Ok(0)
    }
    fn consultar_demonio(&self) -> Option<Valor> {
        self.demonio_vivo.get().then(|| {
            let mut o = Objeto::new();
            o.insertar("version", Valor::Texto(self.version.get().to_string()));
            if self.terco.get() {
                o.insertar("pid", Valor::Numero(f64::from(self.pid.get())));
            }
            if self.sesiones > 0 {
                o.insertar("sessions", Valor::Numero(self.sesiones as f64));
            }
            Valor::Objeto(o)
        })
    }
    fn apagar_demonio(&self, motivo: &str) -> bool {
        if !self.demonio_vivo.get() || self.terco.get() {
            return false;
        }
        self.notas
            .borrow_mut()
            .push(format!("apagar_demonio {motivo}"));
        if let Some(datos) = &self.cerrojo_a_vigilar {
            let tomado = crate::actualizador::cerrojo::ocupado(datos).unwrap_or(false);
            self.notas.borrow_mut().push(format!("cerrojo {tomado}"));
        }
        if self.obedece {
            self.demonio_vivo.set(false);
            self.apagado.set(true);
        }
        true
    }
    fn lanzar_demonio(&self, cerrojo: Cerrojo) -> Result<(), ErrorServicio> {
        self.notas
            .borrow_mut()
            .push(format!("lanzar_demonio {cerrojo:?}"));
        let version = self.al_lanzar.ok_or_else(|| ErrorServicio::SinArrancar {
            detalle: "el demonio falso no arranca".to_string(),
        })?;
        self.version.set(version);
        self.demonio_vivo.set(true);
        Ok(())
    }
    fn terminar_proceso(&self, pid: u32) -> bool {
        self.notas
            .borrow_mut()
            .push(format!("terminar_proceso {pid}"));
        true
    }
    /// Sin esperar de verdad: el demonio falso ha salido si ya no está marcado como vivo (el terco
    /// no sale jamás). La espera real, con sondeo y tope, es del contrato por defecto.
    fn esperar_salida_del_demonio(&self, _pid: Option<u32>, _espera: Espera) -> bool {
        !self.demonio_vivo.get()
    }
    /// El demonio falso responde en cuanto se le lanza.
    fn esperar_respuesta_del_demonio(&self, _espera: Espera) -> bool {
        true
    }
}
