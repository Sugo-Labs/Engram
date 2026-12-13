//! Grafo de co-ocurrencia, canales de llegada y bandas de similitud del canario (porte de
//! `analyzeCooccurrence`, `aggregateChannels`, `aggregateBySimilarityBand` y
//! `crossBucketsWithUtility` de `bin/analyze-hook-log.js`): la medición observacional del pack
//! entidades+grafo (Fase C). Funciones puras sobre los eventos; el cruce con `last_useful_at`
//! (señal limpia de `mark_useful`: el refresco por uso nunca la toca) recibe ya la lectura del
//! corpus. Todo es DESCRIPTIVO, no un A/B: `last_useful_at` es estado global del id.
//!
//! Puerta pública: [`coocurrencia`], [`canales`], [`bandas`], [`cruzar_utilidad`] y los tipos.

use std::collections::HashMap;

use super::numeros::{conteo, opcional_json, r3_json, redondear};
use super::registro::{numero, texto};
use crate::almacen::telemetria::TelemetriaMemoria;
use crate::compat_js::a_cadena_js;
use crate::json::{objeto, Objeto, Valor};
use crate::recall::umbrales_organicos::{bandas_de_similitud, BandaDeSimilitud};
use crate::recall::Umbrales;

/// Ids de las inyecciones de un turno (lista de objetos `{id, ...}`).
fn inyectadas(ev: &Valor) -> &[Valor] {
    ev.campo("injected")
        .and_then(Valor::como_lista)
        .unwrap_or_default()
}

/// PMI en bits: `log2(P(a,b) / (P(a)·P(b)))`. Descuenta la ubicuidad: un hub co-ocurre con todo
/// por azar y su PMI con cualquiera es bajo aunque la co-ocurrencia cruda sea enorme.
fn pmi(n_ab: f64, n_a: f64, n_b: f64, t: f64) -> f64 {
    ((n_ab / t) / ((n_a / t) * (n_b / t))).log2()
}

/// Un par de memorias que salieron juntas.
#[derive(Debug, Clone, PartialEq)]
pub struct Par {
    /// Menor id del par.
    pub a: f64,
    /// Mayor id del par.
    pub b: f64,
    /// Turnos en que salieron juntas.
    pub n: usize,
    /// Turnos de `a`.
    pub fa: usize,
    /// Turnos de `b`.
    pub fb: usize,
    /// PMI redondeado a 3 decimales.
    pub pmi: f64,
}

impl Par {
    fn a_json(&self) -> Valor {
        objeto([
            ("a", Valor::Numero(self.a)),
            ("b", Valor::Numero(self.b)),
            ("n", conteo(self.n)),
            ("fa", conteo(self.fa)),
            ("fb", conteo(self.fb)),
            ("pmi", r3_json(self.pmi)),
        ])
    }
}

/// Memoria más inyectada.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hub {
    /// Su id (`None` sin turnos).
    pub id: Option<f64>,
    /// Turnos en que sale.
    pub freq: usize,
    /// % de turnos.
    pub pct: f64,
}

/// Resultado de [`coocurrencia`].
#[derive(Debug, Clone, PartialEq)]
pub struct Coocurrencia {
    /// Turnos con alguna inyección.
    pub turnos: usize,
    /// Ids distintos.
    pub ids_distintos: usize,
    /// Pares observados.
    pub pares_observados: usize,
    /// El hub.
    pub hub: Hub,
    /// Mejores pares por co-ocurrencia cruda.
    pub por_crudo: Vec<Par>,
    /// Mejores pares por PMI (con el mínimo de co-ocurrencia).
    pub por_pmi: Vec<Par>,
}

