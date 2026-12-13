#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Prueba DIFERENCIAL del protocolo de la colmena (`motor::colmena::protocolo`) contra
//! `src/hive-protocol.js` REAL. Puente temporal (etapa 5).
//!
//! `tests/datos/gen_colmena_protocolo.mjs` importa el módulo de Node y guarda en
//! `colmena_protocolo_node.json` (en git) las constantes del contrato y miles de casos de semilla
//! fija de `parseMessage`, `makeMessage` + `encode` y `sameEmbeddingSpace`, además de las esquinas
//! de `tests/hive-protocol.test.js` (tipos raros, `payload` lista o escalar, `id` nulo, `v` no
//! textual, JSON raro, bytes UTF-8 inválidos). Aquí se reproduce cada caso y se compara el
//! resultado (o el texto del error) al byte.
//!
//! Desde el contrato 0.6.0 Rust y Node DIVERGEN a propósito (el espejo de Node no se toca, 5.6 de
//! la especificación del relé): Rust retiró `rtc_*`, `deliver` y `endorse` y añadió `challenge`,
//! `relay` y `relay_error`, y su versión es la 0.6.0. Lo que sigue valiendo contra Node es todo lo
//! demás: los once tipos comunes, el sobre, los rechazos y las constantes de plazo. Los casos de
//! Node con un tipo retirado se comprueban contra lo que Rust DEBE hacer (rechazarlos como
//! desconocidos); lo nuevo no tiene gemelo en Node y lo cubren las pruebas con vectores escritos a
//! mano de `colmena::protocolo`.

use engram_motor::colmena::protocolo::{
    construir_sobre, leer_sobre, leer_sobre_de_bytes, mismo_espacio_de_embeddings, CodigoDeCierre,
    CodigoDeRechazo, TipoMensaje, CICLOS_DE_SILENCIO, LATIDO, MARGEN_DE_REAUTENTICACION,
    TOLERANCIA_DE_RELOJ, VENTANA_DE_AVAL, VERSION_DEL_PROTOCOLO,
};
use engram_motor::json::{escribir, leer, Objeto, Valor};
use std::path::Path;

/// Tipos que Node todavía tiene y Rust retiró en 0.6.0 (5.6 de la especificación del relé).
const RETIRADOS: [&str; 6] = [
    "rtc_offer",
    "rtc_answer",
    "rtc_ice",
    "rtc_reject",
    "deliver",
    "endorse",
];

/// Tipos que Rust añadió en 0.6.0 y Node no conoce.
const NUEVOS: [&str; 3] = ["challenge", "relay", "relay_error"];

/// La versión que Node guarda en el JSON de referencia: su espejo sigue en 0.5.0.
const VERSION_DE_NODE: &str = "0.5.0";

fn es_retirado(tipo: &str) -> bool {
    RETIRADOS.contains(&tipo)
}

/// El texto del `type` de un sobre de entrada, si el JSON es un objeto con `type` textual.
fn tipo_de_la_entrada(entrada: &Valor) -> Option<String> {
    let crudo = match entrada {
        Valor::Texto(t) => t.clone(),
        otro => {
            let hex = texto(otro, "hex");
            let bytes: Vec<u8> = (0..hex.len() / 2)
                .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
                .collect();
            String::from_utf8_lossy(&bytes).into_owned()
        }
    };
    leer(&crudo)
        .ok()?
        .campo("type")
        .and_then(Valor::como_texto)
        .map(str::to_string)
}

/// La `v` que un sobre de entrada declara por escrito, si es texto.
fn version_declarada(entrada: &Valor) -> Option<String> {
    let Valor::Texto(crudo) = entrada else {
        return None;
    };
    leer(crudo)
        .ok()?
        .campo("v")
        .and_then(Valor::como_texto)
        .map(str::to_string)
}

fn referencia() -> Valor {
    let ruta =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/datos/colmena_protocolo_node.json");
    let texto = std::fs::read_to_string(&ruta).unwrap_or_else(|e| {
        panic!(
            "falta {} (node motor/tests/datos/gen_colmena_protocolo.mjs > ...): {e}",
            ruta.display()
        )
    });
    leer(&texto).unwrap()
}

fn lista<'a>(v: &'a Valor, campo: &str) -> &'a [Valor] {
    v.campo(campo).and_then(Valor::como_lista).unwrap()
}

fn texto<'a>(v: &'a Valor, campo: &str) -> &'a str {
    v.campo(campo).and_then(Valor::como_texto).unwrap()
}

fn numero(v: &Valor, campo: &str) -> f64 {
    v.campo(campo).and_then(Valor::como_numero).unwrap()
}

