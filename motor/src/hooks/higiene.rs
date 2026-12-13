//! Higiene de sesión: monitor de contexto de la sesión (porte de `src/session-hygiene.js`).
//!
//! Avisa al agente cuando el contexto de la ventana engorda, para que compacte a tiempo
//! (`/compact` tardío falla) o cierre guardando el handoff antes de perder estado. Es una
//! mejora ADVISORY: nunca bloquea ni rompe el turno, y todo camino de error devuelve «sin dato»
//! (un hook jamás debe caer por la higiene).
//!
//! Frontera de E/S: mezcla lógica pura (umbrales, redacción del aviso) con la poca E/S que
//! necesita: el tamaño del transcript y lecturas parciales de su CABEZA y su COLA (hasta 64 KB
//! cada una: modelo, marca `[1m]` de la ventana y tokens reales del `usage`). El límite de
//! frecuencia del aviso lo pone el cerrojo compartido ([`super::cerrojo`]).
//!
//! Lo comparten el demonio (que emite el aviso en cada prompt, [`comprobar`]) y los hooks de
//! cierre (que consultan [`sesion_cruzo_umbral`] y [`tokens_estimados`]): un solo punto de verdad
//! evita clonar la heurística y el criterio del cerrojo.
//!
//! Divergencias aceptadas con Node: (1) un `usage` con campos no numéricos cuenta como 0 (Node
//! concatenaría o daría `NaN`); (2) sin id de sesión el cerrojo usa la clave `undefined:<nivel>`,
//! como la plantilla de Node con `undefined`; (3) una línea del transcript anidada a más de 512
//! niveles se salta (límite de [`crate::json`]).
//!
//! Puerta pública: [`habilitada`], [`sesion_cruzo_umbral`], [`tokens_estimados`],
//! [`ventana_para_modelo`], [`detectar_modelo`], [`resolver_ventana`], [`tokens_reales`],
//! [`umbrales`], [`redactar_aviso`], [`comprobar`], [`Nivel`], [`Comprobacion`].

use super::cerrojo::{cerrojo_vigente, ruta_cerrojo, sellar_cerrojo};
use super::Contexto;
use crate::compat_js::{ahora_ms, es_verdadero_js, iso_desde_ms, redondear_js};
use crate::config::Config;
use crate::json::{leer, numero_a_texto, Objeto, Valor};
use crate::regex::Regex;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::OnceLock;

/// Prefijo de los cerrojos de higiene (el mismo que escribe el demonio).
const PREFIJO_CERROJO: &str = "engram-hygiene";

/// Niveles de aviso cuyos cerrojos marcan «la sesión cruzó un umbral».
const NIVELES: [&str; 2] = ["warn", "alert"];

/// Heurística bytes por token del tamaño del transcript.
const BYTES_POR_TOKEN: f64 = 4.0;

/// ¿Está activa la higiene? Solo con `ENGRAM_SESSION_HYGIENE=1` exacto (sin recortar ni
/// pasar a minúsculas): es un interruptor de seguridad que no debe encenderse por un valor
/// tipográfico raro.
pub fn habilitada(ctx: &Contexto) -> bool {
    ctx.config.texto("ENGRAM_SESSION_HYGIENE") == Some("1")
}

/// ¿Cruzó la sesión algún umbral de higiene (`warn` o `alert`)? Es decir: sigue vigente el
/// cerrojo de cualquiera de los dos niveles que dejó el demonio.
///
/// Sin higiene activa o sin id de sesión (ausente o vacío) es `false`. Un cerrojo con el sello
/// ilegible cuenta como «no cruzó» (el cerrojo caduca ante la duda): aquí la consecuencia es no
/// añadir una línea orientativa al cierre, nunca bloquear nada, y lo caro sería lo contrario,
/// dar por cruzada una sesión por un fichero a medio escribir.
pub fn sesion_cruzo_umbral(ctx: &Contexto, sesion: Option<&str>) -> bool {
    let Some(sesion) = sesion.filter(|s| habilitada(ctx) && !s.is_empty()) else {
        return false;
    };
    let ahora = ahora_ms() as f64;
    let temporal = ctx.temporal();
    NIVELES.iter().any(|nivel| {
        let ruta = ruta_cerrojo(&format!("{sesion}:{nivel}"), PREFIJO_CERROJO, &temporal);
        cerrojo_vigente(&ruta, f64::INFINITY, ahora)
    })
}

