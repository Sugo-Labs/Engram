//! Detección de «topics activos» para el boost del recall (porte de `src/topic-boost.js`).
//!
//! Dado el texto de una consulta y los topics que existen en el corpus, decide qué topics está
//! «tratando» el usuario para que el recall aplique un boost suave a sus memorias. Es BOOST, no
//! filtro: reordena, nunca descarta, para conservar las asociaciones remotas de otros topics.
//!
//! Filosofía, token DISTINTIVO y no slug literal: el usuario dice «miura recall», no
//! «miura-recall», y un topic como «sugo-ia-arquitectura» casi nunca aparece literal. Se
//! tokeniza cada topic, se calcula en cuántos topics distintos aparece cada token (frecuencia de
//! documento) y un topic se activa si el prompt contiene suficientes tokens DISTINTIVOS (los de
//! frecuencia baja). Un token genérico como «sugo», presente en una docena de topics, no
//! dispara nada.
//!
//! Puerta pública: [`tokenizar`], [`construir_indice_de_topics`], [`detectar_topics_activos`].

use super::clave::normalizar_texto;
use std::collections::{HashMap, HashSet};

/// Palabras-función frecuentes que, por longitud, podrían colarse como token. No pretende ser
/// exhaustiva: el filtro por longitud y por frecuencia de documento hace el grueso.
const PALABRAS_VACIAS: [&str; 50] = [
    "para", "pero", "porque", "como", "cuando", "donde", "esto", "esta", "estos", "estas", "ese",
    "esa", "esos", "esas", "aquel", "desde", "hasta", "sobre", "entre", "segun", "tambien",
    "aunque", "cual", "cuales", "quien", "mucho", "mucha", "muchos", "muchas", "todo", "toda",
    "todos", "todas", "algo", "algun", "alguna", "cosa", "cosas", "hacer", "tener", "poder",
    "mejor", "menos", "cada", "otro", "otra", "otros", "otras", "antes", "luego",
];

/// Longitud mínima de token por defecto.
pub const LONGITUD_MINIMA_TOKEN: usize = 4;

/// Tokeniza un texto en palabras significativas: normaliza, parte por cualquier carácter que no
/// sea `[a-z0-9]`, descarta los tokens más cortos que `longitud_minima` y las palabras vacías, y
/// quita repetidos conservando el orden de primera aparición (como el `Set` de Node).
///
/// Cuando `longitud_minima` es 0 se reproduce una esquina de Node: `split(/[^a-z0-9]+/)` da
/// cadenas vacías en los extremos y en un texto vacío, y esas pasan el filtro de longitud.
pub fn tokenizar(texto: &str, longitud_minima: usize) -> Vec<String> {
    let normalizado = normalizar_texto(texto);
    // Segmentos de `split(/[^a-z0-9]+/)`: cada racha de separadores cierra el segmento en curso
    // (aunque esté vacío, p. ej. al inicio) y el último segmento se añade siempre.
    let mut segmentos: Vec<String> = Vec::new();
    let mut actual = String::new();
    let mut en_separador = false;
    for c in normalizado.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            actual.push(c);
            en_separador = false;
        } else if !en_separador {
            segmentos.push(std::mem::take(&mut actual));
            en_separador = true;
        }
    }
    segmentos.push(actual);
    let mut vistos: HashSet<String> = HashSet::new();
    let mut salida: Vec<String> = Vec::new();
    for t in segmentos {
        if t.len() < longitud_minima || PALABRAS_VACIAS.contains(&t.as_str()) {
            continue;
        }
        if vistos.insert(t.clone()) {
            salida.push(t);
        }
    }
    salida
}

/// Índice de los tokens de los topics conocidos con su frecuencia de documento.
#[derive(Debug, Clone, PartialEq)]
pub struct IndiceDeTopics {
    /// Topic -> sus tokens significativos, en orden de inserción (un topic repetido conserva su
    /// posición original y toma los tokens de su última aparición, como el `Map` de Node).
    pub tokens_por_topic: Vec<(String, Vec<String>)>,
    /// Token -> en cuántas apariciones de topic figura.
    pub frecuencia: HashMap<String, usize>,
    /// Número de topics válidos indexados (cuenta también las repeticiones, como Node).
    pub total: usize,
}

/// Construye el índice de tokens de los topics conocidos; los vacíos o sin tokens se ignoran.
pub fn construir_indice_de_topics(
    topics_conocidos: &[&str],
    longitud_minima: usize,
) -> IndiceDeTopics {
    let mut tokens_por_topic: Vec<(String, Vec<String>)> = Vec::new();
    let mut posicion: HashMap<&str, usize> = HashMap::new();
    let mut frecuencia: HashMap<String, usize> = HashMap::new();
    let mut total = 0;
    for &topic in topics_conocidos {
        if topic.is_empty() {
            continue;
        }
        let tokens = tokenizar(topic, longitud_minima);
        if tokens.is_empty() {
            continue;
        }
        for t in &tokens {
            *frecuencia.entry(t.clone()).or_insert(0) += 1;
        }
        total += 1;
        match posicion.get(topic) {
            Some(&i) => tokens_por_topic[i].1 = tokens,
            None => {
                posicion.insert(topic, tokens_por_topic.len());
                tokens_por_topic.push((topic.to_string(), tokens));
            }
        }
    }
    IndiceDeTopics {
        tokens_por_topic,
        frecuencia,
        total,
    }
}

