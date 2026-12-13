//! Pruebas del TLS del sistema contra servidores PÚBLICOS de prueba (`#[ignore]`: necesitan red).
//!
//! No se puede montar un servidor TLS local de confianza sin instalar un certificado en el
//! sistema, y eso está prohibido; por eso la validación se comprueba contra los casos negativos
//! públicos de badssl.com y un servidor bueno. Se lanzan a mano:
//! `cargo test -p engram-motor --lib red::tls::pruebas_publicas -- --ignored --test-threads 1`.
//! En las peticiones no viaja ningún dato del usuario ni del proyecto (User-Agent genérico).

use std::io::{Read, Write};
use std::time::Duration;

use super::{ErrorTls, MotivoCertificado};
use crate::red::{Conexion, ErrorConexion, Plazos, Url};

fn plazos() -> Plazos {
    Plazos {
        conexion: Duration::from_secs(20),
        inactividad: Duration::from_secs(20),
    }
}

fn abrir(url: &str) -> Result<Conexion, ErrorConexion> {
    Conexion::abrir(&Url::leer(url).unwrap(), &plazos())
}

/// Pide la ruta de `url` y devuelve la respuesta entera (la conexión se cierra al acabar).
fn pedir_raiz(url: &str) -> String {
    let u = Url::leer(url).unwrap();
    let mut c = Conexion::abrir(&u, &plazos()).unwrap();
    let peticion = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: prueba-tls\r\nConnection: close\r\n\r\n",
        u.ruta(),
        u.cabecera_host()
    );
    c.write_all(peticion.as_bytes()).unwrap();
    let mut respuesta = Vec::new();
    c.read_to_end(&mut respuesta).unwrap();
    String::from_utf8_lossy(&respuesta).into_owned()
}

fn motivo_de(r: Result<Conexion, ErrorConexion>) -> Option<MotivoCertificado> {
    match r {
        Err(ErrorConexion::Tls(ErrorTls::Certificado { motivo, detalle })) => {
            eprintln!("rechazo: {motivo:?} {detalle}");
            Some(motivo)
        }
        Err(otro) => panic!("se esperaba un rechazo de certificado: {otro}"),
        Ok(_) => panic!("se esperaba un rechazo de certificado y CONECTÓ"),
    }
}

#[test]
#[ignore = "red: servidor público bueno"]
fn servidor_bueno_conecta_y_responde() {
    let r = pedir_raiz("https://badssl.com/");
    assert!(r.starts_with("HTTP/1.1 200"), "{}", &r[..r.len().min(200)]);
}

/// El servidor devuelve la versión negociada en el cuerpo. Con TLS 1.3 manda además tickets de
/// sesión tras el apretón, que SChannel entrega como `SEC_I_RENEGOTIATE`: esta prueba recorre ese
/// camino de vuelta al lazo de apretón a mitad de lectura.
#[test]
#[ignore = "red: servidor público bueno con TLS 1.3"]
fn servidor_tls_1_3_conecta_y_lee_tras_los_tickets() {
    let r = pedir_raiz("https://www.cloudflare.com/cdn-cgi/trace");
    assert!(r.starts_with("HTTP/1.1 200"), "{}", &r[..r.len().min(200)]);
    let version = r.lines().find(|l| l.starts_with("tls=")).unwrap_or("tls=?");
    eprintln!("versión negociada: {version}");
    assert!(
        version == "tls=TLSv1.3" || version == "tls=TLSv1.2",
        "{version}"
    );
}

#[test]
#[ignore = "red: servidor público bueno con solo TLS 1.2"]
fn servidor_solo_tls_1_2_conecta() {
    let r = pedir_raiz("https://tls-v1-2.badssl.com:1012/");
    assert!(r.starts_with("HTTP/1.1 200"), "{}", &r[..r.len().min(200)]);
}

#[test]
#[ignore = "red: badssl.com caducado"]
fn caducado_se_rechaza() {
    assert_eq!(
        motivo_de(abrir("https://expired.badssl.com/")),
        Some(MotivoCertificado::Caducado)
    );
}

#[test]
#[ignore = "red: badssl.com nombre equivocado"]
fn nombre_equivocado_se_rechaza() {
    assert_eq!(
        motivo_de(abrir("https://wrong.host.badssl.com/")),
        Some(MotivoCertificado::NombreDistinto)
    );
}

