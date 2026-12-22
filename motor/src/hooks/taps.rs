//! Decisión de qué taps inyectar en un evento (porte de `EventTapHandler`).
//!
//! Un tap es un recordatorio breve del genoma que se re-dispara en el momento justo
//! (antes de buscar, tras leer una fuente, tras un fallo): el arranque ya cargó el
//! reflejo entero, pero el agente lo olvida cuando toca aplicarlo. Para no repetirse
//! en cada llamada se limita a una vez por ventana mediante un cerrojo efímero.
//!
//! Puerta pública: [`decidir`], [`decidir_en`], [`Destinatario`], [`herramienta_casa`], [`ventana_ms`].

use super::cerrojo::{cerrojo_vigente, ruta_cerrojo, sellar_cerrojo};
use super::genoma::Genoma;
use super::perfiles::es_push;
use super::Contexto;
use crate::compat_js::ahora_ms;
use crate::config::Config;
use crate::regex::Regex;

/// Ventana de re-arme por defecto (minutos) cuando `ENGRAM_TAP_REARM_MIN` no es válida.
const REARM_MIN_DEFECTO: f64 = 30.0;

/// Interruptor de desactivación: solo el valor exacto `1` apaga los taps.
const VAR_DESACTIVAR: &str = "ENGRAM_PRETOOL_TAP_DISABLE";

/// ¿La herramienta casa con el matcher del tap?
///
/// `*` y vacío casan con todo y se resuelven antes de compilar. Si no, el matcher es
/// una expresión regular de JavaScript SIN anclas (casa por contenido). Un patrón que
/// no compila (error de sintaxis o construcción no soportada por el motor) cae a
/// igualdad de cadenas, como el `catch` del código de Node: así una errata en el
/// genoma degrada a «solo esa herramienta exacta» en vez de apagar el hook.
pub fn herramienta_casa(matcher: &str, herramienta: &str) -> bool {
    if matcher.is_empty() || matcher == "*" {
        return true;
    }
    Regex::nueva(matcher, "")
        .and_then(|r| r.coincide(herramienta))
        .unwrap_or_else(|_| matcher == herramienta)
}

/// Ventana de re-arme del cerrojo en milisegundos, de `ENGRAM_TAP_REARM_MIN`.
///
/// Por el lector único ([`Config::numero`]): un entero en el rango del catálogo (0 a 1440 minutos;
/// 0 desactiva el cerrojo) o, ausente o no válido, 30 minutos con aviso, para que una variable mal
/// escrita nunca deje el tap mudo. El techo del catálogo mantiene el producto finito: antes `1e305`
/// minutos desbordaba a una ventana infinita y los taps callaban para siempre tras el primero.
pub fn ventana_ms(config: &Config) -> f64 {
    config
        .numero("ENGRAM_TAP_REARM_MIN")
        .unwrap_or(REARM_MIN_DEFECTO)
        * 60_000.0
}

/// Quién recibirá el toque: la ventana de re-arme es de cada uno.
#[derive(Debug, Clone, Copy)]
pub struct Destinatario<'a> {
    /// `session_id` convertido con las reglas de JS, o `default` si faltaba.
    pub sesion: &'a str,
    /// `agent_id` del subagente; `None` es el agente principal. Un subagente comparte
    /// `session_id` con él y sin este dato el primero en tocar la ventana se la quitaría al resto.
    pub agente: Option<&'a str>,
}

/// Decide el texto a inyectar; vacío = no inyectar.
///
/// La sesión y el agente de `destinatario` entran en la clave del cerrojo. Pasos: interruptor
/// apagado, perfil del cliente sin PUSH en ese evento, taps del evento cuyo matcher casa
/// con la herramienta, cerrojo vigente. Al hablar se re-sella el cerrojo: la ventana
/// cuenta desde el último toque. La clave incluye el evento, así que `PreToolUse` y
/// `PostToolUse` no se pisan.
pub fn decidir(
    ctx: &Contexto,
    genoma: &Genoma,
    evento: &str,
    destinatario: Destinatario<'_>,
    herramienta: &str,
    cliente: &str,
) -> String {
    decidir_en(
        ctx,
        genoma,
        evento,
        destinatario,
        herramienta,
        cliente,
        ahora_ms(),
    )
}

