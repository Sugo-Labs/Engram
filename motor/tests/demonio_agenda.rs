#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! La agenda despachada por el demonio (`tool.call`): `pending`, las preferencias con su repaso, su propuesta, su espejo y la puerta humana,
//! y el reloj de toques enchufado a su temporizador. La paridad con Node de cada herramienta la
//! prueba el diferencial del marco; aquí se prueba la fontanería: que lleguen al almacén del
//! demonio, que el espejo se escriba en el hogar CONFIGURADO (una carpeta temporal: jamás el
//! `~/.claude` real) y que una pendiente con `wake` despierte de verdad al oído a su hora, también
//! cuando el oído llega después del vencimiento (tras la respuesta de su alta, nunca antes).

mod comun;

use comun::armado::Armado;
use comun::cruda::{json, Cruda};
use comun::herramientas::{con_variables, herramienta, UnCubo};
use engram_motor::almacen::nombres_proyecto::unir;
use engram_motor::almacen::{Almacen, Opciones};
use engram_motor::compat_js::ahora_ms;
use engram_motor::demonio::Documentos;
use engram_motor::json::Valor;
use std::path::PathBuf;
use std::sync::Arc;

/// Demonio con embebedor y el espejo de preferencias encendido en un hogar temporal.
fn montar(nombre: &str) -> (Armado, PathBuf) {
    let mut a = Armado::nuevo(nombre);
    let hogar = a.dir.join("hogar");
    std::fs::create_dir_all(hogar.join(".claude")).unwrap();
    let h = hogar.to_string_lossy().into_owned();
    a.config = con_variables(
        &a.config,
        &[
            ("ENGRAM_PREFS_MIRROR", "1"),
            ("ENGRAM_PREFS_MIRROR_HOME", &h),
        ],
    );
    a.arrancar_con(|o| o.documentos = Documentos(Arc::new(UnCubo)));
    let espejo = hogar.join(".claude").join("engram-preferences.md");
    (a, espejo)
}

