//! Vocabulario de TOPICS: formato canónico, reutilización por consenso de vecinos y detección de
//! clústeres de casi-duplicados (partes PURAS de `src/topics.js`).
//!
//! Por qué existe (3.22.0 de Node, «domar los topics»): el `topic` es una etiqueta libre que cada
//! captura inventa en vez de reutilizar una existente, y el corpus acumula casi-sinónimos
//! («arquitectura» / «arquitectura-agentes» / «Arquitectura») que no agrupan nada. Invariante: la
//! fusión SEMÁNTICA (juntar topics distintos tras normalizar) es SIEMPRE manual; lo único
//! automático es la canonicalización de FORMATO, que es una transformación pura y segura.
//!
//! Divergencia aceptada: los desempates por nombre usan [`comparar_locale`], que reproduce el
//! orden de ICU solo para ASCII (ver su cabecera); con topics no ASCII el desempate cae a puntos
//! de código.
//!
//! Puerta pública: [`normalizar_topic`], [`resolver_ajuste_de_topic`], [`coeficiente_dice`],
//! [`temas_relacionados`], [`detectar_clusters_de_topics`].

use crate::compat_js::{a_minusculas, comparar_locale, es_espacio_js, longitud_utf16, recortar_js};
use std::collections::{HashMap, HashSet};

/// Forma canónica de FORMATO de un topic: recorte, minúsculas, espacios a guiones, guiones
/// repetidos colapsados y guiones de los extremos fuera. `None` si queda vacío (columna NULL).
///
/// No toca diacríticos ni comas (la coma la rechaza la validación de captura: un Spark tiene UN
/// topic exacto). Mata los duplicados triviales («Arquitectura» -> «arquitectura») pero NUNCA
/// junta «arquitectura» con «arquitectura-agentes»: eso es fusión semántica.
pub fn normalizar_topic(crudo: Option<&str>) -> Option<String> {
    let minusculas = a_minusculas(recortar_js(crudo?));
    // `replace(/\s+/g, '-')` y `replace(/-+/g, '-')` juntos: toda racha de espacios o guiones
    // (también mezclada, porque lo primero produce guiones que lo segundo colapsa) es UN guion.
    let mut salida = String::with_capacity(minusculas.len());
    let mut en_racha = false;
    for c in minusculas.chars() {
        if es_espacio_js(c) || c == '-' {
            if !en_racha {
                salida.push('-');
                en_racha = true;
            }
        } else {
            salida.push(c);
            en_racha = false;
        }
    }
    let recortado = salida.trim_matches('-');
    (!recortado.is_empty()).then(|| recortado.to_string())
}

/// Resultado de [`resolver_ajuste_de_topic`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AjusteDeTopic {
    /// Se respeta el topic propuesto.
    NoAjusta,
    /// El propuesto debe adoptar el topic dominante entre los vecinos.
    Ajusta {
        /// Topic propuesto (`None` si no se pasó ninguno).
        de: Option<String>,
        /// Topic existente que se adopta.
        a: String,
    },
}

/// Decide si el topic propuesto debe ADOPTAR el topic existente dominante entre los vecinos
/// semánticos (consenso). Los vecinos llegan ya filtrados por similitud (el KNN lo hace quien
/// llama, reutilizando la consulta del dedup: cero embeddings extra).
///
/// Doctrina CONSERVADORA (ante la duda, no ajustar): sin vecinos no hay ajuste; un propuesto que
/// ya existe en el corpus es vocabulario establecido y se respeta; se adopta el dominante solo
/// si es ESTRICTAMENTE el más frecuente (un empate no ajusta), aparece en al menos `quórum` de
/// los vecinos (los que no tienen topic cuentan en el denominador pero no votan), existe ya en el
/// corpus y el propuesto es nuevo o ausente. Territorio nuevo = topic nuevo legítimo.
///
/// `vecinos` lleva el topic de cada vecino (`None`/vacío si no lo tiene).
pub fn resolver_ajuste_de_topic(
    propuesto: Option<&str>,
    vecinos: &[Option<&str>],
    existentes: &HashSet<String>,
    quorum: f64,
) -> AjusteDeTopic {
    if vecinos.is_empty() {
        return AjusteDeTopic::NoAjusta;
    }
    // Un propuesto vacío es «falso» en JavaScript: no cuenta como vocabulario existente, pero sí
    // se devuelve tal cual en `de` (`proposedTopic ?? null` solo descarta null/undefined).
    if let Some(p) = propuesto.filter(|p| !p.is_empty()) {
        if existentes.contains(p) {
            return AjusteDeTopic::NoAjusta;
        }
    }
    // Frecuencias en orden de primera aparición (un `Map` de Node itera así y el bucle de abajo
    // depende de ese orden para detectar el empate).
    let mut orden: Vec<&str> = Vec::new();
    let mut cuentas: HashMap<&str, usize> = HashMap::new();
    for t in vecinos.iter().flatten().copied().filter(|t| !t.is_empty()) {
        let c = cuentas.entry(t).or_insert(0);
        if *c == 0 {
            orden.push(t);
        }
        *c += 1;
    }
    if orden.is_empty() {
        return AjusteDeTopic::NoAjusta;
    }
    let mut dominante: Option<&str> = None;
    let mut cuenta_dominante = 0usize;
    let mut empate = false;
    for t in &orden {
        let Some(&c) = cuentas.get(t) else { continue };
        if c > cuenta_dominante {
            dominante = Some(t);
            cuenta_dominante = c;
            empate = false;
        } else if c == cuenta_dominante {
            empate = true;
        }
    }
    let Some(dominante) = dominante else {
        return AjusteDeTopic::NoAjusta;
    };
    if empate
        || Some(dominante) == propuesto
        || (cuenta_dominante as f64 / vecinos.len() as f64) < quorum
        || !existentes.contains(dominante)
    {
        return AjusteDeTopic::NoAjusta;
    }
    AjusteDeTopic::Ajusta {
        de: propuesto.map(str::to_string),
        a: dominante.to_string(),
    }
}

