//! Perfil de la memoria mal guardada y su clasificación POR FILA (puro: sin base de datos).
//!
//! Qué es un candidato (heurística de precisión, cero-LLM, solo texto): un Spark casa si su
//! trigger EMPIEZA por un marcador de handoff, su lesson trae un marcador de trabajo sin cerrar o
//! su topic termina en `-handoff`. Los patrones son deliberadamente estrechos (precisión sobre
//! cobertura: borrar es irreversible): «PENDIENTE» solo en mayúsculas y los demás son frases
//! hechas, no términos genéricos. Es la PUERTA; el DESTINO lo decide [`clasificar`].
//!
//! Tres destinos: `handoff` (volcado de ESTADO de sesión y fresco), `retirar` (el mismo perfil pero
//! rancio: convertirlo fabricaría un handoff con `updated_at` fresco que el arranque inyectaría
//! como «sesión anterior» siendo estado de hace semanas: mentiría) y `pendiente` (acción diferida,
//! el resto).
//!
//! Las expresiones son las de Node, con el motor de [`crate::regex`] (semántica de JavaScript: el
//! `\b` solo reconoce ASCII, así que tras una vocal acentuada no hay frontera; se conserva).

use std::sync::OnceLock;

use super::{MotivoRetiro, Propuesta, PropuestaHandoff, PropuestaPendiente, PropuestaRetiro};
use crate::almacen::pendientes::handoff::DETALLE_MAX;
use crate::compat_js::{cortar_utf16, longitud_utf16, recortar_js};
use crate::regex::Regex;

// Los topes de la pendiente los posee `pendientes`: si el alta cambia el suyo y la cosecha
// conservase una copia, `insertar_pendiente` volvería a abortar el lote entero.
pub(super) use crate::almacen::pendientes::LESSON_MAX as LESSON_PENDIENTE_MAX;
use crate::almacen::pendientes::TRIGGER_MAX as ACCION_MAX;

/// Lo que el perfil necesita de una fila.
pub(super) struct Fila<'a> {
    pub trigger: &'a str,
    pub lesson: &'a str,
    pub topic: &'a str,
    pub ambito: Option<&'a str>,
    pub creada: i64,
}

fn disparador() -> Option<&'static Regex> {
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    Regex::constante(
        &R,
        r"^\s*(retomar|continuar|al volver|siguiente sesión|próxima sesión|la próxima sesión)\b",
        "i",
    )
}

/// Marcadores de trabajo sin cerrar en la lesson, en el orden de Node.
fn marcadores_de_leccion() -> [Option<&'static Regex>; 5] {
    static A: OnceLock<Option<Regex>> = OnceLock::new();
    static B: OnceLock<Option<Regex>> = OnceLock::new();
    static C: OnceLock<Option<Regex>> = OnceLock::new();
    static D: OnceLock<Option<Regex>> = OnceLock::new();
    static E: OnceLock<Option<Regex>> = OnceLock::new();
    [
        Regex::constante(&A, r"\bPENDIENTE\b", ""),
        Regex::constante(
            &B,
            r"pendiente de (publicar|firmar|implementar|hacer|cerrar)",
            "i",
        ),
        Regex::constante(&C, r"siguiente paso\s*:", "i"),
        Regex::constante(&D, r"\bsin publicar\b", "i"),
        Regex::constante(&E, r"\bfalta(n)? (por |que )", "i"),
    ]
}

fn tema_handoff() -> Option<&'static Regex> {
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    Regex::constante(&R, r"-handoff$", "i")
}

/// Marcadores de fecha u hora: solo PROPONEN `cue time`, nunca se convierten a ms (eso lo firma
/// el dueño).
fn pista_de_fecha() -> Option<&'static Regex> {
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    Regex::constante(
        &R,
        r"\b\d{4}-\d{2}-\d{2}\b|\b\d{1,2}[:h]\d{2}\b|\b\d{1,2} de (enero|febrero|marzo|abril|mayo|junio|julio|agosto|septiembre|octubre|noviembre|diciembre)\b|\b(hoy|mañana|pasado mañana)\b|\b(lunes|martes|miércoles|jueves|viernes|sábado|domingo)\b",
        "i",
    )
}

/// 2ª persona del destello-ESTADO («Retomas la migración…»): distinto del imperativo «Retomar»,
/// que es una acción que el dueño se manda y va al carril de pendientes.
fn trigger_de_estado() -> Option<&'static Regex> {
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    Regex::constante(&R, r"^\s*retomas\b", "i")
}

/// Marcador de ESTADO de sesión en la lesson: frases hechas de «foto de la sesión».
fn marcador_de_estado() -> Option<&'static Regex> {
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    Regex::constante(
        &R,
        r"\b(sesión cerrada|quedamos en|estado:|decisiones( importantes)?:|resumen de (la )?sesión)\b",
        "i",
    )
}

fn prefijo_de_handoff() -> Option<&'static Regex> {
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    Regex::constante(
        &R,
        r"^\s*(al volver|siguiente sesión|próxima sesión|la próxima sesión)\s*[,:]?\s*",
        "i",
    )
}

/// Una expresión que no compila o agota su presupuesto cuenta como «no casa»: es el criterio de
/// todos los usos constantes del motor de expresiones (sus pruebas descartan lo primero).
fn casa(re: Option<&Regex>, texto: &str) -> bool {
    re.is_some_and(|r| r.coincide(texto).unwrap_or(false))
}

