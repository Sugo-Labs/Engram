//! Prueba DIFERENCIAL de `listado` contra `src/list-memories.js` de Node (importado en solo
//! lectura): normalización de argumentos (con y sin envoltorio `options`), proyección de filas
//! (compacta y detallada, valores por defecto de colmena y fechas) y respuesta completa con un
//! almacén falso que devuelve filas fijas y registra los filtros recibidos. Casos fijos de cada
//! rama y miles al azar de semilla fija.
//!
//! Oráculo CONGELADO: `tests/datos/listado_diferencial_node.json`, grabado el 2026-12-10 con
//! `congelar_llamadas.mjs` (Node 24) a partir de las entradas de esta misma prueba (semilla fija).
//! Ya no lanza `node`; tras borrarlo el JSON se mantiene como los vectores del instalador (D-369):
//! se edita a propósito revisando el diff. Plataforma: independiente.

mod comun;

const ORACULO: &str = "listado_diferencial_node.json";

use comun::congelado::evaluar_modulo;
use comun::Azar;
use engram_motor::json::{Objeto, Valor};
use engram_motor::listado::{
    construir_respuesta_de_listado, normalizar_argumentos_de_listado, proyectar_fila_de_listado,
};

const MODULO: &str = "src/list-memories.js";

fn t(s: &str) -> Valor {
    Valor::Texto(s.to_string())
}
fn n(x: f64) -> Valor {
    Valor::Numero(x)
}
fn lista<I: IntoIterator<Item = Valor>>(v: I) -> Valor {
    Valor::Lista(v.into_iter().collect())
}

/// Valor al azar de los que puede traer un argumento o una columna.
fn valor_al_azar(az: &mut Azar) -> Valor {
    match az.hasta(9) {
        0 => Valor::Nulo,
        1 => Valor::Booleano(true),
        2 => Valor::Booleano(false),
        3 => n(az.hasta(50) as f64),
        4 => t(""),
        5 => t(["a", "team", "private", "ñ"][az.hasta(4)]),
        6 => Valor::Lista(vec![n(1.0)]),
        7 => n(0.0),
        _ => t("x"),
    }
}

fn argumentos_al_azar(az: &mut Azar) -> Valor {
    const CLAVES: &[&str] = &[
        "sector",
        "topic",
        "project_scope",
        "visibility",
        "type",
        "limit",
        "offset",
        "include_superseded",
        "only_superseded",
        "verbose",
        "otra",
    ];
    let mut o = Objeto::new();
    for c in CLAVES {
        if az.chance(30) {
            o.insertar(*c, valor_al_azar(az));
        }
    }
    // Con frecuencia, los parámetros van anidados bajo `options` (también como lista o nulo).
    match az.hasta(6) {
        0 | 1 => {
            let mut interior = Objeto::new();
            for c in CLAVES {
                if az.chance(40) {
                    interior.insertar(*c, valor_al_azar(az));
                }
            }
            o.insertar("options", Valor::Objeto(interior));
        }
        2 => o.insertar("options", Valor::Lista(vec![n(1.0)])),
        3 => o.insertar("options", Valor::Nulo),
        _ => {}
    }
    match az.hasta(12) {
        0 => Valor::Nulo,
        1 => t("texto"),
        2 => Valor::Lista(vec![]),
        3 => n(0.0),
        _ => Valor::Objeto(o),
    }
}

fn fila_al_azar(az: &mut Azar) -> Valor {
    let mut o = Objeto::new();
    if az.chance(95) {
        o.insertar("id", n(1.0 + az.hasta(100) as f64));
    }
    for c in [
        "topic",
        "sector",
        "project_scope",
        "trigger",
        "superseded_by",
        "visibility",
        "type",
    ] {
        if az.chance(60) {
            o.insertar(c, valor_al_azar(az));
        }
    }
    let instantes = [
        0.0,
        1.7e12,
        1.790_000_000_123_5e12,
        -1.0e9,
        8.64e15,
        253_402_300_799_999.0,
    ];
    for c in ["created_at", "updated_at"] {
        // Un 3 % sin la fecha: `new Date(undefined)` es inválida y lanza `RangeError`.
        if az.chance(97) {
            o.insertar(c, n(*az.elegir(&instantes)));
        }
    }
    match az.hasta(4) {
        0 => o.insertar("superseded_at", Valor::Nulo),
        1 => o.insertar("superseded_at", n(0.0)),
        2 => o.insertar("superseded_at", n(*az.elegir(&instantes))),
        _ => {}
    }
    for c in ["lesson", "evidence", "source_path", "supersede_reason"] {
        if az.chance(60) {
            o.insertar(c, valor_al_azar(az));
        }
    }
    Valor::Objeto(o)
}

