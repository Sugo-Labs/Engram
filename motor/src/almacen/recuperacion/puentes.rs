//! Puentes del grafo en el recall (`bridges.computeBridges`, `bridges.js`, A4(a) del roadmap): la
//! ESTRUCTURA que conecta los resultados entre sí y con el resto del corpus, para que el agente
//! pueda encadenar un segundo salto con criterio. No añade memorias al resultado ni toca el
//! ranking: es metadata sobre lo ya recuperado.
//!
//! Dos productos, ambos baratos (consultas indexadas, sin KNN extra):
//! - [`ParPuente`]: aristas ENTRE los ids devueltos, de tres fuentes por orden de fuerza: hermanas
//!   (`memory_sibling_edges`, juicio manual) > co-recall PMI (`memory_edges`) > entidad compartida
//!   ponderada por IDF (compartir una entidad rara informa; un hub no);
//! - [`PuenteSaliente`]: entidades-puente de las semillas hacia memorias activas FUERA del
//!   resultado, con cuántas esperan al otro lado.
//!
//! Se porta entero, política incluida (rangos, desduplicado por par, orden, umbral de IDF), y no solo
//! el SQL: es una función pura de lo que dicen las tablas, y partirla obligaría al motor a repetir
//! sus detalles. El IDF y el display de las entidades son los de `grafo` (una sola fuente).
//!
//! Dos detalles de paridad que no se ven a primera vista: el orden de aparición de las filas decide
//! los empates (JavaScript ordena de forma estable y su `Map` conserva el primer sitio de una clave
//! que se vuelve a escribir), y el orden alfabético de las entidades usa `localeCompare`, que
//! `comparar_locale` solo reproduce para ASCII (divergencia conocida, declarada en `compat_js`).
//!
//! Node traga cualquier error y devuelve la estructura vacía («metadata opcional: nunca rompe el
//! recall»). Aquí el error sube: degradar es decisión del recall del motor.
//!
//! Puerta pública: [`puentes`], [`OpcionesPuentes`], [`Puentes`], [`ParPuente`], [`TipoPuente`] y
//! [`PuenteSaliente`].

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use crate::almacen::grafo::{display_de, idf_por_frecuencia, total_de_activas};
use crate::almacen::id::IdMemoria;
use crate::almacen::modelo::{ids_json, textos_json, CampoFila};
use crate::almacen::transaccion::Lectura;
use crate::compat_js::{a_fijo_js, comparar_locale, redondear_js};
use crate::error::ErrorAlmacen;
use crate::json::{numero_a_texto, objeto, Valor as Json};

/// Hermanas entre los ids devueltos (`bridges.js:100-104`): `?1` es la lista de ids.
const HERMANAS: &str = "SELECT memory_id_a, memory_id_b, similarity FROM memory_sibling_edges WHERE memory_id_a IN (SELECT value FROM json_each(?1)) AND memory_id_b IN (SELECT value FROM json_each(?1))";
/// Co-recall PMI entre los ids devueltos (`bridges.js:112-117`). El `ORDER BY` decide qué entidad
/// gana cuando dos aristas del mismo par pesan igual.
const PMI: &str = "SELECT memory_id_a, memory_id_b, entity, pmi_score, cooccurrence_count FROM memory_edges WHERE memory_id_a IN (SELECT value FROM json_each(?1)) AND memory_id_b IN (SELECT value FROM json_each(?1)) AND pmi_score IS NOT NULL ORDER BY pmi_score DESC";
/// Entidades de los ids devueltos (`bridges.js:123-125`). Sin `ORDER BY`, como en Node: el orden
/// de las filas decide el orden de los miembros de cada entidad y, con él, los empates.
const ENTIDADES_DE: &str = "SELECT memory_id, entity FROM memory_entities WHERE memory_id IN (SELECT value FROM json_each(?1))";
/// Frecuencia de documento de unas entidades sobre el corpus activo (`bridges.js:209-215`).
const FRECUENCIA: &str = "SELECT e.entity, COUNT(DISTINCT e.memory_id) FROM memory_entities e JOIN memories m ON m.id = e.memory_id WHERE m.superseded_by IS NULL AND e.entity IN (SELECT value FROM json_each(?1)) GROUP BY e.entity";
/// Entidades de las semillas con memorias activas fuera del resultado (`bridges.js:171-179`):
/// `?1` todos los ids devueltos y `?2` las semillas. Sin `ORDER BY`: el orden final lo fija un
/// orden total posterior.
const HACIA_FUERA: &str = "SELECT e.entity, COUNT(DISTINCT e.memory_id) FROM memory_entities e JOIN memories m ON m.id = e.memory_id WHERE m.superseded_by IS NULL AND e.memory_id NOT IN (SELECT value FROM json_each(?1)) AND e.entity IN (SELECT entity FROM memory_entities WHERE memory_id IN (SELECT value FROM json_each(?2))) GROUP BY e.entity";

