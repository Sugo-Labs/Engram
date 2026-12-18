//! Herramientas que escriben, despachadas por el demonio (`tool.call`): el enchufe del marco común
//! (`motor::herramientas`) con el contexto de la SESIÓN. La paridad con Node de cada herramienta la
//! prueba el diferencial del marco; aquí se prueba la fontanería del demonio: que `remember` y
//! `forget` lleguen al almacén del demonio, que sin embebedor `remember` falle con un error claro
//! sin escribir nada, que los efectos salgan (el evento de `mark_useful` al canario con el pid del
//! proceso y la línea del supersede automático al registro del demonio) y que el tope del carril
//! automático sea de cada sesión.
//!
//! El embebedor de estas pruebas es mínimo (un cubo por texto): aquí no se mide similitud, solo
//! que el vector llega y se guarda.

mod comun;

use comun::armado::Armado;
use comun::cruda::json;
use comun::herramientas::{con_variables, herramienta, UnCubo};
use engram_motor::demonio::Documentos;
use engram_motor::json::Valor;
use std::sync::Arc;

const CAPTURA: &str =
    r#"{"trigger":"una situación de prueba","lesson":"una lección","evidence":"un caso"}"#;

#[test]
fn remember_forget_y_efectos_por_el_demonio() {
    let mut a = Armado::nuevo("dh-escritura");
    let canario = a.dir.join("canario.jsonl");
    let ruta = canario.to_string_lossy().into_owned();
    a.config = con_variables(
        &a.config,
        &[("ENGRAM_HOOK_LOG", &ruta), ("ENGRAM_AUTO_SUPERSEDE", "1")],
    );
    a.arrancar_con(|o| o.documentos = Documentos(Arc::new(UnCubo)));
    let mut c = a.cruda_autenticada();

    let (t, error) = herramienta(&mut c, 1.0, "S1", "remember", CAPTURA);
    assert!(
        !error && t.starts_with("✅ Guardada #1 · sin topic «una situación de prueba»"),
        "{t}"
    );
    let (t, error) = herramienta(
        &mut c,
        2.0,
        "S1",
        "remember",
        r#"{"trigger":"otra situación distinta","lesson":"otra lección","evidence":"otro caso"}"#,
    );
    assert!(!error && t.starts_with("✅ Guardada #2"), "{t}");

    // `mark_useful` deja su evento en el canario, con el instante y el pid del demonio.
    let (t, error) = herramienta(
        &mut c,
        3.0,
        "S1",
        "mark_useful",
        r#"{"memory_id":1,"value":1}"#,
    );
    assert!(!error && t.contains("\"applied\": 1"), "{t}");
    let linea = std::fs::read_to_string(&canario).unwrap();
    let evento = json(linea.trim());
    assert_eq!(
        evento.campo("source").and_then(Valor::como_texto),
        Some("mark_useful")
    );
    assert_eq!(
        evento.campo("pid").and_then(Valor::como_numero),
        Some(f64::from(std::process::id()))
    );
    assert!(evento.campo("ts").and_then(Valor::como_texto).is_some());

    // Supersede automático: la línea de auditoría va al registro del demonio.
    let (t, error) = herramienta(
        &mut c,
        4.0,
        "S1",
        "supersede",
        r#"{"old_id":1,"new_id":2,"origin":"auto-ship","reason":"commit abc1234 lo prueba"}"#,
    );
    assert!(!error && t.contains("\"origin\": \"auto-ship\""), "{t}");
    assert!(
        a.log()
            .contains("[engram auto-supersede] #1→#2 (auto-ship): commit abc1234 lo prueba"),
        "{}",
        a.log()
    );

    // `forget` de la cabeza de una cadena: bloqueada; con cascada, borra las dos.
    let (t, _) = herramienta(&mut c, 5.0, "S1", "forget", r#"{"id":2}"#);
    assert!(t.contains("\"is_chain_head\": true"), "{t}");
    // `cascade` exige `true` exacto: un texto o un número «verdaderos» para JS no borran la cadena.
    for impropio in [r#""false""#, "1", r#""true""#] {
        let args = format!(r#"{{"id":2,"cascade":{impropio}}}"#);
        let (t, _) = herramienta(&mut c, 5.5, "S1", "forget", &args);
        assert!(t.contains("\"deleted\": false"), "cascade={impropio}: {t}");
    }
    let (t, error) = herramienta(&mut c, 6.0, "S1", "forget", r#"{"id":2,"cascade":true}"#);
    assert!(
        !error && t.contains("\"deleted_ids\": [\n    1,\n    2\n  ]"),
        "{t}"
    );
    let (t, _) = herramienta(&mut c, 7.0, "S1", "forget", r#"{"id":2}"#);
    assert!(t.contains("No existe memoria con id=2."), "{t}");
}

#[test]
fn el_tope_del_supersede_automatico_es_de_cada_sesion() {
    let mut a = Armado::nuevo("dh-tope");
    a.config = con_variables(&a.config, &[("ENGRAM_AUTO_SUPERSEDE", "1")]);
    a.arrancar_con(|o| o.documentos = Documentos(Arc::new(UnCubo)));
    let mut c = a.cruda_autenticada();
    // 12 memorias distintas: 11 relevos en cadena 1→2→…→12.
    for i in 1..=12 {
        let args = format!(
            r#"{{"trigger":"situación número {i}","lesson":"l {i}","evidence":"e {i}","force":true}}"#
        );
        let (t, error) = herramienta(&mut c, f64::from(i), "S1", "remember", &args);
        assert!(!error, "{t}");
    }
    let auto = |viejo: u32| {
        format!(
            r#"{{"old_id":{viejo},"new_id":{},"origin":"auto-ship","reason":"CHANGELOG 1.2.3 lo cuenta"}}"#,
            viejo + 1
        )
    };
    for viejo in 1..=10 {
        let (t, error) = herramienta(
            &mut c,
            100.0 + f64::from(viejo),
            "S1",
            "supersede",
            &auto(viejo),
        );
        assert!(!error, "relevo {viejo}: {t}");
    }
    let (t, error) = herramienta(&mut c, 200.0, "S1", "supersede", &auto(11));
    assert!(error && t.contains("tope de 10 auto-supersedes"), "{t}");
    // Otra sesión tiene su propio presupuesto.
    let (t, error) = herramienta(&mut c, 201.0, "S2", "supersede", &auto(11));
    assert!(!error, "{t}");
}

#[test]
fn sin_embebedor_remember_falla_claro_y_no_escribe() {
    let mut a = Armado::nuevo("dh-sin-modelo");
    a.arrancar();
    let mut c = a.cruda_autenticada();
    let (t, error) = herramienta(&mut c, 1.0, "S1", "remember", CAPTURA);
    assert!(error, "{t}");
    assert_eq!(
        t,
        "remember: embebedor no disponible: este proceso no tiene cargado el modelo de embeddings"
    );
    // Nada escrito: la memoria 1 no existe.
    let (t, _) = herramienta(&mut c, 2.0, "S1", "forget", r#"{"id":1}"#);
    assert!(t.contains("No existe memoria con id=1."), "{t}");
    // Las de lectura y escritura que no embeben sí funcionan.
    let (t, error) = herramienta(&mut c, 3.0, "S1", "propose_reflection", "{}");
    assert!(!error && t.contains("\"total_candidates\": 0"), "{t}");
}

/// Cerrojo de H1: ninguna herramienta del catálogo ignora en silencio una clave que su esquema no
/// declara. Recorre el catálogo publicado (no una lista aparte), así que una herramienta nueva
/// queda cubierta sola; sin embebedor ni modelos, porque el rechazo ocurre antes de ejecutar.
#[test]
fn toda_herramienta_rechaza_una_clave_inventada() {
    let mut a = Armado::nuevo("dh-claves-ajenas");
    a.arrancar();
    let mut c = a.cruda_autenticada();
    let catalogo = engram_motor::demonio::herramientas::lista().unwrap();
    assert!(!catalogo.is_empty());
    for (i, t) in catalogo.iter().enumerate() {
        let nombre = t.campo("name").and_then(Valor::como_texto).unwrap();
        let (texto, error) = herramienta(
            &mut c,
            1000.0 + i as f64,
            "S1",
            nombre,
            r#"{"clave_inventada_zzz":1}"#,
        );
        assert!(
            error && texto.contains("parámetro desconocido \"clave_inventada_zzz\""),
            "{nombre} no rechazó la clave inventada: {texto}"
        );
        assert!(texto.starts_with(&format!("{nombre}: ")), "{texto}");
    }
}

/// El caso real que lo motivó: `detalle` (la clave de `handoff`) en `pending` perdía el texto sin
/// aviso. Ahora el error la nombra, sugiere `detail` y lista los válidos; y nada se escribió.
#[test]
fn pending_con_detalle_sugiere_detail_y_no_escribe() {
    let mut a = Armado::nuevo("dh-claves-sugerencia");
    a.arrancar_con(|o| o.documentos = Documentos(Arc::new(UnCubo)));
    let mut c = a.cruda_autenticada();
    let (t, error) = herramienta(
        &mut c,
        1.0,
        "S1",
        "pending",
        r#"{"op":"add","action":"revisar","detalle":"texto largo"}"#,
    );
    assert!(error, "{t}");
    assert!(
        t.starts_with("pending: parámetro desconocido \"detalle\"; ¿querías \"detail\"?"),
        "{t}"
    );
    assert!(t.contains("Válidos: op, action, detail,"), "{t}");
    let (t, error) = herramienta(&mut c, 2.0, "S1", "pending", r#"{"op":"list"}"#);
    assert!(!error && t.contains("No hay acciones pendientes"), "{t}");
    // Y `handoff` sí admite `detalle`: la clave válida pasa el filtro.
    let (t, error) = herramienta(
        &mut c,
        3.0,
        "S1",
        "handoff",
        r#"{"op":"set","resumen":"x","detalle":"y"}"#,
    );
    assert!(!error, "{t}");
}