/// Tokens estimados de un transcript por su TAMAÑO en disco (bytes entre 4, redondeado como
/// `Math.round`), o `None` si la ruta no existe o no se puede leer.
///
/// Es barata a propósito (un `stat`, sin leer ni tokenizar): para cruzar umbrales de aviso
/// basta el orden de magnitud. El `.5` redondea hacia arriba como en JavaScript.
pub fn tokens_estimados(ruta: &Path) -> Option<f64> {
    let meta = std::fs::metadata(ruta).ok()?;
    // libuv informa tamaño 0 para una carpeta en Windows (el sistema de ficheros da otra cifra
    // sin significado para un transcript); en Unix ambos dan lo mismo. Se alinea con Node.
    let bytes = if cfg!(windows) && meta.is_dir() {
        0
    } else {
        meta.len()
    };
    Some(redondear_js(bytes as f64 / BYTES_POR_TOKEN))
}

/// Ventana de contexto por defecto: modelo desconocido o indetectable → ventana chica
/// (conservador: avisar de más, nunca de menos).
const VENTANA_CHICA: f64 = 200_000.0;

/// Ventana de la familia de 1M de serie.
const VENTANA_1M: f64 = 1_000_000.0;

/// Tamaño de cada ventana de lectura del transcript (cabeza y cola): coste fijo por turno aunque
/// el fichero mida megas.
const BYTES_LECTURA: u64 = 65_536;

/// Nivel de aviso.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nivel {
    /// «Compacta pronto».
    Aviso,
    /// «Guarda el handoff YA».
    Alto,
}

impl Nivel {
    /// Nombre que entra en la clave del cerrojo y en el evento (`warn` o `alert`).
    pub fn nombre(self) -> &'static str {
        match self {
            Nivel::Aviso => "warn",
            Nivel::Alto => "alert",
        }
    }
}

/// Resultado de [`comprobar`].
#[derive(Debug, Clone, PartialEq)]
pub struct Comprobacion {
    /// Línea markdown dirigida al agente, o `None` (higiene apagada, sin transcript, por debajo
    /// de los umbrales o ya avisado).
    pub aviso: Option<String>,
    /// Evento de telemetría para el registro, o `None` en los mismos casos.
    pub evento: Option<Valor>,
}

fn regex_modelos_1m() -> Option<&'static Regex> {
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    Regex::constante(&R, r"fable|mythos|opus-5|\[1m\]", "i")
}

fn regex_marca_1m() -> Option<&'static Regex> {
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    Regex::constante(&R, r"\[1m\]", "i")
}

fn regex_modelo() -> Option<&'static Regex> {
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    Regex::constante(&R, r#""model"\s*:\s*"([^"]+)""#, "")
}

/// Ventana de contexto de un modelo por su id. Tabla de PATRONES, no de ids exactos (los ids
/// llevan fecha y sufijos y cambian): las familias Fable, Mythos y Opus 5, y el sufijo `[1m]` de
/// Claude Code (beta de 1M en otras familias), tienen 1M; el resto, la ventana chica.
///
/// Causa raíz de que sea por patrón (2026-10-21): Opus 5 trae 1M DE SERIE y su id no lleva
/// `[1m]`, así que caía en la ventana chica y daba un aviso ALTO «77 % de la ventana» con el 16 %
/// real. Cada familia nueva de 1M nativo se añade aquí solo tras VERIFICAR su ventana: adivinar
/// al alza silencia avisos.
pub fn ventana_para_modelo(modelo: Option<&str>) -> f64 {
    let Some(modelo) = modelo else {
        return VENTANA_CHICA;
    };
    match regex_modelos_1m().map(|r| r.coincide(modelo)) {
        Some(Ok(true)) => VENTANA_1M,
        _ => VENTANA_CHICA,
    }
}