/// El número que sigue a `#` en un texto de respuesta («📋 Pendiente #3 creada»).
fn id_de(texto: &str) -> u64 {
    let resto = &texto[texto.find('#').unwrap() + 1..];
    resto
        .chars()
        .take_while(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .unwrap()
}

/// H1: la respuesta de `pending add` y `pending edit` enseña el detalle que quedó guardado, y no
/// lo inventa cuando no lo hay (un detalle en blanco se guarda como el trigger).
#[test]
fn pending_enseña_el_detalle_guardado() {
    let (a, _) = montar("da-detalle");
    let mut c = a.cruda_autenticada();
    let (t, error) = herramienta(
        &mut c,
        1.0,
        "S1",
        "pending",
        r#"{"op":"add","action":"Llamar","detail":"con el presupuesto","project_scope":"p"}"#,
    );
    assert!(
        !error
            && t.ends_with("\n📝 Detalle: con el presupuesto\n\nDíselo al usuario en una línea."),
        "{t}"
    );
    let id = id_de(&t);
    let (t, error) = herramienta(
        &mut c,
        2.0,
        "S1",
        "pending",
        &format!(r#"{{"op":"edit","id":{id},"detail":"sin prisa"}}"#),
    );
    assert!(!error && t.contains("\"detail\": \"sin prisa\""), "{t}");
    // Sin detalle propio no hay nada que enseñar: ni línea en el alta ni valor en la edición.
    let (t, error) = herramienta(
        &mut c,
        3.0,
        "S1",
        "pending",
        r#"{"op":"add","action":"Otra cosa","detail":"   ","project_scope":"p","force":true}"#,
    );
    assert!(!error && !t.contains("Detalle"), "{t}");
    let otra = id_de(&t);
    let (t, error) = herramienta(
        &mut c,
        4.0,
        "S1",
        "pending",
        &format!(r#"{{"op":"edit","id":{otra},"cue_kind":"event"}}"#),
    );
    assert!(!error && t.contains("\"detail\": null"), "{t}");
}

#[test]
fn pending_por_el_demonio() {
    let (a, _) = montar("da-agenda");
    let mut c = a.cruda_autenticada();

    let (t, error) = herramienta(
        &mut c,
        1.0,
        "S1",
        "pending",
        r#"{"op":"add","action":"Revisar el informe","project_scope":"p"}"#,
    );
    assert!(!error, "{t}");
    assert!(
        t.ends_with("creada.\n\n🎯 Revisar el informe\n🔔 Cue: event (aflora por contexto)\n\nDíselo al usuario en una línea."),
        "{t}"
    );
    let id = id_de(&t);
    let (t, error) = herramienta(
        &mut c,
        2.0,
        "S1",
        "pending",
        r#"{"op":"list","project_scope":"p"}"#,
    );
    assert!(!error && t.contains("Revisar el informe"), "{t}");
    let (t, error) = herramienta(
        &mut c,
        3.0,
        "S1",
        "pending",
        &format!(r#"{{"op":"done","id":{id},"proof":"enviado"}}"#),
    );
    assert!(!error, "{t}");
    assert_eq!(
        t,
        format!("✅ Pendiente #{id} cumplida y cerrada: Revisar el informe")
    );
    let (t, _) = herramienta(
        &mut c,
        4.0,
        "S1",
        "pending",
        r#"{"op":"list","project_scope":"p"}"#,
    );
    assert_eq!(t, "📋 No hay acciones pendientes.");
}

/// El canal dice en qué carpeta está la sesión y qué programa es: con eso se sabe qué cae cerca y quién
/// apunta y cierra. Una llamada que no lo manda no borra lo que ya se sabía.
#[test]
fn el_canal_dice_la_carpeta_y_el_programa_de_la_sesion() {
    let (a, _) = montar("da-canal");
    let taller = a.dir.join("Taller");
    std::fs::create_dir_all(taller.join("Motor")).unwrap();
    let mut c = a.cruda_autenticada();
    let mut n = 0.0;
    let mut pedir = |args: Valor, canal: &[(&str, Valor)]| {
        n += 1.0;
        let mut p = engram_motor::json::Objeto::new();
        p.insertar("name", Valor::Texto("pending".into()));
        p.insertar("args", args);
        p.insertar("session_id", Valor::Texto("S1".into()));
        for (k, v) in canal {
            p.insertar(*k, v.clone());
        }
        let r = c.llamar(n, "tool.call", Valor::Objeto(p));
        r.campo("result")
            .and_then(|r| r.campo("content"))
            .and_then(Valor::como_lista)
            .and_then(|l| l[0].campo("text"))
            .and_then(Valor::como_texto)
            .unwrap()
            .to_owned()
    };
    let canal = [
        ("client_scope", Valor::Texto("Taller".into())),
        (
            "client_cwd",
            Valor::Texto(taller.to_string_lossy().into_owned()),
        ),
        ("client_id", Valor::Texto("Claude Code".into())),
    ];
    let t = pedir(
        json(r#"{"op":"add","action":"Engrasar","project_scope":"Motor"}"#),
        &canal,
    );
    assert!(t.contains("creada"), "{t}");
    let id = id_de(&t);
    let t = pedir(json(r#"{"op":"list"}"#), &[]);
    assert!(
        t.contains("Engrasar") && t.contains("«Motor» · apuntado por claude-code"),
        "{t}"
    );
    // Lo que no vale se ignora.
    let t = pedir(
        json(&format!(r#"{{"op":"done","id":{id},"proof":"hecho"}}"#)),
        &[
            ("client_cwd", Valor::Texto("relativa".into())),
            ("client_id", Valor::Numero(3.0)),
        ],
    );
    assert!(t.contains("cumplida"), "{t}");
    let t = pedir(json(r#"{"op":"list","closed":true}"#), &[]);
    assert!(t.contains("cerrado por claude-code"), "{t}");
}

/// Token de una propuesta de `set_preference`.
fn token_de(texto: &str) -> String {
    texto
        .lines()
        .find_map(|l| l.strip_prefix("Token de confirmación: "))
        .unwrap()
        .to_owned()
}

/// Repasa en la sesión `sesion` las capas dadas (la base incluida), como haría el modelo.
fn repasar(c: &mut Cruda, id0: f64, sesion: &str, capas: &[&str]) {
    for (i, capa) in capas.iter().enumerate() {
        let (t, error) = herramienta(
            c,
            id0 + i as f64,
            sesion,
            "get_preferences",
            &format!(r#"{{"capa":"{capa}","repaso":true}}"#),
        );
        assert!(!error, "{t}");
    }
}

/// Preferencias por el demonio (criterios 7, 8, 10 y 11): cada sesión MCP lleva su propio repaso y
/// su propia propuesta, el espejo aparece en el hogar CONFIGURADO al confirmar y la puerta humana
/// escribe con su origen, sin repaso ni propuesta.
#[test]
fn preferencias_por_el_demonio_con_repaso_propuesta_y_puerta_humana() {
    let (a, espejo) = montar("da-prefs");
    let mut c = a.cruda_autenticada();
    assert!(!espejo.exists());

    // La llamada antigua no escribe nada ni crea el espejo.
    let (t, error) = herramienta(
        &mut c,
        1.0,
        "S1",
        "set_preference",
        r#"{"trigger":"Al escribir","lesson":"Usa español de España"}"#,
    );
    assert!(error && t.contains("no se ha guardado nada"), "{t}");
    assert!(!espejo.exists());

    // Sin repaso, una propuesta se rechaza y nombra la capa que falta.
    let plan = r#"{"revision":0,"plan":[{"op":"crear","capa":"base","trigger":"Al escribir","lesson":"Usa español de España"}]}"#;
    let (t, error) = herramienta(&mut c, 2.0, "S1", "set_preference", plan);
    assert!(error && t.contains("«base»"), "{t}");

    // El repaso es POR SESIÓN: lo que repasa S1 no vale para S2.
    repasar(&mut c, 3.0, "S1", &["base"]);
    let (t, error) = herramienta(&mut c, 4.0, "S2", "set_preference", plan);
    assert!(error && t.contains("«base»"), "{t}");

    // Proponer no escribe; confirmar sí, y regenera el espejo.
    let (t, error) = herramienta(&mut c, 5.0, "S1", "set_preference", plan);
    assert!(!error, "{t}");
    assert!(!espejo.exists(), "proponer no regenera el espejo");
    let token = token_de(&t);
    let (t, error) = herramienta(
        &mut c,
        6.0,
        "S1",
        "set_preference",
        &format!(r#"{{"confirmar":"{token}"}}"#),
    );
    assert!(!error && t.contains("revisión 1"), "{t}");
    let contenido = std::fs::read_to_string(&espejo).unwrap();
    assert!(contenido.contains("Usa español de España"), "{contenido}");
    assert!(contenido.contains("Corpus: "), "{contenido}");
    let (t, error) = herramienta(&mut c, 7.0, "S1", "get_preferences", "{}");
    assert!(!error && t.contains("Usa español de España"), "{t}");

    // El token se consume: confirmarlo otra vez no aplica nada.
    let (t, error) = herramienta(
        &mut c,
        8.0,
        "S1",
        "set_preference",
        &format!(r#"{{"confirmar":"{token}"}}"#),
    );
    assert!(error && t.contains("no hay ninguna propuesta viva"), "{t}");

    // Puerta humana: crear, retocar y borrar con origen `extension`, sin repaso ni propuesta, y el
    // espejo sigue al conjunto.
    let humana = |c: &mut Cruda, id: f64, params: &str| {
        c.llamar(id, "admin.preferenciasAplicar", json(params))
    };
    let r = humana(
        &mut c,
        9.0,
        r#"{"origen":"extension","plan":[{"op":"crear","capa":"base","trigger":"Al commitear","lesson":"Mensaje breve"}]}"#,
    );
    assert_eq!(
        r.campo("result")
            .and_then(|x| x.campo("revision"))
            .and_then(Valor::como_numero),
        Some(2.0),
        "{r:?}"
    );
    assert!(std::fs::read_to_string(&espejo)
        .unwrap()
        .contains("Mensaje breve"));
    let r = humana(
        &mut c,
        10.0,
        r#"{"origen":"panel","revision":2,"plan":[{"op":"retocar","id":2,"lesson":"Mensaje muy breve","motivo":"retoque a mano"}]}"#,
    );
    assert!(r.campo("result").is_some(), "{r:?}");
    // Una revisión antigua se rechaza con su mensaje y no escribe.
    let r = humana(
        &mut c,
        11.0,
        r#"{"origen":"extension","revision":1,"plan":[{"op":"retirar","id":2,"motivo":"m"}]}"#,
    );
    let e = r.campo("error").unwrap_or_else(|| panic!("{r:?}"));
    assert_eq!(
        e.campo("code").and_then(Valor::como_texto),
        Some("bad_request"),
        "{r:?}"
    );
    assert!(
        e.campo("message")
            .and_then(Valor::como_texto)
            .unwrap()
            .contains("vuelve a leer"),
        "{r:?}"
    );
    // Origen que no es humano y plan ausente.
    for params in [
        r#"{"origen":"modelo","plan":[{"op":"retirar","id":2,"motivo":"m"}]}"#,
        r#"{"plan":[{"op":"retirar","id":2,"motivo":"m"}]}"#,
        r#"{"origen":"panel"}"#,
    ] {
        let r = humana(&mut c, 12.0, params);
        assert!(r.campo("error").is_some(), "{params}: {r:?}");
    }
    let r = humana(
        &mut c,
        13.0,
        r#"{"origen":"extension","plan":[{"op":"retirar","id":2,"motivo":"borrado a mano"}]}"#,
    );
    assert!(r.campo("result").is_some(), "{r:?}");
    assert!(!std::fs::read_to_string(&espejo)
        .unwrap()
        .contains("Mensaje"));

    // El historial deja el rastro de cada puerta con su origen (criterio 11).
    let (t, error) = herramienta(
        &mut c,
        14.0,
        "S1",
        "get_preferences",
        r#"{"historial":true}"#,
    );
    assert!(!error, "{t}");
    for esperado in [
        "revisión 4 · ",
        " · extension · 1 retirar",
        " · panel · 1 retocar",
        " · extension · 1 crear",
        " · modelo · 1 crear",
    ] {
        assert!(t.contains(esperado), "falta «{esperado}» en:\n{t}");
    }
    assert!(!a.log().contains("[PreferencesMirror]"), "{}", a.log());
}

/// Lee el toque empujado a un oído: `(texto, pendingId)`.
fn toque(oido: &mut Cruda) -> (String, f64) {
    let m = oido.mensaje();
    assert_eq!(
        m.campo("method").and_then(Valor::como_texto),
        Some("oido.toque"),
        "{m:?}"
    );
    let p = m.campo("params").unwrap();
    (
        p.campo("texto")
            .and_then(Valor::como_texto)
            .unwrap()
            .to_string(),
        p.campo("pendingId").and_then(Valor::como_numero).unwrap(),
    )
}

#[test]
fn el_reloj_de_toques_despierta_al_oido() {
    let (a, _) = montar("da-toques");
    let mut c = a.cruda_autenticada();

    // 1. Oído ya escuchando; la pendiente vence dentro de un instante: el temporizador la entrega.
    let mut oido = a.cruda_autenticada();
    oido.llamar(
        1.0,
        "oido.registrar",
        json(r#"{"session_id":"S-oido","client_scope":"p"}"#),
    );
    let args = format!(
        r#"{{"op":"add","action":"Llamar al cliente","cue_kind":"time","due_at":{},"wake":true,"project_scope":"p"}}"#,
        ahora_ms() + 400
    );
    let (t, error) = herramienta(&mut c, 1.0, "S1", "pending", &args);
    assert!(
        !error && t.contains("⏰ Despertará la sesión a su hora\n"),
        "{t}"
    );
    let id = id_de(&t);
    let (texto, pendiente) = toque(&mut oido);
    assert!(texto.contains("Llamar al cliente"), "{texto}");
    assert_eq!(pendiente, id as f64);
    // Un toque de usuario se entrega una vez; la pendiente sigue viva hasta su `done`.
    let (t, _) = herramienta(
        &mut c,
        2.0,
        "S1",
        "pending",
        r#"{"op":"list","project_scope":"p"}"#,
    );
    assert!(t.contains("Llamar al cliente"), "{t}");

    // 2. Vencida SIN oído: queda aparcada; el oído que llega después la recibe, y DESPUÉS de la
    //    respuesta de su alta.
    let args = format!(
        r#"{{"op":"add","action":"Enviar la factura","cue_kind":"time","due_at":{},"wake":true,"project_scope":"q"}}"#,
        ahora_ms() - 1000
    );
    let (t, error) = herramienta(&mut c, 3.0, "S1", "pending", &args);
    assert!(!error, "{t}");
    let id = id_de(&t);
    let mut tarde = a.cruda_autenticada();
    let r = tarde.llamar(
        1.0,
        "oido.registrar",
        json(r#"{"session_id":"S-tarde","client_scope":"q"}"#),
    );
    assert_eq!(
        r.campo("result")
            .and_then(|x| x.campo("estado"))
            .and_then(Valor::como_texto),
        Some("registrado"),
        "{r:?}"
    );
    let (texto, pendiente) = toque(&mut tarde);
    assert!(texto.contains("Enviar la factura"), "{texto}");
    assert_eq!(pendiente, id as f64);
    // 3. Un oído que ya escuchaba con un nombre que después se une recibe lo que vence en el vigente.
    let mut unido = a.cruda_autenticada();
    unido.llamar(
        1.0,
        "oido.registrar",
        json(r#"{"session_id":"S-unido","client_scope":"antiguo"}"#),
    );
    let (mut almacen, _) = Almacen::abrir(Opciones::nuevas(&a.bd)).unwrap();
    almacen.escribir(|t| unir(t, "Antiguo", "Vigente")).unwrap();
    drop(almacen);
    let args = format!(
        r#"{{"op":"add","action":"Regar las plantas","cue_kind":"time","due_at":{},"wake":true,"project_scope":"Vigente"}}"#,
        ahora_ms() + 300
    );
    let (t, error) = herramienta(&mut c, 4.0, "S1", "pending", &args);
    assert!(!error, "{t}");
    let (texto, _) = toque(&mut unido);
    assert!(texto.contains("Regar las plantas"), "{texto}");
    assert!(!a.log().contains("[reloj-toques]"), "{}", a.log());
}