/// Mina el grafo de co-ocurrencia: dos memorias inyectadas en el mismo turno comparten una arista
/// (peso = turnos juntas), cruda y normalizada por PMI. `min_par` filtra el ranking PMI y `top`
/// acota ambos rankings.
pub fn coocurrencia(eventos: &[&Valor], min_par: f64, top: usize) -> Coocurrencia {
    let mut freq: Vec<(f64, usize)> = Vec::new();
    let mut pos_freq: HashMap<u64, usize> = HashMap::new();
    let mut pares: Vec<(f64, f64, usize)> = Vec::new();
    let mut pos_par: HashMap<(u64, u64), usize> = HashMap::new();
    let mut turnos = 0usize;
    for ev in eventos {
        let mut ids: Vec<f64> = Vec::new();
        for inj in inyectadas(ev) {
            if let Some(id) = numero(inj, "id") {
                if !ids.iter().any(|x| x.to_bits() == id.to_bits()) {
                    ids.push(id);
                }
            }
        }
        if ids.is_empty() {
            continue;
        }
        ids.sort_by(f64::total_cmp);
        turnos += 1;
        for id in &ids {
            let p = *pos_freq.entry(id.to_bits()).or_insert_with(|| {
                freq.push((*id, 0));
                freq.len() - 1
            });
            freq[p].1 += 1;
        }
        for i in 0..ids.len() {
            for j in (i + 1)..ids.len() {
                let clave = (ids[i].to_bits(), ids[j].to_bits());
                let p = *pos_par.entry(clave).or_insert_with(|| {
                    pares.push((ids[i], ids[j], 0));
                    pares.len() - 1
                });
                pares[p].2 += 1;
            }
        }
    }
    let f = |id: f64| pos_freq.get(&id.to_bits()).map_or(0, |p| freq[*p].1);
    let t = turnos as f64;
    let con_pmi: Vec<Par> = pares
        .iter()
        .map(|(a, b, n)| Par {
            a: *a,
            b: *b,
            n: *n,
            fa: f(*a),
            fb: f(*b),
            pmi: redondear(pmi(*n as f64, f(*a) as f64, f(*b) as f64, t), 3),
        })
        .collect();
    // Ordenaciones estables: en empate conserva el orden de primera aparición, como `sort` de JS.
    let mut por_crudo = con_pmi.clone();
    por_crudo.sort_by_key(|x| std::cmp::Reverse(x.n));
    por_crudo.truncate(top);
    let mut por_pmi: Vec<Par> = con_pmi
        .into_iter()
        .filter(|p| p.n as f64 >= min_par)
        .collect();
    por_pmi.sort_by(|x, y| y.pmi.total_cmp(&x.pmi));
    por_pmi.truncate(top);
    let (mut hub_id, mut hub_freq) = (None, 0usize);
    for (id, n) in &freq {
        if *n > hub_freq {
            hub_freq = *n;
            hub_id = Some(*id);
        }
    }
    Coocurrencia {
        turnos,
        ids_distintos: freq.len(),
        pares_observados: pares.len(),
        hub: Hub {
            id: hub_id,
            freq: hub_freq,
            pct: if turnos > 0 {
                redondear(hub_freq as f64 / t * 100.0, 1)
            } else {
                0.0
            },
        },
        por_crudo,
        por_pmi,
    }
}

impl Coocurrencia {
    /// Inserta las claves de Node (se esparcen en el bloque `graph`).
    pub fn inserta_json(&self, o: &mut Objeto) {
        o.insertar("turns", conteo(self.turnos));
        o.insertar("distinct_ids", conteo(self.ids_distintos));
        o.insertar("pairs_observed", conteo(self.pares_observados));
        o.insertar(
            "hub",
            objeto([
                ("id", opcional_json(self.hub.id)),
                ("freq", conteo(self.hub.freq)),
                ("pct", Valor::Numero(self.hub.pct)),
            ]),
        );
        o.insertar(
            "by_raw",
            Valor::Lista(self.por_crudo.iter().map(Par::a_json).collect()),
        );
        o.insertar(
            "by_pmi",
            Valor::Lista(self.por_pmi.iter().map(Par::a_json).collect()),
        );
    }
}

