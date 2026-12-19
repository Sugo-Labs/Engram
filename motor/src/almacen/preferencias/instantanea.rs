//! Instantánea del conjunto: capas sin fechas ([`FormaDeCapa`]) y entradas con su id real, tal
//! como queda tras aplicar una revisión. Es lo que guarda `preferencias_revisiones.instantanea`, lo
//! que se restaura y la forma con que se compara lo aplicado con lo simulado.
//!
//! Invariante (protegido por los campos privados y [`Instantanea::nueva`]): nombres de capa
//! únicos, ids de entrada únicos, toda entrada en la base o en una capa de la propia instantánea,
//! y capas y entradas en orden canónico. Así dos instantáneas del mismo conjunto son iguales con
//! `==`.
//!
//! JSON: `{"capas":[{"nombre","cuando","ficheros"}...],"entradas":[{"id","capa","orden","trigger","lesson"}...]}`
//! (`capa` es `"base"` o el nombre; `orden`, número o `null`). Al leerlo de la base es entrada NO
//! fiable: se acota su tamaño y cualquier fallo es un texto de detalle, nunca un pánico.
//!
//! Puerta pública: [`Instantanea`] e [`INSTANTANEA_MAX`].

use std::collections::HashSet;

use super::{
    capa_desde_texto, comparar_entradas, nombre_visible, Conjunto, Entrada, FormaDeCapa, Revision,
};
use crate::almacen::capas::{CuandoDeCapa, NombreDeCapa, PatronesDeCapa};
use crate::almacen::id::IdMemoria;
use crate::compat_js::{es_entero_js, ENTERO_SEGURO_JS};
use crate::json::{self, objeto, Valor};

/// Tope del JSON de una instantánea o de unas cuentas que se acepta leer de la base. Cada capa
/// está acotada por el tope de capa y el número de capas por el uso; 64 MiB es varios órdenes por
/// encima de cualquier conjunto real y frena una fila dañada u hostil antes de interpretarla.
pub const INSTANTANEA_MAX: usize = 64 * 1024 * 1024;

/// Ver la cabecera del módulo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instantanea {
    capas: Vec<FormaDeCapa>,
    entradas: Vec<Entrada>,
}

impl Instantanea {
    /// Valida y ordena.
    ///
    /// # Errors
    ///
    /// El detalle si se repite un nombre de capa o un id, o si una entrada apunta a una capa que
    /// no está en `capas`.
    pub fn nueva(
        mut capas: Vec<FormaDeCapa>,
        mut entradas: Vec<Entrada>,
    ) -> Result<Instantanea, String> {
        let mut nombres = HashSet::new();
        for c in &capas {
            if !nombres.insert(c.nombre.clone()) {
                return Err(format!("la capa «{}» está repetida", c.nombre.como_texto()));
            }
        }
        let mut ids = HashSet::new();
        for e in &entradas {
            if !ids.insert(e.id) {
                return Err(format!("la entrada #{} está repetida", e.id));
            }
            if let Some(capa) = &e.capa {
                if !nombres.contains(capa) {
                    return Err(format!(
                        "la entrada #{} está en la capa «{}», que no figura",
                        e.id,
                        capa.como_texto()
                    ));
                }
            }
        }
        capas.sort_by(|a, b| a.nombre.cmp(&b.nombre));
        entradas.sort_by(comparar_entradas);
        Ok(Instantanea { capas, entradas })
    }

    /// La de un conjunto leído de la base (ya cumple el invariante por construcción).
    pub(super) fn de_conjunto(c: &Conjunto) -> Instantanea {
        Instantanea {
            capas: c.capas.iter().map(FormaDeCapa::from).collect(),
            entradas: c.entradas.clone(),
        }
    }

    /// Las capas, por nombre.
    pub fn capas(&self) -> &[FormaDeCapa] {
        &self.capas
    }

    /// Las entradas, en orden canónico.
    pub fn entradas(&self) -> &[Entrada] {
        &self.entradas
    }

    /// Como JSON (ver la cabecera del módulo).
    pub fn a_json(&self) -> Valor {
        let texto = |t: &str| Valor::Texto(t.to_owned());
        let capas = self
            .capas
            .iter()
            .map(|c| {
                objeto([
                    ("nombre", texto(c.nombre.como_texto())),
                    ("cuando", texto(c.cuando.como_texto())),
                    (
                        "ficheros",
                        Valor::Lista(
                            c.ficheros
                                .como_lista()
                                .iter()
                                .map(|p| texto(p.como_texto()))
                                .collect(),
                        ),
                    ),
                ])
            })
            .collect();
        let entradas = self
            .entradas
            .iter()
            .map(|e| {
                objeto([
                    ("id", e.id.a_json()),
                    ("capa", texto(nombre_visible(e.capa.as_ref()))),
                    (
                        "orden",
                        e.orden.map_or(Valor::Nulo, |n| Valor::Numero(n as f64)),
                    ),
                    ("trigger", texto(&e.trigger)),
                    ("lesson", texto(&e.lesson)),
                ])
            })
            .collect();
        objeto([
            ("capas", Valor::Lista(capas)),
            ("entradas", Valor::Lista(entradas)),
        ])
    }