/// Un campo que el generador guarda como JSON ya serializado (o `null` si no existía).
fn serializado(v: &Valor, campo: &str) -> Option<Valor> {
    v.campo(campo)
        .and_then(Valor::como_texto)
        .map(|t| leer(t).unwrap())
}

#[test]
fn constantes_como_hive_protocol() {
    let r = referencia();
    let c = r.campo("constantes").unwrap();
    // Divergencia a propósito: Node sigue en 0.5.0 y Rust en 0.6.0.
    assert_eq!(texto(c, "version"), VERSION_DE_NODE);
    assert_eq!(VERSION_DEL_PROTOCOLO, "0.6.0");
    // Los tipos comunes, en el orden de `Object.values(MSG)`: los de Rust sin los nuevos son los
    // de Node sin los retirados.
    let de_node: Vec<&str> = c
        .campo("mensajes")
        .and_then(Valor::como_objeto)
        .unwrap()
        .iter()
        .map(|(_, v)| v.como_texto().unwrap())
        .collect();
    assert_eq!(de_node.len(), 17);
    let comunes_de_node: Vec<&str> = de_node
        .iter()
        .copied()
        .filter(|t| !es_retirado(t))
        .collect();
    let comunes_nuestros: Vec<&str> = TipoMensaje::TODOS
        .iter()
        .map(|t| t.como_texto())
        .filter(|t| !NUEVOS.contains(t))
        .collect();
    assert_eq!(comunes_nuestros, comunes_de_node);
    // Y lo retirado y lo nuevo es EXACTAMENTE lo que dice la especificación.
    for retirado in RETIRADOS {
        assert!(de_node.contains(&retirado), "{retirado} ya no está en Node");
        assert_eq!(TipoMensaje::desde_texto(retirado), None);
    }
    for nuevo in NUEVOS {
        assert!(!de_node.contains(&nuevo), "{nuevo} ya existe en Node");
        assert!(TipoMensaje::desde_texto(nuevo).is_some());
    }
    assert_eq!(TipoMensaje::TODOS.len(), 14);
    let rechazo = c.campo("rechazo").unwrap();
    assert_eq!(
        CodigoDeRechazo::CarnetCaducado.como_texto(),
        texto(rechazo, "CARNET_CADUCADO")
    );
    let cierre = c.campo("cierre").unwrap();
    let motivos = c.campo("cierre_motivo").unwrap();
    for (codigo, nombre) in [
        (CodigoDeCierre::CarnetCaducado, "CARNET_CADUCADO"),
        (CodigoDeCierre::Revocado, "REVOCADO"),
    ] {
        let n = numero(cierre, nombre);
        assert_eq!(f64::from(codigo.como_codigo()), n);
        assert_eq!(CodigoDeCierre::desde_codigo(n as u16), Some(codigo));
        assert_eq!(codigo.motivo(), texto(motivos, &(n as u64).to_string()));
    }
    assert_eq!(
        TOLERANCIA_DE_RELOJ.as_secs() as f64,
        numero(c, "tolerancia_reloj_s")
    );
    assert_eq!(
        MARGEN_DE_REAUTENTICACION.as_millis() as f64,
        numero(c, "margen_reauth_ms")
    );
    assert_eq!(LATIDO.as_millis() as f64, numero(c, "latido_ms"));
    assert_eq!(
        VENTANA_DE_AVAL.as_millis() as f64,
        numero(c, "ventana_aval_ms")
    );
    assert_eq!(f64::from(CICLOS_DE_SILENCIO), numero(c, "ciclos_silencio"));
}