/// Inyecciones agrupadas (por canal o por banda): cuántas y qué ids distintos.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Cubo {
    /// Inyecciones.
    pub inyecciones: usize,
    /// Ids distintos, en orden de aparición.
    pub ids: Vec<f64>,
}

impl Cubo {
    fn anota(&mut self, id: f64) {
        self.inyecciones += 1;
        if !self.ids.iter().any(|x| x.to_bits() == id.to_bits()) {
            self.ids.push(id);
        }
    }
}

/// Solape de un canal de expansión con el top-K primario.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Solape {
    /// Vecinos con la marca medida.
    pub medidos: usize,
    /// De ellos, los que ya estaban en el top-K.
    pub en_topk: usize,
    /// Fracción (`None` sin medidos).
    pub tasa: Option<f64>,
}

impl Solape {
    fn a_json(&self) -> Valor {
        objeto([
            ("measured", conteo(self.medidos)),
            ("in_topk", conteo(self.en_topk)),
            ("rate", opcional_json(self.tasa)),
        ])
    }
}

/// Resultado de [`canales`].
#[derive(Debug, Clone, PartialEq)]
pub struct Canales {
    /// Cubo por canal de llegada, en orden de aparición.
    pub cubos: Vec<(String, Cubo)>,
    /// ¿Hay datos del canal `entity_expansion`?
    pub hay_entidades: bool,
    /// Solape del canal `entity_expansion` (el escalar histórico).
    pub solape: Solape,
    /// Solape por canal de expansión.
    pub solape_por_canal: Vec<(String, Solape)>,
}

/// Canales de expansión cuyo solape con el top-K primario se mide.
const CANALES_EXPANSION: [&str; 2] = ["entity_expansion", "semantic_expansion"];

/// Agrega las inyecciones por CANAL de llegada (`reached_by`): de dónde vino cada memoria. Para los
/// canales de expansión mide además cuántos vecinos YA estaban en el top-K primario (redundantes)
/// y cuántos no (señal nueva): los umbrales de lectura son de [`super::veredicto`].
pub fn canales(eventos: &[&Valor]) -> Canales {
    let mut cubos: Vec<(String, Cubo)> = Vec::new();
    let mut medidos: Vec<(String, usize, usize)> = Vec::new();
    for ev in eventos {
        for inj in inyectadas(ev) {
            let canal = inj
                .campo("reached_by")
                .filter(|v| crate::compat_js::es_verdadero_js(v))
                .map_or_else(|| "unlabeled".to_owned(), a_cadena_js);
            let pos = match cubos.iter().position(|(c, _)| *c == canal) {
                Some(p) => p,
                None => {
                    cubos.push((canal.clone(), Cubo::default()));
                    cubos.len() - 1
                }
            };
            // Sin id numérico la inyección sigue contando como inyección del canal.
            match numero(inj, "id") {
                Some(id) => cubos[pos].1.anota(id),
                None => cubos[pos].1.inyecciones += 1,
            }
            if CANALES_EXPANSION.contains(&canal.as_str()) {
                if let Some(Valor::Booleano(en)) = inj.campo("in_primary_topk") {
                    let p = match medidos.iter().position(|(c, _, _)| *c == canal) {
                        Some(p) => p,
                        None => {
                            medidos.push((canal.clone(), 0, 0));
                            medidos.len() - 1
                        }
                    };
                    medidos[p].1 += 1;
                    if *en {
                        medidos[p].2 += 1;
                    }
                }
            }
        }
    }
    let solape_por_canal: Vec<(String, Solape)> = medidos
        .into_iter()
        .map(|(c, m, e)| {
            (
                c,
                Solape {
                    medidos: m,
                    en_topk: e,
                    tasa: (m > 0).then(|| redondear(e as f64 / m as f64, 3)),
                },
            )
        })
        .collect();
    let solape = solape_por_canal
        .iter()
        .find(|(c, _)| c == "entity_expansion")
        .map_or(
            Solape {
                medidos: 0,
                en_topk: 0,
                tasa: None,
            },
            |(_, s)| *s,
        );
    Canales {
        hay_entidades: cubos.iter().any(|(c, _)| c == "entity_expansion"),
        cubos,
        solape,
        solape_por_canal,
    }
}

