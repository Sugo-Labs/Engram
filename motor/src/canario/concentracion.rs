//! Volumen, concentración y lift de las inyecciones del hook (`analyzeLog`, `classifyMotor` y el
//! Gini de `bin/analyze-hook-log.js`): el núcleo de la hipótesis H2 (un puñado de memorias
//! «populares» copa la inyección por encima de las relevantes). Funciones puras sobre los eventos
//! ya leídos; el cruce con el corpus lo hace quien llama con [`crate::almacen::telemetria`].
//!
//! `lift = score − γ·sim` es la parte del score que NO es similitud (recencia, importancia,
//! boost de topic): lift alto significa que la memoria entró encumbrada, no por relevancia.
//!
//! Puerta pública: [`Calibracion`], [`analizar`], [`clasificar_motor`], [`AnalisisLog`].

use super::numeros::{conteo, opcional_json, r3_json, redondear};
use super::registro::{numero, texto, verdadero};
use crate::config::Config;
use crate::json::{objeto, Objeto, Valor};

/// Umbrales y pesos del análisis, calibrables por entorno (los mismos nombres que en Node).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Calibracion {
    /// γ del score combinado: debe coincidir con el que generó el registro (`ENGRAM_GAMMA`).
    pub gamma: f64,
    /// β del score combinado (`ENGRAM_BETA`).
    pub beta: f64,
    /// Por debajo de este lift la memoria entró esencialmente por similitud.
    pub lift_sano: f64,
    /// Suelo universal de importancia (la de inserción): solo el excedente procede de `mark_useful`.
    pub imp_suelo: f64,
    /// Importancia sobre la cual se asume que `mark_useful` actuó.
    pub imp_base: f64,
    /// Una memoria es «ubicua» si sale en este % de turnos o más.
    pub ubicuo_pct: f64,
    /// Turnos mínimos para emitir veredicto y listar ubicuas.
    pub min_turnos: f64,
}

impl Default for Calibracion {
    fn default() -> Self {
        Calibracion {
            gamma: 0.60,
            beta: 0.25,
            lift_sano: 0.03,
            imp_suelo: 0.5,
            imp_base: 0.55,
            ubicuo_pct: 30.0,
            min_turnos: 30.0,
        }
    }
}

impl Calibracion {
    /// Lee las calibraciones del entorno por el lector único ([`Config::numero`], D-731): las de
    /// la puntuación (`ENGRAM_GAMMA`, `ENGRAM_BETA`) y los umbrales del informe
    /// (`ENGRAM_HOOKSTATS_*`, catalogados por la decisión 27). Ausente, vacía o fuera del tipo o del
    /// rango del catálogo vale el de por defecto; Node arrastraba `NaN`.
    pub fn desde_config(c: &Config) -> Calibracion {
        let d = Calibracion::default();
        let f = |clave: &str, defecto: f64| c.numero(clave).unwrap_or(defecto);
        Calibracion {
            gamma: c.numero("ENGRAM_GAMMA").unwrap_or(d.gamma),
            beta: c.numero("ENGRAM_BETA").unwrap_or(d.beta),
            lift_sano: f("ENGRAM_HOOKSTATS_LIFT_SANO", d.lift_sano),
            imp_suelo: f("ENGRAM_HOOKSTATS_IMP_FLOOR", d.imp_suelo),
            imp_base: f("ENGRAM_HOOKSTATS_IMP_BASELINE", d.imp_base),
            ubicuo_pct: f("ENGRAM_HOOKSTATS_UBICUO_PCT", d.ubicuo_pct),
            min_turnos: f("ENGRAM_HOOKSTATS_MIN_TURNS", d.min_turnos),
        }
    }
}

/// Estadística de una memoria inyectada.
#[derive(Debug, Clone, PartialEq)]
pub struct StatId {
    /// Id de la memoria.
    pub id: f64,
    /// Último topic visto.
    pub topic: Valor,
    /// Veces inyectada.
    pub freq: usize,
    /// % de turnos.
    pub freq_pct: f64,
    /// Similitud media.
    pub media_sim: f64,
    /// Score medio.
    pub media_score: f64,
    /// Lift medio.
    pub media_lift: f64,
    /// Veces inyectada con boost.
    pub freq_boost: usize,
}

impl StatId {
    fn a_json(&self) -> Valor {
        objeto([
            ("id", Valor::Numero(self.id)),
            ("topic", self.topic.clone()),
            ("freq", conteo(self.freq)),
            ("freq_pct", Valor::Numero(self.freq_pct)),
            ("mean_sim", r3_json(self.media_sim)),
            ("mean_score", r3_json(self.media_score)),
            ("mean_lift", r3_json(self.media_lift)),
            ("boosted_freq", conteo(self.freq_boost)),
        ])
    }
}

