//! Informe de `engram canario` (porte de `printHuman`, `printGraph`, `printAutoDepth`,
//! `printSessionHygiene`, `printManualRecallProbe` y `printAdaptiveLoop` de
//! `bin/analyze-hook-log.js`, más el JSON de la orden). Es el dueño de las DOS presentaciones de
//! los mismos datos: texto humano y JSON de máquina, alternativas que nunca se mezclan.
//!
//! No calcula nada (eso es de los módulos hermanos) ni lee nada: recibe los agregados ya cruzados
//! con el corpus y los pinta.
//!
//! Puerta pública: [`Informe`], [`Grafo`], [`FilaDominante`], [`sonda_suelta`], [`error_json`].

use std::collections::HashMap;

use super::bucle::{Celda, RecallsManuales, Totales};
use super::concentracion::{AnalisisLog, Calibracion, Motor, StatId};
use super::grafo::{Bandas, Canales, Coocurrencia, CuboUtil};
use super::higiene::Higiene;
use super::numeros::{conteo, r3_json, redondear};
use super::profundidad::Profundidad;
use super::veredicto::{rotulo_umbrales_solape, sin_firma_de_crowding, LecturaSolape, NivelGini};
use crate::almacen::telemetria::TelemetriaMemoria;
use crate::colores::Paleta;
use crate::compat_js::{
    a_fijo_js, cortar_utf16, fecha_media_hora_corta_local, ms_desde_iso, rellenar_der_js,
    rellenar_izq_js, ZonaHoraria,
};
use crate::json::{numero_a_texto, Objeto, Valor};
use crate::recall::umbrales_organicos::BandaDeSimilitud;

/// Una memoria dominante con su fila del corpus y su motor.
pub struct FilaDominante {
    /// Estadística del registro.
    pub stat: StatId,
    /// Fila del corpus (`None` si la memoria ya no existe).
    pub fila: Option<TelemetriaMemoria>,
    /// Motor del crowding.
    pub motor: Motor,
}

/// Bloque `--grafo`: co-ocurrencia, canales y bandas cruzados con la utilidad.
pub struct Grafo {
    /// Co-ocurrencia.
    pub cooc: Coocurrencia,
    /// Canales de llegada.
    pub canales: Canales,
    /// Canales cruzados con la utilidad.
    pub canales_util: Vec<(String, CuboUtil)>,
    /// Bandas de similitud.
    pub bandas: Bandas,
    /// Bandas cruzadas con la utilidad.
    pub bandas_util: Vec<(String, CuboUtil)>,
    /// Definición de las bandas (para el límite inferior de la lectura).
    pub bandas_def: Vec<BandaDeSimilitud>,
    /// Filas del corpus de los ids de los pares PMI (para mostrar sus triggers).
    pub triggers: HashMap<i64, TelemetriaMemoria>,
}

/// Todo lo que muestra `engram canario`.
pub struct Informe {
    /// Ruta del registro leído.
    pub ruta_registro: String,
    /// Líneas del registro descartadas por no ser JSON.
    pub omitidas: usize,
    /// Cuántas memorias dominantes mostrar (`NaN` si `--top` no era número, como en Node).
    pub top: f64,
    /// Análisis de volumen y concentración.
    pub analisis: AnalisisLog,
    /// Dominantes cruzadas con el corpus.
    pub dominantes: Vec<FilaDominante>,
    /// Profundidad automática.
    pub profundidad: Profundidad,
    /// Cruce de utilidad de los ids con disparo.
    pub profundidad_util: CuboUtil,
    /// Higiene de sesión.
    pub higiene: Higiene,
    /// Bloque del grafo (siempre en JSON; en texto solo con `--grafo`).
    pub grafo: Grafo,
    /// Sonda de recalls manuales.
    pub sonda: RecallsManuales,
    /// Bucle adaptativo: celdas, totales, marcas totales y marcas sin atribuir.
    pub bucle: (Vec<Celda>, Totales, usize, usize),
    /// Calibración usada (los umbrales se imprimen).
    pub cal: Calibracion,
}

/// Cierra una línea en el texto de salida (cada `console.log` termina en salto de línea).
fn linea(s: &mut String, t: String) {
    s.push_str(&t);
    s.push('\n');
}

fn tasa_texto(t: Option<f64>) -> String {
    t.map_or_else(|| " - ".to_owned(), |x| a_fijo_js(x, 3))
}

fn opcional_texto(x: Option<f64>) -> String {
    x.map_or_else(|| "null".to_owned(), numero_a_texto)
}

/// Tasa del canal primario que sirve de base para comparar bandas: solo si es finita y positiva.
///
/// D-690, divergencia deliberada con Node: con base 0 (corpus sin ningún `mark_useful`) Node
/// anunciaba «UMBRAL CANDIDATO» con `×NaN` o `×Infinity`, una recomendación de producto sobre
/// datos vacíos. Sin base utilizable la lectura cae en «muestra insuficiente».
fn base_de_referencia(tasa: f64) -> Option<f64> {
    (tasa.is_finite() && tasa > 0.0).then_some(tasa)
}

