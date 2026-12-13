//! Bucle adaptativo y recalls manuales del canario (lectura LOCAL de `src/telemetry.js` y
//! `analyzeManualRecalls`): une los eventos `manual_recall` y `mark_useful` en tuplas
//! (contexto, acción, recompensa), las agrega por celdas régimen × acción y detecta cadenas de
//! recalls encadenados (el juez del multi-hop agéntico).
//!
//! La recompensa se ensambla AQUÍ y no en el servidor: este emite eventos crudos y la atribución
//! marca→recall es análisis a posteriori, así el camino caliente no paga nada y la lógica del join
//! puede evolucionar sin tocar el servidor. Lo que sirve SOLO a la exportación federada
//! (`mergeCells`, los campos `knobs`, `marks_sum` y `marks_by_tier`) no se porta: la telemetría
//! federada está retirada (D-134).
//!
//! Puerta pública: [`unir_tuplas`], [`agregar_celdas`], [`detectar_cadenas`], [`recalls_manuales`].

use std::collections::HashMap;

use super::numeros::redondear;
use super::registro::{ms_de_ts, numero, texto};
use crate::compat_js::{a_cadena_js, comparar_locale};
use crate::hooks::canario::{CAMPO_FUENTE, CAMPO_PID, FUENTE_MARCA_UTIL, FUENTE_RECALL_MANUAL};
use crate::json::{escribir, objeto, Valor};

/// Similitud desde la que un recall posterior cuenta como RESCATE (consulta ≈ trigger).
const SIM_RESCATE: f64 = 0.95;
/// Banda por defecto del régimen (espejo de las envs del servidor).
const BANDA_DELTA: f64 = 0.02;
const BANDA_SUELO: f64 = 0.80;
/// Hueco máximo entre dos recalls manuales para considerarlos ENCADENADOS (10 minutos).
const HUECO_CADENA_MS: f64 = 600_000.0;

/// Régimen del contexto, por la forma de la distribución de similitud.
fn clasificar_regimen(sim_max: Option<f64>, sim_gap: Option<f64>) -> &'static str {
    let Some(max) = sim_max else { return "sin-x" };
    if max < BANDA_SUELO {
        return "flat-bajo";
    }
    // Con un solo match no hay hueco: ganador claro por definición.
    match sim_gap {
        None => "peaky",
        Some(g) if g >= BANDA_DELTA => "peaky",
        Some(_) => "flat-alto",
    }
}

/// Un `manual_recall` con su recompensa atribuida.
#[derive(Debug, Clone)]
pub struct Tupla {
    ms: f64,
    pid: String,
    regimen: &'static str,
    accion: String,
    bytes: f64,
    ids: Vec<Valor>,
    niveles: Option<Vec<Valor>>,
    marcas: usize,
    rescates: usize,
    es_rescate: bool,
}

/// Resultado de [`unir_tuplas`].
#[derive(Debug, Clone)]
pub struct Union {
    /// Tuplas en orden temporal.
    pub tuplas: Vec<Tupla>,
    /// Marcas sin recall al que atribuirlas (canal del hook u otra sesión).
    pub marcas_sin_atribuir: usize,
    /// Marcas totales.
    pub marcas_totales: usize,
}

fn clave_pid(ev: &Valor) -> String {
    let v = ev
        .campo(CAMPO_PID)
        .filter(|v| !v.es_nulo())
        .cloned()
        .unwrap_or(Valor::Nulo);
    escribir(&v).unwrap_or_default()
}

