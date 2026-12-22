//! Vectores de la primera tanda de hooks (`pretooluse`, `posttooluse`, `posttoolusefailure`,
//! `subagent-stop`, `antigravity-tool`): el ejecutable de Rust frente a las salidas guardadas.
//!
//! Por hook: los vectores FIJOS (`<hook>.json`) y los AL AZAR de semilla fija (`<hook>-azar.json`),
//! cuya salida esperada fue la de los guiones de Node antes de borrarlos (0 diferencias en la última
//! pasada en vivo). Más las dos divergencias conocidas con Node, fijadas con su valor de Rust, y las
//! huellas de los textos de la especificación.
//!
//! DIFERENCIA DELIBERADA CON NODE (cierre de subagente): `subagent-stop` ya no inyecta la petición de
//! cosecha ni sella el cerrojo anti-bucle (la petición viaja en el arranque del subagente). Los
//! vectores `subagent-stop*` se editaron a propósito: salida `{}`, registro sin `injected`, sin
//! ficheros `engram-subagent-stop-*.lock` y sin los casos `previo_*` (probaban el cerrojo). Regenerarlos
//! desde Node perdería el cambio.
//!
//! DIFERENCIA DELIBERADA CON NODE (genoma 1.29): el genoma suma el reflejo adn-039 y las referencias adn-024, adn-025, adn-026 y adn-040. El bloque de reflejos de `user-prompt-reales.json` se editó a propósito; NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE (genoma 1.30): el genoma suma el reflejo adn-041 y adn-038 se acorta. El oráculo se editó a propósito en esos textos; NO se regenera.

mod paridad;

use paridad::{ejecutar, vectores_de, vectores_en, Caso};

#[test]
fn vectores_pretooluse() {
    vectores_de("pretooluse", 50);
}

#[test]
fn vectores_posttooluse() {
    vectores_de("posttooluse", 50);
}

#[test]
fn vectores_posttoolusefailure() {
    vectores_de("posttoolusefailure", 50);
}

#[test]
fn vectores_subagent_stop() {
    vectores_de("subagent-stop", 30);
}

#[test]
fn vectores_antigravity_tool() {
    vectores_de("antigravity-tool", 50);
}

#[test]
fn vectores_al_azar() {
    for hook in [
        "pretooluse",
        "posttooluse",
        "posttoolusefailure",
        "subagent-stop",
        "antigravity-tool",
    ] {
        vectores_en(hook, &format!("{hook}-azar"), 30);
    }
}

/// DIVERGENCIA CONOCIDA y aceptada (límite de profundidad del lector JSON de Rust, 512):
/// un documento anidado más allá lo rechaza Rust y Node lo acepta (inyectaba el tap `adn-036`). Para
/// un hook de Claude Code eso solo cambia el resultado si el documento es una lista profunda en
/// `posttoolusefailure` (patrón `*`): Rust calla. Ningún cliente real envía algo así; la prueba lo
/// fija para que no se pierda de vista.
#[test]
fn divergencia_conocida_profundidad_del_json() {
    let profundo = format!("{}{}", "[".repeat(600), "]".repeat(600));
    let caso = Caso::nuevo("posttoolusefailure", "lista_profunda", &profundo);
    assert_eq!(ejecutar(&caso).llamadas[0].stdout, "{}");
}

/// DIVERGENCIA CONOCIDA y aceptada (decisión D-6, sustitutos UTF-16 sueltos): un `\ud800`
/// sin pareja en un campo que el hook REGISTRA salía como `\ud800` en Node (una cadena de JS
/// puede contener medio emoji) y sale como U+FFFD en Rust (un `String` no puede). El nombre del
/// cerrojo (Node también lo codifica como U+FFFD) y el resto del registro no cambian.
#[test]
fn divergencia_conocida_sustituto_suelto_en_el_registro() {
    let caso = Caso::nuevo(
        "subagent-stop",
        "sustituto_suelto",
        "{\"session_id\":\"\\ud800\",\"agent_id\":\"A1\"}",
    );
    let rust = ejecutar(&caso);
    let canary = rust.ficheros.get("canary.jsonl").unwrap();
    assert!(canary.contains("\"session_id\":\"\u{FFFD}\""), "{canary}");
    assert!(canary.contains("\"type\":\"subagent_stop\""), "{canary}");
}

/// Huellas de los textos de los taps del genoma, tal como las fija la especificación.
#[test]
fn textos_de_la_especificacion_por_huella() {
    use engram_motor::cifra::{hex_codificar, sha256};
    let huella = |t: &str| hex_codificar(&sha256(t.as_bytes()));
    // Textos de los taps del genoma real, con las huellas que fijó la especificación.
    let raiz = paridad::raiz();
    let genoma = engram_motor::hooks::genoma::Genoma::cargar(
        &engram_motor::hooks::genoma::ruta_genoma(&raiz),
    )
    .unwrap();
    for (id, esperada) in [
        (
            "adn-022",
            "e0517642257fd1d8088498c193a13db82d3ba556981a02bdb78f8aa368bed744",
        ),
        (
            "adn-035",
            "f843d31c156e60096d68ccbb5db8bd67be0023254d2426455b9dacd1bc9046cc",
        ),
        (
            "adn-030",
            "6471aa208b0bb1681f3f1fdf264730ba6603139e1980d31160e854edd3ba7df2",
        ),
        (
            "adn-032",
            "487ca82be3689bc43f30e4ceaa5695e6c28e4917e2c75871530606134073864f",
        ),
        (
            "adn-036",
            "1ac78cf83cd74d310e5c0c0abb0ef8ea0a48baa34d383907c010ba700c2e82c6",
        ),
    ] {
        let r = genoma.reflejos.iter().find(|r| r.id == id).unwrap();
        // La especificación da la huella del texto con las comillas JSON ya quitadas.
        assert_eq!(huella(&r.tap), esperada, "{id}");
    }
}
