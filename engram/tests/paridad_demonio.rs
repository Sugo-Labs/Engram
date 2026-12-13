//! Vectores de la segunda tanda de hooks (`oido`, `stopfailure`, `user-prompt`, `subagent-start`,
//! `postmodelswitch`): los que hablan con el demonio por la tubería. Son pruebas de EXTREMO A EXTREMO
//! del ejecutable de Rust contra un demonio, con la salida esperada guardada.
//!
//! Cada caso corre contra su demonio en su cajón: el real de Rust (que arranca el propio hook desde
//! una instalación fabricada en el cajón, D-1) o el falso de `paridad/demonio_falso.rs`, que además
//! registra qué le envía cada hook (los dos eran de Node hasta D-369). Por hook:
//! - los vectores FIJOS (`<hook>.json`) y los AL AZAR de semilla fija (`<hook>-azar.json`), cuya salida
//!   esperada fue la de los guiones de Node antes de borrarlos (0 diferencias en la última pasada);
//! - los LENTOS (`-lentos`: temporizadores de 5 a 30 s, reconexión del oído) y los REALES (`-reales`:
//!   demonio de verdad), también con salida de Node;
//! - los PROPIOS (`-propios`): D-2 y D-3, sin oráculo (Node los resolvía con un modo directo que ya no
//!   existe), con la salida que fijan esas decisiones del traspaso.
//!
//! Las pruebas se SERIALIZAN: cada caso arranca procesos y, en los reales, un demonio que abre su
//! base; varias a la vez comerían el presupuesto de arranque de 3 s del contrato.
//!
//! PRUEBAS LENTAS (`#[ignore]`). Esperan de verdad (temporizadores de 5 a 30 s, reconexión del oído,
//! esperas aleatorias del propio hook) o levantan el demonio real, así que `cargo test` no las
//! ejecuta. Se lanzan a propósito, antes de tocar `motor::tuberia`, `motor::hooks::demonio` o un hook
//! que hable con el demonio, y antes de cada release:
//!
//! ```text
//! cargo test --release -p engram --test paridad_demonio -- --ignored
//! ```
//!
//! o una sola con su nombre (`-- --ignored vectores_lentos_y_reales`).

mod paridad;

use paridad::comun::serie;

/// Reproduce un fichero de vectores bajo la exclusión mutua de este fichero de pruebas.
fn vectores_serie(hook: &str, archivo: &str, minimo: usize) {
    let _x = serie();
    paridad::vectores_en(hook, archivo, minimo);
}

#[test]
fn vectores_oido() {
    vectores_serie("oido", "oido", 55);
}

#[test]
fn vectores_stopfailure() {
    vectores_serie("stopfailure", "stopfailure", 75);
}

#[test]
fn vectores_user_prompt() {
    vectores_serie("user-prompt", "user-prompt", 60);
}

#[test]
fn vectores_subagent_start() {
    vectores_serie("subagent-start", "subagent-start", 60);
}

#[test]
fn vectores_postmodelswitch() {
    vectores_serie("postmodelswitch", "postmodelswitch", 40);
}

/// Los casos al azar de los tres relés (rápidos).
#[test]
fn vectores_al_azar_de_los_reles() {
    for hook in ["user-prompt", "subagent-start", "postmodelswitch"] {
        vectores_serie(hook, &format!("{hook}-azar"), 30);
    }
}

/// Los casos al azar del oído y del hook de límite: esperan de verdad, de ahí `#[ignore]`.
#[test]
#[ignore = "lenta: esperas aleatorias del oído y lecturas repetidas del transcript; ver la cabecera del fichero"]
fn vectores_al_azar_del_toque() {
    for hook in ["oido", "stopfailure"] {
        vectores_serie(hook, &format!("{hook}-azar"), 30);
    }
}

/// Los vectores de los casos REALES y LENTOS: esperan de verdad (temporizadores de 5 a 30 s) o
/// levantan el demonio real.
#[test]
#[ignore = "lenta (~3 min): temporizadores reales y demonio real; ver la cabecera del fichero"]
fn vectores_lentos_y_reales() {
    for (hook, archivo, minimo) in [
        ("user-prompt", "user-prompt-reales", 1),
        ("subagent-start", "subagent-start-reales", 1),
        ("postmodelswitch", "postmodelswitch-reales", 1),
        ("oido", "oido-lentos", 4),
        ("postmodelswitch", "postmodelswitch-lentos", 1),
        ("stopfailure", "stopfailure-lentos", 1),
        ("subagent-start", "subagent-start-lentos", 1),
        ("user-prompt", "user-prompt-lentos", 1),
    ] {
        vectores_serie(hook, archivo, minimo);
    }
}

/// D-2 y D-3: sin demonio (o con `ENGRAM_DAEMON=0`) el hook calla y sale con 0.
#[test]
fn vectores_propios() {
    for (hook, archivo, minimo) in [
        ("user-prompt", "user-prompt-propios", 6),
        ("subagent-start", "subagent-start-propios", 6),
        ("postmodelswitch", "postmodelswitch-propios", 6),
        ("stopfailure", "stopfailure-propios", 1),
    ] {
        vectores_serie(hook, archivo, minimo);
    }
}
