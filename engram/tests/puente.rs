#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]
#![expect(
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]

//! Pruebas de `engram puente` de extremo a extremo sobre el arnés de `paridad/mcp.rs` (es otro relé
//! de líneas hacia el demonio: mismo aislamiento, mismo demonio falso, mismo cierre de entrada).
//! Cubren el protocolo documentado en `engram_motor::puente`: petición-respuesta, varias en vuelo
//! casadas por `id`, orden de envío, sin arranque con el demonio caído (y que no lo levanta), con
//! arranque (demonio real de Rust, autoarrancado desde una instalación en el cajón), error del
//! demonio, tiempo agotado, líneas que no son una petición, kill switch y cierre limpio.
//!
//! Las pruebas se SERIALIZAN: cada sesión arranca procesos y, en la real, un demonio que abre su base.

mod paridad;

use engram_motor::json::{escribir, leer, Valor};
use paridad::comun::serie;
use paridad::mcp::{config_con_stats, ejecutar, Observado, Sesion};
use paridad::Demonio;

/// Línea de petición con los campos dados (`params` y `arrancar` en texto JSON tal cual).
fn peticion_puente(id: &str, metodo: &str, params: &str, arrancar: bool) -> String {
    format!(r#"{{"id":{id},"metodo":"{metodo}","params":{params},"arrancar":{arrancar}}}"#)
}

fn sesion(nombre: &str, demonio: Demonio) -> Sesion {
    Sesion::nueva(nombre, demonio).con_orden("puente")
}

/// Ejecuta la sesión exigiendo salida limpia (el cierre de la entrada es el cierre del puente).
fn correr(s: &Sesion) -> Observado {
    let _g = serie();
    let o = ejecutar(s);
    assert_eq!(
        o.codigo,
        Some(0),
        "[{}] debe salir limpio: {:?}",
        s.nombre,
        o.stderr
    );
    o
}

/// Las respuestas, ya como valores, en el orden en que salieron.
fn respuestas(o: &Observado) -> Vec<Valor> {
    o.lineas.iter().map(|l| leer(l).unwrap()).collect()
}

/// La respuesta con ese `id` (texto JSON: `1` o `"a"`).
fn de(o: &Observado, id: &str) -> Valor {
    let id = leer(id).unwrap();
    respuestas(o)
        .into_iter()
        .find(|r| r.campo("id") == Some(&id))
        .unwrap_or_else(|| panic!("falta la respuesta {id:?}: {:?}", o.lineas))
}

/// Código del error de una respuesta.
fn codigo(r: &Valor) -> &str {
    r.campo("error")
        .and_then(|e| e.campo("codigo"))
        .and_then(Valor::como_texto)
        .unwrap_or_else(|| panic!("no es un error: {r:?}"))
}

fn mensaje(r: &Valor) -> &str {
    r.campo("error")
        .and_then(|e| e.campo("mensaje"))
        .and_then(Valor::como_texto)
        .unwrap_or_default()
}

/// Una petición, una respuesta con su `id` y su `resultado` verbatim; el demonio recibe método y
/// parámetros tal cual.
#[test]
fn peticion_respuesta() {
    let s = sesion(
        "peticion-respuesta",
        Demonio::Falso(config_con_stats(None, "hecho")),
    )
    .envia(&peticion_puente("1", "admin.tools", "{}", true))
    .envia(&peticion_puente(
        r#""dos""#,
        "admin.ping",
        r#"{"x":1}"#,
        true,
    ))
    .envia(&peticion_puente(
        "3",
        "tool.call",
        r#"{"name":"stats","args":{}}"#,
        true,
    ))
    .espera(3);
    let o = correr(&s);
    assert_eq!(
        de(&o, "1")
            .campo("resultado")
            .unwrap()
            .campo("tools")
            .and_then(Valor::como_lista)
            .map(<[Valor]>::len),
        Some(1)
    );
    assert_eq!(
        de(&o, r#""dos""#),
        leer(r#"{"id":"dos","resultado":{}}"#).unwrap()
    );
    assert_eq!(
        de(&o, "3"),
        leer(r#"{"id":3,"resultado":{"content":[{"type":"text","text":"hecho"}]}}"#).unwrap()
    );
    assert_eq!(
        o.peticiones.as_deref(),
        Some(concat!(
            "{\"metodo\":\"admin.tools\",\"params\":{}}\n",
            "{\"metodo\":\"admin.ping\",\"params\":{\"x\":1}}\n",
            "{\"metodo\":\"tool.call\",\"params\":{\"name\":\"stats\",\"args\":{}}}\n",
        ))
    );
}

/// Varias en vuelo: una llamada lenta del demonio no retiene a las rápidas, y cada respuesta lleva
/// el `id` de SU petición (no se cruzan).
#[test]
fn varias_en_vuelo_casadas_por_id() {
    let s = sesion(
        "en-vuelo",
        Demonio::Falso(config_con_stats(Some(1500), "lento")),
    )
    .envia(&peticion_puente(
        r#""lenta""#,
        "tool.call",
        r#"{"name":"stats","args":{}}"#,
        true,
    ))
    .envia(&peticion_puente("2", "admin.tools", "{}", true))
    .envia(&peticion_puente("3", "admin.ping", "{}", true))
    .espera(3);
    let o = correr(&s);
    let ids: Vec<String> = respuestas(&o)
        .iter()
        // El id como texto JSON, para comparar sin depender de su tipo.
        .map(|r| escribir(r.campo("id").unwrap()).unwrap())
        .collect();
    assert_eq!(
        ids.last().map(String::as_str),
        Some("\"lenta\""),
        "la lenta sale la última: {ids:?}"
    );
    assert_eq!(
        de(&o, r#""lenta""#),
        leer(r#"{"id":"lenta","resultado":{"content":[{"type":"text","text":"lento"}]}}"#).unwrap()
    );
    assert!(de(&o, "2")
        .campo("resultado")
        .and_then(|r| r.campo("tools"))
        .is_some());
    assert_eq!(de(&o, "3"), leer(r#"{"id":3,"resultado":{}}"#).unwrap());
}

/// Las peticiones llegan al demonio en el orden de envío (`set` y `get` seguidos no se invierten).
#[test]
fn el_orden_de_envio_se_conserva() {
    let mut s = sesion("orden", Demonio::Falso("{}".to_string()));
    for n in 0..8 {
        s = s.envia(&peticion_puente(
            &n.to_string(),
            "admin.ping",
            &format!(r#"{{"n":{n}}}"#),
            true,
        ));
    }
    let o = correr(&s.espera(8));
    let esperado: String = (0..8)
        .map(|n| format!("{{\"metodo\":\"admin.ping\",\"params\":{{\"n\":{n}}}}}\n"))
        .collect();
    assert_eq!(o.peticiones.as_deref(), Some(esperado.as_str()));
}

/// Sin demonio y SIN arranque: respuesta normal `sin_daemon`, el proceso sigue vivo y NO levanta
/// un demonio (la segunda consulta, tras una pausa, sigue sin encontrarlo). Con arranque, el
/// demonio real se lanza y contesta.
#[test]
fn sin_arranque_no_resucita_y_con_arranque_si() {
    let s = sesion("arranque", Demonio::Real)
        .envia(&peticion_puente("1", "admin.status", "{}", false))
        .espera(1)
        .con_pausa(1500)
        .envia(&peticion_puente("2", "admin.status", "{}", false))
        .espera(2)
        .envia(&peticion_puente("3", "admin.ping", "{}", true))
        .espera(3);
    let o = correr(&s);
    assert_eq!(codigo(&de(&o, "1")), "sin_daemon", "{:?}", o.lineas);
    assert_eq!(codigo(&de(&o, "2")), "sin_daemon", "{:?}", o.lineas);
    assert!(de(&o, "3").campo("resultado").is_some(), "{:?}", o.lineas);
}

/// El error del demonio viaja con su código y su mensaje; un demonio mudo agota el `tiempo_ms`.
#[test]
fn error_del_demonio_y_tiempo_agotado() {
    let cfg = r#"{"tool_call":{"modo":"error","codigo":"unknown_tool","mensaje":"no existe"}}"#;
    let o = correr(
        &sesion("error-demonio", Demonio::Falso(cfg.to_string()))
            .envia(&peticion_puente(
                "1",
                "tool.call",
                r#"{"name":"x","args":{}}"#,
                true,
            ))
            .espera(1),
    );
    let r = de(&o, "1");
    assert_eq!((codigo(&r), mensaje(&r)), ("unknown_tool", "no existe"));

    let cfg = r#"{"tool_call":{"modo":"mudo"}}"#;
    let o = correr(
        &sesion("tiempo-agotado", Demonio::Falso(cfg.to_string()))
            .envia(r#"{"id":1,"metodo":"tool.call","params":{"name":"x","args":{}},"arrancar":true,"tiempo_ms":300}"#)
            .envia(&peticion_puente("2", "admin.ping", "{}", true))
            .espera(2),
    );
    assert_eq!(codigo(&de(&o, "1")), "timeout");
    assert_eq!(de(&o, "2"), leer(r#"{"id":2,"resultado":{}}"#).unwrap());
}

/// Lo que no es una petición se contesta con `bad_request` sin cerrar el puente: el `id` vuelve
/// si se pudo leer y es `null` si no; las líneas vacías se saltan; la siguiente petición vale.
#[test]
fn lineas_que_no_son_peticiones() {
    let s = sesion("lineas-invalidas", Demonio::Falso("{}".to_string()))
        .envia("esto no es json")
        .envia("")
        .envia("[1,2]")
        .envia(r#"{"id":5}"#)
        .envia(r#"{"id":6,"metodo":"admin.ping","params":[]}"#)
        .envia(r#"{"id":7,"metodo":"admin.ping","arrancar":"si"}"#)
        .envia(&peticion_puente("8", "admin.ping", "{}", true))
        // Seis respuestas, no siete: la línea vacía no es una petición ni un error y se salta sin
        // contestar (`mensaje::interpretar` devuelve `Ok(None)`). Piden respuesta las otras seis:
        // dos `id: null` (texto no JSON y `[1,2]`) y los ids 5, 6, 7 y 8. Pedir siete agotaba el
        // tope de espera de 20 s.
        .espera(6);
    let o = correr(&s);
    assert_eq!(o.lineas.len(), 6, "{:?}", o.lineas);
    let todas = respuestas(&o);
    let nulos: Vec<&Valor> = todas
        .iter()
        .filter(|r| r.campo("id") == Some(&Valor::Nulo))
        .collect();
    assert_eq!(nulos.len(), 2, "{:?}", o.lineas);
    assert!(nulos.iter().all(|r| codigo(r) == "bad_request"));
    for id in ["5", "6", "7"] {
        assert_eq!(codigo(&de(&o, id)), "bad_request", "id {id}");
    }
    assert_eq!(de(&o, "8"), leer(r#"{"id":8,"resultado":{}}"#).unwrap());
}

/// `ENGRAM_DAEMON=0`: no se contacta con el demonio aunque haya uno vivo, y se dice por qué.
#[test]
fn kill_switch_no_contacta() {
    let s = sesion("kill-switch", Demonio::Falso("{}".to_string()))
        .envia(&peticion_puente("1", "admin.ping", "{}", true))
        .envia(&peticion_puente("2", "admin.status", "{}", false))
        .espera(2)
        .con_env("ENGRAM_DAEMON", "0");
    let o = correr(&s);
    assert_eq!(o.peticiones, None, "no debía llegar nada al demonio");
    for id in ["1", "2"] {
        let r = de(&o, id);
        assert_eq!(codigo(&r), "sin_daemon");
        assert!(mensaje(&r).contains("ENGRAM_DAEMON=0"), "{r:?}");
    }
}

/// Al cerrarse la entrada el puente sale con 0 y no deja respuestas a medias: la petición lenta
/// enviada justo antes del cierre se contesta antes de salir.
#[test]
fn cierre_de_entrada_espera_lo_en_vuelo() {
    let cfg = r#"{"tool_call":{"retardo_ms":800,"resultado":{"content":[{"type":"text","text":"tarde"}]}}}"#;
    // Sin `espera`: la entrada se cierra nada más enviar.
    let s = sesion("cierre", Demonio::Falso(cfg.to_string())).envia(&peticion_puente(
        "1",
        "tool.call",
        r#"{"name":"x","args":{}}"#,
        true,
    ));
    let o = correr(&s);
    assert_eq!(o.lineas.len(), 1, "{:?}", o.lineas);
    assert!(o.lineas[0].contains("tarde"));
}