impl Informe {
    /// JSON completo de la orden (`--json`), con las claves y el orden de Node.
    pub fn a_json(&self) -> Valor {
        let mut o = Objeto::new();
        o.insertar("log", Valor::Texto(self.ruta_registro.clone()));
        o.insertar("skipped", conteo(self.omitidas));
        self.analisis.inserta_json(&mut o);
        o.insertar("top", Valor::Numero(self.top));
        o.insertar(
            "crossed",
            Valor::Lista(self.dominantes.iter().map(FilaDominante::a_json).collect()),
        );
        o.insertar("graph", self.grafo.a_json());
        let mut ad = Objeto::new();
        self.profundidad.inserta_json(&mut ad);
        ad.insertar("utility", self.profundidad_util.a_json());
        o.insertar("auto_depth", Valor::Objeto(ad));
        o.insertar("session_hygiene", self.higiene.a_json());
        o.insertar("manual_recall_probe", self.sonda.a_json());
        Valor::Objeto(o)
    }

    /// Pantalla humana completa; el bloque del grafo solo con `con_grafo`.
    pub fn a_texto(&self, p: &Paleta, zona: ZonaHoraria, con_grafo: bool) -> String {
        let mut s = String::new();
        self.cabecera_y_dominantes(&mut s, p, zona);
        self.profundidad_texto(&mut s, p);
        self.higiene_texto(&mut s, p);
        if con_grafo {
            self.grafo.texto(&mut s, p);
        }
        sonda_texto(&mut s, p, &self.sonda);
        self.bucle_texto(&mut s, p);
        s
    }
}

impl FilaDominante {
    fn a_json(&self) -> Valor {
        let mut o = Objeto::new();
        o.insertar("id", Valor::Numero(self.stat.id));
        o.insertar("topic", self.stat.topic.clone());
        o.insertar("freq", conteo(self.stat.freq));
        o.insertar("freq_pct", Valor::Numero(self.stat.freq_pct));
        o.insertar("mean_sim", r3_json(self.stat.media_sim));
        o.insertar("mean_score", r3_json(self.stat.media_score));
        o.insertar("mean_lift", r3_json(self.stat.media_lift));
        o.insertar("boosted_freq", conteo(self.stat.freq_boost));
        o.insertar(
            "db",
            self.fila
                .as_ref()
                .map_or(Valor::Nulo, TelemetriaMemoria::a_json),
        );
        o.insertar("motor", self.motor.a_json());
        Valor::Objeto(o)
    }
}

impl Grafo {
    /// El bloque `graph` del JSON.
    fn a_json(&self) -> Valor {
        let mut o = Objeto::new();
        self.cooc.inserta_json(&mut o);
        let mut canales = Objeto::new();
        for (c, u) in &self.canales_util {
            canales.insertar(c.clone(), u.a_json());
        }
        o.insertar("channels", Valor::Objeto(canales));
        let mut bandas = Objeto::new();
        for (c, u) in &self.bandas_util {
            bandas.insertar(c.clone(), u.a_json());
        }
        o.insertar("sim_bands", Valor::Objeto(bandas));
        o.insertar("no_sim", conteo(self.bandas.sin_sim));
        o.insertar("excluded_era", conteo(self.bandas.era_excluida));
        o.insertar(
            "has_entity_data",
            Valor::Booleano(self.canales.hay_entidades),
        );
        o.insertar("overlap", self.canales.solape_json());
        o.insertar("overlap_by_channel", self.canales.solape_por_canal_json());
        Valor::Objeto(o)
    }
}

