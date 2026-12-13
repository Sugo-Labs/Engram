//! `engram almacen grafo [pmi|semantico] [--dry-run] [--silencio] [--umbral N] [--max-por-nodo N]
//! [--db ruta]`: reconstruye el grafo del almacén (porte de `bin/refresh-pmi.js` y
//! `bin/refresh-semantic-edges.js`). Cáscara fina: las reglas (PMI, aristas semánticas, poda del
//! co-recall) son de `almacen::grafo`; aquí solo se analizan argumentos, se elige el modo de
//! apertura y se presenta.
//!
//! - `pmi`: poda el co-recall rancio y recalcula las aristas PMI. Sin selector se hacen ambos
//!   pasos, `pmi` primero (las aristas semánticas no dependen de él, el orden solo fija la salida).
//! - `semantico`: reconstruye las aristas trigger-trigger. El umbral por defecto es el del
//!   backend SELLADO en el corpus (los vectores guardados), no el del entorno activo: es de
//!   corrección (un corte de otro backend colapsa el grafo).
//! - `--dry-run`: calcula y deshace. La simulación de Node NO simulaba (ver D-125): aquí el
//!   cálculo corre dentro de la transacción y se fuerza el rollback, de modo que lo informado es
//!   lo que se habría escrito y la base queda intacta.

use std::io::Write;
use std::path::PathBuf;

use super::{abrir_en, resolver_ruta, Entorno};
use crate::almacen::grafo::{
    podar_corecall, reconstruir_aristas_semanticas, refrescar_pmi, ResumenAristas, ResumenPmi,
};
use crate::almacen::{meta, ModoAlmacen};
use crate::argumentos::{Gramatica, Leidos, Opcion};
use crate::compat_js::a_fijo_js;
use crate::error::ErrorAlmacen;
use crate::recall::anclajes::umbrales_del_backend;

/// Días de gracia de la poda del co-recall (el valor fijo de `refresh-pmi.js`).
const DIAS_GRACIA_CORECALL: f64 = 30.0;
/// Umbral de respaldo si el backend sellado no tiene anclajes (e5 clásico).
const UMBRAL_RESPALDO: f64 = 0.82;
/// Tope de vecinos por nodo por defecto.
const MAX_POR_NODO: usize = 10;

/// Qué parte del grafo se reconstruye.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Parte {
    Pmi,
    Semantico,
    Ambas,
}

/// Declaración de la suborden: de aquí salen la lectura de argumentos y la ayuda.
pub(super) static GRAMATICA: Gramatica = Gramatica::nueva(
    "almacen grafo",
    "Reconstruye el grafo: `pmi`, `semantico` o ambos.",
)
.con_opciones(&[
    Opcion::DRY_RUN.ocultos(&["simular"]),
    Opcion::bandera("silencio", "Sin salida de progreso."),
    Opcion::valor(
        "umbral",
        "N",
        "Umbral de similitud de las aristas semánticas.",
    ),
    Opcion::valor("max-por-nodo", "N", "Tope de aristas por nodo."),
])
.con_posicionales(
    "parte",
    0,
    Some(1),
    "`pmi` o `semantico` (sin ella, las dos).",
);

/// Argumentos ya analizados.
struct Argumentos {
    parte: Parte,
    simular: bool,
    silencio: bool,
    umbral: Option<f64>,
    max_por_nodo: usize,
    db: Option<PathBuf>,
}

/// Lo leído, con los valores numéricos validados; `Err` es el motivo de uso.
fn argumentos(l: &Leidos) -> Result<Argumentos, String> {
    let umbral = match l.valor("umbral") {
        None => None,
        // Node daba NaN con un texto no numérico y tejía un grafo vacío sin avisar.
        Some(v) => Some(
            v.parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
                .ok_or_else(|| format!("`--umbral` no es un número: «{v}»"))?,
        ),
    };
    let max_por_nodo = match l.valor("max-por-nodo") {
        None => MAX_POR_NODO,
        Some(v) => v
            .parse::<usize>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| format!("`--max-por-nodo` no es un entero positivo: «{v}»"))?,
    };
    let parte = match l.posicionales().first().map(String::as_str) {
        None => Parte::Ambas,
        Some("pmi") => Parte::Pmi,
        Some("semantico") => Parte::Semantico,
        Some(otro) => return Err(format!("parte del grafo desconocida: «{otro}»")),
    };
    Ok(Argumentos {
        parte,
        simular: l.hay("dry-run"),
        silencio: l.hay("silencio"),
        umbral,
        max_por_nodo,
        db: l.valor("db").map(PathBuf::from),
    })
}

/// Sentinela que fuerza el rollback de una simulación: el cálculo ya se hizo y su resultado está
/// guardado fuera de la transacción.
fn sentinela() -> ErrorAlmacen {
    ErrorAlmacen::Regla {
        mensaje: "simulación: se deshace".to_owned(),
    }
}

