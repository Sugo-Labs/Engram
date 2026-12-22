//! Los pendientes de las pantallas contra un demonio de verdad: `admin.pendientes`, `GET` y
//! `POST /api/pendientes`, y los argumentos de `pending` que manda VS Code.
//!
//! `datos/pendientes_para_interfaces.json` es la frontera: aquí se compara con lo que el demonio
//! responde y se le manda lo que las pantallas dicen que mandan; las pruebas de JavaScript del Panel
//! y de la extensión leen el mismo fichero.

#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

mod comun;

use comun::armado::Armado;
use comun::cruda::{json, Cruda};
use comun::herramientas::{herramienta, UnCubo};
use comun::rest::{cuerpo, pedir, pedir_sin_sesion, servir, Rest};
use engram_motor::compat_js::ahora_ms;
use engram_motor::demonio::Documentos;
use engram_motor::json::{objeto, Objeto, Valor};
use std::sync::Arc;

const DIA_MS: i64 = 24 * 60 * 60 * 1000;

fn frontera() -> Valor {
    json(include_str!("datos/pendientes_para_interfaces.json"))
}

fn lista_de<'a>(v: &'a Valor, campo: &str) -> &'a [Valor] {
    v.campo(campo).and_then(Valor::como_lista).unwrap()
}

/// Los instantes que pone el demonio cambian en cada pasada: se igualan a los del fichero.
fn sin_relojes(v: &Valor) -> Valor {
    match v {
        Valor::Lista(l) => Valor::Lista(l.iter().map(sin_relojes).collect()),
        Valor::Objeto(o) => {
            let mut n = Objeto::new();
            for (k, x) in o.iter() {
                let fijo = match (k, x) {
                    ("creado" | "cambiado" | "cerrado_en", Valor::Numero(_)) => Valor::Numero(1.0),
                    ("pospuesto_hasta", Valor::Numero(_)) => Valor::Numero(4_102_444_800_000.0),
                    _ => sin_relojes(x),
                };
                n.insertar(k, fijo);
            }
            Valor::Objeto(n)
        }
        otro => otro.clone(),
    }
}

