//! Higiene de sesión (`analyzeSessionHygiene` de `bin/analyze-hook-log.js`): agrega por
//! `session_id` los eventos observacionales `session_hygiene` (aviso `warn`/`alert` del monitor de
//! contexto), `precompact` (compactación, con disparador manual o automático) y `session_end`.
//! Es el canario que juzga la función: cuántas sesiones engordan hasta el aviso, cuántas compactan
//! y a qué tamaño llegan, para calibrar los umbrales con uso real.
//!
//! «Cruzó warn» es `warn ∪ alert`: una sesión puede saltar directa a `alert` sin evento `warn`
//! previo (el monitor emite solo el nivel más alto cruzado, con límite de frecuencia por nivel), y
//! `alert` implica haber rebasado también el umbral de `warn`. Función pura.
//!
//! Puerta pública: [`analizar`], [`Higiene`].

use super::numeros::{conteo, opcional_json, redondear};
use super::registro::{numero, texto};
use crate::compat_js::{a_cadena_js, redondear_js};
use crate::hooks::canario::CAMPO_TIPO;
use crate::json::{objeto, Valor};

/// Compactaciones contadas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Compactaciones {
    /// Todas.
    pub total: usize,
    /// Pedidas por el usuario.
    pub manual: usize,
    /// Automáticas (tardías).
    pub auto: usize,
}

/// Agregado de la higiene de sesión.
#[derive(Debug, Clone, PartialEq)]
pub struct Higiene {
    /// Sesiones observadas.
    pub sesiones: usize,
    /// Sesiones que cruzaron `warn`.
    pub sesiones_warn: usize,
    /// % de sesiones que cruzaron `warn`.
    pub warn_pct: Option<f64>,
    /// Sesiones que cruzaron `alert`.
    pub sesiones_alert: usize,
    /// % de sesiones que cruzaron `alert`.
    pub alert_pct: Option<f64>,
    /// Compactaciones.
    pub compactaciones: Compactaciones,
    /// Mediana de los tokens máximos por sesión (resiste las maratones atípicas).
    pub mediana_tokens_max: Option<f64>,
}

impl Higiene {
    /// JSON de Node.
    pub fn a_json(&self) -> Valor {
        objeto([
            ("sessions", conteo(self.sesiones)),
            ("warn_sessions", conteo(self.sesiones_warn)),
            ("warn_pct", opcional_json(self.warn_pct)),
            ("alert_sessions", conteo(self.sesiones_alert)),
            ("alert_pct", opcional_json(self.alert_pct)),
            (
                "compactions",
                objeto([
                    ("total", conteo(self.compactaciones.total)),
                    ("manual", conteo(self.compactaciones.manual)),
                    ("auto", conteo(self.compactaciones.auto)),
                ]),
            ),
            ("median_max_tokens", opcional_json(self.mediana_tokens_max)),
        ])
    }
}

struct Sesion {
    id: String,
    tokens_max: Option<f64>,
    warn: bool,
    alert: bool,
}

/// Mediana (con dos centrales, su media redondeada); `None` si no hay valores.
fn mediana(valores: &[f64]) -> Option<f64> {
    if valores.is_empty() {
        return None;
    }
    let mut s = valores.to_vec();
    s.sort_by(f64::total_cmp);
    let m = s.len() / 2;
    Some(if s.len() % 2 == 1 {
        s[m]
    } else {
        redondear_js((s[m - 1] + s[m]) / 2.0)
    })
}

/// Agrega los eventos del registro (hook y observacionales mezclados).
pub fn analizar(eventos: &[&Valor]) -> Higiene {
    let mut sesiones: Vec<Sesion> = Vec::new();
    let mut compactaciones = Compactaciones::default();
    for ev in eventos {
        let Some(tipo) = texto(ev, CAMPO_TIPO) else {
            continue;
        };
        if !matches!(tipo, "session_hygiene" | "precompact" | "session_end") {
            continue;
        }
        let id = ev
            .campo("session_id")
            .filter(|v| !v.es_nulo())
            .map_or_else(|| "(sin id)".to_owned(), a_cadena_js);
        let pos = match sesiones.iter().position(|s| s.id == id) {
            Some(p) => p,
            None => {
                sesiones.push(Sesion {
                    id,
                    tokens_max: None,
                    warn: false,
                    alert: false,
                });
                sesiones.len() - 1
            }
        };
        let s = &mut sesiones[pos];
        // El mayor tokens_est visto es el proxy del tamaño final del contexto de la sesión.
        if let Some(t) = numero(ev, "tokens_est") {
            s.tokens_max = Some(s.tokens_max.unwrap_or(0.0).max(t));
        }
        if tipo == "session_hygiene" {
            match texto(ev, "level") {
                Some("warn") => s.warn = true,
                Some("alert") => s.alert = true,
                _ => {}
            }
        } else if tipo == "precompact" {
            compactaciones.total += 1;
            match texto(ev, "trigger") {
                Some("manual") => compactaciones.manual += 1,
                Some("auto") => compactaciones.auto += 1,
                _ => {}
            }
        }
    }
    let n = sesiones.len();
    let warn = sesiones.iter().filter(|s| s.warn || s.alert).count();
    let alert = sesiones.iter().filter(|s| s.alert).count();
    let maximos: Vec<f64> = sesiones.iter().filter_map(|s| s.tokens_max).collect();
    let pct = |x: usize| (n > 0).then(|| redondear(x as f64 / n as f64 * 100.0, 1));
    Higiene {
        sesiones: n,
        sesiones_warn: warn,
        warn_pct: pct(warn),
        sesiones_alert: alert,
        alert_pct: pct(alert),
        compactaciones,
        mediana_tokens_max: mediana(&maximos),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::leer;

    #[test]
    fn alert_implica_warn_y_la_mediana_resiste_atipicas() {
        let l = |s: &str| leer(s).unwrap();
        let ev = [
            l(r#"{"type":"session_hygiene","session_id":"a","level":"alert","tokens_est":100}"#),
            l(r#"{"type":"session_end","session_id":"b","tokens_est":300}"#),
            l(r#"{"type":"precompact","session_id":"b","trigger":"auto"}"#),
            l(r#"{"type":"session_end","session_id":"c","tokens_est":999999}"#),
        ];
        let refs: Vec<&Valor> = ev.iter().collect();
        let h = analizar(&refs);
        assert_eq!((h.sesiones, h.sesiones_warn, h.sesiones_alert), (3, 1, 1));
        assert_eq!(h.mediana_tokens_max, Some(300.0));
        assert_eq!(h.compactaciones.auto, 1);
    }
}
