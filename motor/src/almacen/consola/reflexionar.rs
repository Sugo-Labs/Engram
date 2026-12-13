//! `engram almacen reflexionar [--desde X] [--umbral N] [--min-cluster N] [--max-clusters N]
//! [--contradicciones] [--json] [--db ruta]`: revisión del corpus bajo demanda (porte de
//! `bin/cleanup.js`; `--contradicciones` es `bin/contradictions.js`). NO ejecuta nada destructivo:
//! solo informa de candidatos para que el humano decida (supersede, forget).
//!
//! - Por defecto reflexiona: clusters densos de memorias casi iguales (`almacen::ciclo::reflexion`).
//! - Con `--contradicciones`: pares del mismo topic con trigger muy parecido y sin supersede
//!   (`almacen::ciclo::contradicciones`).
//!
//! Cáscara fina: la detección es de `almacen::ciclo`; aquí solo se analizan argumentos (con la
//! misma lectura laxa de números que `parseInt`/`parseFloat` de Node) y se presenta. El umbral por
//! defecto es el orgánico del backend activo si está habilitado y, si no, el de siempre (0,91 y
//! 0,85).
//!
//! Códigos de salida (los de Node, que los scripts usan como señal): 0 sin trabajo pendiente, 1
//! hay clusters o pares que revisar, 2 error de uso, 3 error de ejecución.

use crate::saneado::para_terminal;
use std::io::Write;
use std::path::PathBuf;

use super::presentar::linea_json_sangrada;
use super::{abrir_en, resolver_ruta, Entorno};
use crate::almacen::ciclo::{
    buscar_contradicciones, reflexionar, OpcionesContradicciones, OpcionesReflexion,
    ResultadoContradicciones, ResultadoReflexion,
};
use crate::almacen::ModoAlmacen;
use crate::argumentos::{Gramatica, Leidos, Opcion};
use crate::compat_js::{
    a_fijo_js, analizar_entero_js, analizar_flotante_js, cortar_utf16, iso_desde_numero_js,
    longitud_utf16, ms_desde_iso,
};
use crate::error::ErrorAlmacen;
use crate::json::numero_a_texto;

/// Milisegundos de un día (`24 * 60 * 60 * 1000`).
const MS_DIA: f64 = 86_400_000.0;

/// Argumentos ya analizados.
struct Argumentos {
    desde: Option<f64>,
    umbral: Option<f64>,
    min_cluster: Option<usize>,
    max_clusters: Option<usize>,
    json: bool,
    contradicciones: bool,
    db: Option<PathBuf>,
}

/// Declaración de la suborden: de aquí salen la lectura de argumentos y la ayuda.
pub(super) static GRAMATICA: Gramatica = Gramatica::nueva(
    "almacen reflexionar",
    "Revisión del corpus: clusters densos o, con --contradicciones, pares sin supersede.",
)
.con_detalle("Sin opciones, reflexión sobre todas las memorias activas.")
.con_opciones(&[
    Opcion::valor(
        "desde",
        "7d|AAAA-MM-DD",
        "Solo memorias activas desde hace N días o desde esa fecha.",
    ),
    Opcion::valor("umbral", "n", "Umbral de similitud, en [0, 1]."),
    Opcion::valor(
        "min-cluster",
        "n",
        "Tamaño mínimo de cluster (entero >= 2).",
    ),
    Opcion::valor(
        "max-clusters",
        "n",
        "Tope de clusters mostrados (entero >= 1).",
    ),
    Opcion::bandera(
        "contradicciones",
        "Pares con mismo topic y triggers casi iguales sin supersede.",
    ),
])
.con_pie(
    "Códigos de salida:
  0  OK, sin trabajo pendiente
  1  OK, clusters / pares detectados (revisar)
  2  Error de argumentos
  3  Error de ejecución",
);

/// `--desde`: `7d` (días hacia atrás desde `ahora`) o `YYYY-MM-DD` (inicio del día UTC). `None` si
/// no se entiende. Una fecha como `2026-02-30` desborda al mes siguiente igual que en V8
/// (`ms_desde_iso` ya lo reproduce).
fn analizar_desde(s: &str, ahora: i64) -> Option<f64> {
    let b = s.as_bytes();
    if let Some(dias) = s.strip_suffix('d').filter(|d| !d.is_empty()) {
        if dias.bytes().all(|c| c.is_ascii_digit()) {
            // Solo dígitos: `parseInt` exacto; un exceso absurdo da infinito y la fecha no vale.
            let n = analizar_entero_js(dias);
            return Some(ahora as f64 - n * MS_DIA).filter(|v| v.is_finite());
        }
    }
    let es_fecha = b.len() == 10
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            _ => c.is_ascii_digit(),
        });
    if es_fecha {
        return ms_desde_iso(&format!("{s}T00:00:00Z")).map(|m| m as f64);
    }
    None
}