impl Informe {
    fn cabecera_y_dominantes(&self, s: &mut String, p: &Paleta, zona: ZonaHoraria) {
        let a = &self.analisis;
        let cabeza = "═".repeat(78);
        let fecha = |iso: &Option<String>| match iso {
            None => "N/A".to_owned(),
            Some(t) => ms_desde_iso(t)
                .and_then(|ms| fecha_media_hora_corta_local(ms, zona))
                .unwrap_or_else(|| "Invalid Date".to_owned()),
        };
        linea(s, format!("\n{}{cabeza}{}", p.bold, p.reset));
        linea(
            s,
            format!(
                "{}  SUGO Engram — canario (validación H2 sobre prompts reales){}",
                p.bold, p.reset
            ),
        );
        linea(s, format!("{}{cabeza}{}", p.bold, p.reset));
        linea(
            s,
            format!("{}  Log:{} {}", p.dim, p.reset, self.ruta_registro),
        );
        let omitidas = if self.omitidas > 0 {
            format!(
                "  {}({} líneas malformadas omitidas){}",
                p.yellow, self.omitidas, p.reset
            )
        } else {
            String::new()
        };
        linea(
            s,
            format!(
                "{}  Turnos:{} {}{}{}{omitidas}",
                p.dim, p.reset, p.bold, a.turnos, p.reset
            ),
        );
        linea(
            s,
            format!(
                "{}  Rango:{} {} → {}",
                p.dim,
                p.reset,
                fecha(&a.primero),
                fecha(&a.ultimo)
            ),
        );
        if a.turnos < 200 {
            linea(
                s,
                format!(
                    "\n  {}⚠ Muestra pequeña ({} < 200 turnos). La resolución pide 200-500 prompts",
                    p.yellow, a.turnos
                ),
            );
            linea(
                s,
                format!(
                    "    reales para un veredicto de H2; trata estas cifras como provisionales.{}",
                    p.reset
                ),
            );
        }
        linea(
            s,
            format!("\n{}  Volumen y coste por turno:{}", p.bold, p.reset),
        );
        linea(
            s,
            format!(
                "    · candidatos medios       {}",
                numero_a_texto(a.volumen.candidatos)
            ),
        );
        linea(
            s,
            format!(
                "    · inyectados medios        {}",
                numero_a_texto(a.volumen.inyectados)
            ),
        );
        linea(
            s,
            format!(
                "    · bytes / tokens medios    {} B / ~{} tok",
                numero_a_texto(a.volumen.bytes),
                numero_a_texto(a.volumen.tokens)
            ),
        );
        linea(
            s,
            format!(
                "    · tokens totales (corpus)  {}",
                numero_a_texto(a.volumen.tokens_total)
            ),
        );
        linea(
            s,
            format!(
                "    · modos                    FULL {} · INDEX {} · NONE {}",
                a.modos.full, a.modos.index, a.modos.none
            ),
        );
        linea(
            s,
            format!(
                "    · filtro dinámico activo   {} turnos ({}%)",
                a.turnos_con_filtro,
                numero_a_texto(a.filtro_pct)
            ),
        );
        linea(
            s,
            format!("    · inyecciones con boost    {}", a.inyecciones_boost),
        );
        let gini = redondear(a.gini, 3);
        let color = match NivelGini::de(gini) {
            NivelGini::Crowding => p.red,
            NivelGini::Atencion => p.yellow,
            NivelGini::Bajo => p.green,
        };
        linea(
            s,
            format!(
                "\n{}  Concentración de inyección (núcleo H2):{}",
                p.bold, p.reset
            ),
        );
        linea(
            s,
            format!("    · ids distintos inyectados {}", a.ids_distintos),
        );
        linea(
            s,
            format!(
                "    · Gini de frecuencia       {color}{}{} {}(0=uniforme · →1=crowding){}",
                numero_a_texto(gini),
                p.reset,
                p.gray,
                p.reset
            ),
        );
        if !a.muestra_suficiente {
            linea(
                s,
                format!(
                    "    · {}ubicuos: muestra insuficiente (n={} < {} turnos){}",
                    p.gray,
                    a.turnos,
                    numero_a_texto(a.min_turnos),
                    p.reset
                ),
            );
        } else if !a.ubicuas.is_empty() {
            let lista: Vec<String> = a
                .ubicuas
                .iter()
                .map(|(id, pct)| format!("#{} ({}%)", numero_a_texto(*id), numero_a_texto(*pct)))
                .collect();
            linea(
                s,
                format!(
                    "    · {}ubicuos (>={}% turnos){}  {}",
                    p.red,
                    numero_a_texto(self.cal.ubicuo_pct),
                    p.reset,
                    lista.join(", ")
                ),
            );
        } else {
            linea(
                s,
                format!(
                    "    · {}sin ids ubicuos{} {}(ninguno supera el {}% de turnos){}",
                    p.green,
                    p.reset,
                    p.gray,
                    numero_a_texto(self.cal.ubicuo_pct),
                    p.reset
                ),
            );
        }
        linea(
            s,
            format!(
                "\n{}  Top {} ids por frecuencia — cruce con mark_useful:{}",
                p.bold,
                numero_a_texto(self.top),
                p.reset
            ),
        );
        linea(
            s,
            format!(
                "{}    (lift = score − γ·sim; γ={}. Motor aproximado: ver confound abajo.){}",
                p.gray,
                numero_a_texto(a.gamma),
                p.reset
            ),
        );
        linea(
            s,
            format!(
                "{}    id     turnos    sim    score   lift   imp    rc   motor{}",
                p.dim, p.reset
            ),
        );
        for r in &self.dominantes {
            let imp = r.fila.as_ref().map_or_else(
                || "  - ".to_owned(),
                |f| a_fijo_js(f.importance.unwrap_or(0.0), 2),
            );
            let rc = r
                .fila
                .as_ref()
                .map_or_else(|| "-".to_owned(), |f| opcional_texto(f.recall_count));
            let marca = if r.motor.marcada_util {
                format!("{}★{}", p.magenta, p.reset)
            } else {
                " ".to_owned()
            };
            let color_motor = match r.motor.etiqueta {
                "sim-driven" => p.green,
                "importance-driven" => p.magenta,
                "recency-driven" => p.yellow,
                _ => p.gray,
            };
            linea(
                s,
                format!(
                    "    #{} {}({}%) {} {} {} {} {} {} {}{}{}",
                    rellenar_der_js(&numero_a_texto(r.stat.id), 5),
                    rellenar_izq_js(&r.stat.freq.to_string(), 4),
                    rellenar_izq_js(&numero_a_texto(r.stat.freq_pct), 4),
                    a_fijo_js(r.stat.media_sim, 3),
                    a_fijo_js(r.stat.media_score, 3),
                    a_fijo_js(r.stat.media_lift, 3),
                    rellenar_izq_js(&imp, 4),
                    rellenar_izq_js(&rc, 4),
                    marca,
                    color_motor,
                    r.motor.etiqueta,
                    p.reset
                ),
            );
        }
        linea(
            s,
            format!(
                "\n{}  Confound (declarado): recall_count (rc) cuenta inyecciones por el refresh N1,",
                p.gray
            ),
        );
        linea(
            s,
            format!(
                "  no utilidad. Solo importance > {} (★) es señal limpia de mark_useful (N1 no",
                numero_a_texto(self.cal.imp_base)
            ),
        );
        linea(
            s,
            "  toca importance). El motor se infiere de importance ACTUAL: aproximado si hubo drift."
                .to_owned(),
        );
        linea(
            s,
            format!(
                "  Supone dual OFF (default de producción); con MCP_MEMORY_HOOK_DUAL=1 el lift mezcla la fusión.{}",
                p.reset
            ),
        );
        let ubicuos = a.ubicuas.len();
        let crowders = self
            .dominantes
            .iter()
            .filter(|r| r.motor.etiqueta != "sim-driven")
            .count();
        linea(s, format!("\n{}  Lectura H2:{}", p.bold, p.reset));
        if !a.muestra_suficiente {
            linea(
                s,
                format!(
                    "    {}Muestra insuficiente para veredicto (n={} < {}). Volumen, coste",
                    p.gray,
                    a.turnos,
                    numero_a_texto(a.min_turnos)
                ),
            );
            linea(
                s,
                format!(
                    "    y Gini son orientativos; sigue acumulando (objetivo 200-500 turnos reales).{}",
                    p.reset
                ),
            );
        } else if sin_firma_de_crowding(gini, ubicuos) {
            linea(
                s,
                format!(
                    "    {}Sin firma de crowding en producción: ningún id ubicuo y Gini bajo.",
                    p.green
                ),
            );
            linea(
                s,
                format!(
                    "    El caveat de F0 (prompts reales más largos → γ·sim domina) parece sostenerse.{}",
                    p.reset
                ),
            );
            linea(
                s,
                format!(
                    "{}    Recordatorio: descriptivo, no A/B. Decisión de producto (banded/dual) tras el dato.{}",
                    p.gray, p.reset
                ),
            );
        } else {
            linea(
                s,
                format!(
                    "    {}Firma de crowding presente: {} ids ubicuos, {}/{} dominantes",
                    p.yellow,
                    ubicuos,
                    crowders,
                    numero_a_texto(self.top)
                ),
            );
            linea(
                s,
                format!(
                    "    con lift alto. H2 se reproduce en prompts reales → respalda revisar α/β (banded).{}",
                    p.reset
                ),
            );
            linea(
                s,
                format!(
                    "{}    Recordatorio: descriptivo, no A/B. Decisión de producto (banded/dual) tras el dato.{}",
                    p.gray, p.reset
                ),
            );
        }
        linea(s, format!("\n{}{}{}\n", p.dim, "─".repeat(78), p.reset));
    }