/// Lee la CABEZA (primeros 64 KB) y la COLA (últimos 64 KB) de un fichero, como texto.
///
/// Si cabe entero en dos ventanas se lee una sola vez y se devuelve como COLA con la cabeza
/// vacía (no hay región de cabeza separada, y los consumidores que dependen de la posición miran
/// el FINAL). Ante cualquier error de E/S devuelve dos cadenas vacías: jamás falla. Por qué
/// también la cabeza: la marca `[1m]` de la beta de 1M solo aparece en el PRIMER turno y en
/// sesiones largas queda fuera de la cola.
fn cabeza_y_cola(ruta: &Path) -> (String, String) {
    let leer_trozo = |desde: u64, n: u64| -> Option<String> {
        let mut f = std::fs::File::open(ruta).ok()?;
        f.seek(SeekFrom::Start(desde)).ok()?;
        let mut buf = vec![0u8; usize::try_from(n).ok()?];
        f.read_exact(&mut buf).ok()?;
        Some(String::from_utf8_lossy(&buf).into_owned())
    };
    let Ok(meta) = std::fs::metadata(ruta) else {
        return (String::new(), String::new());
    };
    let tam = meta.len();
    if tam <= 2 * BYTES_LECTURA {
        return (String::new(), leer_trozo(0, tam).unwrap_or_default());
    }
    match (
        leer_trozo(0, BYTES_LECTURA),
        leer_trozo(tam - BYTES_LECTURA, BYTES_LECTURA),
    ) {
        (Some(cabeza), Some(cola)) => (cabeza, cola),
        _ => (String::new(), String::new()),
    }
}

/// Modelo de la sesión: la ÚLTIMA aparición de `"model":"…"` en cabeza y cola (la cola gana, y
/// refleja un cambio de modelo a mitad de sesión). `None` si no se detecta: quien llama cae a la
/// ventana chica, la dirección segura.
pub fn detectar_modelo(transcript: &Path) -> Option<String> {
    let re = regex_modelo()?;
    let (cabeza, cola) = cabeza_y_cola(transcript);
    let mut modelo = None;
    for trozo in [&cabeza, &cola] {
        for m in re.todas(trozo).unwrap_or_default() {
            if let Some(g) = m.grupo(1) {
                modelo = Some(g.to_string());
            }
        }
    }
    modelo
}

/// Resuelve la VENTANA de contexto (tokens) de la sesión, por prioridad de más a menos
/// autoritativa:
/// 1. `ENGRAM_CONTEXT_WINDOW_TOKENS` (entero desde 1000, por el lector único [`Config::numero`]):
///    red de seguridad manual, manda siempre.
/// 2. La marca `[1m]` en cabeza o cola del transcript → 1M, aunque el id de modelo sea otro.
/// 3. [`ventana_para_modelo`].
///
/// Causa raíz del paso 2 (3.24.x): la beta de 1M se elige con `/model …[1m]`, pero ese flag NO se
/// serializa en el campo estructurado `model` del transcript, que queda p. ej. `claude-opus-4-8`:
/// la ventana caía a 200k y disparaba FALSA ALARMA (aviso ALTO al «73 %» siendo el 16 % de 1M). La
/// marca sí vive en el contenido (`/model` y bloque de entorno), en su cabeza.
pub fn resolver_ventana(transcript: Option<&Path>, modelo: Option<&str>, entorno: &Config) -> f64 {
    if let Some(manual) = entorno.numero("ENGRAM_CONTEXT_WINDOW_TOKENS") {
        return manual;
    }
    if let (Some(t), Some(re)) = (transcript, regex_marca_1m()) {
        let (cabeza, cola) = cabeza_y_cola(t);
        let marca = |texto: &str| re.coincide(texto).unwrap_or(false);
        if marca(&cabeza) || marca(&cola) {
            return VENTANA_1M;
        }
    }
    ventana_para_modelo(modelo)
}

/// Contribución de un campo de `usage` (`campo || 0`): ausente, nulo, falso o cero valen 0.
fn tokens_de(usage: &Valor, campo: &str) -> f64 {
    usage
        .campo(campo)
        .and_then(Valor::como_numero)
        .unwrap_or(0.0)
}

