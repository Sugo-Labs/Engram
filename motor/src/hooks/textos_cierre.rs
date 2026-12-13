//! Textos literales del cierre de turno y de la compactación (porte de `AgentOutputHandler.js`
//! y de `hook-precompact.js`).
//!
//! Por qué un módulo aparte: son datos de más de dos mil caracteres que el cliente lee como
//! instrucciones y que no deben cambiar ni un carácter (la especificación fija su huella
//! SHA-256, y una prueba la comprueba). Separarlos de la lógica evita que una edición del
//! código toque por accidente el texto y deja `stop.rs` legible.
//!
//! Puerta pública: [`CUERPO_EVALUACION`], [`SALIDA_CLAUDE_CODE`], [`NO_REPETIR`],
//! [`HANDOFF_NUDGE`], [`HIGIENE_HANDOFF`], [`INSTRUCCIONES_COMPACTACION`], [`recordatorio_claude_code`],
//! [`SALIDA_ANTIGRAVITY`], [`recordatorio_antigravity`].

/// Cuerpo común del recordatorio: la evaluación en sí (termómetro de utilidad y captura).
pub const CUERPO_EVALUACION: &str = "[SUGO Engram — cierre de turno] Mantenimiento interno INVISIBLE para el usuario. Evalúa EN SILENCIO dos cosas antes de cerrar:\n\n(1) TERMÓMETRO DE UTILIDAD (mark_useful): de los Sparks que el hook te inyectó ESTE turno, ¿cuáles USASTE de verdad (te apoyaste en su lección, citaste o derivaste una decisión de ella), no solo aparecieron? Invoca `mark_useful` sobre esos ids — SIN pedir OK (es la señal de refresco N2, NO contamina el corpus): value=+1.0 si fue determinante/citado, +0.5 si contextualizó, +0.1 si útil de pasada; NO marques los que no usaste (ausencia = 0). Si un spark llegó por la VÍA REMOTA / por entidad (lo viste rotulado «↳ vía X» o «asociación remota»), márcalo igual según su utilidad REAL: es la señal que mide si el grafo aporta más allá del coseno. Usa el batch `mark_useful({marks:[{memory_id,value},…]})` si hay varios. Si no usaste ninguno, no marques nada.\n\n(2) CAPTURA: RUTEA ANTES de capturar — cada cosa en su cauce, NO todo es remember: ¿es trabajo A MEDIAS / estado de dónde-lo-dejo → `handoff set`? ¿tarea DIFERIDA que se ejecuta y muere → `pending add`? ¿regla de comportamiento del usuario → `set_preference`? SOLO si es un aprendizaje atómico GENERALIZABLE con evidencia documentada (patrón, decisión de diseño, antipatrón) → `remember`. Criterios del remember: generalizable a sesiones futuras, evidencia real (no profilaxis), no duplicado (recall previo si dudas). Una tarea o un estado guardados como Spark NO disparan por agenda (recall es PULL por similitud) y acaban en pending-harvest.\n\n";

/// Cómo se cierra en Claude Code: en silencio.
pub const SALIDA_CLAUDE_CODE: &str = "SALIDA OBLIGATORIA — CIERRE MUDO: ejecuta directamente las herramientas que correspondan (o ninguna) y CIERRA SIN ESCRIBIR NI UNA PALABRA al usuario sobre esta evaluación. PROHIBIDO redactar resúmenes del tipo «Cierre evaluado», «Sin marcas», «Marcado #X», «Termómetro/Captura: …» o cualquier justificación: el usuario NO debe ver rastro de este paso. ÚNICA excepción: que la CAPTURA (2) revele algo accionable que el usuario deba saber AHORA; en ese caso, dilo en una frase y nada más.\n\n";