/// Interpreta los valores leídos como `cleanup.js`: los números con la laxitud de
/// `parseInt`/`parseFloat` (`"3x"` es 3). `Err` es el motivo de uso.
fn argumentos(l: &Leidos, ahora: i64) -> Result<Argumentos, String> {
    let mut a = Argumentos {
        desde: None,
        umbral: None,
        min_cluster: None,
        max_clusters: None,
        json: l.hay("json"),
        contradicciones: l.hay("contradicciones"),
        db: l.valor("db").map(PathBuf::from),
    };
    if let Some(t) = l.valor("umbral") {
        let u = analizar_flotante_js(t);
        if !u.is_finite() || !(0.0..=1.0).contains(&u) {
            return Err("--umbral debe ser un número en [0, 1]".to_owned());
        }
        a.umbral = Some(u);
    }
    if let Some(t) = l.valor("min-cluster") {
        a.min_cluster = Some(
            entero_valido(analizar_entero_js(t), 2)
                .ok_or("--min-cluster debe ser un entero >= 2")?,
        );
    }
    if let Some(t) = l.valor("max-clusters") {
        a.max_clusters = Some(
            entero_valido(analizar_entero_js(t), 1)
                .ok_or("--max-clusters debe ser un entero >= 1")?,
        );
    }
    if let Some(t) = l.valor("desde").filter(|t| !t.is_empty()) {
        a.desde = Some(analizar_desde(t, ahora).ok_or_else(|| {
            format!("--desde no se entiende: \"{t}\". Formatos: 7d, 30d, AAAA-MM-DD.")
        })?);
    }
    Ok(a)
}

/// Un entero de JavaScript (ya sin `NaN`) válido si es `>= minimo`; fuera de rango de `usize`
/// (un tope absurdo) se satura, igual que cualquier cota práctica.
fn entero_valido(v: f64, minimo: usize) -> Option<usize> {
    if !v.is_finite() || v < minimo as f64 {
        return None;
    }
    Some(if v >= usize::MAX as f64 {
        usize::MAX
    } else {
        v as usize
    })
}

/// `truncate(s, n)` de Node: recorta a `n` unidades UTF-16 con «…».
fn truncar(s: &str, n: usize) -> String {
    if longitud_utf16(s) <= n {
        s.to_owned()
    } else {
        format!("{}…", cortar_utf16(s, 0, n - 1))
    }
}

/// `importance.toFixed(2)`; una importancia nula hace fallar a Node (`null.toFixed`).
fn importancia(i: Option<f64>) -> Result<String, String> {
    i.map(|v| a_fijo_js(v, 2))
        .ok_or_else(|| "Cannot read properties of null (reading 'toFixed')".to_owned())
}