/// Tokens REALES de contexto del último turno, leídos del `usage` que Claude Code graba en cada
/// línea de asistente: entrada, creación de caché y lectura de caché (ausentes = 0). Para no dar
/// falsa alarma hace falta la ocupación real y no la estimación por tamaño, que sobreestima por
/// las envolturas JSON.
///
/// Solo lee la COLA (el último turno vive al final y esto corre en cada turno). La primera línea
/// de la cola puede venir cortada: su JSON falla y se ignora (por eso no vale parsear el bloque
/// entero). `None` sin línea con `usage` o con el fichero ilegible: quien llama cae a la
/// estimación (mejor estimar de más que callar un aviso legítimo).
pub fn tokens_reales(transcript: &Path) -> Option<f64> {
    let (_, cola) = cabeza_y_cola(transcript);
    if cola.is_empty() {
        return None;
    }
    let mut total = None;
    for linea in cola.split('\n') {
        let Ok(obj) = leer(linea) else {
            continue;
        };
        if obj.campo("type").and_then(Valor::como_texto) != Some("assistant") {
            continue;
        }
        let usage = obj
            .campo("message")
            .and_then(|m| m.campo("usage"))
            .filter(|u| es_verdadero_js(u));
        if let Some(u) = usage {
            total = Some(
                tokens_de(u, "input_tokens")
                    + tokens_de(u, "cache_creation_input_tokens")
                    + tokens_de(u, "cache_read_input_tokens"),
            );
        }
    }
    total
}

/// Umbrales de higiene `(aviso, alto)` en tokens: valores por defecto de la VENTANA del modelo
/// (200k: 90k y 140k; 1M: 300k y 600k) con las anulaciones absolutas `ENGRAM_HYGIENE_WARN_TOKENS` y
/// `ENGRAM_HYGIENE_ALERT_TOKENS` (valores no numéricos o menores o iguales a 0 se IGNORAN: no
/// rompe con basura en el `.env`). Una variable fijada manda siempre, sea cual sea la ventana.
///
/// Los de 1M no son proporcionales (45 %/70 % darían 450k/700k) sino más bajos: pasada la ventana
/// chica lo que protegen es el COSTE por turno, no la compactación.
pub fn umbrales(entorno: &Config, ventana: f64) -> (f64, f64) {
    let (aviso_def, alto_def) = if ventana == VENTANA_1M {
        (300_000.0, 600_000.0)
    } else {
        (90_000.0, 140_000.0)
    };
    // Por el lector único: un entero desde 1000 (rango del catálogo) o el defecto de la ventana.
    (
        entorno
            .numero("ENGRAM_HYGIENE_WARN_TOKENS")
            .unwrap_or(aviso_def),
        entorno
            .numero("ENGRAM_HYGIENE_ALERT_TOKENS")
            .unwrap_or(alto_def),
    )
}

/// Redacta el aviso de higiene en UNA línea markdown dirigida al agente. Con la ventana conocida
/// incluye el porcentaje ocupado: la MAGNITUD relativa, no un número absoluto descontextualizado.
///
/// El estado de la sesión se guarda con `handoff set`, no con `remember()`: no es una lección y,
/// como Spark, no caducaría al retomarse (D-726; Node decía `remember()`).
pub fn redactar_aviso(tokens: Option<f64>, nivel: Nivel, ventana: Option<f64>) -> String {
    let t = tokens.unwrap_or(0.0);
    let k = numero_a_texto(redondear_js(t / 1000.0));
    let pct = match ventana {
        Some(v) if v > 0.0 => format!(
            " (~{}% de la ventana)",
            numero_a_texto(redondear_js(t / v * 100.0))
        ),
        _ => String::new(),
    };
    match nivel {
        Nivel::Alto => format!("🧭 Higiene de sesión: contexto ~{k}k tokens{pct}, nivel ALTO. Guarda YA el handoff con `handoff set` (estado exacto + decisiones + siguiente paso) y, acto seguido, compacta con `/compact` o cierra la sesión — no sigas acumulando."),
        Nivel::Aviso => format!("🧭 Higiene de sesión: el contexto ronda los ~{k}k tokens{pct}. Si la tarea sigue, conviene `/compact` pronto (compactar tarde falla); si vas a cambiar de tema, cierra la sesión guardando el handoff con `handoff set` y abre una nueva."),
    }
}