/// Coeficiente de Dice sobre bigramas (similitud de texto en [0, 1]); sirve para cazar erratas
/// («arquictetura» ~ «arquitectura») que la raíz kebab no capta.
///
/// Los bigramas son pares de UNIDADES UTF-16 consecutivas y la longitud es la de JavaScript
/// (`length`/`slice`), no de caracteres: con emojis parte las parejas de sustitutos igual que
/// Node.
pub fn coeficiente_dice(a: &str, b: &str) -> f64 {
    if a == b {
        return 1.0;
    }
    dice_entre(&Bigramas::de(a), &Bigramas::de(b))
}

/// Bigramas UTF-16 de un texto (multiconjunto) y su longitud en unidades, calculados UNA vez: la
/// detección de clústeres compara cada topic con todos los demás y recalcularlos por pareja
/// costaba tres reservas por par (O(n²) en cada `SessionStart`).
struct Bigramas {
    unidades: usize,
    cuentas: HashMap<(u16, u16), usize>,
}

impl Bigramas {
    fn de(texto: &str) -> Bigramas {
        let u: Vec<u16> = texto.encode_utf16().collect();
        let mut cuentas: HashMap<(u16, u16), usize> = HashMap::new();
        for w in u.windows(2) {
            *cuentas.entry((w[0], w[1])).or_insert(0) += 1;
        }
        Bigramas {
            unidades: u.len(),
            cuentas,
        }
    }

    /// Bigramas de cada texto (`unidades - 1`); 0 si no llega a dos unidades.
    fn total(&self) -> usize {
        self.unidades.saturating_sub(1)
    }
}

/// Dice entre dos conjuntos de bigramas ya calculados: único dueño de la fórmula. Los aciertos son
/// la intersección de los multiconjuntos (suma de mínimos), que es lo que daba el emparejado
/// consumiendo cuentas; se recorre el más pequeño.
fn dice_entre(a: &Bigramas, b: &Bigramas) -> f64 {
    if a.unidades < 2 || b.unidades < 2 {
        return 0.0;
    }
    let (corto, largo) = if a.cuentas.len() <= b.cuentas.len() {
        (a, b)
    } else {
        (b, a)
    };
    let aciertos: usize = corto
        .cuentas
        .iter()
        .map(|(par, c)| (*c).min(largo.cuentas.get(par).copied().unwrap_or(0)))
        .sum();
    (2 * aciertos) as f64 / (a.total() + b.total()) as f64
}

/// Longitud mínima de la raíz para agrupar: evita juntar por prefijos triviales («a-b» y «a-c»).
const RAIZ_MINIMA: usize = 4;
/// Similitud Dice a partir de la cual dos topics se consideran una misma familia (erratas).
const UMBRAL_DICE: f64 = 0.72;

/// Raíz de un topic: su primer token kebab, o `None` si es demasiado corto para agrupar.
fn raiz_del_topic(t: &str) -> Option<&str> {
    let raiz = t.split('-').next().unwrap_or("");
    (longitud_utf16(raiz) >= RAIZ_MINIMA).then_some(raiz)
}

/// ¿Son dos topics candidatos a la MISMA familia de casi-duplicados? Heurística de texto sin LLM
/// ni embeddings: comparten raíz kebab significativa o su similitud Dice supera el umbral.
pub fn temas_relacionados(a: &str, b: &str) -> bool {
    relacionados(&PerfilDeTopic::de(a), &PerfilDeTopic::de(b))
}

/// Lo que se precalcula de un topic para compararlo muchas veces: su texto, su raíz y sus bigramas.
struct PerfilDeTopic<'a> {
    topic: &'a str,
    raiz: Option<&'a str>,
    bigramas: Bigramas,
}

