//! La línea base de cada modo: la red anti-regresión del recall (porte de `compareBaseline` y
//! `writeBaseline` de `bin/eval.js`).
//!
//! Congela el resultado de un modo y FALLA si una métrica retrocede más que la tolerancia o si una
//! consulta que antes encontraba su relevante deja de hacerlo (o un negativo empieza a violar).
//! Cualquier cambio de pesos, umbral, modelo o estrategia de embebido se mide contra ella.
//!
//! Puerta pública: [`comparar`], [`congelar`] y [`Comparacion`].

use std::path::Path;

use super::argumentos::Opciones;
use super::ejecucion::{Medida, Resultado};
use super::informe::json_agregado;
use super::metricas::r3;
use crate::compat_js::{a_cadena_js, iso_desde_ms};
use crate::escritura_atomica;
use crate::json::{escribir_sangrado, leer, numero_a_texto, Objeto, Valor};
use crate::lectura_acotada::TOPE_FICHERO_DE_USUARIO;

/// Caída máxima tolerada en las métricas agregadas antes de fallar.
const TOLERANCIA: f64 = 0.02;

/// Veredicto de comparar con la línea base.
#[derive(Debug, Clone, PartialEq)]
pub enum Comparacion {
    /// No hay línea base congelada para el modo: nada que comparar.
    SinBase,
    /// Sin regresiones; trae la fecha en que se congeló la base.
    Limpia {
        /// `generated_at_iso` de la base.
        generada: String,
    },
    /// Regresiones detectadas, una frase cada una.
    Regresion(Vec<String>),
}

/// Texto de un campo de la base como lo interpola `${x}` en JS.
fn texto_de(v: Option<&Valor>) -> String {
    v.map_or_else(|| "undefined".to_owned(), a_cadena_js)
}

/// Compara `r` con la línea base de `ruta`.
///
/// # Errors
/// El mensaje de una base que existe pero no se lee o no es JSON: seguir como si no hubiera base
/// dejaría pasar una regresión.
pub fn comparar(ruta: &Path, r: &Resultado) -> Result<Comparacion, String> {
    if !ruta.exists() {
        return Ok(Comparacion::SinBase);
    }
    let texto = crate::lectura_acotada::leer_texto_estricto(ruta, TOPE_FICHERO_DE_USUARIO)
        .map_err(|e| e.to_string())?;
    let base = leer(&texto).map_err(|e| e.to_string())?;
    // Sin `aggregate` la base no tiene nada con lo que comparar: Node reventaba con una excepción
    // (leía `aggregate.precision_at_k`); aquí es un error claro, no un gate que pasa en silencio.
    let agregado = base
        .campo("aggregate")
        .filter(|a| a.como_objeto().is_some())
        .ok_or_else(|| {
            format!(
                "la línea base {} no tiene `aggregate`; regenérala con --update-baseline",
                ruta.display()
            )
        })?;
    let mut regresiones = Vec::new();
    for (nombre, actual) in r.agregado.comparables() {
        let previo = agregado.campo(nombre).and_then(Valor::como_numero);
        if let Some(b) = previo.filter(|b| actual + TOLERANCIA < *b) {
            regresiones.push(format!(
                "{nombre}: {} → {} (Δ {})",
                numero_a_texto(b),
                numero_a_texto(actual),
                numero_a_texto(r3(actual - b))
            ));
        }
    }
    let limpios_previos = agregado
        .campo("negatives_clean")
        .and_then(Valor::como_numero);
    if let Some(b) = limpios_previos.filter(|b| (r.agregado.negativos_limpios as f64) < *b) {
        regresiones.push(format!(
            "negativos limpios: {} → {}",
            numero_a_texto(b),
            r.agregado.negativos_limpios
        ));
    }
    // Regresión por consulta: una que ANTES encontraba su relevante y ahora no.
    let previas: Vec<&Valor> = base
        .campo("per_query")
        .and_then(Valor::como_lista)
        .map(|l| l.iter().collect())
        .unwrap_or_default();
    for e in &r.entradas {
        let id = e
            .caso
            .id
            .as_ref()
            .map_or_else(|| "undefined".to_owned(), a_cadena_js);
        // Como un objeto de JS indexado por id: gana la última con ese id.
        let Some(previa) = previas.iter().rev().find(|p| texto_de(p.campo("id")) == id) else {
            continue;
        };
        let antes = |campo: &str| previa.campo(campo) == Some(&Valor::Booleano(true));
        match &e.medida {
            Medida::Positiva(m) if antes("found") && !m.encontrada => {
                regresiones.push(format!(
                    "{id}: dejó de encontrar relevante (rank previo {})",
                    texto_de(previa.campo("first_hit_rank"))
                ));
            }
            Medida::Negativa {
                limpia: false,
                violadores,
            } if antes("negative_clean") => {
                regresiones.push(format!(
                    "{id}: negativo ahora viola ({})",
                    violadores
                        .iter()
                        .map(i64::to_string)
                        .collect::<Vec<_>>()
                        .join(",")
                ));
            }
            _ => {}
        }
    }
    Ok(if regresiones.is_empty() {
        Comparacion::Limpia {
            generada: texto_de(base.campo("generated_at_iso")),
        }
    } else {
        Comparacion::Regresion(regresiones)
    })
}

