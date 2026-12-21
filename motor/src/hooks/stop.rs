//! Hook `Stop`: termómetro de utilidad y cosecha del turno (porte de `bin/hook-stop.js` y de
//! `AgentOutputHandler.js` en su variante de Claude Code).
//!
//! Cuando el asistente termina un turno, este hook decide si hay MATERIA para un turno extra
//! de mantenimiento interno y, si la hay, bloquea el cierre con `{"decision":"block",...}`
//! para que el agente evalúe en silencio dos cosas: qué Sparks usó de verdad (`mark_useful`)
//! y si hay una lección que capturar (`remember`). Materia significa: recuperó memoria sin
//! marcar su utilidad, o la prosa del turno tiene señales de lección sin un `remember`, o el
//! usuario se despide (hay que dejar el handoff). Un turno estéril cierra libre: no se piensa
//! en vacío.
//!
//! Garantías y trampas que conviene tener presentes:
//! - ANTI-BUCLE: Claude Code manda `stop_hook_active: true` en la continuación forzada; solo
//!   el booleano exacto `true` cuenta, y entonces el cierre es libre.
//! - FAIL-SAFE: sin transcript analizable se asume que hay materia (mejor pecar de seguro);
//!   por eso una entrada vacía o rota BLOQUEA si el cerrojo no está vigente.
//! - El cerrojo `Stop:default` es COMPARTIDO por todas las sesiones de la máquina: el límite de
//!   frecuencia es por máquina, no por ventana. Solo lo saltan los bloques urgentes (lección
//!   sin capturar o cierre de sesión), que son justo los que no conviene retrasar.
//! - El análisis lee el transcript ENTERO (puede pesar decenas de MB) y el hook cuesta lo que
//!   cueste esa lectura: Claude Code lo lanza con un plazo de 10 s.
//!
//! Puerta pública: [`ejecutar`]. La decisión (`Cierre`, `decidir`) la comparte el `Stop` de
//! Antigravity (`antigravity_stop`): lo único que cambia entre clientes son los parámetros de `Cierre`.

use super::cerrojo::{cerrojo_vigente, ruta_cerrojo, sellar_cerrojo};
use super::esqueleto::evento_recortado;
use super::sonda::UMBRAL_MOMENTO;
use super::textos_cierre::{recordatorio_claude_code, HANDOFF_NUDGE};
use super::turno::{analizar_ultimo_turno, UltimoTurno};
use super::{Contexto, Resultado};
use crate::compat_js::ahora_ms;
use crate::json::{Objeto, Valor};
use crate::lectura_acotada::leer_texto_laxo;
use crate::transcripts::TOPE_TRANSCRIPT;

/// Ventana por defecto del cerrojo de frecuencia, en segundos.
const INTERVALO_POR_DEFECTO_SEGS: f64 = 600.0;

/// Clave del cerrojo de frecuencia. La lleva el evento por delante para que no pueda chocar con
/// los cerrojos de otros pulsos, y NO incluye la sesión (ver «cerrojo compartido» arriba).
const CLAVE_CERROJO: &str = "Stop:default";

/// Prefijo legible del fichero del cerrojo, para reconocerlo de un vistazo en la carpeta temporal.
const PREFIJO_CERROJO: &str = "engram-post-eval";

/// Campo de la entrada si es texto; cualquier otro tipo cuenta como ausente.
fn texto_de<'a>(evento: &'a Valor, campo: &str) -> Option<&'a str> {
    evento.campo(campo).and_then(Valor::como_texto)
}