/// Une los eventos en tuplas. Atribución (mismo `pid` ≈ misma sesión, orden temporal): una marca
/// va al `manual_recall` MÁS RECIENTE (con `ts` no posterior a la marca) que sirvió ese id; sin
/// candidato no se inventa atribución. Un recall con `sim_max ≥ 0,95` cuyo top-1 viajó antes como
/// `index` o `stub` en la misma sesión delata que el original RECORTÓ DE MÁS: se le carga el
/// rescate y la tupla rescatadora se marca para no contarla como uso orgánico del dial. Lo servido
/// `full` no cuenta (re-pedirlo es recuperar contexto compactado, no sub-servicio).
///
/// Divergencia asumida: los eventos sin `ts` válido se ordenan al final (Node daba un orden
/// dependiente del motor al comparar `NaN`) para que la ordenación sea siempre total.
pub fn unir_tuplas(eventos: &[Valor]) -> Union {
    let clave = |e: &Valor| {
        let m = ms_de_ts(e);
        if m.is_nan() {
            f64::INFINITY
        } else {
            m
        }
    };
    let mut orden: Vec<&Valor> = eventos.iter().collect();
    orden.sort_by(|a, b| clave(a).total_cmp(&clave(b)));
    let mut tuplas: Vec<Tupla> = Vec::new();
    let mut por_pid: HashMap<String, Vec<usize>> = HashMap::new();
    let (mut sin_atribuir, mut totales) = (0usize, 0usize);
    for ev in orden {
        match texto(ev, CAMPO_FUENTE) {
            Some(FUENTE_RECALL_MANUAL) => {
                let sim_max = numero(ev, "sim_max");
                let ids: Vec<Valor> = ev
                    .campo("ids")
                    .and_then(Valor::como_lista)
                    .unwrap_or_default()
                    .to_vec();
                let esfuerzo = ev
                    .campo("effort")
                    .filter(|v| !v.es_nulo())
                    .map_or_else(|| "default".to_owned(), a_cadena_js);
                let adaptativo = matches!(ev.campo("adaptive_render"), Some(Valor::Booleano(true)));
                let mut t = Tupla {
                    ms: ms_de_ts(ev),
                    pid: clave_pid(ev),
                    regimen: if numero(ev, "n_matches") == Some(0.0) {
                        "miss"
                    } else {
                        clasificar_regimen(sim_max, numero(ev, "sim_gap"))
                    },
                    accion: if adaptativo {
                        format!("{esfuerzo}+band")
                    } else {
                        esfuerzo
                    },
                    bytes: numero(ev, "bytes").unwrap_or(0.0),
                    ids,
                    niveles: ev
                        .campo("tiers")
                        .and_then(Valor::como_lista)
                        .map(<[Valor]>::to_vec),
                    marcas: 0,
                    rescates: 0,
                    es_rescate: false,
                };
                if sim_max.is_some_and(|s| s >= SIM_RESCATE) && !t.ids.is_empty() {
                    let rescatado = t.ids[0].clone();
                    for &i in por_pid
                        .get(&t.pid)
                        .map(Vec::as_slice)
                        .unwrap_or_default()
                        .iter()
                        .rev()
                    {
                        let p = &mut tuplas[i];
                        let Some(idx) = p.ids.iter().position(|x| *x == rescatado) else {
                            continue;
                        };
                        let Some(niveles) = &p.niveles else { continue };
                        // Solo el servicio MÁS RECIENTE de ese id decide.
                        if matches!(
                            niveles.get(idx).and_then(Valor::como_texto),
                            Some("index" | "stub")
                        ) {
                            p.rescates += 1;
                            t.es_rescate = true;
                        }
                        break;
                    }
                }
                por_pid.entry(t.pid.clone()).or_default().push(tuplas.len());
                tuplas.push(t);
            }
            Some(FUENTE_MARCA_UTIL) => {
                let Some(marcas) = ev.campo("marks").and_then(Valor::como_lista) else {
                    continue;
                };
                let previas = por_pid.get(&clave_pid(ev)).cloned().unwrap_or_default();
                let ms_marca = ms_de_ts(ev);
                for marca in marcas {
                    totales += 1;
                    let id = marca.campo("id");
                    let mut atribuida = false;
                    for &i in previas.iter().rev() {
                        let p = &mut tuplas[i];
                        if p.ms > ms_marca {
                            continue;
                        }
                        if !p.ids.iter().any(|x| Some(x) == id) {
                            continue;
                        }
                        p.marcas += 1;
                        atribuida = true;
                        break;
                    }
                    if !atribuida {
                        sin_atribuir += 1;
                    }
                }
            }
            _ => {}
        }
    }
    Union {
        tuplas,
        marcas_sin_atribuir: sin_atribuir,
        marcas_totales: totales,
    }
}

/// Celda régimen × acción.
#[derive(Debug, Clone, PartialEq)]
pub struct Celda {
    /// Régimen.
    pub regimen: &'static str,
    /// Acción (nivel de esfuerzo, con `+band` si el render adaptativo estaba activo).
    pub accion: String,
    /// Recalls de la celda.
    pub n: usize,
    /// Recalls con alguna marca.
    pub recalls_marcados: usize,
    /// Marcas atribuidas.
    pub marcas: usize,
    /// Rescates cargados.
    pub rescates: usize,
    /// Suma de bytes servidos.
    pub bytes: f64,
}

/// Totales aparte de las celdas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Totales {
    /// Recalls manuales.
    pub recalls: usize,
    /// Recalls que son rescate de otro.
    pub recalls_rescatadores: usize,
    /// Líneas anteriores a la instrumentación (sin contexto), fuera de celdas.
    pub antiguos_sin_contexto: usize,
    /// Rescates.
    pub rescates: usize,
}