/// Texto humano de la reflexión (acaba en un solo salto de línea).
fn texto_reflexion(r: &ResultadoReflexion) -> Result<String, String> {
    let mut o: Vec<String> = vec![
        String::new(),
        "🔍 SUGO Engram — reflexionar · propose_reflection".to_owned(),
        "═".repeat(60),
        String::new(),
        format!("  Candidatas activas: {}", r.total_candidatas),
        format!(
            "  Clusters detectados: {}{}",
            r.total_clusters_detectados,
            if r.clusters.len() < r.total_clusters_detectados {
                format!(" (mostrados {})", r.clusters.len())
            } else {
                String::new()
            }
        ),
    ];
    if let Some(d) = r.desde {
        let iso = iso_desde_numero_js(d).ok_or_else(|| "Invalid time value".to_owned())?;
        o.push(format!("  Filtro --desde: >= {}", &iso[..10]));
    }
    if let Some(m) = &r.mensaje {
        o.push(format!("  {m}"));
    }
    o.push(String::new());
    if r.clusters.is_empty() {
        o.push("  ✓ Sin clusters densos detectados. Corpus limpio bajo este threshold.".to_owned());
        o.push(String::new());
        return Ok(o.join("\n"));
    }
    for (i, c) in r.clusters.iter().enumerate() {
        o.push(format!(
            "Cluster {}  ·  {} memorias  ·  topic: {}",
            i + 1,
            c.tamano,
            para_terminal(&c.topic_dominante)
        ));
        o.push("─".repeat(60));
        o.push(format!(
            "  Ancla  [#{}  imp={}]",
            c.ancla.id.valor(),
            importancia(c.ancla.importance)?
        ));
        o.push(format!(
            "         {}",
            truncar(&para_terminal(&c.ancla.trigger), 90)
        ));
        let ids: Vec<String> = c.ids.iter().map(|i| i.valor().to_string()).collect();
        o.push(format!("  IDs:   {}", ids.join(", ")));
        o.push(
            "  → Revisar manualmente: ¿alguna refina a otra? ¿alguna se puede supersedir?"
                .to_owned(),
        );
        o.push(String::new());
    }
    o.extend(
        [
            "Cómo actuar",
            "───────────",
            "  · Para enlazar dos memorias (la nueva sustituye a la vieja):",
            "      desde el cliente MCP → tool `supersede`(old_id, new_id, \"motivo breve\")",
            "  · Para inspeccionar una memoria:",
            "      tool `list_memories`({}) o consultar la BD SQLite directa.",
            "  · Para borrar (SOLO emergencia: datos personales, captura corrupta):",
            "      tool `forget`(id). Política Fase 5: supersede > forget casi siempre.",
            "",
        ]
        .map(str::to_owned),
    );
    Ok(o.join("\n"))
}

/// Texto humano de las contradicciones (acaba en un solo salto de línea).
fn texto_contradicciones(r: &ResultadoContradicciones) -> Result<String, String> {
    let mut o: Vec<String> = vec![
        String::new(),
        "⚠ SUGO Engram — reflexionar · pares contradictorios sin supersede".to_owned(),
        "═".repeat(60),
        String::new(),
        format!("  Memorias activas escaneadas: {}", r.total_escaneadas),
        format!("  Topics agrupados: {}", r.topics_con_varias),
        format!("  Pares sospechosos: {}", r.pares.len()),
        format!("  Threshold trigger↔trigger: {}", numero_a_texto(r.umbral)),
        String::new(),
    ];
    if r.pares.is_empty() {
        o.push(
            "  ✓ Ningún par detectado. El corpus no tiene refinamientos huérfanos visibles."
                .to_owned(),
        );
        o.push(String::new());
        return Ok(o.join("\n"));
    }
    for (i, p) in r.pares.iter().enumerate() {
        let dia = |ms: i64| crate::compat_js::iso_desde_ms(ms)[..10].to_owned();
        o.push(format!(
            "Par {}  ·  topic: {}  ·  sim trigger↔trigger: {}",
            i + 1,
            para_terminal(&p.topic),
            a_fijo_js(p.similitud, 3)
        ));
        o.push("─".repeat(60));
        o.push(format!(
            "  ANTIGUA  [#{}  {}  imp={}]",
            p.mas_vieja.id.valor(),
            dia(p.mas_vieja.created_at),
            importancia(p.mas_vieja.importance)?
        ));
        o.push(format!(
            "           {}",
            truncar(&para_terminal(&p.mas_vieja.trigger), 90)
        ));
        o.push(format!(
            "  NUEVA    [#{}  {}  imp={}]",
            p.mas_nueva.id.valor(),
            dia(p.mas_nueva.created_at),
            importancia(p.mas_nueva.importance)?
        ));
        o.push(format!(
            "           {}",
            truncar(&para_terminal(&p.mas_nueva.trigger), 90)
        ));
        o.push("  → Si la nueva refina a la antigua, enlazar:".to_owned());
        o.push(format!(
            "      supersede({}, {}, \"motivo\")",
            p.mas_vieja.id.valor(),
            p.mas_nueva.id.valor()
        ));
        o.push(String::new());
    }
    Ok(o.join("\n"))
}

/// Ejecuta la orden.
pub(super) fn ejecutar(
    l: &Leidos,
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let p = &entorno.paleta;
    let a = match argumentos(l, (entorno.reloj)()) {
        Ok(a) => a,
        Err(m) => return GRAMATICA.rechazar(err, &m),
    };
    let ruta = match resolver_ruta(a.db.as_deref(), entorno, err) {
        Ok(r) => r,
        Err(_) => return 3,
    };
    match trabajar(&a, &ruta, entorno, out) {
        Ok(codigo) => codigo,
        Err(m) => {
            let _ = writeln!(err, "{}✗{} {m}", p.red, p.reset);
            3
        }
    }
}