/// Lógica del hook.
pub fn ejecutar(ctx: &mut Contexto, crudo: &str) -> Resultado {
    if ctx.config.texto("ENGRAM_STOP_HOOK_DISABLE") == Some("1") {
        return Resultado::muda();
    }
    let evento = evento_recortado(crudo);
    let continuacion_forzada = evento.campo("stop_hook_active") == Some(&Valor::Booleano(true));
    let recordatorio = recordatorio_claude_code();
    let motivo = decidir(
        ctx,
        &Cierre {
            continuacion_forzada,
            transcript: texto_de(&evento, "transcript_path"),
            clave_cerrojo: CLAVE_CERROJO,
            urgente_salta_limite: true,
            evidencia_sin_transcript: None,
            recordatorio: &recordatorio,
        },
    );
    match motivo {
        Some(razon) => Resultado::json(&Valor::Objeto(Objeto::desde_pares(vec![
            ("decision".to_string(), Valor::Texto("block".to_string())),
            ("reason".to_string(), Valor::Texto(razon)),
        ]))),
        None => Resultado::muda(),
    }
}

/// Ventana del cerrojo en milisegundos, de `ENGRAM_STOP_HOOK_INTERVAL_SECS` por el lector único
/// ([`Config::numero`]): un entero desde 0 (rango del catálogo; 0 = sin ventana, el cerrojo nunca
/// está vigente) o, ausente o no válido, 600 s con aviso. Node leía `parseInt(x, 10) || 600`: el 0
/// valía 600, un negativo era la forma de desactivar el cerrojo y `"12abc"` valía 12 (D-731).
fn ventana_ms(ctx: &Contexto) -> f64 {
    ctx.config
        .numero("ENGRAM_STOP_HOOK_INTERVAL_SECS")
        .unwrap_or(INTERVALO_POR_DEFECTO_SEGS)
        * 1000.0
}

/// Párrafo dirigido a la captura, cuando el turno tiene señales de lección sin `remember`.
fn texto_cosecha(turno: &UltimoTurno) -> String {
    format!(
        "\n\n🎯 SEÑALES DE LECCIÓN DETECTADAS EN ESTE TURNO (sonda léxica, cero-LLM): {} — «{}». \
         No hubo remember en el turno. Para la CAPTURA (2): decide sobre ESTE momento en concreto \
         — captúralo con remember o descártalo a conciencia (recitar reglas/memorias existentes \
         NO es lección nueva; si es eso, descarta). La sonda de demanda mide este mismo marcador: \
         lo que no captures aquí cuenta como lección perdida.",
        turno.senales.etiquetas.join(", "),
        turno.extracto
    )
}

/// Analiza el último turno del transcript. `None` (sin análisis fiable) si no hay ruta, el
/// fichero no se puede leer o no contiene ningún turno: el llamador lo trata como «asume que
/// hay materia».
fn analizar(transcript: Option<&str>) -> Option<UltimoTurno> {
    let ruta = transcript.filter(|r| !r.is_empty())?;
    // `readFileSync(…, 'utf8')` sustituye los bytes inválidos por U+FFFD y NO quita la marca de
    // orden de bytes (la primera línea deja de ser JSON y se salta): lectura laxa igual. Con tope:
    // pasado, «sin análisis fiable» (el llamador asume que hay materia).
    let texto = leer_texto_laxo(ruta, TOPE_TRANSCRIPT).ok()?;
    analizar_ultimo_turno(&texto)
}

/// Lo que distingue el cierre de un cliente de otro; el resto de la decisión es común.
///
/// Por qué un parámetro y no una copia de [`decidir`] por cliente: la regla de «hay materia» y el
/// límite de frecuencia tienen un solo dueño; cada cliente solo declara su clave de cerrojo, si lo
/// urgente salta el límite, el texto de su recordatorio y la evidencia que tenga de la sesión.
pub(super) struct Cierre<'a> {
    /// `stop_hook_active` del cliente (anti-bucle); los que no lo traen pasan `false`.
    pub continuacion_forzada: bool,
    /// Ruta del transcript a analizar.
    pub transcript: Option<&'a str>,
    /// Clave lógica del cerrojo de frecuencia (por máquina en Claude Code, por conversación en
    /// Antigravity).
    pub clave_cerrojo: &'a str,
    /// ¿Lo urgente (lección sin capturar, cierre de sesión) se salta el límite? Sin anti-bucle
    /// propio del cliente, el límite es la única defensa y nada lo salta.
    pub urgente_salta_limite: bool,
    /// Si no hay transcript analizable: `Some(n>0)` manda la evidencia de la sesión; `None` conserva
    /// el fail-safe de asumir que hay materia.
    pub evidencia_sin_transcript: Option<bool>,
    /// Recordatorio del cliente (su variante de salida).
    pub recordatorio: &'a str,
}

