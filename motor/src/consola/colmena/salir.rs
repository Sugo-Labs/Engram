//! `engram colmena salir`: da de baja el nodo localmente (`leave` de `bin/hive.js`): borra la
//! identidad (par de claves y carnet) y, si hay demonio vivo, le pide que pare su enlace. No
//! revoca nada en el panel: eso solo lo hace quien administra el panel.

use std::io::Write;

use super::mundo::Mundo;
use crate::argumentos::Gramatica;
use crate::colmena::identidad::Identidad;

/// Declaración de la suborden: de aquí salen la lectura de argumentos y la ayuda.
pub(super) static GRAMATICA: Gramatica = Gramatica::nueva(
    "colmena salir",
    "da de baja el nodo (borra su identidad local)",
);

/// Ejecuta la orden. No tiene argumentos: la gramática ya rechazó cualquiera.
pub(super) fn ejecutar(mundo: &Mundo<'_>, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    match Identidad::borrar(&mundo.ruta_identidad) {
        Ok(true) => {
            let _ = writeln!(
                out,
                "[hive] identidad del nodo borrada (dado de baja localmente). Para revocarlo de verdad, hazlo también en el panel."
            );
            mundo.avisar_al_demonio(out, err);
            0
        }
        Ok(false) => {
            let _ = writeln!(out, "[hive] este nodo no estaba dado de alta.");
            0
        }
        Err(e) => {
            let _ = writeln!(err, "[hive] error: no se pudo borrar la identidad: {e}");
            1
        }
    }
}