    /// Inversa de [`Instantanea::a_json`] desde el TEXTO guardado, no fiable: acotado a
    /// [`INSTANTANEA_MAX`], estricto en campos y tipos, y validado con [`Instantanea::nueva`].
    ///
    /// # Errors
    ///
    /// El detalle de lo primero que no se pueda interpretar.
    pub fn desde_texto(texto: &str) -> Result<Instantanea, String> {
        let v = leer_acotado(texto, "la instantánea")?;
        let o = campos(&v, "la instantánea", &["capas", "entradas"])?;
        let lista = |campo: &str| {
            o.obtener(campo)
                .and_then(Valor::como_lista)
                .ok_or_else(|| format!("la instantánea no trae «{campo}» como lista"))
        };
        let capas = lista("capas")?
            .iter()
            .map(capa_desde_json)
            .collect::<Result<Vec<_>, _>>()?;
        let entradas = lista("entradas")?
            .iter()
            .map(entrada_desde_json)
            .collect::<Result<Vec<_>, _>>()?;
        Instantanea::nueva(capas, entradas)
    }
}

// ── Lectura de JSON guardado (no fiable), común a instantáneas y cuentas ──────────────────────

/// Interpreta el texto `que` acotado a [`INSTANTANEA_MAX`].
fn leer_acotado(texto: &str, que: &str) -> Result<Valor, String> {
    if texto.len() > INSTANTANEA_MAX {
        return Err(format!("{que} pasa de {INSTANTANEA_MAX} bytes"));
    }
    json::leer(texto).map_err(|e| format!("{que}: {e}"))
}

/// Lista JSON guardada (`que` para el detalle), acotada.
pub(super) fn lista_desde_texto(texto: &str, que: &str) -> Result<Vec<Valor>, String> {
    match leer_acotado(texto, que)? {
        Valor::Lista(l) => Ok(l),
        _ => Err(format!("{que} no es una lista")),
    }
}

/// Los campos de un objeto JSON no fiable, sin desconocidos.
pub(super) fn campos<'a>(
    v: &'a Valor,
    que: &str,
    admitidos: &[&str],
) -> Result<&'a json::Objeto, String> {
    let o = v
        .como_objeto()
        .ok_or_else(|| format!("{que} no es un objeto"))?;
    match o.iter().find(|(k, _)| !admitidos.contains(k)) {
        Some((k, _)) => Err(format!("campo desconocido «{k}» en {que}")),
        None => Ok(o),
    }
}

pub(super) fn texto_de<'a>(o: &'a json::Objeto, campo: &str, que: &str) -> Result<&'a str, String> {
    o.obtener(campo)
        .and_then(Valor::como_texto)
        .ok_or_else(|| format!("{que} no trae «{campo}» como texto"))
}

/// Id de memoria de un campo JSON no fiable.
pub(super) fn id_de(v: Option<&Valor>) -> Result<IdMemoria, String> {
    v.and_then(Valor::como_numero)
        .and_then(|n| IdMemoria::desde_js(n).ok())
        .ok_or_else(|| "id que no es un entero mayor que 0".to_owned())
}

/// Revisión de un campo JSON no fiable.
pub(super) fn revision_de(v: Option<&Valor>) -> Result<Revision, String> {
    v.and_then(Valor::como_numero)
        .filter(|n| es_entero_js(*n) && (0.0..=ENTERO_SEGURO_JS).contains(n))
        .and_then(|n| Revision::nueva(n as i64).ok())
        .ok_or_else(|| "revisión que no es un entero no negativo".to_owned())
}

/// Capa (`"base"` o nombre) de un texto no fiable.
pub(super) fn capa_de(texto: &str) -> Result<Option<NombreDeCapa>, String> {
    capa_desde_texto(texto).map_err(|e| e.to_string())
}

fn capa_desde_json(v: &Valor) -> Result<FormaDeCapa, String> {
    const QUE: &str = "una capa";
    let o = campos(v, QUE, &["nombre", "cuando", "ficheros"])?;
    let ficheros = o
        .obtener("ficheros")
        .and_then(Valor::como_lista)
        .ok_or("una capa no trae «ficheros» como lista")?
        .iter()
        .map(|p| p.como_texto().ok_or("un patrón de una capa no es texto"))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(FormaDeCapa {
        nombre: NombreDeCapa::nuevo(texto_de(o, "nombre", QUE)?).map_err(|e| e.to_string())?,
        cuando: CuandoDeCapa::nuevo(texto_de(o, "cuando", QUE)?).map_err(|e| e.to_string())?,
        ficheros: PatronesDeCapa::nuevos(&ficheros).map_err(|e| e.to_string())?,
    })
}

fn entrada_desde_json(v: &Valor) -> Result<Entrada, String> {
    const QUE: &str = "una entrada";
    let o = campos(v, QUE, &["id", "capa", "orden", "trigger", "lesson"])?;
    let capa = capa_de(texto_de(o, "capa", QUE)?)?;
    let orden = match o.obtener("orden") {
        Some(Valor::Nulo) => None,
        Some(Valor::Numero(n)) if es_entero_js(*n) && n.abs() <= ENTERO_SEGURO_JS => {
            Some(*n as i64)
        }
        _ => return Err("una entrada no trae «orden» como entero o null".to_owned()),
    };
    let trigger = texto_de(o, "trigger", QUE)?;
    let lesson = texto_de(o, "lesson", QUE)?;
    if trigger.is_empty() || lesson.is_empty() {
        return Err("una entrada trae un texto vacío".to_owned());
    }
    Ok(Entrada {
        id: id_de(o.obtener("id"))?,
        capa,
        orden,
        trigger: trigger.to_owned(),
        lesson: lesson.to_owned(),
    })
}