impl<'a> PerfilDeTopic<'a> {
    fn de(topic: &'a str) -> PerfilDeTopic<'a> {
        PerfilDeTopic {
            topic,
            raiz: raiz_del_topic(topic),
            bigramas: Bigramas::de(topic),
        }
    }
}

/// Regla de [`temas_relacionados`] sobre perfiles ya calculados (único dueño, también de la
/// detección de clústeres).
fn relacionados(a: &PerfilDeTopic<'_>, b: &PerfilDeTopic<'_>) -> bool {
    if let (Some(ra), Some(rb)) = (a.raiz, b.raiz) {
        if ra == rb {
            return true;
        }
    }
    if a.topic == b.topic {
        return true;
    }
    // Descarte por longitud: los aciertos no pasan del menor número de bigramas, así que Dice no
    // supera `2·min / (na + nb)` (mismo denominador, numerador mayor: la cota es exacta en coma
    // flotante) y, si esa cota ya queda bajo el umbral, no hace falta contar nada.
    let (na, nb) = (a.bigramas.total(), b.bigramas.total());
    if na == 0 || nb == 0 || (2 * na.min(nb)) as f64 / ((na + nb) as f64) < UMBRAL_DICE {
        return false;
    }
    dice_entre(&a.bigramas, &b.bigramas) >= UMBRAL_DICE
}

/// Número de memorias de un topic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConteoDeTopic {
    /// El topic.
    pub topic: String,
    /// Memorias que lo llevan.
    pub n: i64,
}

/// Clúster de topics casi-duplicados.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClusterDeTopics {
    /// El topic más usado del clúster: candidato natural a destino de la fusión.
    pub raiz: String,
    /// Memorias totales del clúster.
    pub total: i64,
    /// Miembros, el más usado primero.
    pub topics: Vec<ConteoDeTopic>,
}

fn raiz_de(padre: &mut [usize], mut i: usize) -> usize {
    // Compresión de camino por mitades, como el original.
    while padre[i] != i {
        padre[i] = padre[padre[i]];
        i = padre[i];
    }
    i
}

/// Detecta CLÚSTERS de topics casi-duplicados (unión-búsqueda sobre [`temas_relacionados`]). Solo
/// PROPONE; la fusión la firma el dueño. Devuelve los clústeres de 2 o más topics, el de más
/// memorias totales primero, con empates por nombre de la raíz.
pub fn detectar_clusters_de_topics(conteos: &[ConteoDeTopic]) -> Vec<ClusterDeTopics> {
    let n = conteos.len();
    let mut padre: Vec<usize> = (0..n).collect();
    // Raíz y bigramas de cada topic una sola vez, no por pareja.
    let perfiles: Vec<PerfilDeTopic<'_>> = conteos
        .iter()
        .map(|c| PerfilDeTopic::de(&c.topic))
        .collect();
    for i in 0..n {
        for j in (i + 1)..n {
            if relacionados(&perfiles[i], &perfiles[j]) {
                let (a, b) = (raiz_de(&mut padre, i), raiz_de(&mut padre, j));
                if a != b {
                    padre[a] = b;
                }
            }
        }
    }
    // Grupos en orden de primera aparición de su raíz; con índices ascendentes dentro de cada uno.
    let mut grupos: Vec<(usize, Vec<usize>)> = Vec::new();
    for i in 0..n {
        let r = raiz_de(&mut padre, i);
        match grupos.iter_mut().find(|g| g.0 == r) {
            Some(g) => g.1.push(i),
            None => grupos.push((r, vec![i])),
        }
    }
    let mut clusters: Vec<ClusterDeTopics> = Vec::new();
    for (_, indices) in grupos {
        if indices.len() < 2 {
            continue;
        }
        let mut miembros: Vec<ConteoDeTopic> =
            indices.iter().map(|&i| conteos[i].clone()).collect();
        miembros.sort_by(|a, b| {
            b.n.cmp(&a.n)
                .then_with(|| comparar_locale(&a.topic, &b.topic))
        });
        clusters.push(ClusterDeTopics {
            // Un grupo solo llega aquí con 2 o más miembros (`continue` de arriba): hay primero.
            raiz: miembros[0].topic.clone(),
            total: miembros.iter().map(|m| m.n).sum(),
            topics: miembros,
        });
    }
    clusters.sort_by(|a, b| {
        b.total
            .cmp(&a.total)
            .then_with(|| comparar_locale(&a.raiz, &b.raiz))
    });
    clusters
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn formato_canonico() {
        assert_eq!(
            normalizar_topic(Some("  Arquitectura  Agentes ")).as_deref(),
            Some("arquitectura-agentes")
        );
        assert_eq!(normalizar_topic(Some("--a - b--")).as_deref(), Some("a-b"));
        assert_eq!(normalizar_topic(Some("  - ")), None);
        assert_eq!(normalizar_topic(None), None);
    }

    #[test]
    fn dice_y_relacion() {
        assert_eq!(coeficiente_dice("abc", "abc"), 1.0);
        assert!(temas_relacionados("arquictetura", "arquitectura"));
        assert!(!temas_relacionados("a-b", "a-c"));
    }
}
