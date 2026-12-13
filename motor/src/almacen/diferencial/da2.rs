//! Emulación de DA-2: demuestra que la diferencia de una similitud es EXACTAMENTE el redondeo de
//! `vec_to_json`, en lugar de tolerarla con una cota.
//!
//! Por qué: DA-2 dice que Node calcula con los vectores pasados por `vec_to_json` (cada componente
//! como texto `%f`, 6 decimales, y de vuelta a `Number` con `JSON.parse`) y Rust con el `f32`
//! exacto. Una cota de 1e-6 no valía con vectores sin normalizar (diferencias de 2e-6 a 7e-6) y
//! subirla habría dejado pasar cualquier error pequeño. Aquí se REPITE lo que hace Node con los
//! vectores exactos de Rust: se redondean como los imprime sqlite-vec (`sqlite3_str_appendf("%f")`
//! sobre el `f32` promovido a `double`, que es el decimal más cercano, igual que `{:.6}` de Rust)
//! y se aplica la fórmula de `Lifecycle.linkSiblings` (`dot += x[i] * y[i]` en `f64`, de 0 a
//! `len - 1`). El resultado debe coincidir con el de Node BIT A BIT; si no, es un fallo.
//!
//! La diferencia también llega al ESTADO (`memory_sibling_edges.similarity` entra en la huella de
//! la tabla). Para demostrarlo sin tolerancias, el [`Libro`] recuerda las filas cuya similitud
//! emulada difiere de la guardada por Rust y calcula la huella que tendría la tabla de Rust con
//! esas similitudes sustituidas (en un punto de guardado que se deshace): si coincide con la de
//! Node, la única diferencia de la tabla es ese redondeo.
//!
//! Alcance: solo `hermanas_enlazar`, la única operación registrada cuya similitud pasa por
//! `vec_to_json`. `reflect`, `findContradictions` y, comprobado en el código de Node al registrar la
//! recuperación (paso 8b), `recall` (candidatos), `findSimilarCandidates` y `findStaleSiblings`
//! usan `1 - distance` del KNN, sin redondeo: coinciden con Node al bit y cualquier diferencia de
//! similitud en ellas es un fallo. Los únicos usos de `vec_to_json` que quedan fuera del almacén son
//! las expansiones por entidad y semántica y el blanqueo del scoring del recall (`ScoringPipeline.js`,
//! `whiten.js`): cuando el recall del motor se enchufe al arnés tendrán aquí su emulación.

use std::collections::BTreeMap;

use super::ErrorArnes;
use crate::almacen::esquema::huella::huella_tabla;
use crate::almacen::esquema::Espacio;
use crate::almacen::id::IdMemoria;
use crate::almacen::sqlite::Conexion;
use crate::almacen::Almacen;
use crate::cifra::hex_codificar;
use crate::error::ErrorAlmacen;
use crate::json::Valor as Json;

/// Operación a la que se aplica DA-2.
pub(super) const OP_HERMANAS: &str = "hermanas_enlazar";

/// Tabla que guarda la similitud de las hermanas.
pub(crate) const TABLA_HERMANAS: &str = "memory_sibling_edges";

const FILAS_HERMANAS: &str =
    "SELECT memory_id_a, memory_id_b, similarity FROM memory_sibling_edges ORDER BY rowid";

const SUSTITUIR: &str =
    "UPDATE memory_sibling_edges SET similarity = ?1 WHERE memory_id_a = ?2 AND memory_id_b = ?3";

/// Recuento y huella hex de una tabla (el mismo par que guarda `Estado`).
pub(crate) type HuellaHex = (u64, String);

/// Lo que el jugador deduce de un paso para que el comparador pueda demostrar DA-2.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct EmulacionDa2 {
    /// Similitud que habría calculado Node en este paso (solo si no se dio explícita y hay
    /// vectores); `None` si el paso no es de DA-2.
    pub similitud: Option<f64>,
    /// Huella de `memory_sibling_edges` con las similitudes de Node emuladas; `None` si no hay
    /// ninguna fila sustituida (la huella de Rust ya es la que se espera).
    pub hermanas: Option<HuellaHex>,
}