/// Cómo se cierra en Antigravity: con «✓», porque su host rechaza la respuesta vacía (sin texto ni
/// herramientas) y fuerza otra invocación; el silencio total no es posible allí (fix B9 de Node).
pub const SALIDA_ANTIGRAVITY: &str = "SALIDA OBLIGATORIA — CIERRE MÍNIMO: ejecuta directamente las herramientas que correspondan, sin comentar esta evaluación al usuario. Cuando no quede ninguna herramienta por llamar (porque no hacía falta ninguna o porque ya las llamaste), responde ÚNICAMENTE con «✓», ese carácter y nada más: este host rechaza la respuesta vacía (sin texto ni herramientas) y fuerza otra invocación, así que aquí el silencio total no es posible. PROHIBIDO redactar resúmenes del tipo «Cierre evaluado», «Sin marcas», «Marcado #X», «Termómetro/Captura: …» o cualquier justificación: aparte de ese «✓», el usuario NO debe ver rastro de este paso. ÚNICA excepción: que la CAPTURA (2) revele algo accionable que el usuario deba saber AHORA; en ese caso, dilo en una frase y nada más.\n\n";

/// Freno para que el agente no evalúe dos veces en el mismo cierre.
pub const NO_REPETIR: &str = "No repitas esta evaluación si ya la hiciste en este mismo cierre.";

/// Bloque que se añade al recordatorio cuando el usuario se despide: recuerda guardar el handoff.
pub const HANDOFF_NUDGE: &str = "\n\n🤝 CIERRE DE SESIÓN detectado (el usuario se despide / cierra). Antes de terminar, GUARDA EL HANDOFF con `handoff set` (resumen = estado en ≤150 chars; detalle = decisiones + siguiente paso): así la próxima sesión arranca sin reconstruir. NO uses `remember` para esto (el estado de sesión muere al retomarse; un Spark no dispara por agenda) — reserva `remember` para la lección generalizable, si además la hubo.";

/// Línea que se añade cuando la sesión cruzó un umbral de higiene de contexto.
pub const HIGIENE_HANDOFF: &str = "\n\n🧭 Esta sesión cruzó el umbral de higiene de contexto (warn/alert): antes de cerrar, guarda el handoff con `handoff set` (estado + decisiones + siguiente paso) para que la próxima sesión arranque sin reconstruir. NO lo guardes como Spark con `remember` (estado de sesión ≠ lección).";

/// Instrucciones al resumidor de la compactación (texto plano que `PreCompact` escribe en stdout).
pub const INSTRUCCIONES_COMPACTACION: &str = "[SUGO Engram — instrucciones de compactación] El resumen debe preservar SIN pérdida: (1) el estado EXACTO de la tarea en curso (qué está hecho, qué está a medias); (2) las decisiones tomadas con su PORQUÉ; (3) el siguiente paso concreto; (4) los ids de Sparks/memorias citados (#N); (5) las rutas de los ficheros tocados.";

/// Recordatorio completo de Antigravity: cuerpo + salida con «✓» + freno.
pub fn recordatorio_antigravity() -> String {
    [CUERPO_EVALUACION, SALIDA_ANTIGRAVITY, NO_REPETIR].concat()
}

/// Recordatorio completo de Claude Code: cuerpo + salida muda + freno.
pub fn recordatorio_claude_code() -> String {
    [CUERPO_EVALUACION, SALIDA_CLAUDE_CODE, NO_REPETIR].concat()
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::cifra::{hex_codificar, sha256};

    fn huella(t: &str) -> String {
        hex_codificar(&sha256(t.as_bytes()))
    }

    /// Huellas fijadas por la especificación (sin las comillas del literal JSON).
    #[test]
    fn huellas_de_la_especificacion() {
        assert_eq!(
            huella(&recordatorio_claude_code()),
            "140367d424b6348177369a6f05e6d6936db93f28b8791c3fb39a3d50bfb9f3be"
        );
        assert_eq!(
            huella(HANDOFF_NUDGE),
            "28dd5703f3d968bf0e028f638deaf6b7bb60f75413d06c9d75a1bfbd5c60c73c"
        );
        assert_eq!(
            huella(HIGIENE_HANDOFF),
            "a03d26cae917ee090115dd05dbe81d9465a861b7393b546f05090254ed85a1bc"
        );
        assert_eq!(
            huella(INSTRUCCIONES_COMPACTACION),
            "ade6da579decb8068497a9ffa3f27bccf6ec54073725203a645b21b1a780adc3"
        );
    }
}
