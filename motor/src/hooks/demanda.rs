//! Sonda de demanda de captura por LOTE (porte de `analyzeTranscriptDemand`, `aggregateDemand`,
//! `gateVerdict` y `formatDemandReport` de `src/demand-probe.js`).
//!
//! Responde «¿cuánta lección se pierde por no anotarla?»: sobre transcripts completos cuenta los
//! turnos con un momento de lección sin un `remember` cercano. Es el cerrojo 1 del gate de P2.3
//! (menos del 5 % no entra, el 15 % o más desbloquea). La detección léxica y el recorrido de
//! turnos no se repiten aquí: son de [`super::sonda`] y [`super::turno`], los mismos que usa el
//! recordatorio de cierre, para que el gate y el recordatorio midan con una sola vara.
//!
//! Puerta pública: [`analizar_demanda`], [`agregar`], [`veredicto`], [`informe`] y los tipos.

use super::sonda::UMBRAL_MOMENTO;
use super::turno::recorrer_turnos;
use crate::compat_js::{a_fijo_js, cortar_utf16, longitud_utf16, rellenar_der_js, rellenar_izq_js};
use crate::json::{objeto, Valor};

/// Ventana de gracia en turnos: un `remember` en `[turno, turno + 2]` captura el momento (el hook
/// de cierre dispara la captura al final del turno y a veces se materializa uno o dos prompts
/// después).
const VENTANA_CAPTURA: usize = 2;

/// Unidades UTF-16 a cada lado de la señal en las muestras del informe (`excerptAround`).
const RADIO_MUESTRA: usize = 110;

/// Umbral de pérdida bajo el cual P2.3 no entra (6.ª mesa).
const GATE_NO_ENTRA: f64 = 0.05;
/// Umbral de pérdida desde el cual el cerrojo 1 se desbloquea (6.ª mesa).
const GATE_DESBLOQUEA: f64 = 0.15;

/// Un turno con momento de lección.
#[derive(Debug, Clone, PartialEq)]
pub struct Momento {
    /// Índice del turno en la sesión.
    pub turno: usize,
    /// Puntuación de las señales.
    pub puntuacion: u32,
    /// Etiquetas de las señales presentes.
    pub etiquetas: Vec<&'static str>,
    /// Fragmento alrededor de la primera señal.
    pub extracto: String,
    /// Hubo un `remember` en la ventana de captura.
    pub capturado: bool,
}

/// Análisis de un transcript.
#[derive(Debug, Clone, PartialEq)]
pub struct AnalisisDemanda {
    /// Turnos de la sesión.
    pub turnos: usize,
    /// Llamadas a `remember` en toda la sesión.
    pub remembers: u32,
    /// Turnos que son momento de lección.
    pub momentos: Vec<Momento>,
}

/// Lo que de un turno hace falta para decidir sin conservar su prosa entera (un transcript de
/// decenas de MB no debe quedar en memoria).
struct ResumenTurno {
    puntuacion: u32,
    etiquetas: Vec<&'static str>,
    extracto: String,
    tiene_remember: bool,
}

/// Analiza un transcript JSONL entero y clasifica sus turnos. Las líneas corruptas se ignoran:
/// un transcript a medio escribir no debe tumbar la sonda.
pub fn analizar_demanda(transcript: &str) -> AnalisisDemanda {
    let mut resumen: Vec<ResumenTurno> = Vec::new();
    let mut remembers = 0u32;
    recorrer_turnos(transcript, |turno| {
        remembers += turno.remembers;
        let (senales, extracto) = turno.senales_y_extracto(RADIO_MUESTRA);
        resumen.push(ResumenTurno {
            puntuacion: senales.puntuacion,
            etiquetas: senales.etiquetas,
            extracto,
            tiene_remember: turno.remembers > 0,
        });
    });
    let momentos = resumen
        .iter()
        .enumerate()
        .filter(|(_, t)| t.puntuacion >= UMBRAL_MOMENTO)
        .map(|(i, t)| Momento {
            turno: i,
            puntuacion: t.puntuacion,
            etiquetas: t.etiquetas.clone(),
            extracto: t.extracto.clone(),
            capturado: resumen
                .iter()
                .skip(i)
                .take(VENTANA_CAPTURA + 1)
                .any(|v| v.tiene_remember),
        })
        .collect();
    AnalisisDemanda {
        turnos: resumen.len(),
        remembers,
        momentos,
    }
}

/// Totales que evalúa el gate.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Agregado {
    /// Sesiones analizadas.
    pub sesiones: usize,
    /// Turnos totales.
    pub turnos: usize,
    /// Turnos con momento de lección.
    pub turnos_con_momento: usize,
    /// Momentos capturados.
    pub capturados: usize,
    /// Momentos perdidos.
    pub perdidos: usize,
    /// Fracción de turnos con lección perdida.
    pub tasa_perdida: f64,
}