/// Demonio con el corpus de partida del fichero: tres grupos, uno vencido, uno pospuesto, uno con
/// condición, uno que espera a otro y dos cerrados.
fn sembrado(nombre: &str) -> (Armado, Cruda) {
    let mut a = Armado::nuevo(nombre);
    a.arrancar_con(|o| o.documentos = Documentos(Arc::new(UnCubo)));
    let mut c = a.cruda_autenticada();
    let hasta = ahora_ms() + 30 * DIA_MS;
    let altas = [
        r#"{"op":"add","action":"Actualizar el plugin de pagos","detail":"Subir a la 3.2 y probar un cobro","project_scope":"Alfa","generated_by_client":"claude-code"}"#,
        r#"{"op":"add","action":"Anunciar la versión nueva","project_scope":"Alfa","after":1,"generated_by_client":"claude-code"}"#,
        r#"{"op":"add","action":"Retirar el aviso provisional","project_scope":"Alfa","when":"salga la 5.2 en GitHub","generated_by_client":"claude-code"}"#,
        r#"{"op":"add","action":"Responder sobre <b>el presupuesto</b>","project_scope":"Beta","cue_kind":"time","due_at":1000000,"waits_for":"user","generated_by_client":"antigravity"}"#,
        r#"{"op":"add","action":"Renovar el certificado","project_scope":null}"#,
        r#"{"op":"add","action":"Publicar las notas","project_scope":"Alfa"}"#,
        r#"{"op":"add","action":"Migrar el foro antiguo","project_scope":"Beta"}"#,
    ];
    let mut n = 1.0;
    let mut pedir_herramienta = |c: &mut Cruda, args: &str| {
        n += 1.0;
        let (texto, error) = herramienta(c, n, "siembra", "pending", args);
        assert!(!error, "{args}: {texto}");
    };
    for alta in altas {
        // La lista va de lo más reciente a lo más antiguo: cada alta en su milisegundo.
        std::thread::sleep(std::time::Duration::from_millis(3));
        pedir_herramienta(&mut c, alta);
    }
    pedir_herramienta(
        &mut c,
        &format!(r#"{{"op":"snooze","id":5,"until":{hasta}}}"#),
    );
    pedir_herramienta(
        &mut c,
        r#"{"op":"done","id":6,"proof":"commit 1a2b3c","generated_by_client":"claude-code"}"#,
    );
    pedir_herramienta(
        &mut c,
        r#"{"op":"cancel","id":7,"proof":"Ya no hay foro","generated_by_client":"claude-code"}"#,
    );
    (a, c)
}

fn leer(s: &Rest) -> Valor {
    let r = pedir(s, "GET", "/api/pendientes", "", None);
    assert_eq!(r.estado, 200, "{}", r.texto());
    cuerpo(&r)
}

fn mandar(s: &Rest, peticion: &str) -> (u16, Valor) {
    let r = pedir(s, "POST", "/api/pendientes", "", Some(peticion));
    (r.estado, cuerpo(&r))
}

/// El JSON de una petición del fichero con su fecha cambiada por una que el demonio admita.
fn con_fecha(v: &Valor, campo: &str) -> Valor {
    let mut o = Objeto::new();
    for (k, x) in v.como_objeto().unwrap().iter() {
        let x = if k == campo {
            Valor::Numero((ahora_ms() + DIA_MS) as f64)
        } else {
            x.clone()
        };
        o.insertar(k, x);
    }
    Valor::Objeto(o)
}

fn texto_json(v: &Valor) -> String {
    let linea = comun::cruda::linea(v);
    String::from_utf8(linea).unwrap().trim_end().to_owned()
}

fn ids_vivos(lista: &Valor) -> Vec<f64> {
    lista_de(lista, "proyectos")
        .iter()
        .flat_map(|p| lista_de(p, "pendientes"))
        .map(|p| p.campo("id").and_then(Valor::como_numero).unwrap())
        .collect()
}

fn ids_cerrados(lista: &Valor) -> Vec<f64> {
    lista_de(lista, "cerrados")
        .iter()
        .map(|p| p.campo("id").and_then(Valor::como_numero).unwrap())
        .collect()
}

/// El pendiente `id` de la lista, o nada.
fn pendiente(lista: &Valor, id: f64) -> Option<&Valor> {
    lista_de(lista, "proyectos")
        .iter()
        .flat_map(|p| lista_de(p, "pendientes"))
        .find(|p| p.campo("id").and_then(Valor::como_numero) == Some(id))
}

#[test]
fn la_lista_es_la_del_fichero_por_rest_y_por_la_tuberia() {
    let (a, mut c) = sembrado("pend-lista");
    let s = servir(&a);
    let rest = leer(&s);
    assert_eq!(
        sin_relojes(&rest),
        *frontera().campo("lista").unwrap(),
        "{}",
        texto_json(&sin_relojes(&rest))
    );
    let tuberia = c.llamar(50.0, "admin.pendientes", objeto([]));
    assert_eq!(tuberia.campo("result"), Some(&rest));
}

#[test]
fn sin_sesion_no_se_lee_ni_se_toca_nada() {
    let (a, _c) = sembrado("pend-sesion");
    let s = servir(&a);
    let antes = leer(&s);
    for (metodo, peticion) in [
        ("GET", None),
        ("POST", Some(r#"{"accion":"descartar","id":1}"#)),
    ] {
        let r = pedir_sin_sesion(&s, metodo, "/api/pendientes", "", peticion);
        assert_eq!(r.estado, 401, "{metodo}: {}", r.texto());
        assert!(!r.texto().contains("plugin de pagos"));
    }
    assert_eq!(leer(&s), antes);
}

#[test]
fn lo_que_no_vale_se_rechaza_sin_cambiar_nada() {
    let (a, _c) = sembrado("pend-rechazos");
    let s = servir(&a);
    let antes = leer(&s);
    let ayer = ahora_ms() - DIA_MS;
    let lejos = ahora_ms() + 1000 * DIA_MS;
    let pasada = format!(r#"{{"accion":"posponer","id":1,"hasta":{ayer}}}"#);
    let lejana = format!(r#"{{"accion":"posponer","id":1,"hasta":{lejos}}}"#);
    let larga = format!(
        r#"{{"accion":"hecho","id":1,"prueba":"{}"}}"#,
        "x".repeat(301)
    );
    let malas: [(&str, &str); 14] = [
        ("", "id debe ser"),
        ("{no es json", "id debe ser"),
        (r#"{"accion":"hecho","id":"1"}"#, "id debe ser"),
        (r#"{"accion":"hecho","id":1.5}"#, "id debe ser"),
        (r#"{"accion":"borrar","id":1}"#, "accion debe ser"),
        (r#"{"id":1}"#, "accion debe ser"),
        (r#"{"accion":"posponer","id":1}"#, "hasta debe ser"),
        (
            r#"{"accion":"posponer","id":1,"hasta":"mañana"}"#,
            "hasta debe ser",
        ),
        (
            r#"{"accion":"posponer","id":1,"hasta":-5}"#,
            "hasta debe ser",
        ),
        (&pasada, "fecha futura"),
        (&lejana, "dos años"),
        (&larga, "como mucho 300"),
        (r#"{"accion":"hecho","id":1,"prueba":7}"#, "prueba debe ser"),
        (r#"{"accion":"hecho","id":999}"#, "ningún pendiente abierto"),
    ];
    for (peticion, motivo) in malas {
        let (estado, r) = mandar(&s, peticion);
        let error = r.campo("error").and_then(Valor::como_texto).unwrap_or("");
        assert_eq!(estado, 400, "{peticion}: {error}");
        assert!(error.contains(motivo), "{peticion}: {error}");
    }
    let (estado, r) = mandar(&s, r#"{"accion":"reabrir","id":999}"#);
    assert_eq!(estado, 400, "{r:?}");
    assert_eq!(leer(&s), antes);
}

/// Las pantallas reconocen este rechazo por su texto para decirlo en llano: si cambia aquí, cambia allí.
#[test]
fn reabrir_lo_ya_reabierto_se_rechaza_con_el_texto_que_traducen_las_pantallas() {
    let (a, mut c) = sembrado("pend-reabierto");
    let s = servir(&a);
    let fichero = frontera();
    let rechazo = fichero
        .campo("reabrir_lo_ya_reabierto")
        .and_then(|r| r.campo("motor"))
        .and_then(Valor::como_texto)
        .unwrap();
    let (estado, r) = mandar(&s, r#"{"accion":"reabrir","id":6}"#);
    assert_eq!(estado, 200, "{r:?}");
    let (estado, r) = mandar(&s, r#"{"accion":"reabrir","id":6}"#);
    assert_eq!(estado, 400, "{r:?}");
    assert_eq!(r.campo("error").and_then(Valor::como_texto), Some(rechazo));
    let args = r#"{"op":"reopen","id":6,"generated_by_client":"usuario"}"#;
    let (texto, error) = herramienta(&mut c, 100.0, "vscode", "pending", args);
    assert!(error, "{texto}");
    assert_eq!(texto, format!("pending reopen: {rechazo}"));
}

#[test]
fn las_acciones_del_panel_hacen_lo_que_dicen_y_nombran_a_los_que_esperaban() {
    let (a, _c) = sembrado("pend-acciones");
    let s = servir(&a);
    let fichero = frontera();
    let acciones = lista_de(&fichero, "acciones_del_panel");
    let hacer = |i: usize| {
        let peticion = texto_json(&con_fecha(&acciones[i], "hasta"));
        let (estado, r) = mandar(&s, &peticion);
        assert_eq!(estado, 200, "{peticion}: {r:?}");
        assert_eq!(r.campo("success"), Some(&Valor::Booleano(true)));
        r
    };
    let espera = |lista: &Valor| pendiente(lista, 2.0).unwrap().campo("esperando_a").cloned();
    assert_ne!(espera(&leer(&s)), Some(Valor::Nulo));

    // Hecho sobre el 1: el 2 esperaba por él y se nombra.
    let r = hacer(0);
    assert_eq!(
        r.campo("siguientes"),
        Some(&json(r#"[{"id":2,"titulo":"Anunciar la versión nueva"}]"#))
    );
    let lista = leer(&s);
    assert!(pendiente(&lista, 1.0).is_none());
    assert_eq!(espera(&lista), Some(Valor::Nulo));
    let cerrado = &lista_de(&lista, "cerrados")[0];
    assert_eq!(
        cerrado.campo("prueba").and_then(Valor::como_texto),
        Some("Lo cerró el usuario en el Panel")
    );
    assert_eq!(
        cerrado.campo("cerrado_por").and_then(Valor::como_texto),
        Some("usuario")
    );

    // Posponer el 3.
    hacer(1);
    assert_ne!(
        pendiente(&leer(&s), 3.0).unwrap().campo("pospuesto_hasta"),
        Some(&Valor::Nulo)
    );

    // Descartar el 4.
    hacer(2);
    let lista = leer(&s);
    assert!(pendiente(&lista, 4.0).is_none());
    assert_eq!(ids_cerrados(&lista)[0], 4.0);

    // Reabrir el 1: vuelve y el 2 espera otra vez.
    let r = hacer(3);
    assert_eq!(
        r.campo("siguientes"),
        Some(&json(r#"[{"id":2,"titulo":"Anunciar la versión nueva"}]"#))
    );
    let lista = leer(&s);
    assert!(ids_vivos(&lista).contains(&1.0));
    assert_ne!(espera(&lista), Some(Valor::Nulo));
}

#[test]
fn los_argumentos_que_manda_vs_code_los_admite_pending() {
    let (a, mut c) = sembrado("pend-vscode");
    let s = servir(&a);
    let fichero = frontera();
    for (i, args) in lista_de(&fichero, "acciones_de_vscode").iter().enumerate() {
        let args = texto_json(&con_fecha(args, "until"));
        let (texto, error) = herramienta(&mut c, 100.0 + i as f64, "vscode", "pending", &args);
        assert!(!error, "{args}: {texto}");
    }
    let lista = leer(&s);
    // Hecho el 1 y reabierto al final; pospuesto el 3; descartado el 4.
    assert!(ids_vivos(&lista).contains(&1.0));
    assert!(pendiente(&lista, 4.0).is_none());
    assert_ne!(
        pendiente(&lista, 3.0).unwrap().campo("pospuesto_hasta"),
        Some(&Valor::Nulo)
    );
    let cuarto = &lista_de(&lista, "cerrados")[0];
    assert_eq!(
        cuarto.campo("prueba").and_then(Valor::como_texto),
        Some("Lo cerró el usuario en VS Code")
    );
    assert_eq!(
        cuarto.campo("cerrado_por").and_then(Valor::como_texto),
        Some("usuario")
    );
}