/// Agrega las tuplas en celdas, los estadísticos suficientes del bandit. Las tuplas `sin-x` y las
/// rescatadoras (síntoma, no uso orgánico del dial) no entran en las celdas y se cuentan aparte.
pub fn agregar_celdas(tuplas: &[Tupla]) -> (Vec<Celda>, Totales) {
    let mut totales = Totales {
        recalls: tuplas.len(),
        ..Totales::default()
    };
    let mut celdas: Vec<Celda> = Vec::new();
    for t in tuplas {
        totales.rescates += t.rescates;
        if t.es_rescate {
            totales.recalls_rescatadores += 1;
            continue;
        }
        if t.regimen == "sin-x" {
            totales.antiguos_sin_contexto += 1;
            continue;
        }
        let pos = match celdas
            .iter()
            .position(|c| c.regimen == t.regimen && c.accion == t.accion)
        {
            Some(p) => p,
            None => {
                celdas.push(Celda {
                    regimen: t.regimen,
                    accion: t.accion.clone(),
                    n: 0,
                    recalls_marcados: 0,
                    marcas: 0,
                    rescates: 0,
                    bytes: 0.0,
                });
                celdas.len() - 1
            }
        };
        let c = &mut celdas[pos];
        c.n += 1;
        if t.marcas > 0 {
            c.recalls_marcados += 1;
        }
        c.marcas += t.marcas;
        c.rescates += t.rescates;
        c.bytes += t.bytes;
    }
    celdas.sort_by(|a, b| {
        comparar_locale(a.regimen, b.regimen).then(comparar_locale(&a.accion, &b.accion))
    });
    (celdas, totales)
}

/// Cadenas de recalls encadenados.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Cadenas {
    /// Cadenas (runs de al menos dos recalls del mismo `pid` con hueco corto).
    pub cadenas: usize,
    /// Cadenas que acabaron en una marca útil dentro del hueco tras el último recall.
    pub marcadas: usize,
    /// Recalls de la mayor.
    pub mayor: usize,
}

/// Detecta cadenas (A4, multi-hop agéntico) con eventos de `desde_ms` en adelante. Si los puentes
/// y el reflejo de recall encadenado funcionan, las cadenas (y las que terminan en marca) deben
/// subir. Una pasada ordenada; la consume `pulso`.
pub fn detectar_cadenas(eventos: &[Valor], desde_ms: f64) -> Cadenas {
    let mut por_pid: Vec<(String, Vec<(f64, bool)>)> = Vec::new();
    for ev in eventos {
        let ms = ms_de_ts(ev);
        if !ms.is_finite() || ms < desde_ms {
            continue;
        }
        let es_recall = match texto(ev, CAMPO_FUENTE) {
            Some(FUENTE_RECALL_MANUAL) => true,
            Some(FUENTE_MARCA_UTIL) => false,
            _ => continue,
        };
        let pid = match ev.campo(CAMPO_PID).filter(|v| !v.es_nulo()) {
            Some(v) => escribir(v).unwrap_or_default(),
            None => "\"sin-pid\"".to_owned(),
        };
        match por_pid.iter_mut().find(|(k, _)| *k == pid) {
            Some((_, l)) => l.push((ms, es_recall)),
            None => por_pid.push((pid, vec![(ms, es_recall)])),
        }
    }
    let mut r = Cadenas::default();
    for (_, mut lista) in por_pid {
        lista.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut largo, mut ultimo) = (0usize, 0.0f64);
        let mut cerrar = |largo: &mut usize, ultimo: f64, marca: Option<f64>| {
            if *largo >= 2 {
                r.cadenas += 1;
                r.mayor = r.mayor.max(*largo);
                if marca.is_some_and(|m| m - ultimo <= HUECO_CADENA_MS) {
                    r.marcadas += 1;
                }
            }
            *largo = 0;
        };
        for (ms, es_recall) in lista {
            if es_recall {
                if largo > 0 && ms - ultimo > HUECO_CADENA_MS {
                    cerrar(&mut largo, ultimo, None);
                }
                largo += 1;
                ultimo = ms;
            } else {
                // Una marca cierra la cadena en curso acreditándola.
                cerrar(&mut largo, ultimo, Some(ms));
            }
        }
        cerrar(&mut largo, ultimo, None);
    }
    r
}

/// Sonda de recalls manuales (adn-022, recall primero).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RecallsManuales {
    /// Recalls manuales.
    pub total: usize,
    /// Sesiones distintas (`pid`).
    pub sesiones: usize,
    /// Recalls sin ningún match (la situación que adn-032 pide cerrar con `remember`).
    pub fallos: usize,
    /// Fracción de fallos.
    pub tasa_fallos: Option<f64>,
    /// Matches medios.
    pub matches_medios: Option<f64>,
}