/// [`decidir`] con el instante dado por quien llama. Existe para que un evento del demonio, que
/// lee el reloj UNA vez y lo reparte entre todos sus pasos, selle y compare el cerrojo con ese mismo
/// instante (y para que la prueba diferencial lo gobierne): con dos relojes distintos la ventana
/// del toque se medía contra una hora y se sellaba con otra.
pub fn decidir_en(
    ctx: &Contexto,
    genoma: &Genoma,
    evento: &str,
    destinatario: Destinatario<'_>,
    herramienta: &str,
    cliente: &str,
    ahora: i64,
) -> String {
    if ctx.config.texto(VAR_DESACTIVAR) == Some("1") {
        return String::new();
    }
    if !es_push(cliente, evento) {
        return String::new();
    }
    let candidatos: Vec<_> = genoma
        .de_evento(evento)
        .filter(|r| herramienta_casa(&r.matcher, herramienta))
        .collect();
    if candidatos.is_empty() {
        return String::new();
    }
    let mut ids: Vec<&str> = candidatos.iter().map(|r| r.id.as_str()).collect();
    // `Array.prototype.sort()` ordena por unidades UTF-16, no por bytes.
    ids.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    let Destinatario { sesion, agente } = destinatario;
    let mut clave = format!("{evento}:{sesion}:{}", ids.join(","));
    if let Some(agente) = agente {
        clave = format!("{clave}:{agente}");
    }
    let cerrojo = ruta_cerrojo(&clave, "engram-tap", &ctx.temporal());
    if cerrojo_vigente(&cerrojo, ventana_ms(&ctx.config), ahora as f64) {
        return String::new();
    }
    sellar_cerrojo(&cerrojo, ahora);
    candidatos
        .iter()
        .map(|r| r.tap.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn matchers_como_en_node() {
        assert!(herramienta_casa("*", "lo que sea"));
        assert!(herramienta_casa("", "x"));
        assert!(herramienta_casa("Read|Grep|Glob", "NotebookRead"));
        assert!(!herramienta_casa("Read|Grep|Glob", "Write"));
        assert!(herramienta_casa(
            "mcp__engram__(correct|forget|supersede)",
            "mcp__engram__forget"
        ));
        // Patrón inválido: igualdad de cadenas.
        assert!(herramienta_casa("(", "("));
        assert!(!herramienta_casa("(", "x"));
    }

    #[test]
    fn ventana_de_rearme() {
        let cfg = |v: Option<&str>| {
            Config::desde_pares(v.map(|v| ("ENGRAM_TAP_REARM_MIN".to_string(), v.to_string())))
        };
        assert_eq!(ventana_ms(&cfg(None)), 1_800_000.0);
        assert_eq!(ventana_ms(&cfg(Some(""))), 1_800_000.0);
        assert_eq!(ventana_ms(&cfg(Some("2"))), 120_000.0);
        assert_eq!(ventana_ms(&cfg(Some("0"))), 0.0, "0 desactiva el cerrojo");
        assert_eq!(ventana_ms(&cfg(Some("1440"))), 86_400_000.0);
        // Lo que el catálogo no admite cae al defecto (D-731): Node leía `Number()`, con lo que
        // un espacio valía 0, `0x10` valía 16 y `1e305` desbordaba la ventana.
        for malo in [" ", "-1", "abc", "Infinity", "0x10", "1e305", "1441", "1.5"] {
            assert_eq!(ventana_ms(&cfg(Some(malo))), 1_800_000.0, "{malo:?}");
        }
    }

    #[test]
    fn cada_agente_de_la_sesion_recibe_su_toque_una_vez() {
        let dir = std::env::temp_dir().join(format!("engram-taps-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let carpeta = dir.to_string_lossy().into_owned();
        let config =
            Config::desde_pares([("TEMP", carpeta.as_str()), ("TMPDIR", carpeta.as_str())]);
        let ctx = Contexto::nuevo(config, crate::rutas::Rutas::desde_raiz(dir.clone()));
        let genoma = Genoma::cargar(&super::super::genoma::ruta_genoma(std::path::Path::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/.."),
        )))
        .unwrap();
        let toca = |agente| {
            !decidir(
                &ctx,
                &genoma,
                "PostToolUseFailure",
                Destinatario {
                    sesion: "s",
                    agente,
                },
                "Bash",
                "claude-code",
            )
            .is_empty()
        };
        for agente in [Some("a1"), Some("a2"), None] {
            assert!(toca(agente), "{agente:?} se queda sin su toque");
            assert!(!toca(agente), "{agente:?} lo recibe dos veces");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