/// Texto de la parte PMI (el mismo de `refresh-pmi.js`).
fn texto_pmi(r: &ResumenPmi, simular: bool, podados: u64) -> String {
    let mut t = String::new();
    t.push_str(&format!("\n{}\n", "═".repeat(70)));
    t.push_str("  SUGO Engram · Refrescar PMI Graph (Fase B)\n");
    t.push_str(&format!("{}\n\n", "═".repeat(70)));
    if simular {
        t.push_str("  [DRY-RUN] No se escriben cambios.\n\n");
        t.push_str("  [DRY-RUN] Poda de co-recall omitida (no se borra nada).\n");
    } else if podados > 0 {
        t.push_str(&format!(
            "  Co-recall podado:   {podados} tags rancios (count=1, >30d)\n"
        ));
    }
    t.push_str(&format!("  Arcos creados:   {}\n", r.creadas));
    t.push_str(&format!("  Arcos actualizados: {}\n", r.actualizadas));
    match r.rango {
        Some((min, max)) => t.push_str(&format!(
            "  PMI range:       [{}, {}]\n",
            a_fijo_js(min, 3),
            a_fijo_js(max, 3)
        )),
        None => t.push_str("  PMI range:       (vacío — corpus sin entidades)\n"),
    }
    t.push_str(&format!("\n{}\n\n", "─".repeat(70)));
    if simular {
        t.push_str(
            "  [DRY-RUN] Cambios fueron REVERTIDOS. Ejecuta sin --dry-run para aplicar.\n\n",
        );
    } else {
        t.push_str("  ✓ PMI graph refrescado.\n\n");
    }
    t
}

/// Línea de la parte semántica (la de `refresh-semantic-edges.js`).
fn texto_semantico(r: &ResumenAristas, ms: i64) -> String {
    let rango = r.rango.map_or_else(
        || "—".to_owned(),
        |(min, max)| format!("[{}, {}]", a_fijo_js(min, 3), a_fijo_js(max, 3)),
    );
    format!(
        "aristas semánticas: {}  ·  nodos: {}  ·  sim ∈ {rango}  ·  {ms}ms\n",
        r.aristas, r.nodos
    )
}

/// Ejecuta la orden. Código de salida: 0 hecho, 1 falló, 2 uso.
pub(super) fn ejecutar(
    l: &Leidos,
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let p = &entorno.paleta;
    let a = match argumentos(l) {
        Ok(a) => a,
        Err(m) => return GRAMATICA.rechazar(err, &m),
    };
    let ruta = match resolver_ruta(a.db.as_deref(), entorno, err) {
        Ok(r) => r,
        Err(codigo) => return codigo,
    };
    match trabajar(&a, &ruta, entorno, out) {
        Ok(()) => 0,
        Err(e) => {
            // Node salía con 0 incluso al fallar (D-125): un lote fallido no puede parecer bueno.
            let _ = writeln!(err, "{}✗{} {e}", p.red, p.reset);
            1
        }
    }
}

fn trabajar(
    a: &Argumentos,
    ruta: &std::path::Path,
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
) -> Result<(), ErrorAlmacen> {
    let (mut almacen, _) = abrir_en(ruta, ModoAlmacen::Mantenimiento, entorno)?;
    let ahora = (entorno.reloj)();
    if a.parte != Parte::Semantico {
        let mut podados = 0;
        let mut resumen = None;
        let r = almacen.escribir(|t| {
            if !a.simular {
                podados = podar_corecall(t, DIAS_GRACIA_CORECALL, ahora)?;
            }
            let r = refrescar_pmi(t, ahora)?;
            if a.simular {
                resumen = Some(r);
                return Err(sentinela());
            }
            Ok(r)
        });
        let r = match (r, resumen) {
            (Ok(r), _) => r,
            (Err(_), Some(r)) => r,
            (Err(e), None) => return Err(e),
        };
        if !a.silencio {
            let _ = write!(out, "{}", texto_pmi(&r, a.simular, podados));
        }
    }
    if a.parte != Parte::Pmi {
        let umbral = match a.umbral {
            Some(u) => u,
            None => almacen
                .leer(|l| meta::leer(l, "embed_backend"))?
                .and_then(|b| {
                    (entorno.dir_datos)()
                        .and_then(|d| umbrales_del_backend(&b, &d))
                        .map(|u| u.aristas_semanticas)
                })
                .unwrap_or(UMBRAL_RESPALDO),
        };
        let inicio = (entorno.reloj)();
        let mut resumen = None;
        let r = almacen.escribir(|t| {
            let r = reconstruir_aristas_semanticas(t, umbral, a.max_por_nodo, ahora)?;
            if a.simular {
                resumen = Some(r);
                return Err(sentinela());
            }
            Ok(r)
        });
        let r = match (r, resumen) {
            (Ok(r), _) => r,
            (Err(_), Some(r)) => r,
            (Err(e), None) => return Err(e),
        };
        let ms = (entorno.reloj)() - inicio;
        if !a.silencio {
            let _ = write!(out, "{}", texto_semantico(&r, ms));
        }
    }
    Ok(())
}