fn trabajar(
    a: &Argumentos,
    ruta: &std::path::Path,
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
) -> Result<i32, String> {
    let (mut almacen, _) = abrir_en(ruta, ModoAlmacen::SoloLectura, entorno)
        .map_err(|e: ErrorAlmacen| e.to_string())?;
    let organicos = (entorno.umbrales_organicos)();
    if a.contradicciones {
        let mut o = OpcionesContradicciones::default();
        if let Some(u) = a.umbral.or(organicos.map(|u| u.contradicciones)) {
            o.umbral = u;
        }
        let r = almacen
            .leer(|l| buscar_contradicciones(l, &o))
            .map_err(|e| e.to_string())?;
        if a.json {
            let _ = writeln!(out, "{}", linea_json_sangrada(&r.a_json()));
        } else {
            let _ = write!(out, "{}", texto_contradicciones(&r)?);
        }
        return Ok(i32::from(!r.pares.is_empty()));
    }
    let mut o = OpcionesReflexion {
        desde: a.desde,
        ..OpcionesReflexion::default()
    };
    if let Some(u) = a.umbral.or(organicos.map(|u| u.proponer_reflexion)) {
        o.umbral = u;
    }
    if let Some(n) = a.min_cluster {
        o.tamano_minimo = n;
    }
    if let Some(n) = a.max_clusters {
        o.max_clusters = n;
    }
    let r = almacen
        .leer(|l| reflexionar(l, &o))
        .map_err(|e| e.to_string())?;
    if a.json {
        let _ = writeln!(out, "{}", linea_json_sangrada(&r.a_json()));
    } else {
        let _ = write!(out, "{}", texto_reflexion(&r)?);
    }
    Ok(i32::from(!r.clusters.is_empty()))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    /// `truncate` de Node: 90 unidades UTF-16 caben enteras; con una más, 89 y «…». Un emoji (2
    /// unidades) no se parte por la mitad.
    #[test]
    fn truncar_como_node() {
        let justo = "a".repeat(90);
        assert_eq!(truncar(&justo, 90), justo);
        assert_eq!(truncar(&"a".repeat(91), 90), format!("{}…", "a".repeat(89)));
        let con_emoji = format!("{}🧠cola", "a".repeat(88));
        assert_eq!(truncar(&con_emoji, 90), format!("{}…", "a".repeat(88)));
    }

    /// Los números se leen con la laxitud de `parseInt`/`parseFloat`, y `--desde` acepta `Nd` y
    /// `AAAA-MM-DD` (con el desborde de V8) y nada más.
    #[test]
    fn analisis_como_cleanup_js() {
        let analizar = |v: &[&str], ahora: i64| match GRAMATICA.analizar(&args(v)) {
            crate::argumentos::Lectura::Leidos(l) => argumentos(&l, ahora),
            otra => Err(format!("{otra:?}")),
        };
        let a = analizar(&["--umbral", "0.5x", "--min-cluster", "3.9"], 0).unwrap();
        assert_eq!(a.umbral, Some(0.5));
        assert_eq!(a.min_cluster, Some(3));
        assert!(analizar(&["--umbral", "1.0001"], 0).is_err());
        assert!(analizar(&["--min-cluster", "1"], 0).is_err());
        assert!(analizar(&["--max-clusters", "0"], 0).is_err());
        // Un valor ausente es un error de uso en el dueño de los argumentos (D-670).
        assert!(analizar(&["--desde"], 0).is_err());
        assert!(analizar(&["--umbral"], 0).is_err());
        let dia = 86_400_000.0;
        assert_eq!(analizar_desde("2d", 5 * 86_400_000), Some(3.0 * dia));
        assert_eq!(analizar_desde("1970-01-02", 0), Some(dia));
        assert_eq!(analizar_desde("1970-01-02T00:00:00Z", 0), None);
        assert_eq!(analizar_desde("d", 0), None);
        // La ayuda gana a la validación (Node la comprueba antes).
        assert!(matches!(
            GRAMATICA.analizar(&args(&["--ayuda", "--umbral", "9"])),
            crate::argumentos::Lectura::Ayuda(_)
        ));
    }
}