    fn profundidad_texto(&self, s: &mut String, p: &Paleta) {
        let ad = &self.profundidad;
        linea(
            s,
            format!(
                "\n{}— Auto-depth (profundidad adaptativa en queries difusas, #855) —{}",
                p.bold, p.reset
            ),
        );
        if ad.turnos_instrumentados == 0 {
            linea(
                s,
                format!(
                    "{}  Sin turnos instrumentados aún (el hook escribe 'auto_depth' desde esta versión;",
                    p.gray
                ),
            );
            linea(
                s,
                format!(
                    "  deja que el canary acumule prompts reales con ENGRAM_AUTO_DEPTH=1 y repite).{}",
                    p.reset
                ),
            );
            return;
        }
        let modos = if ad.modos.is_empty() {
            "—".to_owned()
        } else {
            ad.modos
                .iter()
                .map(|(m, n)| format!("{m} {n}"))
                .collect::<Vec<_>>()
                .join(" · ")
        };
        linea(
            s,
            format!(
                "  turnos elegibles: {} · disparó: {}{}{} ({}%) · modos: {modos}",
                ad.turnos_instrumentados,
                p.bold,
                ad.disparos,
                p.reset,
                ad.disparos_pct
                    .map_or_else(|| "0".to_owned(), numero_a_texto)
            ),
        );
        if ad.disparos > 0 {
            // El modelo promete cero tokens: la salida debe quedarse en top_k (10). Si los
            // devueltos medios suben de ~11 la premisa se rompe y se avisa en amarillo.
            let coste = if ad.devueltos_medios.unwrap_or(0.0) > 11.0 {
                p.yellow
            } else {
                p.green
            };
            linea(
                s,
                format!(
                    "  al disparar: techo-sim medio {} · devueltos {coste}{}{} {}(cero-tokens: debe quedarse ≤ top_k){}",
                    opcional_texto(ad.techo_sim_medio),
                    opcional_texto(ad.devueltos_medios),
                    p.reset,
                    p.gray,
                    p.reset
                ),
            );
            linea(
                s,
                format!(
                    "  utilidad de lo devuelto: {}/{} ids marcados útiles (tasa {})",
                    self.profundidad_util.ids_utiles,
                    self.profundidad_util.ids_distintos,
                    tasa_texto(self.profundidad_util.tasa_util)
                ),
            );
            linea(
                s,
                format!(
                    "{}  Confound (igual que el resto): last_useful_at es estado global del id, no por-turno → descriptivo, no A/B.{}",
                    p.gray, p.reset
                ),
            );
        }
    }

