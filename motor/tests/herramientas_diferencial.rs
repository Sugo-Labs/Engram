//! Prueba DIFERENCIAL de la lista de herramientas MCP del demonio contra Node: lo que Rust sirve por
//! `admin.tools` (`demonio::herramientas::lista`, del fichero incrustado) y lo que carga
//! `src/tools-catalog.js` (`definirHerramientas`, el mismo `recursos/herramientas.json`) tienen que ser
//! el mismo documento, con el mismo orden de claves.
//!
//! Importa porque el fichero es la ÚNICA fuente de los dos demonios (decisión D-23): esta prueba fija
//! que los dos lectores lo interpretan igual y que nadie lo edita a medias (JSON roto, herramienta
//! sin esquema).
//!
//! Oráculo CONGELADO: `tests/datos/herramientas_diferencial_node.json`, grabado el 2026-12-10 con
//! `congelar_llamadas.mjs` (Node 24) a partir de las entradas de esta misma prueba (semilla fija).
//! Ya no lanza `node`; tras borrarlo el JSON se mantiene como los vectores del instalador (D-369):
//! se edita a propósito revisando el diff. Plataforma: independiente.
//!
//! DIFERENCIA DELIBERADA CON NODE desde la 5.1.0 (spec de las capas, criterio 12): el catálogo pasa de 19 a 17 herramientas. `edit_preference` y `delete_preference` se retiran (retocar y retirar son operaciones del plan de `set_preference`) y las descripciones y esquemas de `get_preferences` y `set_preference` se reescriben (capas, repaso, propuesta y confirmación). Las herramientas de preferencias dejan de tener gemelo en Node: el oráculo se editó a propósito en esas entradas, el resto sigue siendo el de Node. NO se regenera desde Node.
//!
//! DIFERENCIA DELIBERADA CON NODE: las descripciones de `health` y `get_adn` citan el genoma donde está, `recursos/adn.json`. El oráculo se editó a propósito en esas dos frases; NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE: las descripciones de `recall` y `mark_useful` no presumen un gancho que inyecte Sparks. El oráculo se editó a propósito en esas dos frases; NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE (guía de preferencias): la descripción de `set_preference` remite a la guía del genoma. El oráculo se editó a propósito en esa frase; NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE (vida de los pendientes): la descripción y los parámetros de `pending` son otros. El oráculo se editó a propósito en esos textos; NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE (lectura por partes): la descripción de `get_preferences` y su parámetro `parte` son nuevos. El oráculo se editó a propósito en esos textos; NO se regenera.

mod comun;

/// Tabla única de textos que Rust dice distinto de Node (la misma que usan las pruebas del motor).
#[expect(
    dead_code,
    reason = "cada sitio que incluye la tabla usa solo una de sus dos funciones"
)]
#[path = "../src/herramientas/diferencial/textos.rs"]
mod textos;

const ORACULO: &str = "herramientas_diferencial_node.json";

use comun::congelado::evaluar_modulo;
use comun::primera_diferencia;
use engram_motor::demonio::herramientas;
use engram_motor::json::{escribir, Valor};

#[test]
fn la_lista_de_rust_y_la_de_node_son_el_mismo_documento() {
    let node = evaluar_modulo(
        ORACULO,
        "src/tools-catalog.js",
        "return m.definirHerramientas();",
        &Valor::Lista(vec![Valor::Nulo]),
    );
    let mut node = node.como_lista().unwrap()[0].clone();
    // D-732: la descripción de `stats` ya no manda a `npm run stats` (fila de la tabla única).
    engram_motor::catalogo::retiradas::a_forma_de_rust(&mut node, &textos::a_texto_de_catalogo);
    let rust = Valor::Lista(herramientas::lista().unwrap().to_vec());
    if let Some(d) = primera_diferencia(&rust, &node) {
        panic!("las listas difieren en {d}");
    }
    assert_eq!(rust, node);
    // Y con el mismo texto serializado (el orden de claves es observable en `admin.tools`).
    assert_eq!(escribir(&rust).unwrap(), escribir(&node).unwrap());
    assert_eq!(rust.como_lista().unwrap().len(), 17);
}
