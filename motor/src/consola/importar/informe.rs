//! El informe de `engram importar`: lo que se va a añadir, lo que ya estaba y lo descartado, en
//! texto humano (`renderReport`) o JSON (`--json`). Solo presenta; el reparto en esas tres
//! cubetas es de `mod.rs`.

use super::fuentes::Fuente;
use crate::compat_js::{a_fijo_js, cortar_utf16, longitud_utf16, rellenar_izq_js};
use crate::json::{numero_a_texto, Objeto, Valor};
use crate::saneado::para_terminal;

/// Una candidata que se añadiría (con su vector ya calculado).
pub struct Nueva {
    pub datos: Objeto,
    pub vector: Vec<f32>,
}

/// Una candidata que ya está en el corpus: la memoria con la que casó y su similitud.
pub struct Repetida {
    pub datos: Objeto,
    pub id: Valor,
    pub similitud: f64,
}

/// El reparto de las candidatas.
pub struct Informe {
    pub fuente: Fuente,
    pub umbral: f64,
    pub aplicar: bool,
    pub memorias_en_corpus: i64,
    pub leidas: usize,
    pub nuevas: Vec<Nueva>,
    pub repetidas: Vec<Repetida>,
    pub invalidas: Vec<Objeto>,
}

/// `str.slice(0, n - 1) + '…'` si pasa de `n` unidades UTF-16 (`truncate`).
fn truncar(texto: &str, n: usize) -> String {
    if longitud_utf16(texto) <= n {
        texto.to_owned()
    } else {
        format!("{}…", cortar_utf16(texto, 0, n - 1))
    }
}

/// `c._source_name || c.trigger.slice(0, 30)`: cómo se nombra una candidata en las listas.
fn nombre_de(c: &Objeto, recorte: usize) -> String {
    match c.obtener("_source_name") {
        Some(Valor::Texto(t)) if !t.is_empty() => para_terminal(t),
        _ => match c.obtener("trigger") {
            Some(Valor::Texto(t)) => cortar_utf16(t, 0, recorte).to_owned(),
            _ => String::new(),
        },
    }
}

fn texto_de(c: &Objeto, clave: &str) -> String {
    match c.obtener(clave) {
        Some(Valor::Texto(t)) => t.clone(),
        _ => String::new(),
    }
}

