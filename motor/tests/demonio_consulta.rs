//! `list_memories`, `stats` y `repair` despachados por el demonio (`tool.call`): la fontanería, no
//! la paridad (esa la prueban los diferenciales del marco). Las tres leen y escriben el almacén
//! del demonio, y `repair` re-embebe con el embebedor que el demonio tenga inyectado.

mod comun;

use comun::armado::Armado;
use comun::cruda::json;
use comun::herramientas::{herramienta, UnCubo};
use engram_motor::demonio::Documentos;
use engram_motor::json::Valor;
use std::sync::Arc;

const UNA: &str = r#"{"trigger":"riego por goteo","lesson":"l1","evidence":"e1","force":true}"#;
const OTRA: &str = r#"{"trigger":"poda de invierno","lesson":"l2","evidence":"e2","force":true}"#;

#[test]
fn inspeccion_y_reparacion_por_el_demonio() {
    let mut a = Armado::nuevo("dc-consulta");
    a.arrancar_con(|o| o.documentos = Documentos(Arc::new(UnCubo)));
    let mut c = a.cruda_autenticada();
    for (i, m) in [UNA, OTRA].into_iter().enumerate() {
        let (t, error) = herramienta(&mut c, i as f64 + 1.0, "S1", "remember", m);
        assert!(!error, "{t}");
    }

    let (t, error) = herramienta(&mut c, 3.0, "S1", "list_memories", r#"{"limit":1}"#);
    assert!(!error, "{t}");
    let listado = json(&t);
    assert_eq!(
        listado.campo("count").and_then(Valor::como_numero),
        Some(1.0)
    );
    let (t, error) = herramienta(&mut c, 4.0, "S1", "list_memories", r#"{"limit":"1"}"#);
    assert!(error, "{t}");
    assert_eq!(
        t,
        "Error en tool list_memories: el parámetro `limit` debe ser un número."
    );

    let (t, error) = herramienta(&mut c, 5.0, "S1", "stats", "{}");
    assert!(!error, "{t}");
    assert_eq!(
        json(&t).campo("total_active").and_then(Valor::como_numero),
        Some(2.0)
    );

    let (t, error) = herramienta(&mut c, 6.0, "S1", "repair", r#"{"dry_run":true}"#);
    assert!(!error, "{t}");
    let r = json(&t);
    assert_eq!(r.campo("dryRun"), Some(&Valor::Booleano(true)));
    assert_eq!(
        r.campo("summary").and_then(Valor::como_texto),
        Some("Diagnóstico: grafo actual: 0 PMI + 0 semánticas")
    );
    let (t, error) = herramienta(&mut c, 7.0, "S1", "repair", "{}");
    assert!(!error, "{t}");
    assert_eq!(
        json(&t).campo("summary").and_then(Valor::como_texto),
        Some("✅ Grafo reconstruido; sin vectores ausentes que reparar")
    );
}