/// `JSON.parse(vec_to_json(v))` de un vector: cada componente a 6 decimales y de vuelta a `f64`.
/// Un `NaN` sale como `null` en el JSON (`null * y` vale 0 en JS); un infinito haría fallar el
/// `JSON.parse` de Node (su `try/catch` dejaría la similitud en `null`), caso que devuelve
/// `None`.
pub(crate) fn vector_como_node(v: &[f32]) -> Option<Vec<f64>> {
    v.iter()
        .map(|x| {
            if x.is_nan() {
                Some(0.0)
            } else if x.is_infinite() {
                None
            } else {
                format!("{:.6}", f64::from(*x)).parse::<f64>().ok()
            }
        })
        .collect()
}

/// La similitud de `linkSiblings` con los vectores leídos como los lee Node: producto escalar
/// secuencial en `f64`. `None` si algún vector no se puede leer como Node o difieren en longitud
/// (en JS `y[i]` sería `undefined` y el producto `NaN`, caso que no se da con vectores validados).
pub(crate) fn similitud_como_node(x: &[f32], y: &[f32]) -> Option<f64> {
    if x.len() != y.len() {
        return None;
    }
    let (x, y) = (vector_como_node(x)?, vector_como_node(y)?);
    Some(x.iter().zip(&y).fold(0.0_f64, |dot, (p, q)| dot + p * q))
}

/// Libro de las similitudes de hermanas donde Node difiere de Rust por el redondeo de
/// `vec_to_json`: `(id_a, id_b)` -> similitud que Node guarda.
#[derive(Debug, Default)]
pub(crate) struct Libro {
    sustituidas: BTreeMap<(IdMemoria, IdMemoria), f64>,
}

impl Libro {
    /// Actualiza el libro con un paso ya ejecutado en Rust y devuelve lo que el comparador necesita.
    /// Solo mira `hermanas_enlazar` que haya terminado bien; en cualquier otro paso devuelve la
    /// huella de la tabla si hay filas sustituidas pendientes (siguen siendo diferencia).
    pub(super) fn tras_el_paso(
        &mut self,
        almacen: &mut Almacen,
        op: &str,
        args: &Json,
        resultado: &Json,
    ) -> Result<EmulacionDa2, ErrorArnes> {
        let mut similitud = None;
        if op == OP_HERMANAS {
            if let Some((a, b)) = ids_del_resultado(resultado) {
                // Con similitud explícita Node y Rust guardan el mismo número: sin emulación.
                let explicita = args
                    .campo("opciones")
                    .and_then(|o| o.campo("similarity"))
                    .is_some_and(|s| !matches!(s, Json::Nulo));
                let guardada = resultado.campo("similarity").and_then(Json::como_numero);
                let emulada = if explicita {
                    None
                } else {
                    let (x, y) = almacen.leer(|l| {
                        Ok((l.vector(Espacio::Trigger, a), l.vector(Espacio::Trigger, b)))
                    })?;
                    match (x, y) {
                        (Some(x), Some(y)) => similitud_como_node(&x, &y),
                        _ => None,
                    }
                };
                similitud = emulada;
                self.anotar((a, b), emulada, guardada);
            }
        }
        Ok(EmulacionDa2 {
            similitud,
            hermanas: self.huella(almacen)?,
        })
    }

    /// Anota una fila escrita por Rust: si la similitud que Node habría guardado difiere de la
    /// guardada, la fila queda sustituida; si coincide (o no hay nada que emular), deja de
    /// estarlo (una sustitución anterior de la misma fila quedó sobrescrita por el upsert).
    fn anotar(&mut self, par: (IdMemoria, IdMemoria), emulada: Option<f64>, guardada: Option<f64>) {
        match (emulada, guardada) {
            (Some(e), Some(g)) if e.to_bits() != g.to_bits() => {
                self.sustituidas.insert(par, e);
            }
            _ => {
                self.sustituidas.remove(&par);
            }
        }
    }