    fn higiene_texto(&self, s: &mut String, p: &Paleta) {
        let h = &self.higiene;
        linea(
            s,
            format!(
                "\n{}— Higiene de sesión (monitor de contexto + compactaciones, 3.12.0) —{}",
                p.bold, p.reset
            ),
        );
        if h.sesiones == 0 {
            linea(
                s,
                format!(
                    "{}  Aún no hay datos (los eventos session_hygiene/precompact/session_end se escriben",
                    p.gray
                ),
            );
            linea(
                s,
                format!(
                    "  desde esta versión con ENGRAM_SESSION_HYGIENE=1; acumula sesiones y repite).{}",
                    p.reset
                ),
            );
            return;
        }
        let warn = if h.warn_pct.unwrap_or(0.0) >= 50.0 {
            p.yellow
        } else {
            p.green
        };
        let alert = if h.alert_pct.unwrap_or(0.0) >= 25.0 {
            p.red
        } else {
            p.green
        };
        linea(
            s,
            format!(
                "  sesiones observadas: {}{}{} · cruzaron warn: {warn}{} ({}%){} · cruzaron alert: {alert}{} ({}%){}",
                p.bold,
                h.sesiones,
                p.reset,
                h.sesiones_warn,
                h.warn_pct.map_or_else(|| "0".to_owned(), numero_a_texto),
                p.reset,
                h.sesiones_alert,
                h.alert_pct.map_or_else(|| "0".to_owned(), numero_a_texto),
                p.reset
            ),
        );
        linea(
            s,
            format!(
                "  compactaciones: {} (manual {} · auto {}) · mediana de tokens máx./sesión: {}",
                h.compactaciones.total,
                h.compactaciones.manual,
                h.compactaciones.auto,
                h.mediana_tokens_max
                    .map_or_else(|| "—".to_owned(), |m| format!("~{}", numero_a_texto(m)))
            ),
        );
        linea(
            s,
            format!(
                "{}  Lectura: si casi ninguna sesión cruza warn, los umbrales van holgados; si el alert",
                p.gray
            ),
        );
        linea(
            s,
            "  abunda o las compactaciones son mayormente 'auto' (tardías), conviene bajar los umbrales"
                .to_owned(),
        );
        linea(
            s,
            format!(
                "  (ENGRAM_HYGIENE_WARN_TOKENS / ENGRAM_HYGIENE_ALERT_TOKENS) para avisar antes.{}",
                p.reset
            ),
        );
    }

    fn bucle_texto(&self, s: &mut String, p: &Paleta) {
        let (celdas, totales, marcas_total, sin_atribuir) = &self.bucle;
        if totales.recalls == 0 {
            return;
        }
        linea(
            s,
            format!(
                "\n{}— Bucle adaptativo (0.9.0+: contexto × acción × recompensa) —{}",
                p.bold, p.reset
            ),
        );
        let antiguos = if totales.antiguos_sin_contexto > 0 {
            format!(
                " {}(+{} pre-0.9.0 sin contexto, fuera de celdas){}",
                p.gray, totales.antiguos_sin_contexto, p.reset
            )
        } else {
            String::new()
        };
        linea(
            s,
            format!(
                "  recalls instrumentados: {}{antiguos}",
                totales.recalls - totales.antiguos_sin_contexto
            ),
        );
        let rescatadores = if totales.recalls_rescatadores > 0 {
            format!(" (recalls-rescate: {})", totales.recalls_rescatadores)
        } else {
            String::new()
        };
        linea(
            s,
            format!(
                "  marcas en el log: {} (atribuidas {}, sin atribuir {}) · rescates: {}{rescatadores}",
                marcas_total,
                marcas_total - sin_atribuir,
                sin_atribuir,
                totales.rescates
            ),
        );
        if celdas.is_empty() {
            linea(
                s,
                format!(
                    "{}  Aún sin celdas (la sonda de marcas escribe desde 0.10.0; acumula uso y repite).{}",
                    p.gray, p.reset
                ),
            );
            return;
        }
        linea(
            s,
            format!(
                "\n  {}{}{}{}{}{}{}",
                rellenar_der_js("régimen", 11),
                rellenar_der_js("acción", 14),
                rellenar_izq_js("n", 5),
                rellenar_izq_js("marcados", 10),
                rellenar_izq_js("marcas", 8),
                rellenar_izq_js("rescates", 10),
                rellenar_izq_js("KB medios", 11)
            ),
        );
        for c in celdas {
            let kb = if c.n > 0 {
                a_fijo_js(c.bytes / c.n as f64 / 1024.0, 1)
            } else {
                "—".to_owned()
            };
            let marcados = if c.n > 0 {
                format!("{}/{}", c.recalls_marcados, c.n)
            } else {
                "—".to_owned()
            };
            linea(
                s,
                format!(
                    "  {}{}{}{}{}{}{}",
                    rellenar_der_js(c.regimen, 11),
                    rellenar_der_js(&c.accion, 14),
                    rellenar_izq_js(&c.n.to_string(), 5),
                    rellenar_izq_js(&marcados, 10),
                    rellenar_izq_js(&c.marcas.to_string(), 8),
                    rellenar_izq_js(&c.rescates.to_string(), 10),
                    rellenar_izq_js(&kb, 11)
                ),
            );
        }
        // «n<30» es TEXTO FIJO también en Node (`printAdaptiveLoop`, `bin/analyze-hook-log.js`): es la
        // nota de las celdas del bucle adaptativo, que no leen `Calibracion` (su `min_turnos` es del
        // veredicto de concentración, otra cosa que se parece en el 30). Si se enlazara a esa
        // calibración, el informe dejaría de ser byte a byte el de Node.
        linea(
            s,
            format!(
                "{}  El veredicto por celda exige n suficiente: con n<30 trata la fila como tendencia, no decisión.{}",
                p.gray, p.reset
            ),
        );
    }
}

