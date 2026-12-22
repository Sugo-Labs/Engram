//! `engram colmena ocultar <id>…` y `engram colmena compartir <id>…`: retirar Sparks de la Colmena
//! (`private`; nacen compartidos) o volver a ofrecerlos (`team`) (`unshare`/`share` de
//! `bin/hive.js`). Cáscara sobre `admin.share`: el demonio es el único
//! escritor del almacén y el dueño de la validación fail-closed de ids y destino.

use std::io::Write;
use std::time::Duration;

use super::mundo::{FalloDelDemonio, Mundo};
use crate::argumentos::{ids_de_argumentos, Gramatica, Leidos};
use crate::colmena::{OCULTAR_NO_BORRA_COPIAS, QUIEN_PUEDE_LEERLOS};
use crate::json::{objeto, Valor};

/// Plazo de la llamada.
const PLAZO: Duration = Duration::from_secs(30);

/// Destino de la orden.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Destino {
    /// `compartir`: `visibility = 'team'`.
    Compartir,
    /// `ocultar`: `visibility = 'private'`.
    Ocultar,
}

impl Destino {
    fn gramatica(self) -> &'static Gramatica {
        match self {
            Destino::Compartir => &COMPARTIR,
            Destino::Ocultar => &OCULTAR,
        }
    }
}

/// Declaración de `colmena compartir`: de aquí salen la lectura de argumentos y la ayuda.
pub(super) static COMPARTIR: Gramatica = Gramatica::nueva(
    "colmena compartir",
    "vuelve a compartir con la Colmena Sparks que ocultaste",
)
.con_posicionales(
    "id",
    1,
    None,
    "Identificadores de los Sparks (enteros positivos).",
);

/// Declaración de `colmena ocultar`: de aquí salen la lectura de argumentos y la ayuda.
pub(super) static OCULTAR: Gramatica =
    Gramatica::nueva("colmena ocultar", "deja de compartir Sparks con la Colmena")
        .con_posicionales(
            "id",
            1,
            None,
            "Identificadores de los Sparks (enteros positivos).",
        );

/// Ejecuta la orden con lo ya leído de `compartir` u `ocultar`.
pub(super) fn ejecutar(
    destino: Destino,
    l: &Leidos,
    mundo: &Mundo<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    // Lectura estricta común: un id mal tecleado es error de uso, no un id menos en silencio.
    let ids = match ids_de_argumentos(l.posicionales().iter().map(String::as_str)) {
        Ok(ids) => ids,
        Err(motivo) => return destino.gramatica().rechazar(err, &motivo),
    };
    if ids.is_empty() {
        return destino
            .gramatica()
            .rechazar(err, "falta al menos un id de Spark (entero positivo)");
    }
    let visibilidad = match destino {
        Destino::Compartir => "team",
        Destino::Ocultar => "private",
    };
    let params = objeto([
        (
            "ids",
            Valor::Lista(ids.iter().map(|n| Valor::Numero(*n as f64)).collect()),
        ),
        ("visibility", Valor::Texto(visibilidad.to_owned())),
    ]);
    // Aquí SÍ se permite arrancar el demonio: escribir en el almacén es cosa suya.
    let cambiados = match mundo.demonio.llamar("admin.share", params, PLAZO, true) {
        Ok(v) => v
            .campo("changed")
            .and_then(Valor::como_numero)
            .unwrap_or(0.0) as usize,
        Err(FalloDelDemonio::SinDemonio) => {
            let _ = writeln!(
                err,
                "[hive] no hay demonio con el que cambiar la visibilidad."
            );
            return 1;
        }
        Err(FalloDelDemonio::Otro(m)) => {
            let _ = writeln!(err, "[hive] error: {m}");
            return 1;
        }
    };
    let _ = match destino {
        Destino::Compartir => writeln!(
            out,
            "{cambiados} Spark(s) compartidos con la Colmena (visibility='team'): {QUIEN_PUEDE_LEERLOS}."
        ),
        Destino::Ocultar => writeln!(
            out,
            "{cambiados} Spark(s) devueltos a privado (visibility='private'). {OCULTAR_NO_BORRA_COPIAS}"
        ),
    };
    if cambiados < ids.len() {
        let _ = writeln!(
            err,
            "[hive] aviso: {} id(s) no se tocaron (no existen o no son Sparks tipo 'memory').",
            ids.len() - cambiados
        );
    }
    0
}