impl Canales {
    /// JSON de `overlap_by_channel`.
    pub fn solape_por_canal_json(&self) -> Valor {
        let mut o = Objeto::new();
        for (c, s) in &self.solape_por_canal {
            o.insertar(c.clone(), s.a_json());
        }
        Valor::Objeto(o)
    }

    /// JSON de `overlap` (el canal `entity_expansion`).
    pub fn solape_json(&self) -> Valor {
        self.solape.a_json()
    }
}

/// Bandas de similitud del backend activo: derivadas de sus anclajes (`umbrales`) o, sin ellos
/// (clon sin medir ni seed), el esquema fijo en escala e5 de siempre. Un solo dueño para quien
/// pinta la curva tasa-útil frente a sim.
pub fn bandas_del_backend(umbrales: Option<&Umbrales>) -> Vec<BandaDeSimilitud> {
    let derivadas = umbrales.map(bandas_de_similitud).filter(|b| !b.is_empty());
    derivadas.unwrap_or_else(|| {
        [
            (0.78, 0.82, "[0.78,0.82)"),
            (0.82, 0.86, "[0.82,0.86)"),
            (0.86, 0.90, "[0.86,0.90)"),
            (0.90, 0.94, "[0.90,0.94)"),
            (0.94, 1.0001, "[0.94,1.00]"),
        ]
        .iter()
        .map(|(lo, hi, e)| BandaDeSimilitud {
            etiqueta: (*e).to_owned(),
            lo: *lo,
            hi: *hi,
        })
        .collect()
    })
}

/// Resultado de [`bandas`].
#[derive(Debug, Clone, PartialEq)]
pub struct Bandas {
    /// Cubo por banda, en el orden de las bandas.
    pub cubos: Vec<(String, Cubo)>,
    /// Inyecciones sin similitud numérica.
    pub sin_sim: usize,
    /// Turnos de otra era del embebedor, excluidos.
    pub era_excluida: usize,
}

/// Agrega las inyecciones por BANDA DE SIMILITUD. En el momento del enter no se conoce la tasa de
/// acierto de un recall, solo su similitud: si la tasa-útil se dispara a partir de un umbral, es
/// candidato a puerta de empuje selectivo; si la curva es plana, la similitud no predice utilidad
/// y se respalda el recall a demanda. Solo cuenta la ERA del embebedor `backend` (la `sim` está en
/// la escala del backend que la generó; las líneas de otra era o sin estampar se excluyen).
pub fn bandas(eventos: &[&Valor], bandas: &[BandaDeSimilitud], backend: &str) -> Bandas {
    let mut cubos: Vec<(String, Cubo)> = bandas
        .iter()
        .map(|b| (b.etiqueta.clone(), Cubo::default()))
        .collect();
    let (mut sin_sim, mut era_excluida) = (0usize, 0usize);
    for ev in eventos {
        if texto(ev, "backend") != Some(backend) {
            era_excluida += 1;
            continue;
        }
        for inj in inyectadas(ev) {
            let Some(sim) = numero(inj, "sim") else {
                sin_sim += 1;
                continue;
            };
            let Some(i) = bandas.iter().position(|b| sim >= b.lo && sim < b.hi) else {
                continue;
            };
            match numero(inj, "id") {
                Some(id) => cubos[i].1.anota(id),
                None => cubos[i].1.inyecciones += 1,
            }
        }
    }
    Bandas {
        cubos,
        sin_sim,
        era_excluida,
    }
}

/// Un cubo cruzado con la utilidad del corpus.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CuboUtil {
    /// Inyecciones.
    pub inyecciones: usize,
    /// Ids distintos.
    pub ids_distintos: usize,
    /// Ids marcados útiles (`last_useful_at` no nulo).
    pub ids_utiles: usize,
    /// Fracción de útiles sobre los distintos (`None` sin ids).
    pub tasa_util: Option<f64>,
}

