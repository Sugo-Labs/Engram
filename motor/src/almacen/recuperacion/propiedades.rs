//! Lecturas de las propiedades metamórficas (`bin/test-metamorphic.js`): qué memorias están
//! supersedidas, cuántas hijas directas tiene una cabeza y una muestra de memorias activas con
//! las que probar que un casi-duplicado colapsa.
//!
//! El SQL de estas lecturas vive aquí y no en la orden de consola: el almacén es el dueño de la
//! forma de sus tablas y la orden solo pide filas ya tipadas.
//!
//! Puerta pública: [`supersedidas`], [`hijas_directas`], [`muestra_para_duplicados`] y
//! [`MuestraDuplicado`].

use crate::almacen::id::IdMemoria;
use crate::almacen::modelo::definir_fila;
use crate::almacen::sqlite::NumeroJs;
use crate::almacen::transaccion::Lectura;
use crate::error::ErrorAlmacen;

/// Memorias con sucesora, en el orden de la tabla (`SELECT id, trigger ... WHERE superseded_by IS
/// NOT NULL`, sin `ORDER BY`: el del rowid, como en Node).
const SUPERSEDIDAS: &str = "SELECT id, trigger FROM memories WHERE superseded_by IS NOT NULL";
/// Hijas directas de una cabeza (`?1`).
const HIJAS: &str = "SELECT COUNT(*) FROM memories WHERE superseded_by = ?1";
/// Activas con topic y longitudes que no disparan el lint (`LENGTH` cuenta caracteres, como la
/// longitud en JS de las cadenas BMP del corpus). El tope de 880 deja sitio al sufijo de la
/// variante de prueba sin pasar de los 900 duros.
const MUESTRA: &str = "SELECT trigger, lesson, topic FROM memories WHERE superseded_by IS NULL AND topic IS NOT NULL AND LENGTH(trigger) <= 150 AND LENGTH(lesson) <= 880 ORDER BY id LIMIT ?1";

definir_fila! {
    solo_lectura
    /// Una memoria supersedida: su id y su trigger (la situación desde la que se busca su cabeza).
    FilaSupersedida {
        id: IdMemoria = "id",
        trigger: String = "trigger",
    }
}

definir_fila! {
    solo_lectura
    /// Una memoria activa de la muestra de duplicados.
    MuestraDuplicado {
        /// Trigger tal cual está guardado.
        trigger: String = "trigger",
        /// Lesson tal cual está guardada.
        lesson: String = "lesson",
        /// Topic (la consulta solo devuelve memorias con topic).
        topic: String = "topic",
    }
}

/// Las memorias supersedidas con su trigger, en el orden del almacén.
///
/// # Errors
/// El del almacén si la lectura falla.
pub fn supersedidas(l: &Lectura<'_>) -> Result<Vec<(IdMemoria, String)>, ErrorAlmacen> {
    Ok(l.conexion()
        .preparar(SUPERSEDIDAS)?
        .filas(&[], FilaSupersedida::de_fila)?
        .into_iter()
        .map(|f| (f.id, f.trigger))
        .collect())
}

/// Cuántas memorias apuntan directamente a `cabeza` como sucesora (más de una = fusión N a 1).
///
/// # Errors
/// El del almacén si la lectura falla.
pub fn hijas_directas(l: &Lectura<'_>, cabeza: IdMemoria) -> Result<i64, ErrorAlmacen> {
    Ok(l.conexion()
        .preparar(HIJAS)?
        .una(&[&NumeroJs::from(cabeza)], |f| f.entero(0))?
        .unwrap_or(0))
}

/// Hasta `n` memorias activas con topic, por id, aptas para la prueba de duplicados.
///
/// # Errors
/// El del almacén si la lectura falla.
pub fn muestra_para_duplicados(
    l: &Lectura<'_>,
    n: usize,
) -> Result<Vec<MuestraDuplicado>, ErrorAlmacen> {
    let tope = i64::try_from(n).unwrap_or(i64::MAX);
    Ok(l.conexion()
        .preparar(MUESTRA)?
        .filas(&[&tope], MuestraDuplicado::de_fila)?)
}