/// Volumen medio por turno.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Volumen {
    /// Candidatos medios.
    pub candidatos: f64,
    /// Inyectados medios.
    pub inyectados: f64,
    /// Bytes medios.
    pub bytes: f64,
    /// Tokens medios.
    pub tokens: f64,
    /// Tokens totales.
    pub tokens_total: f64,
}

/// Modos de inyección contados.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modos {
    /// Completa.
    pub full: usize,
    /// Solo índice.
    pub index: usize,
    /// Nada.
    pub none: usize,
}

/// Resultado de [`analizar`].
#[derive(Debug, Clone, PartialEq)]
pub struct AnalisisLog {
    /// Turnos analizados.
    pub turnos: usize,
    /// `ts` del primer y del último turno.
    pub primero: Option<String>,
    /// Ver `primero`.
    pub ultimo: Option<String>,
    /// Volumen por turno.
    pub volumen: Volumen,
    /// Modos de inyección.
    pub modos: Modos,
    /// Turnos con el filtro dinámico activo.
    pub turnos_con_filtro: usize,
    /// % de turnos con filtro.
    pub filtro_pct: f64,
    /// Inyecciones con boost.
    pub inyecciones_boost: usize,
    /// ¿Hay muestra para veredicto?
    pub muestra_suficiente: bool,
    /// Mínimo de turnos para veredicto.
    pub min_turnos: f64,
    /// γ usado.
    pub gamma: f64,
    /// Por memoria, de más a menos frecuente.
    pub por_id: Vec<StatId>,
    /// Ids distintos inyectados.
    pub ids_distintos: usize,
    /// Gini de las frecuencias.
    pub gini: f64,
    /// Ubicuas: (id, % de turnos).
    pub ubicuas: Vec<(f64, f64)>,
}

impl AnalisisLog {
    /// Las claves de Node, en su orden (se esparcen en la raíz del JSON de `canario`).
    pub fn inserta_json(&self, o: &mut Objeto) {
        o.insertar("turns", conteo(self.turnos));
        o.insertar(
            "span",
            objeto([
                (
                    "first",
                    self.primero.clone().map_or(Valor::Nulo, Valor::Texto),
                ),
                (
                    "last",
                    self.ultimo.clone().map_or(Valor::Nulo, Valor::Texto),
                ),
            ]),
        );
        o.insertar(
            "volume",
            objeto([
                ("avg_candidates", Valor::Numero(self.volumen.candidatos)),
                ("avg_injected", Valor::Numero(self.volumen.inyectados)),
                ("avg_bytes", Valor::Numero(self.volumen.bytes)),
                ("avg_tokens", Valor::Numero(self.volumen.tokens)),
                ("total_tokens", Valor::Numero(self.volumen.tokens_total)),
            ]),
        );
        o.insertar(
            "modes",
            objeto([
                ("FULL", conteo(self.modos.full)),
                ("INDEX", conteo(self.modos.index)),
                ("NONE", conteo(self.modos.none)),
            ]),
        );
        o.insertar("filter_active_turns", conteo(self.turnos_con_filtro));
        o.insertar("filter_active_pct", Valor::Numero(self.filtro_pct));
        o.insertar("boosted_injections", conteo(self.inyecciones_boost));
        o.insertar("sample_ok", Valor::Booleano(self.muestra_suficiente));
        o.insertar("min_turns", Valor::Numero(self.min_turnos));
        o.insertar("gamma", Valor::Numero(self.gamma));
        o.insertar(
            "by_id",
            Valor::Lista(self.por_id.iter().map(StatId::a_json).collect()),
        );
        o.insertar(
            "concentration",
            objeto([
                ("distinct_ids", conteo(self.ids_distintos)),
                ("gini", r3_json(self.gini)),
                (
                    "ubiquitous",
                    Valor::Lista(
                        self.ubicuas
                            .iter()
                            .map(|(id, pct)| {
                                objeto([
                                    ("id", Valor::Numero(*id)),
                                    ("freq_pct", Valor::Numero(*pct)),
                                ])
                            })
                            .collect(),
                    ),
                ),
            ]),
        );
    }
}

/// Acumulador por id.
struct Acum {
    id: f64,
    freq: usize,
    suma_sim: f64,
    suma_score: f64,
    suma_lift: f64,
    boost: usize,
    topic: Valor,
}