impl Informe {
    /// El informe humano, línea a línea como `renderReport`.
    pub fn texto(&self) -> String {
        let mut o: Vec<String> = vec![String::new()];
        o.push(format!(
            "🔄 SUGO Engram — import {}",
            if self.aplicar { "(APPLY)" } else { "(dry-run)" }
        ));
        o.push("═".repeat(60));
        o.push(String::new());
        let ruta = self
            .fuente
            .ruta()
            .map(|r| format!(" · {r}"))
            .unwrap_or_default();
        o.push(format!(
            "  Fuente:            {}{ruta}",
            self.fuente.etiqueta()
        ));
        o.push(format!(
            "  Corpus actual:     {} memorias",
            self.memorias_en_corpus
        ));
        o.push(format!(
            "  Threshold dedup:   {}",
            numero_a_texto(self.umbral)
        ));
        o.push(String::new());
        o.push(format!("  Candidatas leídas:    {}", self.leidas));
        o.push(format!("  ✓ Nuevas a añadir:    {}", self.nuevas.len()));
        o.push(format!(
            "  = Ya en el corpus:    {}  (similitud >= {})",
            self.repetidas.len(),
            numero_a_texto(self.umbral)
        ));
        o.push(format!(
            "  ⚠ Sin frontmatter / cuerpo vacío: {}  (descartadas)",
            self.invalidas.len()
        ));
        o.push(String::new());

        if !self.nuevas.is_empty() {
            o.push("Nuevas a añadir:".to_owned());
            o.push("─".repeat(60));
            for (i, n) in self.nuevas.iter().enumerate() {
                let origen = match n.datos.obtener("_source_name") {
                    Some(Valor::Texto(t)) if !t.is_empty() => format!("  [{}]", para_terminal(t)),
                    _ => String::new(),
                };
                let topic = match n.datos.obtener("topic") {
                    Some(Valor::Texto(t)) if !t.is_empty() => para_terminal(t),
                    _ => "(none)".to_owned(),
                };
                o.push(format!(
                    "  [{}] topic={topic}{origen}",
                    rellenar_izq_js(&(i + 1).to_string(), 3).replace(' ', "0")
                ));
                o.push(format!(
                    "        T: {}",
                    truncar(&para_terminal(&texto_de(&n.datos, "trigger")), 80)
                ));
            }
            o.push(String::new());
        }

        if !self.repetidas.is_empty() && self.repetidas.len() <= 20 {
            o.push("Saltadas (ya en corpus):".to_owned());
            o.push("─".repeat(60));
            for r in &self.repetidas {
                o.push(format!(
                    "  [{}] → match #{} (sim {})",
                    nombre_de(&r.datos, 30),
                    numero_de(&r.id),
                    a_fijo_js(r.similitud, 3)
                ));
            }
            o.push(String::new());
        } else if self.repetidas.len() > 20 {
            o.push(format!(
                "Saltadas (ya en corpus): {} (lista omitida por brevedad; usa --json para detalle)",
                self.repetidas.len()
            ));
            o.push(String::new());
        }

        if !self.invalidas.is_empty() {
            o.push("Descartadas (sin frontmatter válido o cuerpo vacío):".to_owned());
            o.push("─".repeat(60));
            for c in &self.invalidas {
                let nombre = match c.obtener("_source_name") {
                    Some(Valor::Texto(t)) if !t.is_empty() => para_terminal(t),
                    _ => "(sin nombre)".to_owned(),
                };
                o.push(format!("  [{nombre}]"));
            }
            o.push(String::new());
        }

        if !self.aplicar && !self.nuevas.is_empty() {
            o.push("────────────────────────────────────────────────────────────".to_owned());
            o.push("Esto es un DRY-RUN. No se ha escrito nada.".to_owned());
            o.push("Para confirmar e insertar, ejecuta el mismo comando con --apply".to_owned());
            o.push(String::new());
        } else if self.aplicar && self.nuevas.is_empty() {
            o.push("Nada que insertar. Corpus sin cambios.".to_owned());
            o.push(String::new());
        }
        o.join("\n")
    }

    /// El informe JSON: `{source, base_count, candidates, to_insert, skipped, invalid, will_apply}`.
    pub fn json(&self) -> Valor {
        let objetos = |l: Vec<Objeto>| Valor::Lista(l.into_iter().map(Valor::Objeto).collect());
        let repetidas = self
            .repetidas
            .iter()
            .map(|r| {
                let mut o = r.datos.clone();
                o.insertar("matched_id", r.id.clone());
                o.insertar("matched_similarity", Valor::Numero(r.similitud));
                o
            })
            .collect();
        let mut raiz = Objeto::new();
        raiz.insertar("source", Valor::Texto(self.fuente.etiqueta().to_owned()));
        raiz.insertar("base_count", Valor::Numero(self.memorias_en_corpus as f64));
        raiz.insertar("candidates", Valor::Numero(self.leidas as f64));
        raiz.insertar(
            "to_insert",
            objetos(self.nuevas.iter().map(|n| n.datos.clone()).collect()),
        );
        raiz.insertar("skipped", objetos(repetidas));
        raiz.insertar("invalid", objetos(self.invalidas.clone()));
        raiz.insertar("will_apply", Valor::Booleano(self.aplicar));
        Valor::Objeto(raiz)
    }
}

/// El número de un id en texto (`match #${id}`).
fn numero_de(id: &Valor) -> String {
    id.como_numero().map_or_else(String::new, numero_a_texto)
}