/// Comprueba la higiene de un turno: estima tokens, cruza umbrales, aplica el límite de
/// frecuencia (una vez por sesión Y por nivel) y devuelve el aviso con su evento de telemetría.
///
/// Límite por nivel y no solo por sesión: la clave del cerrojo incluye el nivel, así que si la
/// sesión ya avisó de `warn` y luego cruza `alert`, el aviso ALTO SÍ se emite (la escalada no se
/// silencia). El cerrojo con ventana infinita es disparo único por (sesión, nivel).
///
/// Tokens: los REALES del `usage` con la estimación por tamaño como red de seguridad. La
/// escritura del cerrojo es de mejor esfuerzo: si falla se avisa igualmente (mejor un aviso de
/// más que ninguno).
pub fn comprobar(ctx: &Contexto, transcript: Option<&Path>, sesion: Option<&str>) -> Comprobacion {
    let nada = Comprobacion {
        aviso: None,
        evento: None,
    };
    if !habilitada(ctx) {
        return nada;
    }
    let Some(transcript) = transcript else {
        return nada;
    };
    let Some(tokens) = tokens_reales(transcript).or_else(|| tokens_estimados(transcript)) else {
        return nada;
    };
    let modelo = detectar_modelo(transcript);
    let ventana = resolver_ventana(Some(transcript), modelo.as_deref(), &ctx.config);

    // Nivel MÁS ALTO cruzado (alto manda sobre aviso).
    let (umbral_aviso, umbral_alto) = umbrales(&ctx.config, ventana);
    let nivel = if tokens >= umbral_alto {
        Nivel::Alto
    } else if tokens >= umbral_aviso {
        Nivel::Aviso
    } else {
        return nada;
    };

    let ahora = ahora_ms();
    let clave = format!("{}:{}", sesion.unwrap_or("undefined"), nivel.nombre());
    let cerrojo = ruta_cerrojo(&clave, PREFIJO_CERROJO, &ctx.temporal());
    if cerrojo_vigente(&cerrojo, f64::INFINITY, ahora as f64) {
        return nada;
    }
    sellar_cerrojo(&cerrojo, ahora);

    let texto = |s: &str| Valor::Texto(s.to_string());
    let mut e = Objeto::new();
    // `ts` en ISO: coherencia con el resto del registro y con el filtro `--since` del analizador.
    e.insertar("ts", texto(&iso_desde_ms(ahora)));
    e.insertar("type", texto("session_hygiene"));
    e.insertar("session_id", sesion.map_or(Valor::Nulo, texto));
    e.insertar("tokens_est", Valor::Numero(tokens));
    e.insertar("level", texto(nivel.nombre()));
    // Contexto del umbral aplicado: audita el canario la escala nueva.
    e.insertar("model", modelo.as_deref().map_or(Valor::Nulo, texto));
    e.insertar("context_window", Valor::Numero(ventana));
    Comprobacion {
        aviso: Some(redactar_aviso(Some(tokens), nivel, Some(ventana))),
        evento: Some(Valor::Objeto(e)),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::config::Config;
    use crate::hooks::cerrojo::sellar_cerrojo;
    use crate::rutas::Rutas;

    fn contexto(extra: &[(&str, &str)], tmp: &Path) -> Contexto {
        let mut pares: Vec<(String, String)> = vec![
            ("TEMP".into(), tmp.to_string_lossy().into_owned()),
            ("TMP".into(), tmp.to_string_lossy().into_owned()),
            ("TMPDIR".into(), tmp.to_string_lossy().into_owned()),
        ];
        pares.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        Contexto::nuevo(Config::desde_pares(pares), Rutas::desde_raiz(tmp))
    }

    #[test]
    fn cruce_de_umbral_solo_con_higiene_y_cerrojo() {
        let tmp = std::env::temp_dir().join(format!("engram-higiene-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let cerrojo = ruta_cerrojo("s1:alert", PREFIJO_CERROJO, &tmp);
        sellar_cerrojo(&cerrojo, ahora_ms());
        let con = contexto(&[("ENGRAM_SESSION_HYGIENE", "1")], &tmp);
        let sin = contexto(&[], &tmp);
        assert!(sesion_cruzo_umbral(&con, Some("s1")));
        assert!(!sesion_cruzo_umbral(&con, Some("s2")));
        assert!(!sesion_cruzo_umbral(&con, Some("")));
        assert!(!sesion_cruzo_umbral(&con, None));
        assert!(!sesion_cruzo_umbral(&sin, Some("s1")), "sin el interruptor");
        let _ = std::fs::remove_file(&cerrojo);
        let _ = std::fs::remove_dir(&tmp);
    }

    #[test]
    fn tokens_por_tamano_con_redondeo_de_javascript() {
        let tmp = std::env::temp_dir().join(format!("engram-tokens-{}.jsonl", std::process::id()));
        std::fs::write(&tmp, vec![b'x'; 3902]).unwrap();
        assert_eq!(tokens_estimados(&tmp), Some(976.0), "975,5 sube");
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(tokens_estimados(&tmp), None);
    }
}
