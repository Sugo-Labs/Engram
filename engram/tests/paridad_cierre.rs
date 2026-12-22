//! Vectores de la tercera tanda de hooks (`stop`, `precompact`, `session-end`) y de la línea de
//! estado (`engram statusline`): el ejecutable de Rust frente a las salidas guardadas.
//!
//! Por hook, los vectores FIJOS (`<hook>.json`) y los AL AZAR de semilla fija (`<hook>-azar.json`),
//! cuya salida esperada fue la de los guiones de Node antes de borrarlos. Donde un caso al azar
//! caía en la divergencia D-6 (corte del extracto de `stop` entre las mitades de un emoji) el vector
//! guarda la salida de Rust. Además: los transcripts ENORMES (varios MB), que no se guardan (pesarían
//! lo mismo en el repositorio) y se construyen aquí con la salida que fija su construcción, y la
//! divergencia D-6 fijada con valores a mano.
//!
//! DIFERENCIA DELIBERADA CON NODE (`stop`): la sonda busca cada señal solo en su fuente (la
//! corrección y la prohibición, en el mensaje del usuario; el resto, en la prosa del asistente), el cierre no repite la evaluación de un
//! mismo extracto en una sesión (deja un fichero de huella junto al cerrojo) y no hay aviso de
//! higiene de contexto. Los vectores afectados se editaron a mano y se retiraron los `higiene_*`.
//!
//! Los casos `senal_correccion*` y `senal_prohibicion*` dicen la frase en boca del asistente y
//! cierran libres; `senal_en_el_prompt_del_usuario` la dice el usuario y bloquea.
//!
//! DIFERENCIA DELIBERADA CON NODE (`stop`): el termómetro pregunta por los Sparks que el modelo trajo con `recall`, porque ningún gancho los inyecta por turno. Los vectores `stop*.json` se editaron a propósito en esa frase; NO se regeneran.
//!
//! DIFERENCIA DELIBERADA CON NODE (`precompact`): la línea del registro no lleva el tamaño estimado
//! del transcript, que nadie lee. Los vectores `precompact*.json` se editaron a propósito en esa
//! línea; NO se regeneran.
//!
//! DIFERENCIA DELIBERADA CON NODE (`session-end`): el gancho ya no anota el cierre en el registro. Los vectores `session-end*.json` se editaron a propósito quitando esa línea; NO se regeneran.
//!
//! DIFERENCIA DELIBERADA CON NODE (`stop`, negación): «no está mal» no es una corrección del usuario.
//!
//! DIFERENCIA DELIBERADA CON NODE (`stop`, pendientes): si el turno usó algo que no es de solo lectura
//! ni de Engram, la evaluación acaba con la línea de los pendientes cumplidos. El vector `azar_26` se
//! editó a propósito en ese final; NO se regenera.

mod paridad;

use paridad::enormes::{a, enormes_statusline, enormes_stop, u};
use paridad::{ejecutar, vectores_de, vectores_en, Caso};
use std::time::{Duration, Instant};

#[test]
fn vectores_stop() {
    vectores_de("stop", 120);
}

#[test]
fn vectores_precompact() {
    vectores_de("precompact", 60);
}

#[test]
fn vectores_session_end() {
    vectores_de("session-end", 45);
}

#[test]
fn vectores_statusline() {
    vectores_de("statusline", 60);
}

#[test]
fn vectores_al_azar() {
    for hook in ["stop", "precompact", "session-end", "statusline"] {
        vectores_en(hook, &format!("{hook}-azar"), 30);
    }
}

/// Los transcripts enormes se reproducen con la salida que fija su construcción y un tiempo acotado.
/// El tope (60 s) cubre los TRES procesos de la prueba en una máquina cargada, no el plazo de 10 s
/// que Claude Code da a un `stop` suelto: solo caza una lectura que se dispara, no mide el plazo.
#[test]
fn enormes_con_su_salida_conocida() {
    let ini = Instant::now();
    let casos = enormes_stop();
    let con_senal = ejecutar(&casos[0]);
    let con_recall = ejecutar(&casos[1]);
    assert!(con_senal.llamadas[0].stdout.contains("causa-raíz"));
    assert!(con_senal.llamadas[0]
        .stdout
        .starts_with("{\"decision\":\"block\""));
    assert!(con_recall.llamadas[0].stdout.contains("mark_useful"));
    assert!(!con_recall.llamadas[0].stdout.contains("SEÑALES"));
    let linea = ejecutar(&enormes_statusline()[0]);
    assert!(linea.llamadas[0].stdout.starts_with("🧠 SLE "));
    assert!(linea.llamadas[0].stdout.ends_with(" recalls\n"));
    assert!(
        ini.elapsed() < Duration::from_secs(60),
        "los transcripts enormes tardan demasiado: {:?}",
        ini.elapsed()
    );
}

/// DIVERGENCIA CONOCIDA y aceptada (decisión D-6): si el extracto de la sonda cae entre las
/// mitades de un emoji, Node dejaba un sustituto suelto (que `JSON.stringify` escribe como
/// `\ud83d`) y Rust corta una unidad antes, de modo que el emoji queda fuera por el final y
/// entero por el comienzo. Se comprueba la salida de Rust con valores calculados a mano.
#[test]
fn divergencia_conocida_d6_extracto_con_emoji_partido() {
    let transcript = |prosa: &str| [u("p"), a(prosa, &[])].join("\n");
    let caso = |nombre: &str, prosa: &str| {
        Caso::nuevo("stop", nombre, "{\"transcript_path\":\"{CAJON}/t.jsonl\"}")
            .en_cajon("t.jsonl", &transcript(prosa))
    };
    // La prosa del turno es «p» + salto + respuesta: 2 unidades de prefijo. Radio de 90 unidades.
    // FINAL: señal en el índice 2; el límite final cae en la unidad 92. «causa raíz » ocupa 11
    // unidades (2..13) y 78 «x» llegan a la 91, donde empieza el emoji: el corte lo parte, y Rust
    // lo deja fuera (Node dejaba el alto suelto antes de «…»»).
    let fin = ejecutar(&caso(
        "fin_partido",
        &format!("causa raíz {}😀 colofón", "x".repeat(78)),
    ));
    let r = &fin.llamadas[0].stdout;
    assert!(
        !r.contains("\\ud8"),
        "Rust no puede emitir sustitutos sueltos: {r}"
    );
    assert!(
        r.contains("…»"),
        "el extracto debe terminar en elipsis: {r}"
    );
    assert!(!r.contains('😀'), "el emoji queda fuera por el final: {r}");
    // COMIENZO: señal en el índice 100 (2 de prefijo + 7 «a» + emoji en 9..11 + 89 «z»); la
    // ventana empieza en la unidad 10, entre las mitades del emoji: Rust lo mete entero (Node
    // empezaba con el bajo suelto).
    let inicio = ejecutar(&caso(
        "inicio_partido",
        &format!("{}😀{}causa raíz fin", "a".repeat(7), "z".repeat(89)),
    ));
    let r = &inicio.llamadas[0].stdout;
    assert!(
        !r.contains("\\ud"),
        "Rust no puede emitir sustitutos sueltos: {r}"
    );
    assert!(
        r.contains("«…😀z"),
        "el emoji entra entero por el comienzo: {r}"
    );
}