/// Congela `r` como línea base en `ruta` (escritura atómica: una base a medias dejaría el gate
/// ciego o con falsas regresiones).
///
/// `ahora_ms` fecha la base; `umbral_hook` es el del modo hook de esa máquina, que viaja en el
/// fichero para saber con qué umbral se midió.
///
/// # Errors
/// El mensaje del fallo de escritura.
pub fn congelar(
    ruta: &Path,
    r: &Resultado,
    o: &Opciones,
    umbral_hook: f64,
    ahora_ms: i64,
) -> Result<(), String> {
    // `toISOString().replace(/\.\d+Z$/, 'Z')`: sin milésimas.
    let iso = iso_desde_ms(ahora_ms);
    let fecha = match iso.split_once('.') {
        Some((cabeza, _)) => format!("{cabeza}Z"),
        None => iso,
    };
    let por_consulta = r
        .entradas
        .iter()
        .map(|e| {
            let mut q = Objeto::new();
            if let Some(id) = &e.caso.id {
                q.insertar("id", id.clone());
            }
            if let Some(m) = &e.caso.modo {
                q.insertar("mode", m.clone());
            }
            let (found, rango, limpia, ndcg) = match &e.medida {
                Medida::Positiva(m) => (
                    Valor::Booleano(m.encontrada),
                    m.rango_acierto
                        .map_or(Valor::Nulo, |x| Valor::Numero(x as f64)),
                    Valor::Nulo,
                    Valor::Numero(m.ndcg),
                ),
                Medida::Negativa { limpia, .. } => (
                    Valor::Nulo,
                    Valor::Nulo,
                    Valor::Booleano(*limpia),
                    Valor::Nulo,
                ),
            };
            q.insertar("found", found);
            q.insertar("first_hit_rank", rango);
            q.insertar("negative_clean", limpia);
            q.insertar("ndcg", ndcg);
            Valor::Objeto(q)
        })
        .collect();
    let mut base = Objeto::new();
    base.insertar("mode", Valor::Texto(o.modo.nombre().to_owned()));
    base.insertar("golden", Valor::Texto(o.banco.nombre().to_owned()));
    base.insertar("generated_at_iso", Valor::Texto(fecha));
    base.insertar("hook_threshold", Valor::Numero(umbral_hook));
    base.insertar("fetch_k", Valor::Numero(o.candidatos as f64));
    base.insertar("aggregate", json_agregado(&r.agregado));
    base.insertar("per_query", Valor::Lista(por_consulta));
    let mut texto = escribir_sangrado(&Valor::Objeto(base)).map_err(|e| e.to_string())?;
    texto.push('\n');
    escritura_atomica::escribir(ruta, texto.as_bytes()).map_err(|e| e.to_string())
}