#[test]
fn leer_sobre_como_parse_message() {
    let r = referencia();
    let casos = lista(&r, "lecturas");
    let (mut validas, mut rechazadas, mut retirados) = (0, 0, 0);
    for caso in casos {
        let entrada = caso.campo("entrada").unwrap();
        let resultado = match entrada {
            Valor::Texto(t) => leer_sobre(t),
            otro => {
                let hex = texto(otro, "hex");
                let bytes: Vec<u8> = (0..hex.len() / 2)
                    .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
                    .collect();
                leer_sobre_de_bytes(&bytes)
            }
        };
        let que = format!("{entrada:?}");
        // Un tipo retirado: Node pasa la comprobación del tipo y Rust DEBE rechazarlo como
        // desconocido (el error de la carga, que Node comprueba después, no se compara).
        if let Some(tipo) = tipo_de_la_entrada(entrada).filter(|t| es_retirado(t)) {
            let pasa_el_tipo_en_node = caso.campo("ok").is_some()
                || caso
                    .campo("error")
                    .and_then(Valor::como_texto)
                    .is_some_and(|m| m == "protocol.parseMessage: falta payload");
            if pasa_el_tipo_en_node {
                assert_eq!(
                    resultado.unwrap_err().to_string(),
                    format!("protocol.parseMessage: tipo desconocido \"{tipo}\""),
                    "{que}"
                );
                retirados += 1;
                continue;
            }
        }
        match (caso.campo("ok"), caso.campo("error")) {
            (Some(ok), None) => {
                let s =
                    resultado.unwrap_or_else(|e| panic!("{que}: Node lo acepta y Rust no: {e}"));
                // Sin `v` textual Node pone SU versión y Rust la suya.
                let v_esperada =
                    version_declarada(entrada).unwrap_or_else(|| VERSION_DEL_PROTOCOLO.to_string());
                if version_declarada(entrada).is_none() {
                    assert_eq!(texto(ok, "v"), VERSION_DE_NODE, "v de Node en {que}");
                }
                assert_eq!(s.version, v_esperada, "v de {que}");
                assert_eq!(s.tipo.como_texto(), texto(ok, "type"), "type de {que}");
                assert_eq!(
                    s.id.is_some(),
                    ok.campo("id_presente")
                        .and_then(Valor::como_booleano)
                        .unwrap(),
                    "id presente de {que}"
                );
                assert_eq!(s.id, serializado(ok, "id"), "id de {que}");
                assert_eq!(
                    escribir(&s.payload).unwrap(),
                    texto(ok, "payload"),
                    "payload de {que}"
                );
                validas += 1;
            }
            (None, Some(mensaje)) => {
                let e = resultado.expect_err(&que);
                assert_eq!(
                    e.to_string(),
                    mensaje.como_texto().unwrap(),
                    "error de {que}"
                );
                rechazadas += 1;
            }
            _ => panic!("caso mal formado: {que}"),
        }
    }
    eprintln!(
        "{validas} lecturas válidas y {rechazadas} rechazadas iguales a Node; {retirados} con un tipo retirado, rechazadas por Rust"
    );
    assert!(validas >= 1000 && rechazadas >= 1000 && retirados >= 300);
}

#[test]
fn construir_sobre_como_make_message() {
    let r = referencia();
    let casos = lista(&r, "construcciones");
    let (mut hechas, mut rechazadas, mut retirados) = (0, 0, 0);
    for caso in casos {
        let tipo = texto(caso, "tipo");
        // Un `payload` ausente del guion es `undefined` en Node: toma el `{}` por defecto.
        let payload = serializado(caso, "payload").unwrap_or_else(|| Valor::Objeto(Objeto::new()));
        let id = if caso
            .campo("id_presente")
            .and_then(Valor::como_booleano)
            .unwrap()
        {
            Some(serializado(caso, "id").unwrap_or(Valor::Nulo))
        } else {
            None
        };
        let que = format!("{tipo:?} {payload:?} {id:?}");
        let resultado = construir_sobre(tipo, payload, id);
        if es_retirado(tipo) {
            // Node construye el sobre y Rust no conoce el tipo.
            assert_eq!(
                resultado.unwrap_err().to_string(),
                format!("protocol.makeMessage: tipo desconocido \"{tipo}\""),
                "{que}"
            );
            assert_eq!(TipoMensaje::desde_texto(tipo), None, "{que}");
            retirados += 1;
            continue;
        }
        match resultado {
            Ok(sobre) => {
                // Node escribe su versión (0.5.0) y Rust la suya: lo único que difiere.
                let de_node = texto(caso, "ok").replacen(
                    &format!(r#"{{"v":"{VERSION_DE_NODE}","#),
                    &format!(r#"{{"v":"{VERSION_DEL_PROTOCOLO}","#),
                    1,
                );
                assert_eq!(de_node, sobre.codificar().unwrap(), "{que}");
                hechas += 1;
            }
            Err(e) => {
                assert_eq!(texto(caso, "error"), e.to_string(), "{que}");
                rechazadas += 1;
            }
        }
        assert_eq!(
            caso.campo("conocido")
                .and_then(Valor::como_booleano)
                .unwrap_or(false),
            TipoMensaje::desde_texto(tipo).is_some(),
            "isKnownType de {que}"
        );
    }
    eprintln!(
        "{hechas} sobres construidos y {rechazadas} rechazados iguales a Node; {retirados} con un tipo retirado, rechazados por Rust"
    );
    assert!(hechas >= 1000 && rechazadas >= 100 && retirados >= 300);
}

#[test]
fn mismo_espacio_como_same_embedding_space() {
    let r = referencia();
    let casos = lista(&r, "espacios");
    for caso in casos {
        let (a, b) = (texto(caso, "a"), texto(caso, "b"));
        assert_eq!(
            mismo_espacio_de_embeddings(a, b),
            caso.campo("igual").and_then(Valor::como_booleano).unwrap(),
            "{a:?} frente a {b:?}"
        );
    }
    assert_eq!(casos.len(), 81);
}
