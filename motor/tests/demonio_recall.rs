//! `recall` despachado por el demonio (`tool.call`): la fontanería, no la paridad (esa la prueba el
//! diferencial del marco). Sin modelos, el error del embebedor de Node; con un embebedor inyectado,
//! el render escalonado con el dedup de CADA sesión, el evento `manual_recall` en el canario con el
//! pid del proceso, la exposición escrita en el almacén del demonio y, con la compuerta del
//! reranker abierta y sin reranker cargado, la degradación al orden denso con su aviso en el
//! registro del demonio.

mod comun;

use comun::armado::Armado;
use comun::cruda::json;
use comun::herramientas::{con_variables, herramienta, UnCubo};
use engram_motor::demonio::{Consultas, Documentos};
use engram_motor::json::Valor;
use std::sync::Arc;

/// Dos memorias con los mismos bytes en otro orden: el embebedor de prueba les da el mismo vector.
const UNA: &str = r#"{"trigger":"riego por goteo","lesson":"l1","evidence":"e1","force":true}"#;
const OTRA: &str = r#"{"trigger":"goteo por riego","lesson":"l2","evidence":"e2","force":true}"#;
const CONSULTA: &str = r#"{"query":"riego por goteo"}"#;

#[test]
fn sin_embebedor_recall_responde_el_error_de_node() {
    let mut a = Armado::nuevo("dr-sin-modelo");
    a.arrancar();
    let mut c = a.cruda_autenticada();
    let (t, error) = herramienta(&mut c, 1.0, "S1", "recall", CONSULTA);
    assert!(error, "{t}");
    assert_eq!(
        t,
        "recall: embebedor no disponible: este proceso no tiene cargado el modelo de embeddings"
    );
    // La validación de argumentos va antes de embeber, como en Node.
    let (t, error) = herramienta(&mut c, 2.0, "S1", "recall", "{}");
    assert!(
        error && t == "recall: el parámetro `query` es obligatorio (string).",
        "{t}"
    );
}

#[test]
fn recall_por_el_demonio_con_sesion_canario_y_reranker_degradado() {
    let mut a = Armado::nuevo("dr-recall");
    let canario = a.dir.join("canario.jsonl");
    let ruta = canario.to_string_lossy().into_owned();
    a.config = con_variables(
        &a.config,
        &[("ENGRAM_HOOK_LOG", &ruta), ("ENGRAM_RERANKER", "1")],
    );
    a.arrancar_con(|o| {
        o.documentos = Documentos(Arc::new(UnCubo));
        o.consultas = Consultas(Arc::new(UnCubo));
    });
    let mut c = a.cruda_autenticada();
    for (i, m) in [UNA, OTRA].into_iter().enumerate() {
        let (t, error) = herramienta(&mut c, i as f64 + 1.0, "S1", "remember", m);
        assert!(!error, "{t}");
    }

    let (t, error) = herramienta(&mut c, 3.0, "S1", "recall", CONSULTA);
    assert!(
        !error && t.starts_with("**🧠 SUGO Engram — 2 Sparks"),
        "{t}"
    );
    assert!(t.contains("L: l1") && t.contains("L: l2"), "{t}");
    // Compuerta abierta sin reranker cargado: orden denso y el aviso de Node en el registro.
    assert!(
        a.log().contains(
            "[engram] reranker no disponible; recall sin re-rankear: reranker no disponible: este proceso no tiene cargado el modelo del reranker"
        ),
        "{}",
        a.log()
    );
    let evento = json(std::fs::read_to_string(&canario).unwrap().trim());
    assert_eq!(
        evento.campo("source").and_then(Valor::como_texto),
        Some("manual_recall")
    );
    assert_eq!(
        evento.campo("pid").and_then(Valor::como_numero),
        Some(f64::from(std::process::id()))
    );
    assert_eq!(
        evento
            .campo("rerank")
            .and_then(|r| r.campo("applied"))
            .and_then(Valor::como_booleano),
        Some(false)
    );

    // La misma sesión ya los recibió completos: vuelven como stub y sin la cabecera.
    let (t, _) = herramienta(&mut c, 4.0, "S1", "recall", CONSULTA);
    assert!(t.contains("↻ ya servido") && !t.contains("L: l1"), "{t}");
    // Otra sesión tiene su propio dedup.
    let (t, _) = herramienta(&mut c, 5.0, "S2", "recall", CONSULTA);
    assert!(
        t.contains("L: l1") && t.contains("*Memorias relevantes"),
        "{t}"
    );

    // Sin coincidencias: la tarjeta del MISS.
    let (t, _) = herramienta(
        &mut c,
        6.0,
        "S1",
        "recall",
        r#"{"query":"nada que ver aquí"}"#,
    );
    assert!(t.starts_with("**🧠 SUGO Engram — 0 Sparks**"), "{t}");
}