/// Decide si bloquear el cierre y con qué texto (`AgentOutputHandler.handle`). `None` = cierre
/// libre.
pub(super) fn decidir(ctx: &Contexto, cierre: &Cierre<'_>) -> Option<String> {
    // ANTI-BUCLE: la continuación forzada trae `stop_hook_active`: se deja cerrar.
    if cierre.continuacion_forzada {
        return None;
    }
    let turno = analizar(cierre.transcript);

    // ¿Hay MATERIA? Sin análisis fiable (`turno` ausente) se asume que sí para el termómetro.
    let captura_apagada = ctx.config.texto("ENGRAM_HARVEST_DISABLE") == Some("1");
    let necesita_captura = turno.as_ref().is_some_and(|t| {
        !captura_apagada && t.senales.puntuacion >= UMBRAL_MOMENTO && !t.tiene_remember
    });
    let necesita_termometro = turno
        .as_ref()
        .map_or(cierre.evidencia_sin_transcript.unwrap_or(true), |t| {
            t.tiene_recall && !t.tiene_mark_useful
        });
    let necesita_cierre = turno.as_ref().is_some_and(|t| t.tiene_cierre_sesion);

    // Turno estéril: ni recall que marcar, ni lección que capturar, ni cierre que cosechar.
    if !necesita_captura && !necesita_termometro && !necesita_cierre {
        return None;
    }

    // Bloques URGENTES (saltan el límite de frecuencia): lección sin capturar y cierre de sesión.
    let cosecha = turno
        .as_ref()
        .filter(|_| necesita_captura)
        .map(texto_cosecha);
    let handoff = necesita_cierre.then_some(HANDOFF_NUDGE);
    let urgente = cierre.urgente_salta_limite && (cosecha.is_some() || handoff.is_some());

    // Límite de frecuencia (no machacar): lo urgente lo salta; el termómetro a secas lo respeta.
    // Un sello ilegible hace que el cerrojo no esté vigente: se evalúa, que es «pecar de seguro».
    let cerrojo = ruta_cerrojo(cierre.clave_cerrojo, PREFIJO_CERROJO, &ctx.temporal());
    let ahora = ahora_ms();
    if !urgente && cerrojo_vigente(&cerrojo, ventana_ms(ctx), ahora as f64) {
        return None;
    }

    // Re-sella el cerrojo (la ventana cuenta desde el ÚLTIMO toque). Es mejor esfuerzo: si la
    // carpeta temporal no es escribible se recuerda de más antes que romper el cierre.
    sellar_cerrojo(&cerrojo, ahora);
    Some(format!(
        "{}{}{}",
        cierre.recordatorio,
        cosecha.unwrap_or_default(),
        handoff.unwrap_or_default()
    ))
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::config::Config;
    use crate::rutas::Rutas;

    fn contexto(extra: &[(&str, &str)]) -> Contexto {
        let tmp = std::env::temp_dir().join("engram-stop-sin-uso");
        let mut pares: Vec<(String, String)> = vec![
            ("TEMP".into(), tmp.to_string_lossy().into_owned()),
            ("TMP".into(), tmp.to_string_lossy().into_owned()),
            ("TMPDIR".into(), tmp.to_string_lossy().into_owned()),
        ];
        pares.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        Contexto::nuevo(Config::desde_pares(pares), Rutas::desde_raiz(&tmp))
    }

    #[test]
    fn la_ventana_sigue_al_catalogo_con_600_de_respaldo() {
        let ventana = |v: &str| ventana_ms(&contexto(&[("ENGRAM_STOP_HOOK_INTERVAL_SECS", v)]));
        assert_eq!(ventana_ms(&contexto(&[])), 600_000.0);
        assert_eq!(ventana("30"), 30_000.0);
        assert_eq!(ventana(" 7"), 7_000.0);
        assert_eq!(
            ventana("0"),
            0.0,
            "0 es «sin ventana»: el mínimo del catálogo"
        );
        for malo in ["12abc", "abc", "", "-5", "1.5"] {
            assert_eq!(ventana(malo), 600_000.0, "{malo:?} cae al defecto");
        }
    }

    #[test]
    fn el_interruptor_calla_antes_de_mirar_nada() {
        let mut ctx = contexto(&[("ENGRAM_STOP_HOOK_DISABLE", "1")]);
        assert_eq!(ejecutar(&mut ctx, ""), Resultado::muda());
    }

    /// Carpeta temporal propia de una prueba, con su transcript y el contexto que la usa de
    /// carpeta temporal (el cerrojo vive ahí).
    struct Escenario {
        dir: std::path::PathBuf,
        ctx: Contexto,
    }

    impl Escenario {
        fn con_entorno(nombre: &str, extra: &[(&str, &str)]) -> Self {
            let dir =
                std::env::temp_dir().join(format!("engram-stop-{nombre}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let d = dir.to_string_lossy().into_owned();
            let mut pares = vec![
                ("TEMP", d.as_str()),
                ("TMP", d.as_str()),
                ("TMPDIR", d.as_str()),
            ];
            pares.extend_from_slice(extra);
            let ctx = Contexto::nuevo(Config::desde_pares(pares), Rutas::desde_raiz(&dir));
            Self { dir, ctx }
        }

        fn transcript(&self, lineas: &[String]) -> String {
            let ruta = self.dir.join("t.jsonl");
            std::fs::write(&ruta, lineas.join("\n")).unwrap();
            ruta.to_string_lossy().into_owned()
        }

        fn cerrar(&self, transcript: &str) -> Option<String> {
            decidir(
                &self.ctx,
                &Cierre {
                    continuacion_forzada: false,
                    transcript: Some(transcript),
                    clave_cerrojo: CLAVE_CERROJO,
                    urgente_salta_limite: true,
                    evidencia_sin_transcript: None,
                    recordatorio: "R",
                },
            )
        }
    }

    impl Drop for Escenario {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    // Formas reales de las líneas de Claude Code: prompt del usuario con su origen y respuesta del
    // asistente con bloques.
    fn humano(t: &str) -> String {
        format!("{{\"type\":\"user\",\"origin\":{{\"kind\":\"human\"}},\"message\":{{\"role\":\"user\",\"content\":{t:?}}}}}")
    }
    fn asistente(t: &str) -> String {
        format!("{{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"text\",\"text\":{t:?}}}]}}}}")
    }
    #[test]
    fn el_cierre_no_habla_de_higiene_de_contexto() {
        // Un transcript enorme y el cerrojo de higiene que dejaba el aviso por tamaño: el cierre
        // solo lleva el recordatorio y la cosecha.
        let e = Escenario::con_entorno("higiene", &[("ENGRAM_SESSION_HYGIENE", "1")]);
        let mut lineas = vec![
            humano(&"x".repeat(600_000)),
            asistente("La causa raíz era un typo"),
        ];
        lineas.push("{\"type\":\"assistant\",\"message\":{\"usage\":{\"input_tokens\":150000},\"content\":[]}}".to_string());
        let t = e.transcript(&lineas);
        let cerrojo = ruta_cerrojo("s1:alert", "engram-hygiene", &e.dir);
        sellar_cerrojo(&cerrojo, ahora_ms());
        let razon = e.cerrar(&t).unwrap();
        assert!(
            !razon.contains("🧭") && !razon.contains("higiene"),
            "{razon}"
        );
    }

    #[test]
    fn la_continuacion_forzada_cierra_libre() {
        let ctx = contexto(&[]);
        let cierre = Cierre {
            continuacion_forzada: true,
            transcript: None,
            clave_cerrojo: CLAVE_CERROJO,
            urgente_salta_limite: true,
            evidencia_sin_transcript: None,
            recordatorio: "",
        };
        assert_eq!(decidir(&ctx, &cierre), None);
    }
}
