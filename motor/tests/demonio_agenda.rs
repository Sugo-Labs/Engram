#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! La agenda despachada por el demonio (`tool.call`): `pending` y las preferencias con su espejo,
//! y el reloj de toques enchufado a su temporizador. La paridad con Node de cada herramienta la
//! prueba el diferencial del marco; aquí se prueba la fontanería: que lleguen al almacén del
//! demonio, que el espejo se escriba en el hogar CONFIGURADO (una carpeta temporal: jamás el
//! `~/.claude` real) y que una pendiente con `wake` despierte de verdad al oído a su hora, también
//! cuando el oído llega después del vencimiento (tras la respuesta de su alta, nunca antes).

mod comun;

use comun::armado::Armado;
use comun::cruda::{json, Cruda};
use comun::herramientas::{con_variables, herramienta, UnCubo};
use engram_motor::compat_js::ahora_ms;
use engram_motor::demonio::Documentos;
use engram_motor::json::Valor;
use std::path::PathBuf;
use std::sync::Arc;

/// Demonio con embebedor, carpeta temporal propia (`TEMP`/`TMP` también: en Windows son las que
/// dan la carpeta de los candados) y el espejo de preferencias encendido en un hogar temporal.
fn montar(nombre: &str) -> (Armado, PathBuf) {
    let mut a = Armado::nuevo(nombre);
    let hogar = a.dir.join("hogar");
    std::fs::create_dir_all(hogar.join(".claude")).unwrap();
    let tmp = a.dir.join("tmp").to_string_lossy().into_owned();
    let h = hogar.to_string_lossy().into_owned();
    a.config = con_variables(
        &a.config,
        &[
            ("TEMP", &tmp),
            ("TMP", &tmp),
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
        !error && t.ends_with("\n📝 Detalle: con el presupuesto"),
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
        r#"{"op":"add","action":"Otra cosa","detail":"   ","project_scope":"p"}"#,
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
fn pending_y_preferencias_por_el_demonio() {
    let (a, espejo) = montar("da-agenda");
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
        t.ends_with("creada.\n\n🎯 Revisar el informe\n🔔 Cue: event (aflora por contexto)"),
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
        &format!(r#"{{"op":"done","id":{id}}}"#),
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

    // Preferencias: el espejo aparece en el hogar configurado, con el dueño en la cabecera.
    assert!(!espejo.exists());
    let (t, error) = herramienta(
        &mut c,
        5.0,
        "S1",
        "set_preference",
        r#"{"trigger":"Al escribir","lesson":"Usa español de España"}"#,
    );
    assert!(!error && t.contains("creada."), "{t}");
    let pref = id_de(&t);
    let contenido = std::fs::read_to_string(&espejo).unwrap();
    assert!(contenido.contains("Usa español de España"), "{contenido}");
    assert!(contenido.contains("Corpus: "), "{contenido}");
    let (t, error) = herramienta(&mut c, 6.0, "S1", "get_preferences", "{}");
    assert!(!error && t.contains("Usa español de España"), "{t}");
    let (t, error) = herramienta(
        &mut c,
        7.0,
        "S1",
        "delete_preference",
        &format!(r#"{{"id":{pref}}}"#),
    );
    assert!(!error, "{t}");
    let contenido = std::fs::read_to_string(&espejo).unwrap();
    assert!(!contenido.contains("Usa español de España"), "{contenido}");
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
        !error && t.ends_with("⏰ Despertará la sesión a su hora"),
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
    assert!(!a.log().contains("[reloj-toques]"), "{}", a.log());
}
