//! Arnés DIFERENCIAL del almacén contra Node (especificación `almacen-sqlite-spec.md` §10, paso 6).
//!
//! Para qué: el método del traspaso es porte, prueba diferencial con 0 diferencias salvo un
//! catálogo de divergencias aprobadas, y borrado de lo viejo. Este módulo es la mitad de Rust de
//! esa prueba. La otra mitad (Node como oráculo) son los generadores de `tests/datos/`
//! (`gen_almacen_dif.mjs`, `operaciones_node.mjs`, `comun_guion.mjs`): crean con el almacén REAL
//! de Node bases sintéticas por semilla, ejecutan un GUION de operaciones paso a paso y dejan
//! en `almacen_dif_node.json` el resultado de cada una y el estado de la base tras ella. Las
//! pruebas de `cargo test` NO necesitan Node: leen ese fichero (al salir Node quedan como vectores
//! congelados, igual que los hooks). Solo se compila con `cargo test`.
//!
//! Qué hace cada pieza (una responsabilidad por fichero):
//! - `referencia`: lee el fichero de Node y lo parte en bases y casos.
//! - `guion`: el formato de un guion (`op`, `reloj`, `args`), común a los dos lados.
//! - `estado`: el ESTADO de una base (huella por tabla, contadores, vector por id y huérfanos),
//!   capturado en Rust con la misma codificación que `esquema/huella.rs` y el generador.
//! - `catalogo`: el catálogo de divergencias (DA-1 a DA-11 del §9.2, más lo previsto por la
//!   migración 2) y qué operaciones pueden ampararse en cada una.
//! - `resultados`: comparación de lo que devuelve una operación (exacta, con tolerancia de
//!   DA-2, o de vecinos con la regla de empates de DA-1).
//! - `da1`: la comprobación fila a fila de DA-1 aguas abajo (el corte de `k` dentro de un empate).
//! - `da2`: la emulación del redondeo de `vec_to_json` con la que DA-2 se DEMUESTRA (sin cota).
//! - `emulacion`: lo que Node escribía en `memories` y Rust ya no (D-728, D-729), emulado para
//!   comparar con sus oráculos congelados.
//! - `comparador`: reconoce cada diferencia (resultado o estado) como exacta, amparada por una
//!   divergencia concreta (y dice cuál) o fallo.
//! - `operaciones`: el registro de operaciones de Rust (las del paso 7 y las del paso 8: grafo,
//!   ciclo de vida y recuperación).
//! - `jugador`: monta la base de un caso con el código del paso 4, reproduce el guion y compara.
//!
//! Cómo se enchufa una operación nueva (pasos 7 y 8): la entrada del mismo nombre ya existe en el
//! lado de Node (`operaciones_node.mjs`, con su `doc` de argumentos y resultado). En Rust, una
//! función `fn(&mut Almacen, &Json, i64) -> Result<Json, ErrorOperacion>` en `operaciones.rs`
//! (o un fichero hijo suyo por dominio) que llame a la función tipada del almacén y devuelva
//! el MISMO JSON que Node, y UNA línea `.con("nombre", funcion)` en
//! `operaciones::registro_del_almacen`. Nada más: el guion, el comparador y las referencias
//! no cambian. Mientras una operación no esté registrada, reproducir un guion que la use FALLA con
//! [`ErrorArnes::SinImplementar`] y la lista de todas las que faltan: jamás pasa en falso.
//!
//! Puerta: [`ErrorArnes`] y, en sus módulos, `referencia::{Referencia, Caso}`, `guion::Guion`,
//! `estado::Estado`, `catalogo::Divergencia`, `comparador::Comparador`, `operaciones::Registro`
//! y `jugador::{montar, reproducir, comparar_base_migrada}`. Solo existe con `cargo test`.

mod catalogo;
mod comparador;
mod da1;
pub(crate) mod da2;
pub(crate) mod emulacion;
pub(crate) mod estado;
mod guion;
pub(crate) mod jugador;
mod operaciones;
mod referencia;
mod resultados;

#[cfg(test)]
mod pruebas;

use std::fmt;

use crate::error::ErrorAlmacen;
use crate::json::Valor as Json;

/// Por qué no se pudo comparar (no es una diferencia: es que el arnés no pudo ni empezar).
#[derive(Debug)]
pub(crate) enum ErrorArnes {
    /// El fichero de referencia o el guion no tienen la forma esperada: error del generador o
    /// del fichero, nunca del almacén.
    Formato(String),
    /// El guion usa operaciones que Rust aún no ha registrado. Falla EN VOZ ALTA en lugar de
    /// pasar en falso: un guion que «no compara nada» parecería verde.
    SinImplementar {
        /// Caso que se intentaba reproducir.
        caso: String,
        /// Primer paso (desde 1) cuya operación falta.
        paso: usize,
        /// Esa operación.
        op: String,
        /// TODAS las que faltan, sin repetir y por orden de aparición.
        todas: Vec<String>,
    },
    /// El almacén de Rust falló al montar la base o al leer su estado.
    Almacen(ErrorAlmacen),
}

impl fmt::Display for ErrorArnes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorArnes::Formato(m) => write!(f, "referencia o guion mal formados: {m}"),
            ErrorArnes::SinImplementar {
                caso, paso, op, todas,
            } => write!(
                f,
                "operación sin implementar en Rust: «{op}» (paso {paso} del caso «{caso}»); faltan {}: {}",
                todas.len(),
                todas.join(", ")
            ),
            ErrorArnes::Almacen(e) => write!(f, "almacén de Rust: {e}"),
        }
    }
}

impl std::error::Error for ErrorArnes {}

impl From<ErrorAlmacen> for ErrorArnes {
    fn from(e: ErrorAlmacen) -> Self {
        ErrorArnes::Almacen(e)
    }
}

/// Campo obligatorio de un objeto JSON de la referencia.
pub(super) fn requerido<'a>(j: &'a Json, campo: &str) -> Result<&'a Json, ErrorArnes> {
    j.campo(campo)
        .ok_or_else(|| ErrorArnes::Formato(format!("falta el campo «{campo}»")))
}

/// Texto obligatorio.
pub(super) fn texto<'a>(j: &'a Json, campo: &str) -> Result<&'a str, ErrorArnes> {
    requerido(j, campo)?
        .como_texto()
        .ok_or_else(|| ErrorArnes::Formato(format!("«{campo}» no es un texto")))
}

/// Lista obligatoria.
pub(super) fn lista<'a>(j: &'a Json, campo: &str) -> Result<&'a [Json], ErrorArnes> {
    requerido(j, campo)?
        .como_lista()
        .ok_or_else(|| ErrorArnes::Formato(format!("«{campo}» no es una lista")))
}

/// Entero de un valor JSON (los ids y contadores caben de sobra en 2^53).
pub(super) fn entero(j: &Json, que: &str) -> Result<i64, ErrorArnes> {
    j.como_numero()
        .map(|n| n as i64)
        .ok_or_else(|| ErrorArnes::Formato(format!("«{que}» no es un número")))
}