fn sonda_texto(s: &mut String, p: &Paleta, sonda: &RecallsManuales) {
    linea(
        s,
        format!(
            "\n{}— Sonda recall manual (adn-022 v1.3) —{}",
            p.bold, p.reset
        ),
    );
    if sonda.total == 0 {
        linea(
            s,
            format!(
                "{}  Sin recalls manuales registrados aún (la sonda escribe desde Engram 0.7.0).{}",
                p.gray, p.reset
            ),
        );
        return;
    }
    linea(
        s,
        format!(
            "  recalls manuales: {} · sesiones (pid): {} · miss 0-matches: {} ({}) · matches medios: {}",
            sonda.total,
            sonda.sesiones,
            sonda.fallos,
            opcional_texto(sonda.tasa_fallos),
            opcional_texto(sonda.matches_medios)
        ),
    );
}

/// La sonda sola (el caso de un registro con recalls manuales pero sin turnos del hook).
pub fn sonda_suelta(p: &Paleta, sonda: &RecallsManuales) -> String {
    let mut s = String::new();
    sonda_texto(&mut s, p, sonda);
    s
}

impl Grafo {
    fn texto(&self, s: &mut String, p: &Paleta) {
        let cabeza = "═".repeat(78);
        let corto = |id: f64| match self.triggers.get(&(id as i64)) {
            Some(f) => format!(
                "#{} {}…",
                numero_a_texto(id),
                cortar_utf16(&f.trigger, 0, 44)
            ),
            None => format!("#{}", numero_a_texto(id)),
        };
        let g = &self.cooc;
        linea(s, format!("\n{}{cabeza}{}", p.bold, p.reset));
        linea(
            s,
            format!(
                "{}  Grafo de co-ocurrencia + canales (Pack entidades+grafo, Fase C){}",
                p.bold, p.reset
            ),
        );
        linea(s, format!("{}{cabeza}{}", p.bold, p.reset));
        linea(
            s,
            format!(
                "{}  Turnos: {} · ids distintos: {} · pares observados: {}{}",
                p.dim, g.turnos, g.ids_distintos, g.pares_observados, p.reset
            ),
        );
        linea(
            s,
            format!(
                "{}  Hub máximo: #{} en {}/{} turnos ({}%) — co-ocurre con todo por ubicuidad.{}",
                p.dim,
                opcional_texto(g.hub.id),
                g.hub.freq,
                g.turnos,
                numero_a_texto(g.hub.pct),
                p.reset
            ),
        );
        linea(
            s,
            format!(
                "\n{}  Top pares por PMI{} {}(co-ocurrencia ≥ umbral; descuenta hubs → vínculo real):{}",
                p.bold, p.reset, p.gray, p.reset
            ),
        );
        if g.por_pmi.is_empty() {
            linea(
                s,
                format!(
                    "    {}(sin pares por encima del umbral mínimo){}",
                    p.gray, p.reset
                ),
            );
        }
        for par in g.por_pmi.iter().take(12) {
            linea(
                s,
                format!(
                    "    {}PMI {}{} {}({}×){}",
                    p.cyan,
                    a_fijo_js(par.pmi, 2),
                    p.reset,
                    p.gray,
                    par.n,
                    p.reset
                ),
            );
            linea(s, format!("        {}", corto(par.a)));
            linea(s, format!("        {}", corto(par.b)));
        }
        linea(
            s,
            format!(
                "\n{}  Tasa-de-útil por CANAL{} {}(useful = last_useful_at ≠ null, señal limpia de mark_useful):{}",
                p.bold, p.reset, p.gray, p.reset
            ),
        );
        linea(
            s,
            format!(
                "{}    canal               inyec.  ids   útiles  tasa{}",
                p.dim, p.reset
            ),
        );
        for (ch, c) in &self.canales_util {
            let color = if ch == "entity_expansion" {
                p.magenta
            } else {
                p.gray
            };
            linea(
                s,
                format!(
                    "    {color}{}{} {} {} {}  {}",
                    rellenar_der_js(ch, 18),
                    p.reset,
                    rellenar_izq_js(&c.inyecciones.to_string(), 6),
                    rellenar_izq_js(&c.ids_distintos.to_string(), 5),
                    rellenar_izq_js(&c.ids_utiles.to_string(), 6),
                    tasa_texto(c.tasa_util)
                ),
            );
        }
        linea(
            s,
            format!(
                "\n{}  Solape canal-de-expansión ∩ ranking-top-K (Rank 3 — respuesta a Q7):{}",
                p.bold, p.reset
            ),
        );
        let medidos: Vec<_> = self
            .canales
            .solape_por_canal
            .iter()
            .filter(|(_, o)| o.medidos > 0)
            .collect();
        if medidos.is_empty() {
            linea(
                s,
                format!(
                    "    {}sin datos aún: requiere turnos con expand_entities/expand_semantic ON + RRF (el flag in_primary_topk lo emite el hook).{}",
                    p.gray, p.reset
                ),
            );
        } else {
            for (ch, ov) in medidos {
                let tasa = ov.tasa.unwrap_or(f64::NAN);
                let veredicto = LecturaSolape::de(tasa);
                let col = match veredicto {
                    LecturaSolape::Redundante => p.yellow,
                    LecturaSolape::AportaSenal => p.green,
                    LecturaSolape::Intermedia => p.gray,
                };
                let lectura = veredicto.texto();
                let umbrales = rotulo_umbrales_solape();
                linea(
                    s,
                    format!(
                        "    {}{ch}{}: {} vecinos · ya en top-K RRF {col}{} ({}%){}",
                        p.bold,
                        p.reset,
                        ov.medidos,
                        ov.en_topk,
                        a_fijo_js(tasa * 100.0, 0),
                        p.reset
                    ),
                );
                linea(
                    s,
                    format!(
                        "      {}umbral mesa: {umbrales} → {lectura}{}",
                        p.gray, p.reset
                    ),
                );
            }
        }
        linea(
            s,
            format!(
                "\n{}  Veredicto observacional (entidades+grafo):{}",
                p.bold, p.reset
            ),
        );
        // Se miran AMBOS canales de expansión para no ocultar `semantic_expansion` cuando su modo
        // sombra ya cosecha pero `expand_entities` aún no tiene datos.
        let util = |ch: &str| {
            self.canales_util
                .iter()
                .find(|(c, _)| c == ch)
                .map(|(_, u)| *u)
        };
        let expansion: Vec<(&str, CuboUtil)> = ["entity_expansion", "semantic_expansion"]
            .iter()
            .filter_map(|ch| util(ch).map(|u| (*ch, u)))
            .collect();
        if expansion.is_empty() {
            linea(
                s,
                format!(
                    "    {}Aún no hay datos de canales de expansión (entity/semantic) en el log.{}",
                    p.yellow, p.reset
                ),
            );
            linea(
                s,
                format!(
                    "    {}Activa MCP_MEMORY_HOOK_EXPAND_ENTITIES=1 (y/o el modo sombra de expand_semantic) y deja",
                    p.gray
                ),
            );
            linea(
                s,
                "    que el canary acumule turnos; luego compara su tasa-de-útil con la de 'rrf'/'recall'."
                    .to_owned(),
            );
            linea(
                s,
                format!(
                    "    Si > 0 y comparable, el canal aporta; si ~0, es ruido y se apaga (falsable en producción).{}",
                    p.reset
                ),
            );
        } else {
            let base = ["rrf", "recall", "unlabeled"]
                .iter()
                .find_map(|ch| util(ch));
            for (ch, c) in &expansion {
                linea(
                    s,
                    format!(
                        "    {ch}: {}/{} útiles (tasa {})",
                        c.ids_utiles,
                        c.ids_distintos,
                        opcional_texto(c.tasa_util)
                    ),
                );
            }
            if let Some(b) = base {
                linea(
                    s,
                    format!(
                        "    canal primario:   {}/{} útiles (tasa {})",
                        b.ids_utiles,
                        b.ids_distintos,
                        opcional_texto(b.tasa_util)
                    ),
                );
            }
            linea(
                s,
                format!(
                    "    {}Descriptivo, no A/B. Decisión de promover/apagar cada canal tras suficiente muestra.{}",
                    p.gray, p.reset
                ),
            );
        }
        self.bandas_texto(s, p);
        linea(s, format!("\n{}{}{}\n", p.dim, "─".repeat(78), p.reset));
    }