/// IDF mínimo para que una entidad cuente como puente: filtra los hubs ubicuos (`bridges.js:50`).
const IDF_MINIMO: f64 = 0.7;

/// Fuente de una arista entre resultados, de más a menos fuerte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TipoPuente {
    /// Juicio manual (`related_to`).
    Hermana,
    /// Co-recall Hebbiano con PMI.
    Pmi,
    /// Entidad compartida ponderada por IDF.
    Entidad,
}

impl TipoPuente {
    /// Fuerza relativa (`RANK` de Node): manda la fuente, y a igual fuente, el peso.
    fn rango(self) -> u8 {
        match self {
            TipoPuente::Hermana => 3,
            TipoPuente::Pmi => 2,
            TipoPuente::Entidad => 1,
        }
    }

    /// El `kind` que escribe Node.
    fn etiqueta(self) -> &'static str {
        match self {
            TipoPuente::Hermana => "sibling",
            TipoPuente::Pmi => "pmi",
            TipoPuente::Entidad => "entity",
        }
    }
}

/// Una arista entre dos de los resultados (`a < b`).
#[derive(Debug, Clone, PartialEq)]
pub struct ParPuente {
    /// Extremo menor de la arista.
    pub a: IdMemoria,
    /// Extremo mayor de la arista.
    pub b: IdMemoria,
    /// Clase de arista.
    pub tipo: TipoPuente,
    /// Texto legible de la arista, con el formato de Node (`toFixed(2)` incluido).
    pub etiqueta: String,
    /// Peso de la arista.
    pub peso: f64,
}

/// Una entidad-puente hacia memorias activas fuera del resultado.
#[derive(Debug, Clone, PartialEq)]
pub struct PuenteSaliente {
    /// Forma de display de la entidad.
    pub entidad: String,
    /// Cuántas memorias activas esperan al otro lado.
    pub otros: i64,
    /// IDF redondeado a 3 decimales.
    pub idf: f64,
}

/// Lo que devolvía `computeBridges`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Puentes {
    /// Aristas entre dos de los resultados.
    pub pares: Vec<ParPuente>,
    /// Entidades que llevan a memorias no devueltas.
    pub hacia_fuera: Vec<PuenteSaliente>,
}

impl Puentes {
    /// La forma JSON de Node: `pairs` y `outward`.
    pub fn a_json(&self) -> Json {
        let pares = self
            .pares
            .iter()
            .map(|p| {
                objeto([
                    ("a", p.a.a_json()),
                    ("b", p.b.a_json()),
                    ("kind", Json::Texto(p.tipo.etiqueta().to_owned())),
                    ("label", Json::Texto(p.etiqueta.clone())),
                    ("weight", Json::Numero(p.peso)),
                ])
            })
            .collect();
        let fuera = self
            .hacia_fuera
            .iter()
            .map(|p| {
                objeto([
                    ("entity", Json::Texto(p.entidad.clone())),
                    ("others", Json::Numero(p.otros as f64)),
                    ("idf", Json::Numero(p.idf)),
                ])
            })
            .collect();
        objeto([
            ("pairs", Json::Lista(pares)),
            ("outward", Json::Lista(fuera)),
        ])
    }
}

/// Topes de [`puentes`]. El llamador los resuelve (en Node, `Number.isInteger` y rango; si no, el
/// valor por defecto).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpcionesPuentes {
    /// Aristas entre resultados que se reportan (las más fuertes).
    pub max_pares: usize,
    /// Entidades-puente hacia fuera del resultado.
    pub max_hacia_fuera: usize,
    /// Resultados del primario que ejercen de semilla de los puentes hacia fuera.
    pub semillas: usize,
}

impl Default for OpcionesPuentes {
    /// `DEFAULT_MAX_PAIRS`, `DEFAULT_MAX_OUTWARD` y `DEFAULT_SEEDS` (`bridges.js:46-50`).
    fn default() -> Self {
        OpcionesPuentes {
            max_pares: 4,
            max_hacia_fuera: 2,
            semillas: 3,
        }
    }
}

