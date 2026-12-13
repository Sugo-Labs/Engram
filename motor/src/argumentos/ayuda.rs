//! Generación de la ayuda a partir de la declaración: ni una opción se documenta a mano, así la
//! ayuda no puede decir algo distinto de lo que la orden acepta.
//!
//! El formato es texto plano y estable (los títulos `Órdenes:`, `Subórdenes:`, `Uso:` y
//! `Opciones:` y dos espacios de sangría): lo lee también la prueba de tabla que recorre todas las
//! órdenes del ejecutable, así que cambiarlo es cambiar un contrato.

use super::{Gramatica, Lleva, Opcion};

/// Texto de la petición de ayuda en la tabla de opciones de cada orden.
const LINEA_AYUDA: &str = "Muestra esta ayuda y no hace nada más.";

/// La parte izquierda de la fila de una opción: `-k, --max <N>`. Sin forma corta se sangra lo que
/// ocuparía `-k, ` para que los nombres largos queden alineados.
fn nombre_de(o: &Opcion) -> String {
    let largos: Vec<String> = std::iter::once(o.largo)
        .chain(o.alias.iter().copied())
        .map(|n| format!("--{n}"))
        .collect();
    let valor = match o.lleva {
        Lleva::Nada => String::new(),
        Lleva::Uno(n) => format!(" <{n}>"),
        Lleva::Opcional(n) => format!(" [{n}]"),
        Lleva::Lista(n) => format!(" <{n}>..."),
        Lleva::Fijos(ns) => ns.iter().map(|n| format!(" <{n}>")).collect(),
    };
    let corto = o
        .corto
        .map_or_else(|| "    ".to_owned(), |c| format!("-{c}, "));
    format!("{corto}{}{valor}", largos.join(", "))
}

/// Filas `nombre  texto` con el texto alineado en la misma columna.
fn tabla(filas: &[(String, &str)]) -> String {
    let ancho = filas
        .iter()
        .map(|(n, _)| n.chars().count())
        .max()
        .unwrap_or(0);
    let mut t = String::new();
    for (nombre, texto) in filas {
        let relleno = " ".repeat(ancho - nombre.chars().count());
        t.push_str(&format!("  {nombre}{relleno}  {texto}\n"));
    }
    t
}

impl Gramatica {
    /// La ayuda de esta orden, generada de su declaración.
    pub fn ayuda(&self) -> String {
        self.ayuda_heredando(None)
    }

    /// La ayuda de una suborden: incluye también las opciones del `padre` que hereda.
    pub(super) fn ayuda_heredando(&self, padre: Option<&Gramatica>) -> String {
        let mut t = format!("engram {} — {}\n", self.nombre, self.resumen);
        if !self.detalle.is_empty() {
            t.push('\n');
            t.push_str(self.detalle.trim_end_matches('\n'));
            t.push('\n');
        }
        t.push_str(&format!("\nUso:\n  {}\n", self.linea_de_uso()));
        if !self.subordenes.is_empty() {
            let filas: Vec<(String, &str)> = self
                .subordenes
                .iter()
                .map(|s| (s.nombre_corto().to_owned(), s.resumen))
                .collect();
            t.push_str("\nSubórdenes:\n");
            t.push_str(&tabla(&filas));
        }
        let mut filas: Vec<(String, &str)> = self
            .opciones
            .iter()
            .chain(padre.map_or(&[][..], |p| p.opciones).iter())
            .map(|o| (nombre_de(o), o.ayuda))
            .collect();
        filas.push(("-h, --help, --ayuda".to_owned(), LINEA_AYUDA));
        t.push_str("\nOpciones:\n");
        t.push_str(&tabla(&filas));
        if let Some(p) = self.posicionales {
            if !p.ayuda.is_empty() {
                t.push_str(&format!("\nArgumentos:\n  <{}>  {}\n", p.nombre, p.ayuda));
            }
        }
        if !self.pie.is_empty() {
            t.push('\n');
            t.push_str(self.pie.trim_end_matches('\n'));
            t.push('\n');
        }
        t
    }

    /// `engram buscar [opciones] [consulta...]`, derivada de lo declarado.
    fn linea_de_uso(&self) -> String {
        let mut l = format!("engram {}", self.nombre);
        if !self.subordenes.is_empty() {
            l.push_str(" <suborden>");
        }
        l.push_str(" [opciones]");
        if let Some(p) = self.posicionales {
            let varios = p.maximo.is_none_or(|m| m > 1);
            let punto = if varios { "..." } else { "" };
            if p.minimo == 0 {
                l.push_str(&format!(" [{}{punto}]", p.nombre));
            } else {
                l.push_str(&format!(" <{}>{punto}", p.nombre));
            }
        }
        l
    }
}

/// El índice de `engram --help`: una fila por orden con su resumen. `pie` es el texto que cierra
/// la ayuda (lo que no es una orden: `--version`).
pub fn indice(programa: &str, ordenes: &[&Gramatica], pie: &str) -> String {
    let filas: Vec<(String, &str)> = ordenes
        .iter()
        .map(|g| (g.nombre.to_owned(), g.resumen))
        .collect();
    let mut t = format!("uso: {programa} <orden> [opciones]\n\nÓrdenes:\n");
    t.push_str(&tabla(&filas));
    t.push_str(&format!(
        "\n`{programa} <orden> --help` explica cada orden y sus opciones.\n"
    ));
    if !pie.is_empty() {
        t.push_str(pie);
    }
    t
}
