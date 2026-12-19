//! Doble de pruebas del [`Sistema`]: anota lo que se le pide y contesta como se le configure, sin
//! tocar el registro, la unidad de systemd ni el demonio reales. Lo comparten las pruebas del relevo
//! y de la desinstalación (una sola copia: dos dobles habrían divergido al cambiar el contrato).
//!
//! Solo existe en pruebas.

use super::sistema::{Ejecucion, Sistema};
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
    /// Un cliente relanza el demonio en cuanto se consulta el registro tras haberlo apagado.
    relanza: bool,
    /// `reg` no llega a ejecutarse (sin código de salida), como con una carpeta de trabajo inexistente.
    reg_sin_lanzar: bool,
    apagado: Cell<bool>,
    /// Hubo un `reg delete`: desde entonces el valor ya no existe, como en el registro de verdad
    /// (el servicio relee tras borrar y solo da la baja por buena si ya no está).
    borrado: Cell<bool>,
    /// Cuántas escrituras se pidieron en UTF-16 con marca (el lanzador `.vbs`).
    pub(crate) escrituras_utf16: Cell<u32>,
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
            relanza: false,
            reg_sin_lanzar: false,
            apagado: Cell::new(false),
            borrado: Cell::new(false),
            escrituras_utf16: Cell::new(0),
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
        Ejecucion {
            status: Some(0),
            ..Ejecucion::default()
        }
    }
    fn escribir_fichero(&self, ruta: &Path, _c: &str) -> Result<(), ErrorServicio> {
        self.notas
            .borrow_mut()
            .push(format!("escribir {}", ruta.display()));
        Ok(())
    }
    /// Anota lo mismo que [`Sistema::escribir_fichero`] (las secuencias anotadas no cambian) y
    /// cuenta la codificación pedida.
    fn escribir_fichero_utf16(&self, ruta: &Path, c: &str) -> Result<(), ErrorServicio> {
        self.escrituras_utf16.set(self.escrituras_utf16.get() + 1);
        self.escribir_fichero(ruta, c)
    }
    fn crear_carpetas(&self, _r: &Path) -> Result<(), ErrorServicio> {
        Ok(())
    }
    fn borrar_fichero(&self, _r: &Path) -> Result<(), ErrorServicio> {
        Ok(())
    }
    fn existe(&self, _r: &Path) -> bool {
        true
    }
    fn uid(&self) -> Result<u32, ErrorServicio> {
        Ok(0)
    }
    fn consultar_demonio(&self) -> Option<Valor> {
        self.demonio_vivo.get().then(|| {
            let mut o = Objeto::new();
            if self.terco.get() {
                o.insertar("pid", Valor::Numero(4242.0));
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
        if self.obedece {
            self.demonio_vivo.set(false);
            self.apagado.set(true);
        }
        true
    }
    fn terminar_proceso(&self, pid: u32) -> bool {
        self.notas
            .borrow_mut()
            .push(format!("terminar_proceso {pid}"));
        true
    }
}