/// IDF de unas entidades sobre el corpus activo: `log(N / df)` con suelo en 0. Una consulta de
/// frecuencias para todas; sin entidades, nada que consultar.
fn idf_de(l: &Lectura<'_>, entidades: &[String]) -> Result<HashMap<String, f64>, ErrorAlmacen> {
    if entidades.is_empty() {
        return Ok(HashMap::new());
    }
    let total = total_de_activas(l)?;
    let df: HashMap<String, i64> = l
        .conexion()
        .preparar(FRECUENCIA)?
        .filas(&[&textos_json(entidades)?], |f| {
            Ok((f.texto(0)?.to_owned(), f.entero(1)?))
        })?
        .into_iter()
        .collect();
    Ok(entidades
        .iter()
        .map(|e| (e.clone(), idf_por_frecuencia(total, df.get(e).copied())))
        .collect())
}

/// Un número como lo escribe JavaScript en una plantilla de texto (`${n}`): entero sin `.0` y
/// `null` para NULL (el contador de coincidencias puede leerse como real o como entero).
fn texto_de_numero(n: Option<f64>) -> String {
    n.map_or_else(|| "null".to_owned(), numero_a_texto)
}

/// Aristas deduplicadas por par: se queda la fuente más fuerte y, a igual fuente, el peso mayor
/// (estricto: en un empate gana la que llegó primero). Conserva el orden de la PRIMERA aparición de
/// cada par, como el `Map` de Node.
#[derive(Default)]
struct Aristas {
    orden: Vec<ParPuente>,
    posicion: HashMap<(IdMemoria, IdMemoria), usize>,
}

impl Aristas {
    fn guardar(
        &mut self,
        x: IdMemoria,
        y: IdMemoria,
        tipo: TipoPuente,
        etiqueta: String,
        peso: f64,
    ) {
        let (a, b) = (x.min(y), x.max(y));
        let nueva = ParPuente {
            a,
            b,
            tipo,
            etiqueta,
            peso,
        };
        match self.posicion.get(&(a, b)) {
            None => {
                self.posicion.insert((a, b), self.orden.len());
                self.orden.push(nueva);
            }
            Some(&i) => {
                let previa = &self.orden[i];
                if tipo.rango() > previa.tipo.rango()
                    || (tipo.rango() == previa.tipo.rango() && peso > previa.peso)
                {
                    self.orden[i] = nueva;
                }
            }
        }
    }
}

/// Aristas entre los ids devueltos (`bridgePairs`).
fn pares_entre(
    l: &Lectura<'_>,
    ids: &[IdMemoria],
    maximo: usize,
) -> Result<Vec<ParPuente>, ErrorAlmacen> {
    if maximo == 0 {
        return Ok(Vec::new());
    }
    let lista = ids_json(ids)?;
    let c = l.conexion();
    let mut aristas = Aristas::default();

    // 1) Hermanas: juicio manual, la señal más fuerte.
    for (a, b, similitud) in c.preparar(HERMANAS)?.filas(&[&lista], |f| {
        Ok((
            IdMemoria::leer(f, 0)?,
            IdMemoria::leer(f, 1)?,
            f.opcional(2, |f, i| f.numero(i))?,
        ))
    })? {
        let sufijo = similitud.map_or_else(String::new, |s| format!(" (sim {})", a_fijo_js(s, 2)));
        aristas.guardar(
            a,
            b,
            TipoPuente::Hermana,
            format!("hermanas related_to{sufijo}"),
            similitud.unwrap_or(0.0),
        );
    }

    // 2) Co-recall PMI: evidencia Hebbiana real (`pmi_score` no nulo).
    for (a, b, entidad, pmi, coincidencias) in c.preparar(PMI)?.filas(&[&lista], |f| {
        Ok((
            IdMemoria::leer(f, 0)?,
            IdMemoria::leer(f, 1)?,
            f.texto(2)?.to_owned(),
            f.numero(3)?,
            f.opcional(4, |f, i| f.numero(i))?,
        ))
    })? {
        let visible = display_de(l, &entidad)?;
        aristas.guardar(
            a,
            b,
            TipoPuente::Pmi,
            format!(
                "co-recall PMI {} vía «{visible}» ({}×)",
                a_fijo_js(pmi, 2),
                texto_de_numero(coincidencias)
            ),
            pmi,
        );
    }

    // 3) Entidad compartida ponderada por IDF (los hubs aportan ~0 información).
    let filas = c.preparar(ENTIDADES_DE)?.filas(&[&lista], |f| {
        Ok((IdMemoria::leer(f, 0)?, f.texto(1)?.to_owned()))
    })?;
    if !filas.is_empty() {
        let mut distintas: Vec<String> = Vec::new();
        let mut miembros: Vec<(String, Vec<IdMemoria>)> = Vec::new();
        let mut indice: HashMap<String, usize> = HashMap::new();
        for (id, entidad) in filas {
            let i = *indice.entry(entidad.clone()).or_insert_with(|| {
                distintas.push(entidad.clone());
                miembros.push((entidad, Vec::new()));
                miembros.len() - 1
            });
            miembros[i].1.push(id);
        }
        let idf = idf_de(l, &distintas)?;
        for (entidad, ids_de_entidad) in &miembros {
            let peso = idf.get(entidad).copied().unwrap_or(0.0);
            if peso < IDF_MINIMO || ids_de_entidad.len() < 2 {
                continue;
            }
            let visible = display_de(l, entidad)?;
            for (i, x) in ids_de_entidad.iter().enumerate() {
                for y in &ids_de_entidad[i + 1..] {
                    aristas.guardar(
                        *x,
                        *y,
                        TipoPuente::Entidad,
                        format!("comparten «{visible}»"),
                        peso,
                    );
                }
            }
        }
    }

    let mut orden = aristas.orden;
    // `(RANK[y] - RANK[x]) || (y.weight - x.weight) || (x.a - y.a)`, sobre un sort estable.
    orden.sort_by(|x, y| {
        y.tipo
            .rango()
            .cmp(&x.tipo.rango())
            .then(y.peso.partial_cmp(&x.peso).unwrap_or(Ordering::Equal))
            .then(x.a.cmp(&y.a))
    });
    orden.truncate(maximo);
    Ok(orden)
}

