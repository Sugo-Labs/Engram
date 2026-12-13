//! Declaración y lectura de las opciones de `engram preparar` (las banderas de `bin/setup.js`).
//! La gramática es la de `crate::argumentos`: antes `setup.js` buscaba tres banderas con
//! `argv.includes` e ignoraba el resto, de modo que un `--warmup-onyl` mal escrito corría la
//! instalación completa.
//!
//! Puerta pública: [`GRAMATICA`], [`Opciones`].

use crate::argumentos::{Gramatica, Leidos, Opcion};

/// Declaración de la orden: de aquí salen la lectura de argumentos y la ayuda.
pub static GRAMATICA: Gramatica = Gramatica::nueva(
    "preparar",
    "orquestador del corpus (base, modelo, relleno, bloques del cliente, validación)",
)
.con_detalle(
    "Sin opciones hace la instalación completa (pasos 0-7). No modifica la config del cliente:
imprime los bloques mcpServers + hooks con las rutas ya resueltas para que los pegues (o los
cablee el asistente).",
)
.con_opciones(&[
    Opcion::bandera("warmup-only", "Solo descargar/cargar el modelo (paso 3)."),
    Opcion::bandera(
        "checkpoint",
        "Consolidar el WAL antes de copiar memories.db a otra máquina.",
    ),
])
.con_excluyentes(&[&["warmup-only", "checkpoint"]]);

/// Qué se pidió.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Opciones {
    /// `--warmup-only`: solo el paso del modelo.
    pub solo_modelo: bool,
    /// `--checkpoint`: consolidar el WAL y salir.
    pub checkpoint: bool,
}

impl Opciones {
    /// Lee las banderas de lo ya analizado.
    pub fn de(l: &Leidos) -> Opciones {
        Opciones {
            solo_modelo: l.hay("warmup-only"),
            checkpoint: l.hay("checkpoint"),
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::argumentos::Lectura;

    fn leer(v: &[&str]) -> Lectura {
        let args: Vec<String> = v.iter().map(|s| (*s).to_string()).collect();
        GRAMATICA.analizar(&args)
    }

    #[test]
    fn las_banderas_se_leen_y_lo_demas_se_rechaza() {
        match leer(&[]) {
            Lectura::Leidos(l) => assert_eq!(Opciones::de(&l), Opciones::default()),
            otra => panic!("{otra:?}"),
        }
        match leer(&["--checkpoint"]) {
            Lectura::Leidos(l) => assert!(Opciones::de(&l).checkpoint),
            otra => panic!("{otra:?}"),
        }
        assert!(matches!(leer(&["--warmup-onyl"]), Lectura::Uso { .. }));
        assert!(matches!(leer(&["x"]), Lectura::Uso { .. }));
        assert!(matches!(
            leer(&["--checkpoint", "--warmup-only"]),
            Lectura::Uso { .. }
        ));
        assert!(matches!(leer(&["-h"]), Lectura::Ayuda(_)));
    }
}