/// ¿Encaja el perfil de memoria mal guardada? Es la puerta de entrada de la cosecha.
pub(super) fn parece_pendiente(f: &Fila<'_>) -> bool {
    if casa(disparador(), f.trigger) || casa(tema_handoff(), f.topic) {
        return true;
    }
    if marcadores_de_leccion().iter().any(|re| casa(*re, f.lesson)) {
        return true;
    }
    // El perfil handoff-estado también es memoria mal guardada aunque el imperativo no aparezca:
    // si no entrara por aquí, `clasificar` nunca lo vería y el legado handoff no se drenaría.
    senal_de_estado(f).is_some()
}

/// ¿Casa el perfil HANDOFF-ESTADO y por qué señal? Cualquiera basta; el orden es el de prioridad
/// del texto devuelto: topic `-handoff`, trigger «retomas…» o lesson de más de 500 caracteres con
/// marcador de estado (una lección corta que mencione «estado:» de pasada no es un volcado).
pub(super) fn senal_de_estado(f: &Fila<'_>) -> Option<&'static str> {
    if casa(tema_handoff(), f.topic) {
        return Some("topic «-handoff»");
    }
    if casa(trigger_de_estado(), f.trigger) {
        return Some("trigger «retomas…»");
    }
    if longitud_utf16(f.lesson) > 500 && casa(marcador_de_estado(), f.lesson) {
        return Some("lesson-estado (>500 chars)");
    }
    None
}

/// Destila la acción imperativa del trigger: sin los prefijos de handoff («Al volver, »),
/// primera letra en mayúscula y a lo sumo 150 unidades UTF-16. «Retomar»/«Continuar» ya son
/// imperativos y se conservan.
pub(super) fn destilar_accion(trigger: &str) -> String {
    let t = recortar_js(trigger);
    let sin_prefijo = match prefijo_de_handoff().and_then(|r| r.buscar(t).ok().flatten()) {
        Some(m) => &t[m.fin()..],
        None => t,
    };
    let a = recortar_js(sin_prefijo);
    let mut chars = a.chars();
    let capitalizada = match chars.next() {
        // `a[0].toUpperCase()` actúa sobre una unidad UTF-16: una letra de fuera del plano básico
        // (media pareja de sustitutos) no cambia.
        Some(c) if c.len_utf16() == 1 => format!("{}{}", c.to_uppercase(), chars.as_str()),
        _ => a.to_owned(),
    };
    cortar_utf16(&capitalizada, 0, ACCION_MAX).to_owned()
}

/// Propone la conversión a PENDIENTE: `cue time` solo si el texto trae una fecha u hora clara.
pub(super) fn proponer_pendiente(f: &Fila<'_>) -> PropuestaPendiente {
    let texto = format!("{} {}", f.trigger, f.lesson);
    let pista = pista_de_fecha()
        .and_then(|r| r.buscar(&texto).ok().flatten())
        .map(|m| m.texto().to_owned());
    PropuestaPendiente {
        senal: None,
        forzada: false,
        accion: destilar_accion(f.trigger),
        cue: if pista.is_some() { "time" } else { "event" },
        ambito: f.ambito.map(str::to_owned),
        pista_fecha: pista,
        // Los handoff (candidato típico) casi siempre pasan de 500: se avisa y se trunca al
        // aplicar, no se revienta el lote.
        leccion_recortada: longitud_utf16(f.lesson) > LESSON_PENDIENTE_MAX,
    }
}

/// Propone la conversión a HANDOFF: resumen = acción destilada, detalle = lesson recortada al tope
/// del handoff con elipsis (la elipsis cuenta 1: `max - 1` unidades más ella son `max` exactos y no
/// rebasan la validación del alta, que aborta si el detalle lo supera).
pub(super) fn proponer_handoff(f: &Fila<'_>, edad_ms: f64) -> PropuestaHandoff {
    let recortado = longitud_utf16(f.lesson) > DETALLE_MAX;
    let detalle = if recortado {
        format!("{}…", cortar_utf16(f.lesson, 0, DETALLE_MAX - 1))
    } else {
        f.lesson.to_owned()
    };
    PropuestaHandoff {
        senal: None,
        forzada: false,
        edad_ms,
        resumen: destilar_accion(f.trigger),
        detalle,
        detalle_recortado: recortado,
        ambito: f.ambito.map(str::to_owned),
    }
}

/// Clasifica una fila (puro por fila: no conoce el conjunto ni los handoffs vivos, así que NO
/// decide la guarda del slot único). La edad se mide sobre `created_at`: es la vejez del
/// CONTENIDO lo que decide si mentiría como «sesión anterior».
pub(super) fn clasificar(f: &Fila<'_>, ahora: i64, ttl_ms: f64) -> Propuesta {
    let Some(senal) = senal_de_estado(f) else {
        return Propuesta::Pendiente(proponer_pendiente(f));
    };
    let edad = ahora.saturating_sub(f.creada) as f64;
    if edad < ttl_ms {
        return Propuesta::Handoff(PropuestaHandoff {
            senal: Some(senal.to_owned()),
            ..proponer_handoff(f, edad)
        });
    }
    // Rancio: convertirlo fabricaría estado fresco falso.
    Propuesta::Retirar(PropuestaRetiro {
        motivo: MotivoRetiro::Rancio,
        senal: Some(senal.to_owned()),
        edad_ms: edad,
        ambito: f.ambito.map(str::to_owned),
    })
}