/// Entidades-puente de las semillas hacia memorias activas fuera del resultado
/// (`bridgeOutward`): raras primero (IDF) y, de desempate, las que tienen más memorias esperando.
fn salientes(
    l: &Lectura<'_>,
    todos: &[IdMemoria],
    semillas: &[IdMemoria],
    maximo: usize,
) -> Result<Vec<PuenteSaliente>, ErrorAlmacen> {
    if maximo == 0 || semillas.is_empty() {
        return Ok(Vec::new());
    }
    let filas = l
        .conexion()
        .preparar(HACIA_FUERA)?
        .filas(&[&ids_json(todos)?, &ids_json(semillas)?], |f| {
            Ok((f.texto(0)?.to_owned(), f.entero(1)?))
        })?;
    if filas.is_empty() {
        return Ok(Vec::new());
    }
    let claves: Vec<String> = filas.iter().map(|(e, _)| e.clone()).collect();
    let idf = idf_de(l, &claves)?;
    let mut candidatas = Vec::with_capacity(filas.len());
    for (clave, otros) in filas {
        let peso = idf.get(&clave).copied().unwrap_or(0.0);
        candidatas.push((display_de(l, &clave)?, otros, peso));
    }
    candidatas.retain(|(_, otros, peso)| *peso >= IDF_MINIMO && *otros > 0);
    candidatas.sort_by(|x, y| {
        y.2.partial_cmp(&x.2)
            .unwrap_or(Ordering::Equal)
            .then(y.1.cmp(&x.1))
            .then_with(|| comparar_locale(&x.0, &y.0))
    });
    candidatas.truncate(maximo);
    Ok(candidatas
        .into_iter()
        .map(|(entidad, otros, peso)| PuenteSaliente {
            entidad,
            otros,
            idf: redondear_js(peso * 1000.0) / 1000.0,
        })
        .collect())
}

/// Computa los puentes del grafo para los resultados PRIMARIOS de un recall (`ids`, en el orden del
/// resultado: los primeros `semillas` ejercen de semilla de los puentes hacia fuera). Solo lee.
/// Sin ids, estructura vacía; con uno solo no hay aristas entre resultados pero sí puentes.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn puentes(
    l: &Lectura<'_>,
    ids: &[IdMemoria],
    o: &OpcionesPuentes,
) -> Result<Puentes, ErrorAlmacen> {
    let mut vistos = HashSet::new();
    let ids: Vec<IdMemoria> = ids.iter().copied().filter(|i| vistos.insert(*i)).collect();
    if ids.is_empty() {
        return Ok(Puentes::default());
    }
    let semillas = &ids[..o.semillas.min(ids.len())];
    Ok(Puentes {
        pares: if ids.len() >= 2 {
            pares_entre(l, &ids, o.max_pares)?
        } else {
            Vec::new()
        },
        hacia_fuera: salientes(l, &ids, semillas, o.max_hacia_fuera)?,
    })
}