/// Agrega los turnos del hook en volumen, concentración y lift. No toca el corpus.
pub fn analizar(eventos: &[&Valor], cal: &Calibracion) -> AnalisisLog {
    let turnos = eventos.len();
    let (mut cand, mut inyect, mut bytes, mut tokens) = (0.0, 0.0, 0.0, 0.0);
    let (mut filtro, mut boost_total) = (0usize, 0usize);
    let mut modos = Modos::default();
    let mut acums: Vec<Acum> = Vec::new();
    let mut indice: std::collections::HashMap<u64, usize> = std::collections::HashMap::new();
    for ev in eventos {
        cand += numero(ev, "n_candidates").unwrap_or(0.0);
        inyect += numero(ev, "n_injected").unwrap_or(0.0);
        bytes += numero(ev, "bytes").unwrap_or(0.0);
        tokens += numero(ev, "tokens_est").unwrap_or(0.0);
        if verdadero(ev, "filter_active") {
            filtro += 1;
        }
        match texto(ev, "mode") {
            Some("FULL") => modos.full += 1,
            Some("INDEX") => modos.index += 1,
            Some("NONE") => modos.none += 1,
            _ => {}
        }
        for inj in ev
            .campo("injected")
            .and_then(Valor::como_lista)
            .unwrap_or_default()
        {
            let Some(id) = numero(inj, "id") else {
                continue;
            };
            let pos = *indice.entry(id.to_bits()).or_insert_with(|| {
                acums.push(Acum {
                    id,
                    freq: 0,
                    suma_sim: 0.0,
                    suma_score: 0.0,
                    suma_lift: 0.0,
                    boost: 0,
                    topic: Valor::Nulo,
                });
                acums.len() - 1
            });
            let a = &mut acums[pos];
            a.freq += 1;
            let sim = numero(inj, "sim").unwrap_or(0.0);
            let score = numero(inj, "score").unwrap_or(sim);
            a.suma_sim += sim;
            a.suma_score += score;
            // Recortado a 0: el ruido de coma flotante puede dar un lift levemente negativo en
            // memorias puramente guiadas por similitud.
            a.suma_lift += (score - cal.gamma * sim).max(0.0);
            if verdadero(inj, "boosted") {
                a.boost += 1;
                boost_total += 1;
            }
            if let Some(t) = inj
                .campo("topic")
                .filter(|t| crate::compat_js::es_verdadero_js(t))
            {
                a.topic = t.clone();
            }
        }
    }
    let t = turnos as f64;
    let mut por_id: Vec<StatId> = acums
        .iter()
        .map(|a| {
            let f = a.freq as f64;
            StatId {
                id: a.id,
                topic: a.topic.clone(),
                freq: a.freq,
                freq_pct: if turnos > 0 {
                    redondear(f / t * 100.0, 1)
                } else {
                    0.0
                },
                media_sim: redondear(a.suma_sim / f, 3),
                media_score: redondear(a.suma_score / f, 3),
                media_lift: redondear(a.suma_lift / f, 3),
                freq_boost: a.boost,
            }
        })
        .collect();
    por_id.sort_by(|a, b| {
        b.freq
            .cmp(&a.freq)
            .then(b.media_lift.total_cmp(&a.media_lift))
            .then(a.id.total_cmp(&b.id))
    });
    let freqs: Vec<f64> = por_id.iter().map(|s| s.freq as f64).collect();
    let muestra_suficiente = t >= cal.min_turnos;
    // Con pocos turnos «100 % de turnos» es aparecer una o dos veces y TODA memoria saldría
    // ubicua: falso positivo. Además se exige frecuencia absoluta >= 2 como segunda red.
    let ubicuas = if muestra_suficiente {
        por_id
            .iter()
            .filter(|s| s.freq_pct >= cal.ubicuo_pct && s.freq >= 2)
            .map(|s| (s.id, s.freq_pct))
            .collect()
    } else {
        Vec::new()
    };
    let avg = |x: f64| if turnos > 0 { x / t } else { 0.0 };
    AnalisisLog {
        turnos,
        primero: eventos
            .first()
            .and_then(|e| texto(e, "ts"))
            .map(str::to_owned),
        ultimo: eventos
            .last()
            .and_then(|e| texto(e, "ts"))
            .map(str::to_owned),
        volumen: Volumen {
            candidatos: redondear(avg(cand), 2),
            inyectados: redondear(avg(inyect), 2),
            bytes: crate::compat_js::redondear_js(avg(bytes)),
            tokens: crate::compat_js::redondear_js(avg(tokens)),
            tokens_total: tokens,
        },
        modos,
        turnos_con_filtro: filtro,
        filtro_pct: if turnos > 0 {
            redondear(filtro as f64 / t * 100.0, 1)
        } else {
            0.0
        },
        inyecciones_boost: boost_total,
        muestra_suficiente,
        min_turnos: cal.min_turnos,
        gamma: cal.gamma,
        ids_distintos: por_id.len(),
        gini: gini(&freqs),
        ubicuas,
        por_id,
    }
}

