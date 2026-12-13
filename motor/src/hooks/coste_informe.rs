//! Informe de coste de contexto de una sesión (porte de `formatCostReport` y `fmtKB` /
//! `fmtDateTime` de `src/transcript-cost.js`): la línea de la `statusline` más un desglose por
//! canal en KB y, si se conoce el transcript de origen, una cabecera con su id corto y su última
//! actividad en hora local con segundos (los renders llevan SIEMPRE la hora completa).
//!
//! Lo consume `engram coste` ([`super::coste_consola`]); el cálculo de las cifras vive en
//! [`super::coste`] y aquí solo se compone el texto, para que la línea de estado y el informe no
//! puedan divergir.
//!
//! Puerta pública: [`Origen`], [`informe`].

use super::coste::{formatear_linea, Estadisticas};
use crate::compat_js::fecha_hora_local;
use crate::compat_js::{a_fijo_js, ZonaHoraria};

/// Transcript del que salen las cifras.
pub struct Origen<'a> {
    /// Ruta del `.jsonl` (de ella sale el id de sesión).
    pub ruta: &'a str,
    /// Última modificación en ms desde la época; `0` (o ausente) no pinta fecha, como el `0`
    /// «falsy» de Node.
    pub mtime_ms: i64,
}

/// KB con coma decimal española (`27,3 KB`).
fn formato_kb(bytes: u64) -> String {
    format!(
        "{} KB",
        a_fijo_js(bytes as f64 / 1024.0, 1).replacen('.', ",", 1)
    )
}

/// Informe multilínea de `est`, sin salto final. Con `origen`, cabecera `── sesión <id8> ·
/// última actividad <fecha local>`.
pub fn informe(est: &Estadisticas, origen: Option<&Origen<'_>>, zona: ZonaHoraria) -> String {
    let mut lineas = Vec::new();
    if let Some(o) = origen {
        let normalizada = o.ruta.replace('\\', "/");
        let nombre = normalizada.rsplit('/').next().unwrap_or("");
        let id = nombre.strip_suffix(".jsonl").unwrap_or(nombre);
        let cuando = if o.mtime_ms != 0 {
            fecha_hora_local(o.mtime_ms, zona)
                .map(|f| format!(" · última actividad {f}"))
                .unwrap_or_default()
        } else {
            String::new()
        };
        // `slice(0, 8)` cuenta unidades UTF-16; un id de sesión es un UUID (ASCII).
        let corto: String = id.chars().take(8).collect();
        lineas.push(format!("── sesión {corto}{cuando}"));
    }
    lineas.push(formatear_linea(est));
    lineas.push(format!(
        "   recalls {} · otras tools SLE ({}) {} · ADN {}",
        formato_kb(est.recall_bytes),
        est.otras_cuenta,
        formato_kb(est.otras_bytes),
        formato_kb(est.adn_bytes)
    ));
    lineas.join("\n")
}
