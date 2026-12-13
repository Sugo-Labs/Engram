//! Telemetría de la profundidad automática (`analyzeAutoDepth` de `bin/analyze-hook-log.js`): el
//! hook anota en cada turno elegible si la profundidad adaptativa saltó. Responde a las tres
//! preguntas que juzgan su activación por defecto: DISPARO (en qué fracción de turnos elegibles
//! saltó), COSTE (cuántos Sparks devolvió; la promesa es «cero tokens», es decir, no pasar de
//! `top_k`) y UTILIDAD (los ids devueltos en turnos con disparo, que quien llama cruza con
//! `last_useful_at`).
//!
//! Solo cuentan los turnos INSTRUMENTADOS (los que llevan `auto_depth`): las líneas anteriores a
//! la instrumentación no entran en el denominador y no diluyen la tasa. Función pura.
//!
//! Puerta pública: [`analizar`], [`Profundidad`].

use super::numeros::{conteo, opcional_json, redondear};
use super::registro::{numero, texto, verdadero};
use crate::compat_js::es_verdadero_js;
use crate::json::{Objeto, Valor};

/// Agregado de la profundidad automática.
#[derive(Debug, Clone, PartialEq)]
pub struct Profundidad {
    /// Turnos con `auto_depth` (denominador).
    pub turnos_instrumentados: usize,
    /// Turnos en que saltó.
    pub disparos: usize,
    /// % de disparos sobre los instrumentados.
    pub disparos_pct: Option<f64>,
    /// Sparks devueltos de media al disparar.
    pub devueltos_medios: Option<f64>,
    /// Techo de similitud medio al disparar.
    pub techo_sim_medio: Option<f64>,
    /// Modos de disparo, en orden de aparición.
    pub modos: Vec<(String, usize)>,
    /// Ids distintos devueltos en turnos con disparo, en orden de aparición.
    pub ids_disparados: Vec<f64>,
}

impl Profundidad {
    /// Inserta las claves de Node (`utility` va aparte, la añade quien cruza con el corpus).
    pub fn inserta_json(&self, o: &mut Objeto) {
        o.insertar("instrumented_turns", conteo(self.turnos_instrumentados));
        o.insertar("fired", conteo(self.disparos));
        o.insertar("fired_pct", opcional_json(self.disparos_pct));
        o.insertar("avg_returned_fired", opcional_json(self.devueltos_medios));
        o.insertar("avg_ceil_sim_fired", opcional_json(self.techo_sim_medio));
        let mut modos = Objeto::new();
        for (m, n) in &self.modos {
            modos.insertar(m.clone(), conteo(*n));
        }
        o.insertar("modes", Valor::Objeto(modos));
        o.insertar(
            "fired_ids",
            Valor::Lista(
                self.ids_disparados
                    .iter()
                    .map(|i| Valor::Numero(*i))
                    .collect(),
            ),
        );
    }

    /// El agregado como objeto JSON (sin `utility`).
    pub fn a_json(&self) -> Valor {
        let mut o = Objeto::new();
        self.inserta_json(&mut o);
        Valor::Objeto(o)
    }
}

/// Agrega los turnos del hook (`auto_depth`, `injected`).
pub fn analizar(eventos: &[&Valor]) -> Profundidad {
    let (mut instrumentados, mut disparos) = (0usize, 0usize);
    let (mut suma_n, mut suma_techo) = (0.0, 0.0);
    let mut modos: Vec<(String, usize)> = Vec::new();
    let mut ids: Vec<f64> = Vec::new();
    for ev in eventos {
        let Some(ad) = ev.campo("auto_depth").filter(|v| es_verdadero_js(v)) else {
            continue; // turno no instrumentado: fuera del denominador
        };
        instrumentados += 1;
        if !verdadero(ad, "fired") {
            continue;
        }
        disparos += 1;
        suma_n += numero(ad, "n").unwrap_or(0.0);
        suma_techo += numero(ad, "ceil_sim").unwrap_or(0.0);
        if let Some(m) = texto(ad, "mode").filter(|m| !m.is_empty()) {
            match modos.iter_mut().find(|(k, _)| k == m) {
                Some((_, n)) => *n += 1,
                None => modos.push((m.to_owned(), 1)),
            }
        }
        for inj in ev
            .campo("injected")
            .and_then(Valor::como_lista)
            .unwrap_or_default()
        {
            if let Some(id) = numero(inj, "id") {
                if !ids.iter().any(|x| x.to_bits() == id.to_bits()) {
                    ids.push(id);
                }
            }
        }
    }
    let d = disparos as f64;
    Profundidad {
        turnos_instrumentados: instrumentados,
        disparos,
        disparos_pct: (instrumentados > 0).then(|| redondear(d / instrumentados as f64 * 100.0, 1)),
        devueltos_medios: (disparos > 0).then(|| redondear(suma_n / d, 2)),
        techo_sim_medio: (disparos > 0).then(|| redondear(suma_techo / d, 3)),
        modos,
        ids_disparados: ids,
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::leer;

    #[test]
    fn solo_cuentan_los_turnos_instrumentados() {
        let a = leer(r#"{"auto_depth":{"fired":true,"n":8,"ceil_sim":0.5,"mode":"x"},"injected":[{"id":1},{"id":2}]}"#).unwrap();
        let b = leer(r#"{"auto_depth":{"fired":false}}"#).unwrap();
        let c = leer(r#"{"injected":[{"id":3}]}"#).unwrap();
        let p = analizar(&[&a, &b, &c]);
        assert_eq!((p.turnos_instrumentados, p.disparos), (2, 1));
        assert_eq!(p.disparos_pct, Some(50.0));
        assert_eq!(p.ids_disparados, vec![1.0, 2.0]);
    }
}