impl CuboUtil {
    /// JSON de Node.
    pub fn a_json(&self) -> Valor {
        objeto([
            ("injections", conteo(self.inyecciones)),
            ("distinct_ids", conteo(self.ids_distintos)),
            ("useful_ids", conteo(self.ids_utiles)),
            ("useful_rate", opcional_json(self.tasa_util)),
        ])
    }
}

/// Cruza los ids de un cubo con la señal LIMPIA de utilidad: `last_useful_at` no nulo. Solo cuentan
/// los ids con fila en `filas` (los borrados no puntúan como útiles pero sí como distintos).
pub fn cruzar_utilidad(cubo: &Cubo, filas: &HashMap<i64, TelemetriaMemoria>) -> CuboUtil {
    let utiles = cubo
        .ids
        .iter()
        .filter(|id| {
            filas
                .get(&(**id as i64))
                .is_some_and(|f| f.last_useful_at.is_some())
        })
        .count();
    CuboUtil {
        inyecciones: cubo.inyecciones,
        ids_distintos: cubo.ids.len(),
        ids_utiles: utiles,
        tasa_util: (!cubo.ids.is_empty())
            .then(|| redondear(utiles as f64 / cubo.ids.len() as f64, 3)),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::leer;

    fn evs(textos: &[&str]) -> Vec<Valor> {
        textos.iter().map(|t| leer(t).unwrap()).collect()
    }

    /// El hub (id 1) sale en TODOS los turnos: por azar co-ocurre con todo, así que su PMI es 0
    /// con cualquiera. Los pares 1-2, 1-3 y 2-3 empatan en crudo (n = 2); solo el PMI distingue
    /// el par específico 2-3 (1 bit) de los que arrastra el hub (0 bits). Si se rompiera el
    /// descuento (p. ej. PMI = crudo), el hub volvería a salir arriba y esta prueba falla.
    #[test]
    fn el_pmi_descuenta_al_hub() {
        let e = evs(&[
            r#"{"injected":[{"id":1},{"id":2},{"id":3}]}"#,
            r#"{"injected":[{"id":1},{"id":2},{"id":3}]}"#,
            r#"{"injected":[{"id":1},{"id":4}]}"#,
            r#"{"injected":[{"id":1},{"id":5}]}"#,
        ]);
        let r: Vec<&Valor> = e.iter().collect();
        let c = coocurrencia(&r, 1.0, 20);
        assert_eq!(c.turnos, 4);
        assert_eq!(c.hub.id, Some(1.0));
        let par = |a: f64, b: f64| c.por_crudo.iter().find(|p| p.a == a && p.b == b).unwrap();
        assert_eq!(
            (par(1.0, 2.0).n, par(1.0, 3.0).n, par(2.0, 3.0).n),
            (2, 2, 2)
        );
        assert_eq!(par(1.0, 2.0).pmi, 0.0);
        assert_eq!(par(1.0, 3.0).pmi, 0.0);
        assert_eq!(par(1.0, 4.0).pmi, 0.0);
        assert_eq!(par(2.0, 3.0).pmi, 1.0);
        let primero = &c.por_pmi[0];
        assert_eq!((primero.a, primero.b), (2.0, 3.0));
    }

    #[test]
    fn las_bandas_excluyen_otra_era() {
        let e = evs(&[
            r#"{"backend":"qwen","injected":[{"id":1,"sim":0.6}]}"#,
            r#"{"backend":"e5","injected":[{"id":2,"sim":0.6}]}"#,
        ]);
        let r: Vec<&Valor> = e.iter().collect();
        let b = [BandaDeSimilitud {
            etiqueta: "[0.5,0.7)".into(),
            lo: 0.5,
            hi: 0.7,
        }];
        let res = bandas(&r, &b, "qwen");
        assert_eq!((res.era_excluida, res.cubos[0].1.inyecciones), (1, 1));
    }
}
