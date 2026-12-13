//! Prueba DIFERENCIAL de `avisos` contra `buildRebrandNotice` de `src/notices.js` de Node
//! (importado en solo lectura): documentos MCP de proyecto y de usuario de todas las formas
//! (ausentes, vacíos, con valores falsos y verdaderos de JavaScript, con la clave vieja y la
//! nueva en distintos ámbitos). Casos fijos de cada rama y miles al azar de semilla fija.
//!
//! Oráculo CONGELADO: `tests/datos/avisos_diferencial_node.json`, grabado el 2026-12-10 con
//! `congelar_llamadas.mjs` (Node 24) a partir de las entradas de esta misma prueba (semilla fija).
//! Ya no lanza `node`; tras borrarlo el JSON se mantiene como los vectores del instalador (D-369):
//! se edita a propósito revisando el diff. Plataforma: independiente.

mod comun;

const ORACULO: &str = "avisos_diferencial_node.json";
/// Tabla única de textos que Rust dice distinto de Node (la misma que usan las pruebas del motor).
#[expect(
    dead_code,
    reason = "cada sitio que incluye la tabla usa solo una de sus dos funciones"
)]
#[path = "../src/herramientas/diferencial/textos.rs"]
mod textos;

use comun::congelado::evaluar_modulo;
use comun::Azar;
use engram_motor::avisos::aviso_de_traspaso;
use engram_motor::json::{Objeto, Valor};

fn t(s: &str) -> Valor {
    Valor::Texto(s.to_string())
}
fn obj(pares: Vec<(&str, Valor)>) -> Valor {
    Valor::Objeto(Objeto::desde_pares(
        pares.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
    ))
}
fn lista<I: IntoIterator<Item = Valor>>(v: I) -> Valor {
    Valor::Lista(v.into_iter().collect())
}

/// Valor de una entrada de servidor: objeto, vacío, y los valores falsos de JavaScript.
fn entrada(a: &mut Azar) -> Valor {
    match a.hasta(8) {
        0 => Valor::Nulo,
        1 => Valor::Booleano(false),
        2 => Valor::Numero(0.0),
        3 => t(""),
        4 => t("x"),
        5 => lista([]),
        6 => Valor::Numero(2.0),
        _ => obj(vec![("command", t("node"))]),
    }
}

/// Documento MCP al azar.
fn documento(a: &mut Azar) -> Valor {
    match a.hasta(10) {
        0 => Valor::Nulo,
        1 => obj(vec![]),
        2 => Valor::Numero(5.0),
        3 => t("texto"),
        4 => lista([]),
        5 => obj(vec![("mcpServers", Valor::Nulo)]),
        6 => obj(vec![("mcpServers", t("x"))]),
        _ => {
            let mut pares = Vec::new();
            if a.chance(70) {
                pares.push(("miura-recall", entrada(a)));
            }
            if a.chance(40) {
                pares.push(("engram", entrada(a)));
            }
            obj(vec![("mcpServers", obj(pares))])
        }
    }
}

#[test]
fn aviso_de_traspaso_igual_que_node() {
    let mut a = Azar::new(0x4E07_1CE5);
    let mut docs: Vec<(Valor, Valor)> = Vec::new();
    for _ in 0..4000 {
        docs.push((documento(&mut a), documento(&mut a)));
    }
    let casos = lista(
        docs.iter()
            .map(|(p, u)| obj(vec![("mcp", p.clone()), ("user", u.clone())])),
    );
    let nodo = evaluar_modulo(
        ORACULO,
        "src/notices.js",
        "return m.buildRebrandNotice(caso.mcp, caso.user);",
        &casos,
    );
    // El aviso de Node manda a `npm run migrate`: Rust dice la orden de `engram` (D-597).
    let nodo = lista(nodo.como_lista().unwrap().iter().map(|v| match v {
        Valor::Texto(t) => Valor::Texto(textos::a_texto_de_rust(t)),
        otro => otro.clone(),
    }));
    let esperado = lista(
        docs.iter()
            .map(|(p, u)| aviso_de_traspaso(Some(p), Some(u)).map_or(Valor::Nulo, Valor::Texto)),
    );
    assert_eq!(nodo, esperado);
    let con_aviso = esperado
        .como_lista()
        .unwrap()
        .iter()
        .filter(|v| !v.es_nulo())
        .count();
    assert!(con_aviso > 200 && con_aviso < 3800, "{con_aviso}");
}