impl RecallsManuales {
    /// JSON de Node (`manual_recall_probe`).
    pub fn a_json(&self) -> Valor {
        objeto([
            ("total", Valor::Numero(self.total as f64)),
            ("sessions", Valor::Numero(self.sesiones as f64)),
            ("misses", Valor::Numero(self.fallos as f64)),
            (
                "miss_rate",
                self.tasa_fallos.map_or(Valor::Nulo, Valor::Numero),
            ),
            (
                "avg_matches",
                self.matches_medios.map_or(Valor::Nulo, Valor::Numero),
            ),
        ])
    }
}

/// Agrega los `manual_recall` del registro entero (contador acumulado de adopción del reflejo, no
/// una ventana de análisis).
pub fn recalls_manuales(eventos: &[Valor]) -> RecallsManuales {
    let sondas: Vec<&Valor> = eventos
        .iter()
        .filter(|e| texto(e, CAMPO_FUENTE) == Some(FUENTE_RECALL_MANUAL))
        .collect();
    let mut pids: Vec<String> = Vec::new();
    for s in &sondas {
        if let Some(p) = s.campo(CAMPO_PID).filter(|v| !v.es_nulo()) {
            let k = escribir(p).unwrap_or_default();
            if !pids.contains(&k) {
                pids.push(k);
            }
        }
    }
    let n = sondas.len();
    let fallos = sondas
        .iter()
        .filter(|s| numero(s, "n_matches") == Some(0.0))
        .count();
    let suma: f64 = sondas
        .iter()
        .map(|s| numero(s, "n_matches").unwrap_or(0.0))
        .sum();
    RecallsManuales {
        total: n,
        sesiones: pids.len(),
        fallos,
        tasa_fallos: (n > 0).then(|| redondear(fallos as f64 / n as f64, 3)),
        matches_medios: (n > 0).then(|| redondear(suma / n as f64, 3)),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::leer;

    fn evs(textos: &[&str]) -> Vec<Valor> {
        textos.iter().map(|t| leer(t).unwrap()).collect()
    }

    #[test]
    fn la_marca_se_atribuye_al_recall_mas_reciente_que_sirvio_el_id() {
        let e = evs(&[
            r#"{"ts":"2026-01-01T10:00:00.000Z","source":"manual_recall","pid":1,"ids":[5],"sim_max":0.9,"sim_gap":0.1,"n_matches":1}"#,
            r#"{"ts":"2026-01-01T10:01:00.000Z","source":"mark_useful","pid":1,"marks":[{"id":5,"value":1},{"id":9,"value":1}]}"#,
        ]);
        let u = unir_tuplas(&e);
        assert_eq!((u.marcas_totales, u.marcas_sin_atribuir), (2, 1));
        let (celdas, t) = agregar_celdas(&u.tuplas);
        assert_eq!(celdas.len(), 1);
        assert_eq!(
            (celdas[0].regimen, celdas[0].recalls_marcados, t.recalls),
            ("peaky", 1, 1)
        );
    }

    #[test]
    fn un_recall_pegado_a_otro_servido_en_indice_es_un_rescate() {
        let e = evs(&[
            r#"{"ts":"2026-01-01T10:00:00.000Z","source":"manual_recall","pid":1,"ids":[5],"tiers":["index"],"sim_max":0.9,"n_matches":1}"#,
            r#"{"ts":"2026-01-01T10:01:00.000Z","source":"manual_recall","pid":1,"ids":[5],"sim_max":0.99,"n_matches":1}"#,
        ]);
        let (celdas, t) = agregar_celdas(&unir_tuplas(&e).tuplas);
        assert_eq!(
            (t.recalls_rescatadores, t.rescates, celdas.len()),
            (1, 1, 1)
        );
    }

    #[test]
    fn dos_recalls_seguidos_y_una_marca_son_una_cadena_marcada() {
        let e = evs(&[
            r#"{"ts":"2026-01-01T10:00:00.000Z","source":"manual_recall","pid":1}"#,
            r#"{"ts":"2026-01-01T10:02:00.000Z","source":"manual_recall","pid":1}"#,
            r#"{"ts":"2026-01-01T10:03:00.000Z","source":"mark_useful","pid":1,"marks":[]}"#,
        ]);
        assert_eq!(
            detectar_cadenas(&e, 0.0),
            Cadenas {
                cadenas: 1,
                marcadas: 1,
                mayor: 2
            }
        );
    }
}