/// Coeficiente de Gini de las frecuencias: 0 = todas salen igual; hacia 1 = unas pocas copan la
/// inyección (firma de crowding).
fn gini(valores: &[f64]) -> f64 {
    let n = valores.len();
    if n == 0 {
        return 0.0;
    }
    let mut orden = valores.to_vec();
    orden.sort_by(f64::total_cmp);
    let suma: f64 = orden.iter().sum();
    if suma == 0.0 {
        return 0.0;
    }
    let acumulado: f64 = orden
        .iter()
        .enumerate()
        .map(|(i, v)| (i + 1) as f64 * v)
        .sum();
    let n = n as f64;
    (2.0 * acumulado) / (n * suma) - (n + 1.0) / n
}

/// Motor del crowding de una memoria dominante.
#[derive(Debug, Clone, PartialEq)]
pub struct Motor {
    /// `sim-driven`, `crowder?`, `importance-driven` o `recency-driven`.
    pub etiqueta: &'static str,
    /// ¿Importancia por encima de la base (`mark_useful` actuó)?
    pub marcada_util: bool,
    /// Excedente de importancia atribuido a la β.
    pub contrib_imp: Option<f64>,
    /// Residuo atribuido a la recencia.
    pub contrib_rec: Option<f64>,
}

impl Motor {
    /// JSON de Node (`{label, marked_useful, imp_contrib, rec_contrib}`).
    pub fn a_json(&self) -> Valor {
        objeto([
            ("label", Valor::Texto(self.etiqueta.to_owned())),
            ("marked_useful", Valor::Booleano(self.marcada_util)),
            ("imp_contrib", opcional_json(self.contrib_imp)),
            ("rec_contrib", opcional_json(self.contrib_rec)),
        ])
    }
}

/// Clasifica una memoria dominante por el MOTOR de su crowding, cruzando su lift medio con la
/// importancia ACTUAL del corpus (`importancia`: `None` si la memoria ya no existe). La
/// atribución es aproximada si hubo deriva: el score del registro usó la importancia de aquel turno.
pub fn clasificar_motor(
    stat: &StatId,
    importancia: Option<Option<f64>>,
    cal: &Calibracion,
) -> Motor {
    if stat.media_lift < cal.lift_sano {
        return Motor {
            etiqueta: "sim-driven",
            marcada_util: false,
            contrib_imp: None,
            contrib_rec: None,
        };
    }
    let Some(imp) = importancia else {
        return Motor {
            etiqueta: "crowder?",
            marcada_util: false,
            contrib_imp: None,
            contrib_rec: None,
        };
    };
    let imp = imp.unwrap_or(0.0);
    // El suelo β·imp_suelo lo reciben todas las memorias y no distingue a un crowder: solo el
    // excedente procede de mark_useful; el residuo tras la importancia completa es recencia.
    let excedente = cal.beta * (imp - cal.imp_suelo).max(0.0);
    let recencia = (stat.media_lift - cal.beta * imp).max(0.0);
    Motor {
        etiqueta: if excedente > recencia {
            "importance-driven"
        } else {
            "recency-driven"
        },
        marcada_util: imp > cal.imp_base,
        contrib_imp: Some(redondear(excedente, 3)),
        contrib_rec: Some(redondear(recencia, 3)),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::leer;

    fn ev(s: &str) -> Valor {
        leer(s).expect("json de prueba")
    }

    #[test]
    fn el_lift_es_la_parte_que_no_es_similitud() {
        let e = ev(r#"{"n_injected":1,"injected":[{"id":7,"sim":0.5,"score":0.9}]}"#);
        let a = analizar(&[&e], &Calibracion::default());
        // 0,9 − 0,6·0,5 = 0,6
        assert_eq!(a.por_id[0].media_lift, 0.6);
        assert_eq!(a.ids_distintos, 1);
    }

    #[test]
    fn con_poca_muestra_no_hay_ubicuas() {
        let e = ev(r#"{"injected":[{"id":1,"sim":1},{"id":1,"sim":1}]}"#);
        let a = analizar(&[&e], &Calibracion::default());
        assert!(a.ubicuas.is_empty());
        assert!(!a.muestra_suficiente);
    }

    #[test]
    fn el_gini_de_frecuencias_iguales_es_cero() {
        assert_eq!(gini(&[3.0, 3.0, 3.0]), 0.0);
        assert!(gini(&[1.0, 1.0, 10.0]) > 0.3);
    }

    #[test]
    fn un_crowder_sin_fila_no_se_atribuye() {
        let s = StatId {
            id: 1.0,
            topic: Valor::Nulo,
            freq: 3,
            freq_pct: 10.0,
            media_sim: 0.5,
            media_score: 0.9,
            media_lift: 0.6,
            freq_boost: 0,
        };
        let m = clasificar_motor(&s, None, &Calibracion::default());
        assert_eq!(m.etiqueta, "crowder?");
    }
}