impl Agregado {
    /// Claves de Node (`sessions`, `turns`, `momentTurns`, `captured`, `lost`, `lostRate`):
    /// consumidas por otros scripts, no se renombran. `extra` va delante (`workspace`).
    pub fn a_json(&self, extra: Option<(&str, &str)>) -> Valor {
        let mut o = crate::json::Objeto::new();
        if let Some((k, v)) = extra {
            o.insertar(k, Valor::Texto(v.to_owned()));
        }
        o.insertar("sessions", Valor::Numero(self.sesiones as f64));
        o.insertar("turns", Valor::Numero(self.turnos as f64));
        o.insertar("momentTurns", Valor::Numero(self.turnos_con_momento as f64));
        o.insertar("captured", Valor::Numero(self.capturados as f64));
        o.insertar("lost", Valor::Numero(self.perdidos as f64));
        o.insertar("lostRate", Valor::Numero(self.tasa_perdida));
        Valor::Objeto(o)
    }
}

/// Agrega los análisis por sesión en el total del gate.
pub fn agregar<'a>(sesiones: impl IntoIterator<Item = &'a AnalisisDemanda>) -> Agregado {
    let mut a = Agregado::default();
    for s in sesiones {
        a.sesiones += 1;
        a.turnos += s.turnos;
        a.turnos_con_momento += s.momentos.len();
        for m in &s.momentos {
            if m.capturado {
                a.capturados += 1;
            } else {
                a.perdidos += 1;
            }
        }
    }
    a.tasa_perdida = if a.turnos > 0 {
        a.perdidos as f64 / a.turnos as f64
    } else {
        0.0
    };
    a
}

/// Estado del cerrojo 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EstadoGate {
    /// Menos del 5 %: sin demanda real.
    NoEntra,
    /// Entre el 5 % y el 15 %: acumular más sesiones.
    ZonaGris,
    /// El 15 % o más: demanda real.
    Desbloquea,
}

impl EstadoGate {
    /// Nombre de Node (`no-entra`, `zona-gris`, `desbloquea`).
    pub fn nombre(self) -> &'static str {
        match self {
            EstadoGate::NoEntra => "no-entra",
            EstadoGate::ZonaGris => "zona-gris",
            EstadoGate::Desbloquea => "desbloquea",
        }
    }
}

/// Porcentaje con una cifra decimal y coma (`(x*100).toFixed(1).replace('.', ',')`).
fn pct_coma(fraccion: f64) -> String {
    a_fijo_js(fraccion * 100.0, 1).replace('.', ",")
}

/// Veredicto del cerrojo 1 según los umbrales de la 6.ª mesa: estado y frase.
pub fn veredicto(tasa_perdida: f64) -> (EstadoGate, String) {
    let pct = pct_coma(tasa_perdida);
    if tasa_perdida < GATE_NO_ENTRA {
        (
            EstadoGate::NoEntra,
            format!(
                "{pct} % < 5 % — sin demanda real: P2.3 NO entra (la captura en caliente basta)"
            ),
        )
    } else if tasa_perdida >= GATE_DESBLOQUEA {
        (
            EstadoGate::Desbloquea,
            format!("{pct} % ≥ 15 % — demanda real: cerrojo 1 de P2.3 DESBLOQUEADO (quedan P0.3 ✓ y P0.6 ✓ + test anti-aceptar-todo)"),
        )
    } else {
        (
            EstadoGate::ZonaGris,
            format!("{pct} % en [5 %, 15 %) — zona gris: acumular más sesiones antes de decidir"),
        )
    }
}

/// JSON del veredicto: `{state, detail}`.
pub fn veredicto_json(tasa_perdida: f64) -> Valor {
    let (estado, detalle) = veredicto(tasa_perdida);
    objeto([
        ("state", Valor::Texto(estado.nombre().to_owned())),
        ("detail", Valor::Texto(detalle)),
    ])
}

/// Un momento perdido de la muestra del informe, con su procedencia.
pub struct MuestraPerdida<'a> {
    /// Carpeta de workspace.
    pub workspace: &'a str,
    /// Nombre del transcript sin extensión.
    pub sesion: &'a str,
    /// El momento.
    pub momento: &'a Momento,
}

/// `pct(n, d)` del informe: `—` sin denominador.
fn pct_de(n: usize, d: usize) -> String {
    if d > 0 {
        format!("{} %", pct_coma(n as f64 / d as f64))
    } else {
        "—".to_owned()
    }
}

fn fila(nombre: &str, a: &Agregado) -> String {
    format!(
        "  {nombre}  {}  {}  {}  {}  {}  {}",
        rellenar_izq_js(&a.sesiones.to_string(), 4),
        rellenar_izq_js(&a.turnos.to_string(), 6),
        rellenar_izq_js(&a.turnos_con_momento.to_string(), 8),
        rellenar_izq_js(&a.capturados.to_string(), 5),
        rellenar_izq_js(&a.perdidos.to_string(), 8),
        rellenar_izq_js(&pct_de(a.perdidos, a.turnos), 7),
    )
}