#[test]
#[ignore = "red: badssl.com autofirmado"]
fn autofirmado_se_rechaza() {
    assert_eq!(
        motivo_de(abrir("https://self-signed.badssl.com/")),
        Some(MotivoCertificado::RaizNoFiable)
    );
}

#[test]
#[ignore = "red: badssl.com raíz no fiable"]
fn raiz_no_fiable_se_rechaza() {
    assert_eq!(
        motivo_de(abrir("https://untrusted-root.badssl.com/")),
        Some(MotivoCertificado::RaizNoFiable)
    );
}

#[test]
#[ignore = "red: badssl.com solo TLS 1.0"]
fn tls_1_0_se_rechaza() {
    let r = abrir("https://tls-v1-0.badssl.com:1010/");
    match r {
        Err(ErrorConexion::Tls(e)) => eprintln!("rechazo: {e}"),
        Err(otro) => panic!("se esperaba un fallo de TLS: {otro}"),
        Ok(_) => panic!("conectó con un servidor que solo habla TLS 1.0"),
    }
}

#[test]
#[ignore = "red: badssl.com solo TLS 1.1"]
fn tls_1_1_se_rechaza() {
    let r = abrir("https://tls-v1-1.badssl.com:1011/");
    match r {
        Err(ErrorConexion::Tls(e)) => eprintln!("rechazo: {e}"),
        Err(otro) => panic!("se esperaba un fallo de TLS: {otro}"),
        Ok(_) => panic!("conectó con un servidor que solo habla TLS 1.1"),
    }
}

/// HTTP de extremo a extremo sobre TLS: el cliente HTTP con el TLS inyectado por `Conexion`.
#[test]
#[ignore = "red: servidor público bueno, por el cliente HTTP"]
fn https_de_extremo_a_extremo_con_el_cliente_http() {
    use crate::red::http::{pedir, Opciones, Peticion};
    let opciones = Opciones {
        plazos: plazos(),
        agente: "prueba-tls".to_string(),
        ..Opciones::default()
    };
    let r = pedir(
        &Peticion::get(Url::leer("https://badssl.com/").unwrap()).unwrap(),
        &opciones,
    )
    .unwrap();
    eprintln!("estado {} y {} bytes", r.estado, r.cuerpo.len());
    assert_eq!(r.estado, 200);
    assert!(!r.cuerpo.is_empty());
}

/// WebSocket sobre TLS contra un servidor público de eco: ejercita la espera con plazo sobre la
/// sesión TLS (latido sin hilo por conexión) y el cierre con código.
#[test]
#[ignore = "red: servidor público de eco WebSocket"]
fn wss_eco_espera_con_plazo_y_cierre() {
    use crate::red::websocket::{CodigoCierre, Lectura, OpcionesWs, WebSocket};
    use std::time::Instant;
    let opciones = OpcionesWs {
        plazos: plazos(),
        agente: "prueba-tls".to_string(),
        ..OpcionesWs::default()
    };
    let mut ws =
        WebSocket::conectar(&Url::leer("wss://echo.websocket.org/").unwrap(), &opciones).unwrap();
    ws.enviar_texto("eco ñ").unwrap();
    // El servidor saluda con un mensaje propio antes del eco: se leen unos pocos.
    let mut eco = false;
    for _ in 0..4 {
        match ws.leer(Instant::now() + Duration::from_secs(10)).unwrap() {
            Lectura::Texto(t) if t == "eco ñ" => {
                eco = true;
                break;
            }
            otra => eprintln!("antes del eco: {otra:?}"),
        }
    }
    assert!(eco, "no llegó el eco");
    let t = Instant::now();
    assert_eq!(
        ws.leer(Instant::now() + Duration::from_millis(500))
            .unwrap(),
        Lectura::PlazoVencido
    );
    eprintln!("plazo vencido en {:?}", t.elapsed());
    let cierre = ws
        .cerrar(
            CodigoCierre::NORMAL,
            "",
            Instant::now() + Duration::from_secs(10),
        )
        .unwrap();
    eprintln!("cierre del servidor: {cierre:?}");
}