    fn bandas_texto(&self, s: &mut String, p: &Paleta) {
        const MIN_N: usize = 5;
        const FACTOR: f64 = 1.5;
        linea(
            s,
            format!(
                "\n{}  Tasa-de-útil por BANDA DE SIMILITUD{} {}(¿la sim predice utilidad? → ¿umbral para auto-PUSH selectivo?):{}",
                p.bold, p.reset, p.gray, p.reset
            ),
        );
        linea(
            s,
            format!(
                "{}    banda          inyec.  ids   útiles  tasa   fiable{}",
                p.dim, p.reset
            ),
        );
        let mut fiables: Vec<(&str, f64, Option<f64>)> = Vec::new();
        for (etiqueta, b) in &self.bandas_util {
            let tasa = b
                .tasa_util
                .map_or_else(|| "  -  ".to_owned(), |t| a_fijo_js(t, 3));
            let ok = b.ids_distintos >= MIN_N && b.tasa_util.is_some();
            if ok {
                let lo = self
                    .bandas_def
                    .iter()
                    .find(|x| x.etiqueta == *etiqueta)
                    .map(|x| x.lo);
                fiables.push((etiqueta, b.tasa_util.unwrap_or(0.0), lo));
            }
            let marca = if ok {
                format!("{}✓{}", p.green, p.reset)
            } else {
                format!("{}·{}", p.gray, p.reset)
            };
            linea(
                s,
                format!(
                    "    {} {} {} {}  {tasa}   {marca}",
                    rellenar_der_js(etiqueta, 13),
                    rellenar_izq_js(&b.inyecciones.to_string(), 6),
                    rellenar_izq_js(&b.ids_distintos.to_string(), 5),
                    rellenar_izq_js(&b.ids_utiles.to_string(), 6)
                ),
            );
        }
        let base = ["rrf", "recall", "unlabeled"]
            .iter()
            .find_map(|ch| {
                self.canales_util
                    .iter()
                    .find(|(c, _)| c == ch)
                    .map(|(_, u)| *u)
            })
            .and_then(|u| u.tasa_util)
            .and_then(base_de_referencia);
        linea(
            s,
            format!(
                "\n{}  Lectura (umbral de PUSH selectivo):{}",
                p.bold, p.reset
            ),
        );
        match (fiables.len() >= 2, base) {
            (true, Some(base)) => {
                let hi = fiables[fiables.len() - 1];
                let lo = fiables[0];
                if hi.1 >= base * FACTOR && hi.1 >= lo.1 {
                    linea(
                        s,
                        format!(
                            "    {}Señal: la tasa-útil CRECE con la similitud.{} Banda alta {}: {} vs primario {} (×{}).",
                            p.green,
                            p.reset,
                            hi.0,
                            a_fijo_js(hi.1, 3),
                            a_fijo_js(base, 3),
                            a_fijo_js(hi.1 / base, 1)
                        ),
                    );
                    linea(
                        s,
                        format!(
                            "    {}→ UMBRAL CANDIDATO para auto-PUSH: sim ≥ {}{} {}(inyectar auto solo esa banda; el resto sigue PULL). Calibrar con más muestra antes de cablear.{}",
                            p.green,
                            hi.2.map_or_else(|| "undefined".to_owned(), |x| a_fijo_js(x, 2)),
                            p.reset,
                            p.gray,
                            p.reset
                        ),
                    );
                } else {
                    linea(
                        s,
                        format!(
                            "    {}Curva plana: la banda alta {} ({}) no supera ×{} al primario ({}).{}",
                            p.yellow,
                            hi.0,
                            a_fijo_js(hi.1, 3),
                            numero_a_texto(FACTOR),
                            a_fijo_js(base, 3),
                            p.reset
                        ),
                    );
                    linea(
                        s,
                        format!(
                            "    {}→ la similitud NO predice utilidad por sí sola → respalda Corpus=PULL. No auto-inyectar por umbral de sim.{}",
                            p.gray, p.reset
                        ),
                    );
                }
            }
            _ => {
                linea(
                    s,
                    format!(
                        "    {}Muestra insuficiente: <2 bandas con ≥{MIN_N} ids cruzables (o sin primario de referencia).{}",
                        p.yellow, p.reset
                    ),
                );
                linea(
                    s,
                    format!(
                        "    {}La curva sim↗tasa aún no es legible. Acumula más feedback (mark_useful) y repite.{}",
                        p.gray, p.reset
                    ),
                );
            }
        }
        if self.bandas.sin_sim > 0 {
            linea(
                s,
                format!(
                    "    {}({} inyecciones sin sim numérica, omitidas){}",
                    p.gray, self.bandas.sin_sim, p.reset
                ),
            );
        }
        if self.bandas.era_excluida > 0 {
            linea(
                s,
                format!(
                    "    {}({} turnos de otra era del embebedor excluidos: sim en escala distinta, #776){}",
                    p.gray, self.bandas.era_excluida, p.reset
                ),
            );
        }
    }
}

/// Objeto `{error, ...extra}` de la orden (JSON de máquina de los fallos de lectura).
pub fn error_json(mensaje: &str, extra: &[(&str, Valor)]) -> Valor {
    let mut o = Objeto::new();
    o.insertar("error", Valor::Texto(mensaje.to_owned()));
    for (k, v) in extra {
        o.insertar(*k, v.clone());
    }
    Valor::Objeto(o)
}

#[cfg(test)]
mod pruebas {
    use super::base_de_referencia;

    #[test]
    fn sin_utilidad_no_hay_base_para_anunciar_umbral() {
        assert_eq!(base_de_referencia(0.0), None);
        assert_eq!(base_de_referencia(-0.1), None);
        assert_eq!(base_de_referencia(f64::NAN), None);
        assert_eq!(base_de_referencia(f64::INFINITY), None);
        assert_eq!(base_de_referencia(0.4), Some(0.4));
    }
}