/// Informe legible: tabla por workspace, veredicto y muestra de momentos perdidos. Sin salto
/// final (lo pone el `console.log` de quien lo imprime).
pub fn informe(
    por_workspace: &[(String, Agregado)],
    total: &Agregado,
    muestra: &[MuestraPerdida<'_>],
) -> String {
    let mut l: Vec<String> = vec![
        "── Sonda de demanda de captura (P2.3, cerrojo 1) — cero-LLM ──".to_owned(),
        String::new(),
        "  workspace                                 ses.  turnos  momentos  capt.  PERDIDOS  pérdida".to_owned(),
    ];
    for (ws, a) in por_workspace {
        let nombre = if longitud_utf16(ws) > 40 {
            let n = longitud_utf16(ws);
            format!("…{}", cortar_utf16(ws, n - 39, n))
        } else {
            rellenar_der_js(ws, 40)
        };
        l.push(fila(&nombre, a));
    }
    l.push(fila(&rellenar_der_js("TOTAL", 40), total));
    l.push(String::new());
    let (estado, detalle) = veredicto(total.tasa_perdida);
    let icono = match estado {
        EstadoGate::NoEntra => "🔒",
        EstadoGate::ZonaGris => "🟡",
        EstadoGate::Desbloquea => "🔓",
    };
    l.push(format!("  Veredicto del gate: {icono} {detalle}"));
    l.push(String::new());
    if !muestra.is_empty() {
        l.push(
            "  Muestra de momentos PERDIDOS (audita la precisión antes de creerte el %):"
                .to_owned(),
        );
        for m in muestra {
            let corta = cortar_utf16(m.sesion, 0, 8);
            l.push(format!(
                "  · [{} {} turno {}] ({})",
                m.workspace,
                corta,
                m.momento.turno,
                m.momento.etiquetas.join(", ")
            ));
            l.push(format!("    «{}»", m.momento.extracto));
        }
        l.push(String::new());
    }
    l.push(
        "  Límites (v1, deliberados): heurística léxica es-centrada = PROXY, no verdad-terreno;"
            .to_owned(),
    );
    l.push("  señales en la prosa del asistente (corrección y prohibición, en la del usuario; tool_results y hooks fuera); ventana de captura ±2 turnos.".to_owned());
    l.join("\n")
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn usuario(t: &str) -> String {
        format!("{{\"type\":\"user\",\"message\":{{\"content\":{t:?}}}}}")
    }

    fn asistente(t: &str) -> String {
        format!("{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"text\",\"text\":{t:?}}}]}}}}")
    }

    fn remember() -> String {
        "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"name\":\"mcp__engram__remember\",\"id\":\"x\",\"input\":{}}]}}".to_owned()
    }

    #[test]
    fn un_remember_dentro_de_la_ventana_captura_el_momento() {
        let lineas = [
            usuario("primero"),
            asistente("la causa raíz era el cierre"),
            usuario("segundo"),
            usuario("tercero"),
            remember(),
        ];
        let a = analizar_demanda(&lineas.join("\n"));
        assert_eq!(a.turnos, 3);
        assert_eq!(a.momentos.len(), 1);
        assert!(a.momentos[0].capturado);
        assert_eq!(a.remembers, 1);
    }

    #[test]
    fn fuera_de_la_ventana_se_pierde() {
        let lineas = [
            usuario("primero"),
            asistente("la causa raíz era el cierre"),
            usuario("a"),
            usuario("b"),
            usuario("c"),
            remember(),
        ];
        let a = analizar_demanda(&lineas.join("\n"));
        assert!(!a.momentos[0].capturado);
        let g = agregar([&a]);
        assert_eq!((g.perdidos, g.turnos), (1, 4));
    }

    #[test]
    fn el_diagnostico_del_usuario_no_es_un_momento() {
        let a = analizar_demanda(
            &[usuario("la causa raíz era el cierre"), asistente("vale")].join("\n"),
        );
        assert!(a.momentos.is_empty());
    }

    #[test]
    fn mide_con_la_misma_vara_que_el_cierre() {
        let t = [
            usuario("no era eso, el precio va sin IVA"),
            asistente("La causa raíz era el redondeo"),
        ]
        .join("\n");
        let cierre = crate::hooks::turno::analizar_ultimo_turno(&t).unwrap();
        let momento = &analizar_demanda(&t).momentos[0];
        assert_eq!(momento.puntuacion, cierre.senales.puntuacion);
        assert_eq!(momento.etiquetas, cierre.senales.etiquetas);
        assert!(
            momento.extracto.starts_with("no era eso"),
            "{}",
            momento.extracto
        );
        assert_eq!(momento.extracto, cierre.extracto);
    }

    #[test]
    fn el_veredicto_respeta_los_umbrales() {
        assert_eq!(veredicto(0.049).0, EstadoGate::NoEntra);
        assert_eq!(veredicto(0.05).0, EstadoGate::ZonaGris);
        assert_eq!(veredicto(0.15).0, EstadoGate::Desbloquea);
    }
}