#[test]
fn normalizar_argumentos_como_node() {
    let mut az = Azar::new(0x5EED_0A01);
    let mut casos: Vec<Valor> = (0..5000).map(|_| argumentos_al_azar(&mut az)).collect();
    casos.push(Valor::Booleano(false));
    casos.push(Valor::Booleano(true));
    let esperado = evaluar_modulo(
        ORACULO,
        MODULO,
        "return m.normalizeListArgs(caso);",
        &lista(casos.iter().cloned()),
    );
    let mut con_envoltorio = 0;
    for (c, e) in casos.iter().zip(esperado.como_lista().unwrap()) {
        let propio = normalizar_argumentos_de_listado(c);
        assert_eq!(&propio, e, "normalizeListArgs({c:?})");
        con_envoltorio += usize::from(matches!(c.campo("options"), Some(Valor::Objeto(_))));
    }
    assert!(con_envoltorio > 1000, "{con_envoltorio}");
}

#[test]
fn proyectar_fila_como_node() {
    let mut az = Azar::new(0x5EED_0A02);
    let casos: Vec<(Valor, bool)> = (0..5000)
        .map(|_| (fila_al_azar(&mut az), az.chance(50)))
        .collect();
    let entrada = lista(
        casos
            .iter()
            .map(|(f, v)| lista([f.clone(), Valor::Booleano(*v)])),
    );
    let esperado = evaluar_modulo(
        ORACULO,
        MODULO,
        "try { return { ok: m.projectListRow(caso[0], caso[1]) }; } catch (e) { return { error: e.name }; }",
        &entrada,
    );
    let (mut aceptadas, mut rechazadas) = (0, 0);
    for ((f, v), e) in casos.iter().zip(esperado.como_lista().unwrap()) {
        match (
            proyectar_fila_de_listado(f, *v),
            e.campo("ok"),
            e.campo("error"),
        ) {
            (Ok(p), Some(nodo), _) => {
                aceptadas += 1;
                assert_eq!(&p, nodo, "projectListRow({f:?}, {v})");
            }
            (Err(_), _, Some(nombre)) => {
                rechazadas += 1;
                assert_eq!(nombre.como_texto(), Some("RangeError"));
            }
            otro => panic!("divergencia en {f:?} {v}: {otro:?}"),
        }
    }
    assert!(
        aceptadas > 3000 && rechazadas > 100,
        "{aceptadas}/{rechazadas}"
    );
}

#[test]
fn respuesta_de_listado_como_node() {
    let mut az = Azar::new(0x5EED_0A03);
    let casos: Vec<(Valor, Vec<Valor>)> = (0..3000)
        .map(|_| {
            let filas = (0..az.hasta(4))
                .map(|_| {
                    let mut f = fila_al_azar(&mut az);
                    // Sin fechas límite: la respuesta completa se prueba en el camino feliz.
                    if let Valor::Objeto(o) = &mut f {
                        o.insertar("created_at", n(1.7e12));
                        o.insertar("updated_at", n(1.7e12));
                        o.insertar("superseded_at", Valor::Nulo);
                    }
                    f
                })
                .collect();
            (argumentos_al_azar(&mut az), filas)
        })
        .collect();
    let entrada = lista(
        casos
            .iter()
            .map(|(a, f)| lista([a.clone(), lista(f.iter().cloned())])),
    );
    let esperado = evaluar_modulo(
        ORACULO,
        MODULO,
        "let filtros = null; const stats = { listMemories: (f) => { filtros = f; return caso[1]; } }; const respuesta = m.buildListResponse(caso[0], stats); return { respuesta, filtros };",
        &entrada,
    );
    let mut con_filtros = 0;
    for ((args, filas), e) in casos.iter().zip(esperado.como_lista().unwrap()) {
        let mut recibidos: Option<Valor> = None;
        let respuesta = construir_respuesta_de_listado(args, |f| {
            recibidos = Some(Valor::Objeto(f.clone()));
            Ok::<_, engram_motor::error::ErrorListado>(filas.clone())
        })
        .unwrap();
        assert_eq!(
            &respuesta,
            e.campo("respuesta").unwrap(),
            "buildListResponse({args:?})"
        );
        assert_eq!(
            recibidos.as_ref(),
            e.campo("filtros"),
            "filtros de {args:?}"
        );
        con_filtros +=
            usize::from(recibidos.is_some_and(|f| f.como_objeto().is_some_and(|o| o.len() > 1)));
    }
    assert!(con_filtros > 1000, "{con_filtros}");
}