    /// Para arneses que no pasan por `hermanas_enlazar` (las herramientas: `remember` con
    /// `related_to`): repasa TODAS las filas de hermanas de la base, cuya similitud se calculó sin
    /// darla explícita, y anota las que Node habría guardado distintas.
    pub(crate) fn revisar_hermanas(&mut self, almacen: &mut Almacen) -> Result<(), ErrorAlmacen> {
        let filas = almacen.conexion.preparar(FILAS_HERMANAS)?.filas(&[], |f| {
            let s = if f.es_nulo(2)? {
                None
            } else {
                Some(f.numero(2)?)
            };
            Ok((f.entero(0)?, f.entero(1)?, s))
        })?;
        self.sustituidas.clear();
        for (a, b, guardada) in filas {
            let (Ok(a), Ok(b)) = (IdMemoria::nuevo(a), IdMemoria::nuevo(b)) else {
                continue;
            };
            let (x, y) = almacen
                .leer(|l| Ok((l.vector(Espacio::Trigger, a), l.vector(Espacio::Trigger, b))))?;
            let emulada = match (x, y) {
                (Some(x), Some(y)) => similitud_como_node(&x, &y),
                _ => None,
            };
            self.anotar((a, b), emulada, guardada);
        }
        Ok(())
    }

    /// Huella de `memory_sibling_edges` con las similitudes de Node, o `None` si no hay ninguna
    /// fila sustituida (la huella de Rust ya es la que se espera).
    pub(crate) fn huella(&self, almacen: &Almacen) -> Result<Option<HuellaHex>, ErrorAlmacen> {
        if self.sustituidas.is_empty() {
            return Ok(None);
        }
        huella_con_sustituciones(&almacen.conexion, &self.sustituidas).map(Some)
    }
}

/// Ids `(menor, mayor)` de un resultado de `hermanas_enlazar`, o `None` si fue un error.
fn ids_del_resultado(r: &Json) -> Option<(IdMemoria, IdMemoria)> {
    let a = r.campo("memory_id_a")?.como_numero()?;
    let b = r.campo("memory_id_b")?.como_numero()?;
    Some((IdMemoria::desde_js(a).ok()?, IdMemoria::desde_js(b).ok()?))
}

/// Huella de la tabla de hermanas con las similitudes sustituidas, SIN dejar rastro: todo ocurre
/// en un punto de guardado que se deshace (también si algo falla a medias).
fn huella_con_sustituciones(
    c: &Conexion,
    sustituidas: &BTreeMap<(IdMemoria, IdMemoria), f64>,
) -> Result<HuellaHex, ErrorAlmacen> {
    let punto = c.punto()?;
    let resultado = (|| {
        for ((a, b), s) in sustituidas {
            c.preparar(SUSTITUIR)?.ejecutar(&[s, a, b])?;
        }
        huella_tabla(c, TABLA_HERMANAS)
    })();
    c.volver_al_punto(punto)?;
    let h = resultado?;
    Ok((h.filas, hex_codificar(&h.huella)))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn el_redondeo_es_el_de_vec_to_json_a_seis_decimales() {
        // Lejos de un empate exacto: 0.1234564 baja a 0.123456, 0.9999996 sube a 1 y -4e-7 queda en 0.
        let v = vector_como_node(&[0.123_456_4_f32, 0.999_999_6_f32, -0.000_000_4_f32, 0.5]);
        assert_eq!(v, Some(vec![0.123_456, 1.0, 0.0, 0.5]));
    }

    #[test]
    fn nan_es_null_y_un_infinito_inutiliza_el_vector() {
        assert_eq!(vector_como_node(&[f32::NAN, 1.0]), Some(vec![0.0, 1.0]));
        assert_eq!(vector_como_node(&[f32::INFINITY]), None);
    }

    #[test]
    fn el_producto_es_secuencial_en_f64_sobre_los_valores_redondeados() {
        let (x, y) = ([0.123_456_7_f32, 0.5], [0.25_f32, 0.000_000_4_f32]);
        // Redondeados: [0.123457, 0.5] y [0.25, 0.0]; 0 + 0.123457*0.25 + 0.5*0.
        let esperado = 0.123_457_f64 * 0.25 + 0.5 * 0.0;
        assert_eq!(
            similitud_como_node(&x, &y).map(f64::to_bits),
            Some(esperado.to_bits())
        );
        // Longitudes distintas: no hay emulación.
        assert_eq!(similitud_como_node(&x, &[1.0]), None);
    }
}
