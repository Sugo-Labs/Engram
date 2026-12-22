//! La entrada al panel sobre TCP real: el canje del vale por una sesión, lo que se exige a esa
//! petición, y el cierre y el latido de la sesión. Las reglas de caducidad y de tope, con reloj de
//! prueba, están en `demonio::accesos`.
#![expect(
    clippy::expect_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]

mod comun;

use comun::armado::Armado;
use comun::cruda::json;
use comun::herramientas::UnCubo;
use comun::rest::{con_rest, enviar, http_del_estado, pedir_sin_sesion, servir, Recibida, Rest};
use engram_motor::demonio::Documentos;
use engram_motor::json::{leer, Valor};
use std::sync::Arc;

const NO_SIRVE: &str = "Este enlace ya se ha usado o ha caducado. Vuelve a abrir el panel con engram panel o desde la extensión.";

fn demonio(nombre: &str) -> Armado {
    let mut a = Armado::nuevo(nombre);
    a.arrancar_con(|o| o.documentos = Documentos(Arc::new(UnCubo)));
    a
}

fn vale(a: &Armado) -> String {
    a.d()
        .estado()
        .accesos
        .emitir_vale()
        .expect("el sistema da aleatorio")
        .texto()
}

fn origen(s: &Rest) -> String {
    format!("Origin: http://127.0.0.1:{}\r\n", s.puerto())
}

/// El canje tal como lo manda el panel.
fn canjear(s: &Rest, vale: &str) -> Recibida {
    canjear_con(s, &origen(s), vale)
}

