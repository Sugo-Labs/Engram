//! Prueba DIFERENCIAL de `hooks::perfiles` contra `src/ClientProfiles.js` de Node (importado en
//! solo lectura): la capacidad de cada cliente en cada evento, incluidos los clientes no
//! catalogados (perfil PULL puro) y los eventos que el perfil no menciona. Como los datos son un
//! fichero común a los dos lados, esta prueba fija que los dos lectores lo interpretan igual.
//!
//! Oráculo CONGELADO: `tests/datos/perfiles_diferencial_node.json`, grabado el 2026-12-10 con
//! `congelar_llamadas.mjs` (Node 24) a partir de las entradas de esta misma prueba (semilla fija).
//! Ya no lanza `node`; tras borrarlo el JSON se mantiene como los vectores del instalador (D-369):
//! se edita a propósito revisando el diff. Plataforma: independiente.

mod comun;

const ORACULO: &str = "perfiles_diferencial_node.json";

use comun::congelado::evaluar_modulo;
use engram_motor::hooks::perfiles::{capacidad, Capacidad};
use engram_motor::json::{Objeto, Valor};

fn t(s: &str) -> Valor {
    Valor::Texto(s.to_string())
}
fn obj(pares: Vec<(&str, Valor)>) -> Valor {
    Valor::Objeto(Objeto::desde_pares(
        pares.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
    ))
}

const CLIENTES: &[&str] = &[
    "claude-code",
    "antigravity",
    "vscode",
    "cursor",
    "desconocido",
    "",
    "Claude-Code",
    "constructor",
    "__proto__",
];
const EVENTOS: &[&str] = &[
    "SessionStart",
    "SessionStartCompact",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "Stop",
    "PreCompact",
    "SessionEnd",
    "SubagentStart",
    "EventoInventado",
    "",
];

#[test]
fn capacidades_igual_que_node() {
    let mut casos = Vec::new();
    let mut esperados = Vec::new();
    for c in CLIENTES {
        for e in EVENTOS {
            casos.push(obj(vec![("cliente", t(c)), ("evento", t(e))]));
            esperados.push(match capacidad(c, e) {
                Some(Capacidad::Push) => t("PUSH"),
                Some(Capacidad::Pull) => t("PULL"),
                Some(Capacidad::NoAplica) => t("N/A"),
                Some(Capacidad::Obs) => t("OBS"),
                None => Valor::Nulo,
            });
        }
    }
    // `get(cliente)` en Node devuelve un objeto; un evento ausente es `undefined` y JSON lo
    // convierte en `null`. Con `constructor` o `__proto__` el objeto de perfiles hereda del
    // prototipo: Node no los trata como clientes catalogados al nivel de los datos, pero su
    // `||` los deja pasar; la prueba los incluye para fijar cuál es el comportamiento.
    let nodo = evaluar_modulo(
        ORACULO,
        "src/ClientProfiles.js",
        "const p = new m.ClientProfiles().get(caso.cliente); const v = p[caso.evento]; return typeof v === 'string' ? v : null;",
        &Valor::Lista(casos),
    );
    let mut diferencias = Vec::new();
    for ((c, e), (n, r)) in CLIENTES
        .iter()
        .flat_map(|c| EVENTOS.iter().map(move |e| (c, e)))
        .zip(nodo.como_lista().unwrap().iter().zip(esperados.iter()))
    {
        if n != r {
            diferencias.push(format!("{c:?}/{e:?}: node {n:?} rust {r:?}"));
        }
    }
    // Un cliente con nombre heredado del prototipo de `Object` (`constructor`, `__proto__`) no
    // es un cliente real: Node devuelve ahí una función o el prototipo y ningún texto, y Rust
    // da el perfil PULL puro. Esa es la ÚNICA diferencia tolerada (nadie nombra así a un cliente).
    diferencias.retain(|d| !d.starts_with("\"constructor\"") && !d.starts_with("\"__proto__\""));
    assert!(diferencias.is_empty(), "{diferencias:#?}");
}