/// Parámetros de [`detectar_topics_activos`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OpcionesBoost {
    /// Longitud mínima de token.
    pub longitud_minima: usize,
    /// Fracción de topics por encima de la cual un token deja de ser distintivo. Con 30 topics y
    /// 0,25 el corte es 7: un token presente en 7 topics o menos es distintivo.
    pub razon_frecuencia_maxima: f64,
    /// Mínimo de tokens distintivos que el prompt debe compartir con un topic para activarlo.
    pub coincidencias_minimas: usize,
}

impl Default for OpcionesBoost {
    fn default() -> Self {
        OpcionesBoost {
            longitud_minima: LONGITUD_MINIMA_TOKEN,
            razon_frecuencia_maxima: 0.25,
            coincidencias_minimas: 1,
        }
    }
}

/// Un topic activo en un prompt.
#[derive(Debug, Clone, PartialEq)]
pub struct TopicActivo {
    /// El topic tal como figura en el corpus.
    pub topic: String,
    /// Tokens distintivos que comparte con el prompt.
    pub coincidencias: Vec<String>,
    /// Suma de 1/frecuencia de cada coincidencia: pesa más lo más raro.
    pub puntuacion: f64,
}

/// Detecta los topics activos de un prompt, ordenados por puntuación descendente (estable). Vacío
/// si ninguno casa.
///
/// Un token es distintivo si su frecuencia de documento es como mucho el corte
/// `max(1, floor(razón * total))` (mínimo 1 para que con pocos topics siga discriminando).
pub fn detectar_topics_activos(
    prompt: &str,
    topics_conocidos: &[&str],
    opciones: &OpcionesBoost,
) -> Vec<TopicActivo> {
    let indice = construir_indice_de_topics(topics_conocidos, opciones.longitud_minima);
    if indice.total == 0 {
        return Vec::new();
    }
    let corte = ((opciones.razon_frecuencia_maxima * indice.total as f64).floor()).max(1.0);
    let tokens_prompt = tokenizar(prompt, opciones.longitud_minima);
    if tokens_prompt.is_empty() {
        return Vec::new();
    }
    let mut activos: Vec<TopicActivo> = Vec::new();
    for (topic, tokens) in &indice.tokens_por_topic {
        let mut coincidencias: Vec<String> = Vec::new();
        let mut puntuacion = 0.0_f64;
        for t in tokens {
            if !tokens_prompt.contains(t) {
                continue;
            }
            let frecuencia = indice.frecuencia.get(t).copied().unwrap_or(1);
            // Token genérico: no cuenta.
            if frecuencia as f64 > corte {
                continue;
            }
            coincidencias.push(t.clone());
            puntuacion += 1.0 / frecuencia as f64;
        }
        if coincidencias.len() >= opciones.coincidencias_minimas {
            activos.push(TopicActivo {
                topic: topic.clone(),
                coincidencias,
                puntuacion,
            });
        }
    }
    // `sort` de Rust es estable, como el de V8: los empates conservan el orden del índice.
    // `total_cmp`: la puntuación es una suma de 1/frecuencia (siempre finita), así que ordena igual
    // que Node y no hay un `unwrap_or(Equal)` que esconda un NaN como empate.
    activos.sort_by(|a, b| b.puntuacion.total_cmp(&a.puntuacion));
    activos
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn tokeniza_sin_tildes_ni_palabras_vacias() {
        assert_eq!(
            tokenizar("Afinar el ranking de Miura-recall, para ÑANDÚ", 4),
            vec!["afinar", "ranking", "miura", "recall", "nandu"]
        );
    }

    #[test]
    fn activa_la_familia_distintiva() {
        let conocidos = [
            "miura-recall",
            "miura-recall-arquitectura",
            "plantillas-sugo-ia",
        ];
        // Con 3 topics el corte por defecto (0,25 * 3 -> 1) deja sin distintivos a los que
        // comparten token, igual que Node; con razón 1 el corte es 3 y sí se activan.
        let por_defecto = detectar_topics_activos(
            "afinar el ranking de miura recall",
            &conocidos,
            &OpcionesBoost::default(),
        );
        assert!(por_defecto.is_empty());
        let opciones = OpcionesBoost {
            razon_frecuencia_maxima: 1.0,
            ..OpcionesBoost::default()
        };
        let r = detectar_topics_activos("afinar el ranking de miura recall", &conocidos, &opciones);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].topic, "miura-recall");
    }
}