fn canjear_con(s: &Rest, extra: &str, vale: &str) -> Recibida {
    let cuerpo = format!(r#"{{"vale":"{vale}"}}"#);
    pedir_sin_sesion(s, "POST", "/api/sesion", extra, Some(&cuerpo))
}

fn sesion_de(r: &Recibida) -> String {
    assert_eq!(r.estado, 200, "{}", r.texto());
    let v = leer(&r.texto()).expect("el canje responde JSON");
    v.campo("sesion")
        .and_then(Valor::como_texto)
        .expect("el canje trae la sesión")
        .to_string()
}

fn estado_con(s: &Rest, metodo: &str, ruta: &str, sesion: &str) -> u16 {
    let extra = format!("Authorization: Bearer {sesion}\r\n");
    let cuerpo = (metodo == "POST").then_some("");
    pedir_sin_sesion(s, metodo, ruta, &extra, cuerpo).estado
}

fn exigir_rechazo(r: &Recibida) {
    assert_eq!(r.estado, 401);
    assert_eq!(r.cabecera("www-authenticate"), Some("Bearer"));
    assert_eq!(r.cabecera("cache-control"), Some("no-store"));
    assert_eq!(
        r.texto(),
        format!(r#"{{"error":"{NO_SIRVE}","isError":true}}"#)
    );
}

#[test]
fn un_vale_abre_una_sesion_que_abre_la_api() {
    let a = demonio("rest-canje");
    let s = servir(&a);
    let v = vale(&a);
    let r = canjear(&s, &v);
    let sesion = sesion_de(&r);
    assert_eq!(r.cabecera("cache-control"), Some("no-store"));
    assert!(sesion != v && sesion != a.testigo());
    assert_eq!(estado_con(&s, "GET", "/mcp/health", &sesion), 200);
    // `localhost` es el mismo panel con otro nombre.
    let extra = format!(
        "Origin: http://localhost:{}\r\nContent-Type: application/json; charset=utf-8\r\n",
        s.puerto()
    );
    let cuerpo = format!(r#"{{"vale":"{}"}}"#, vale(&a));
    let texto = format!(
        "POST /api/sesion HTTP/1.1\r\nHost: localhost:{}\r\nConnection: close\r\n{extra}Content-Length: {}\r\n\r\n{cuerpo}",
        s.puerto(),
        cuerpo.len()
    );
    sesion_de(&enviar(&s, texto.as_bytes()));
}

/// El vale presentado dos veces: el segundo recibe la misma 401 que un vale inventado, y la sesión que
/// abrió el primero deja de valer, sea de quien sea. Queda en el registro, sin el vale ni la sesión.
#[test]
fn el_segundo_canje_da_401_revoca_la_sesion_y_queda_en_el_registro() {
    let a = demonio("rest-doble-canje");
    let s = servir(&a);
    let v = vale(&a);
    let sesion = sesion_de(&canjear(&s, &v));
    assert_eq!(estado_con(&s, "GET", "/mcp/health", &sesion), 200);
    exigir_rechazo(&canjear(&s, &v));
    assert_eq!(estado_con(&s, "GET", "/mcp/health", &sesion), 401);
    let registro = a.log();
    assert!(
        registro.contains("se ha presentado dos veces"),
        "{registro}"
    );
    assert!(!registro.contains(&v) && !registro.contains(&sesion));
    // La sesión de otra pestaña no se entera.
    assert_eq!(estado_con(&s, "GET", "/mcp/health", &s.sesion), 200);
}

#[test]
fn dos_canjes_a_la_vez_no_dejan_ninguna_sesion_viva() {
    let a = demonio("rest-canjes-a-la-vez");
    let s = servir(&a);
    let v = vale(&a);
    let salida = std::sync::Barrier::new(4);
    let respuestas: Vec<Recibida> = std::thread::scope(|ambito| {
        let hilos: Vec<_> = (0..4)
            .map(|_| {
                ambito.spawn(|| {
                    salida.wait();
                    canjear(&s, &v)
                })
            })
            .collect();
        hilos.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let abiertas: Vec<&Recibida> = respuestas.iter().filter(|r| r.estado == 200).collect();
    assert_eq!(abiertas.len(), 1, "un vale abre una sola sesión");
    assert_eq!(
        estado_con(&s, "GET", "/mcp/health", &sesion_de(abiertas[0])),
        401
    );
}

#[test]
fn un_vale_que_no_existe_o_no_es_un_vale_recibe_la_misma_401() {
    let a = demonio("rest-vale-malo");
    let s = servir(&a);
    for malo in [
        "0".repeat(64),
        "0".repeat(63),
        String::new(),
        a.testigo(),
        s.sesion.clone(),
    ] {
        exigir_rechazo(&canjear(&s, &malo));
    }
    for cuerpo in ["", "{}", "null", "no es json", r#"{"vale":7}"#] {
        exigir_rechazo(&pedir_sin_sesion(
            &s,
            "POST",
            "/api/sesion",
            &origen(&s),
            Some(cuerpo),
        ));
    }
}

/// El canje solo se atiende si viene del propio panel. Ningún rechazo gasta el vale: al final, bien
/// presentado, todavía abre.
#[test]
fn el_canje_exige_el_origen_del_panel_y_no_gasta_el_vale() {
    let a = demonio("rest-canje-origen");
    let s = servir(&a);
    let (v, puerto) = (vale(&a), s.puerto());
    let propio = origen(&s);
    for (extra, por_que) in [
        (String::new(), "sin Origin"),
        ("Origin: \r\n".to_string(), "Origin vacío"),
        ("Origin: null\r\n".to_string(), "marco aislado o fichero"),
        (
            format!("Origin: http://127.0.0.1:{}\r\n", puerto ^ 1),
            "otro puerto",
        ),
        (
            format!("Origin: https://127.0.0.1:{puerto}\r\n"),
            "otro esquema",
        ),
        ("Origin: https://evil.example\r\n".to_string(), "otra web"),
        (format!("{propio}{propio}"), "dos Origin"),
        (format!("{propio}Origin: null\r\n"), "dos Origin distintos"),
    ] {
        assert_eq!(canjear_con(&s, &extra, &v).estado, 403, "{por_que}");
    }
    let cuerpo = format!(r#"{{"vale":"{v}"}}"#);
    let host_ajeno = format!(
        "POST /api/sesion HTTP/1.1\r\nHost: evil.example:{puerto}\r\nConnection: close\r\n{propio}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{cuerpo}",
        cuerpo.len()
    );
    assert_eq!(enviar(&s, host_ajeno.as_bytes()).estado, 403);
    sesion_de(&canjear(&s, &v));
}

#[test]
fn el_canje_exige_json_y_un_cuerpo_pequeno_y_no_gasta_el_vale() {
    let a = demonio("rest-canje-cuerpo");
    let s = servir(&a);
    let v = vale(&a);
    let cuerpo = format!(r#"{{"vale":"{v}"}}"#);
    for tipo in [
        "",
        "Content-Type: text/plain\r\n",
        "Content-Type: application/x-www-form-urlencoded\r\n",
        "Content-Type: application/jsonp\r\n",
    ] {
        let texto = format!(
            "POST /api/sesion HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n{}{tipo}Content-Length: {}\r\n\r\n{cuerpo}",
            s.puerto(),
            origen(&s),
            cuerpo.len()
        );
        assert_eq!(enviar(&s, texto.as_bytes()).estado, 415, "{tipo:?}");
    }
    let con_relleno = |total: usize| {
        let relleno = " ".repeat(total - cuerpo.len());
        pedir_sin_sesion(
            &s,
            "POST",
            "/api/sesion",
            &origen(&s),
            Some(&format!("{cuerpo}{relleno}")),
        )
    };
    assert_eq!(con_relleno(513).estado, 413);
    sesion_de(&con_relleno(512));
}

#[test]
fn la_sesion_cerrada_deja_de_abrir_y_el_latido_exige_sesion() {
    let a = demonio("rest-cerrar");
    let s = servir(&a);
    let sesion = sesion_de(&canjear(&s, &vale(&a)));
    assert_eq!(estado_con(&s, "POST", "/api/sesion/latido", &sesion), 204);
    assert_eq!(estado_con(&s, "POST", "/api/sesion/cerrar", &sesion), 204);
    for (metodo, ruta) in [
        ("GET", "/mcp/health"),
        ("POST", "/api/sesion/latido"),
        ("POST", "/api/sesion/cerrar"),
    ] {
        assert_eq!(estado_con(&s, metodo, ruta, &sesion), 401, "{ruta}");
    }
    assert_eq!(estado_con(&s, "GET", "/mcp/health", &s.sesion), 200);
}

/// `admin.panelVale`, la única fuente de vales: con el panel en marcha da uno que abre; sin panel es
/// `internal`, nunca el `bad_request` con el que contesta un demonio que no conoce el método.
#[test]
fn admin_panel_vale_da_un_vale_que_abre_o_dice_que_no_hay_panel() {
    let a = con_rest("rest-panel-vale", &[]);
    let mut c = a.cruda_autenticada();
    let r = c.llamar(1.0, "admin.panelVale", json("{}"));
    let vale = r
        .campo("result")
        .and_then(|r| r.campo("vale"))
        .and_then(Valor::como_texto)
        .unwrap();
    let puerto = http_del_estado(&a)
        .campo("port")
        .and_then(Valor::como_numero)
        .unwrap() as u16;
    let cuerpo = format!(r#"{{"vale":"{vale}"}}"#);
    let texto = format!(
        "POST /api/sesion HTTP/1.1\r\nHost: 127.0.0.1:{puerto}\r\nConnection: close\r\nOrigin: http://127.0.0.1:{puerto}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{cuerpo}",
        cuerpo.len()
    );
    let mut s = std::net::TcpStream::connect(("127.0.0.1", puerto)).unwrap();
    std::io::Write::write_all(&mut s, texto.as_bytes()).unwrap();
    let mut respuesta = String::new();
    std::io::Read::read_to_string(&mut s, &mut respuesta).unwrap();
    assert!(respuesta.starts_with("HTTP/1.1 200"), "{respuesta}");

    let sin_panel = demonio("rest-panel-vale-apagado");
    let r = sin_panel
        .cruda_autenticada()
        .llamar(1.0, "admin.panelVale", json("{}"));
    let codigo = r.campo("error").and_then(|e| e.campo("code"));
    assert_eq!(codigo.and_then(Valor::como_texto), Some("internal"));
}

/// La variable con la que el usuario quita la comprobación de quién abre el panel llega hasta el
/// canje, y cada apertura sin comprobar queda en el registro.
#[test]
fn la_comprobacion_de_quien_abre_el_panel_se_quita_con_su_variable() {
    let nota = "por ENGRAM_PANEL_SIN_COMPROBAR_DUENO (admitido)";
    for (valor, se_anota) in [("0", false), ("1", true)] {
        let a = con_rest(
            &format!("rest-sin-comprobar-{valor}"),
            &[("ENGRAM_PANEL_SIN_COMPROBAR_DUENO", valor)],
        );
        let s = servir(&a);
        let v = vale(&a);
        sesion_de(&canjear(&s, &v));
        let registro = a.log();
        assert_eq!(registro.contains(nota), se_anota, "{valor}: {registro}");
        assert!(!registro.contains(&v));
    }
}
