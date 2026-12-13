//! Pruebas del cliente WebSocket contra un servidor de guion en bucle local (TCP llano), con los
//! vectores del RFC 6455 §5.7 y tramas malformadas.

use super::*;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread::{self, JoinHandle};

/// Servidor de una conexión: hace lo que diga el guion con el socket ya aceptado.
fn servidor(guion: impl FnOnce(TcpStream) + Send + 'static) -> (u16, JoinHandle<()>) {
    let oyente = TcpListener::bind("127.0.0.1:0").unwrap();
    let puerto = oyente.local_addr().unwrap().port();
    let hilo = thread::spawn(move || {
        let (s, _) = oyente.accept().unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        guion(s);
    });
    (puerto, hilo)
}

/// Lee la petición de apertura y devuelve la clave.
fn leer_apertura(s: &mut TcpStream) -> String {
    let mut datos = Vec::new();
    let mut b = [0u8; 1];
    while !datos.ends_with(b"\r\n\r\n") {
        assert_eq!(s.read(&mut b).unwrap(), 1);
        datos.push(b[0]);
    }
    let cabeza = String::from_utf8(datos).unwrap();
    assert!(cabeza.starts_with("GET /colmena HTTP/1.1\r\n"), "{cabeza}");
    for linea in [
        "Upgrade: websocket",
        "Connection: Upgrade",
        "Sec-WebSocket-Version: 13",
    ] {
        assert!(
            cabeza.contains(&format!("{linea}\r\n")),
            "{linea} en {cabeza}"
        );
    }
    cabeza
        .lines()
        .find_map(|l| l.strip_prefix("Sec-WebSocket-Key: "))
        .unwrap()
        .to_string()
}

/// Apretón correcto del servidor, con `pegado` justo detrás del 101 en la misma escritura.
fn aceptar(s: &mut TcpStream, pegado: &[u8]) {
    let clave = leer_apertura(s);
    let mut r = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
        apreton::aceptacion(&clave)
    )
    .into_bytes();
    r.extend_from_slice(pegado);
    s.write_all(&r).unwrap();
}

/// Lee una trama del cliente, comprueba que viene enmascarada y la desenmascara.
fn trama_del_cliente(s: &mut TcpStream) -> (u8, Vec<u8>) {
    let mut c = [0u8; 2];
    s.read_exact(&mut c).unwrap();
    assert_eq!(c[0] & 0x80, 0x80, "el cliente manda siempre FIN");
    assert_eq!(c[1] & 0x80, 0x80, "el cliente debe enmascarar");
    let n = match c[1] & 0x7F {
        126 => {
            let mut l = [0u8; 2];
            s.read_exact(&mut l).unwrap();
            u64::from(u16::from_be_bytes(l))
        }
        127 => {
            let mut l = [0u8; 8];
            s.read_exact(&mut l).unwrap();
            u64::from_be_bytes(l)
        }
        n => u64::from(n),
    };
    let mut m = [0u8; 4];
    s.read_exact(&mut m).unwrap();
    let mut carga = vec![0u8; n as usize];
    s.read_exact(&mut carga).unwrap();
    for (i, b) in carga.iter_mut().enumerate() {
        *b ^= m[i % 4];
    }
    (c[0] & 0x0F, carga)
}

fn opciones() -> OpcionesWs {
    OpcionesWs {
        plazos: Plazos {
            conexion: Duration::from_secs(5),
            inactividad: Duration::from_secs(3),
        },
        plazo_apreton: Duration::from_secs(5),
        tope_trama: 70_000,
        tope_mensaje: 100_000,
        agente: "prueba/1".to_string(),
    }
}

fn conectar(p: u16) -> Result<WebSocket<Conexion>, ErrorWebSocket> {
    WebSocket::conectar(
        &Url::leer(&format!("ws://127.0.0.1:{p}/colmena")).unwrap(),
        &opciones(),
    )
}

fn pronto() -> Instant {
    Instant::now() + Duration::from_secs(3)
}

/// El servidor manda `bytes` tras el apretón y luego comprueba el cierre que manda el cliente.
fn protocolo_roto(bytes: &'static [u8], codigo_esperado: u16) {
    let (p, h) = servidor(move |mut s| {
        aceptar(&mut s, &[]);
        s.write_all(bytes).unwrap();
        let (op, carga) = trama_del_cliente(&mut s);
        assert_eq!(op, 0x8);
        assert_eq!(u16::from_be_bytes([carga[0], carga[1]]), codigo_esperado);
    });
    let mut ws = conectar(p).unwrap();
    match ws.leer(pronto()) {
        Err(ErrorWebSocket::Protocolo { codigo, .. }) => {
            assert_eq!(codigo.valor(), codigo_esperado)
        }
        otro => panic!("se esperaba violación {codigo_esperado}: {otro:?}"),
    }
    assert!(!ws.esta_abierto());
    assert!(matches!(ws.enviar_texto("x"), Err(ErrorWebSocket::Cerrado)));
    h.join().unwrap();
}

#[test]
fn apreton_eco_y_trama_pegada_al_101() {
    let (p, h) = servidor(|mut s| {
        // El primer mensaje llega en la misma escritura que el 101.
        aceptar(&mut s, &[0x81, 0x05, 0x48, 0x65, 0x6c, 0x6c, 0x6f]);
        let (op, carga) = trama_del_cliente(&mut s);
        assert_eq!((op, carga.as_slice()), (0x1, &b"hola \xc3\xb1"[..]));
        let (op, carga) = trama_del_cliente(&mut s);
        assert_eq!((op, carga.len()), (0x2, 70_000));
    });
    let mut ws = conectar(p).unwrap();
    assert_eq!(
        ws.leer(pronto()).unwrap(),
        Lectura::Texto("Hello".to_string())
    );
    ws.enviar_texto("hola ñ").unwrap();
    ws.enviar_dato(Opcode::Binario, &vec![3u8; 70_000]).unwrap();
    h.join().unwrap();
}

#[test]
fn vectores_del_rfc_6455_5_7_por_la_red() {
    let (p, h) = servidor(|mut s| {
        aceptar(&mut s, &[]);
        s.write_all(&[0x01, 0x03, 0x48, 0x65, 0x6c]).unwrap();
        // Un ping entre fragmentos (los de control pueden intercalarse).
        s.write_all(&[0x89, 0x05, 0x48, 0x65, 0x6c, 0x6c, 0x6f])
            .unwrap();
        s.write_all(&[0x80, 0x02, 0x6c, 0x6f]).unwrap();
        let (op, carga) = trama_del_cliente(&mut s);
        assert_eq!(
            (op, carga.as_slice()),
            (0xA, &b"Hello"[..]),
            "pong con la carga del ping"
        );
        let mut d = vec![0x82, 0x7E, 0x01, 0x00];
        d.extend(std::iter::repeat_n(1u8, 256));
        let mut grande = vec![0x82, 0x7F, 0, 0, 0, 0, 0, 1, 0, 0];
        grande.extend(std::iter::repeat_n(2u8, 65_536));
        s.write_all(&d).unwrap();
        s.write_all(&grande).unwrap();
        s.write_all(&[0x8A, 0x01, 0x07]).unwrap();
    });
    let mut ws = conectar(p).unwrap();
    assert_eq!(ws.leer(pronto()).unwrap(), Lectura::Ping(b"Hello".to_vec()));
    assert_eq!(
        ws.leer(pronto()).unwrap(),
        Lectura::Texto("Hello".to_string())
    );
    assert_eq!(ws.leer(pronto()).unwrap(), Lectura::Binario(vec![1u8; 256]));
    assert_eq!(
        ws.leer(pronto()).unwrap(),
        Lectura::Binario(vec![2u8; 65_536])
    );
    assert_eq!(ws.leer(pronto()).unwrap(), Lectura::Pong(vec![7]));
    h.join().unwrap();
}

#[test]
fn aceptacion_equivocada_se_rechaza() {
    let (p, h) = servidor(|mut s| {
        leer_apertura(&mut s);
        s.write_all(
            b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n",
        )
        .unwrap();
    });
    let r = conectar(p);
    assert!(
        matches!(r, Err(ErrorWebSocket::AceptacionInvalida { .. })),
        "{r:?}"
    );
    h.join().unwrap();
}

#[test]
fn respuestas_de_apertura_invalidas() {
    // (respuesta, `Some(estado)` si debe ser `Rechazado`; `None` si `AceptacionInvalida`)
    let casos = [
        ("HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n", Some(403)),
        ("HTTP/1.1 101 X\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {A}\r\n\r\n", None),
        ("HTTP/1.1 101 X\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: {A}\r\n\r\n", None),
        (
            "HTTP/1.1 101 X\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {A}\r\nSec-WebSocket-Extensions: permessage-deflate\r\n\r\n",
            None,
        ),
    ];
    for (respuesta, rechazo) in casos {
        let (p, h) = servidor(move |mut s| {
            let clave = leer_apertura(&mut s);
            let r = respuesta.replace("{A}", &apreton::aceptacion(&clave));
            s.write_all(r.as_bytes()).unwrap();
        });
        let r = conectar(p);
        let bien = match (rechazo, &r) {
            (Some(e), Err(ErrorWebSocket::Rechazado { estado })) => e == *estado,
            (None, Err(ErrorWebSocket::AceptacionInvalida { .. })) => true,
            _ => false,
        };
        assert!(bien, "{respuesta}: {r:?}");
        h.join().unwrap();
    }
}

#[test]
fn tramas_malformadas_se_cierran_con_1002() {
    protocolo_roto(&[0x81, 0x85, 1, 2, 3, 4, 0, 0, 0, 0, 0], 1002); // máscara del servidor
    protocolo_roto(&[0x82, 0x7E, 0x00, 0x05, 1, 2, 3, 4, 5], 1002); // longitud falsa (no mínima)
    protocolo_roto(&[0x82, 0x7F, 0x80, 0, 0, 0, 0, 0, 0, 1], 1002); // longitud con el bit alto
    protocolo_roto(&[0x09, 0x00], 1002); // ping sin FIN
    protocolo_roto(&[0xC1, 0x00], 1002); // RSV1 sin extensión
    protocolo_roto(&[0x83, 0x00], 1002); // opcode reservado
    protocolo_roto(&[0x80, 0x01, 0x61], 1002); // continuación sin mensaje
    protocolo_roto(&[0x01, 0x01, 0x61, 0x81, 0x01, 0x62], 1002); // mensaje nuevo a mitad de otro
    protocolo_roto(&[0x88, 0x01, 0x03], 1002); // cierre de un byte
    protocolo_roto(&[0x88, 0x02, 0x03, 0xED], 1002); // código 1005 (reservado)
}

#[test]
fn texto_no_utf8_se_cierra_con_1007_y_topes_con_1009() {
    protocolo_roto(&[0x81, 0x02, 0xC3, 0x28], 1007);
    protocolo_roto(&[0x88, 0x04, 0x03, 0xE8, 0xC3, 0x28], 1007); // motivo de cierre no UTF-8
                                                                 // Trama de 80 000 bytes anunciada con tope de 70 000: se corta sin esperar la carga.
    protocolo_roto(&[0x82, 0x7F, 0, 0, 0, 0, 0, 1, 0x38, 0x80], 1009);
    // Dos fragmentos de 60 000 superan el tope de mensaje de 100 000.
    static FRAGMENTOS: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    let f = FRAGMENTOS.get_or_init(|| {
        let mut f = vec![0x02, 0x7E, 0xEA, 0x60];
        f.extend(std::iter::repeat_n(0u8, 60_000));
        f.extend_from_slice(&[0x80, 0x7E, 0xEA, 0x60]);
        f.extend(std::iter::repeat_n(0u8, 60_000));
        f
    });
    protocolo_roto(f, 1009);
}

#[test]
fn cierre_del_servidor_con_codigos_del_contrato() {
    for (codigo, motivo) in [(4001u16, "carnet_caducado"), (4003, "revocado"), (1000, "")] {
        let (p, h) = servidor(move |mut s| {
            aceptar(&mut s, &[]);
            let mut t = vec![0x88, (2 + motivo.len()) as u8];
            t.extend_from_slice(&codigo.to_be_bytes());
            t.extend_from_slice(motivo.as_bytes());
            s.write_all(&t).unwrap();
            let (op, carga) = trama_del_cliente(&mut s);
            assert_eq!(op, 0x8);
            assert_eq!(
                u16::from_be_bytes([carga[0], carga[1]]),
                codigo,
                "se devuelve el código"
            );
        });
        let mut ws = conectar(p).unwrap();
        let l = ws.leer(pronto()).unwrap();
        assert_eq!(
            l,
            Lectura::Cerrado(Cierre {
                codigo: CodigoCierre::nuevo(codigo),
                motivo: motivo.to_string()
            })
        );
        assert!(matches!(ws.leer(pronto()), Err(ErrorWebSocket::Cerrado)));
        h.join().unwrap();
    }
}

#[test]
fn cierre_del_cliente_espera_el_del_servidor() {
    let (p, h) = servidor(|mut s| {
        aceptar(&mut s, &[]);
        // Un mensaje que ya iba de camino: el cliente lo descarta mientras cierra.
        s.write_all(&[0x81, 0x01, 0x61]).unwrap();
        let (op, carga) = trama_del_cliente(&mut s);
        assert_eq!(op, 0x8);
        assert_eq!(&carga[..2], &1000u16.to_be_bytes());
        assert_eq!(&carga[2..], "adiós".as_bytes());
        s.write_all(&[0x88, 0x02, 0x03, 0xE8]).unwrap();
    });
    let mut ws = conectar(p).unwrap();
    let c = ws.cerrar(CodigoCierre::NORMAL, "adiós", pronto()).unwrap();
    assert_eq!(c.and_then(|c| c.codigo), Some(CodigoCierre::NORMAL));
    assert!(matches!(ws.enviar_texto("x"), Err(ErrorWebSocket::Cerrado)));
    h.join().unwrap();
}

#[test]
fn lectura_con_plazo_conserva_la_trama_a_medias() {
    let (p, h) = servidor(|mut s| {
        aceptar(&mut s, &[]);
        // Media trama (anuncia 5 bytes, manda 2) y silencio.
        s.write_all(&[0x81, 0x05, 0x48, 0x65]).unwrap();
        // El latido del cliente llega entre lecturas. Leerlo antes de seguir también evita un
        // cierre con datos sin leer, que en Windows manda RST y borra lo pendiente del cliente.
        let (op, carga) = trama_del_cliente(&mut s);
        assert_eq!((op, carga.as_slice()), (0x9, &b"latido"[..]));
        s.write_all(&[0x6c, 0x6c, 0x6f]).unwrap();
        // Ahora media trama y corte del TCP.
        s.write_all(&[0x81, 0x05, 0x48]).unwrap();
    });
    let mut ws = conectar(p).unwrap();
    // Sin cota de reloj: el servidor no manda nada más hasta que el cliente envía su latido, y
    // eso ocurre DESPUÉS de esta lectura; el único modo de que `leer` vuelva con `PlazoVencido`
    // es que corte por su plazo. Medir «< 350 ms» decidía la prueba por la carga de la máquina.
    assert_eq!(
        ws.leer(Instant::now() + Duration::from_millis(100))
            .unwrap(),
        Lectura::PlazoVencido
    );
    assert!(ws.esta_abierto());
    // El dueño puede mandar su latido entre lecturas.
    ws.enviar_dato(Opcode::Ping, b"latido").unwrap();
    assert_eq!(
        ws.leer(pronto()).unwrap(),
        Lectura::Texto("Hello".to_string())
    );
    h.join().unwrap();
    assert!(matches!(
        ws.leer(pronto()),
        Err(ErrorWebSocket::ConexionPerdida)
    ));
    assert!(!ws.esta_abierto());
}

#[test]
fn codigos_de_cierre_validos() {
    for valido in [
        1000, 1001, 1002, 1003, 1007, 1011, 1014, 3000, 4001, 4003, 4999,
    ] {
        assert!(CodigoCierre::nuevo(valido).is_some(), "{valido}");
    }
    for invalido in [0, 999, 1004, 1005, 1006, 1015, 2999, 5000] {
        assert!(CodigoCierre::nuevo(invalido).is_none(), "{invalido}");
    }
    assert!(matches!(
        WebSocket::conectar(&Url::leer("http://127.0.0.1:1/").unwrap(), &opciones()),
        Err(ErrorWebSocket::EsquemaNoWs { .. })
    ));
    assert_eq!(cuerpo_de_cierre(None, "x"), Vec::<u8>::new());
    let largo = "ñ".repeat(100);
    let c = cuerpo_de_cierre(Some(CodigoCierre::NORMAL), &largo);
    assert_eq!(c.len(), 2 + 122, "recorta en un límite de carácter");
}

// ---------------------------------------------------------------------------------------------
// Lado servidor (característica `servidor-ws-de-pruebas`): el cliente propio contra el servidor
// propio, y el servidor contra un cliente de guion que rompe la apertura o la máscara.
// ---------------------------------------------------------------------------------------------

/// Servidor de una conexión que acepta con [`WebSocket::aceptar`] y sigue con `guion`.
fn servidor_ws(
    guion: impl FnOnce(Result<WebSocket<TcpStream>, ErrorWebSocket>) + Send + 'static,
) -> (u16, JoinHandle<()>) {
    servidor(|s| guion(WebSocket::aceptar(s, &opciones())))
}

#[test]
fn el_servidor_propio_habla_con_el_cliente_propio() {
    let (p, h) = servidor_ws(|ws| {
        let mut ws = ws.unwrap();
        assert_eq!(ws.leer(pronto()).unwrap(), Lectura::Texto("hola".into()));
        ws.enviar_texto("adiós").unwrap();
        // El cliente cierra: el servidor ve su código y le devuelve el cierre.
        let Lectura::Cerrado(c) = ws.leer(pronto()).unwrap() else {
            panic!("se esperaba el cierre");
        };
        assert_eq!(c.codigo, Some(CodigoCierre::NORMAL));
    });
    let mut ws = conectar(p).unwrap();
    ws.enviar_texto("hola").unwrap();
    assert_eq!(ws.leer(pronto()).unwrap(), Lectura::Texto("adiós".into()));
    let eco = ws.cerrar(CodigoCierre::NORMAL, "fin", pronto()).unwrap();
    assert_eq!(eco.and_then(|c| c.codigo), Some(CodigoCierre::NORMAL));
    h.join().unwrap();
}

#[test]
fn el_cierre_del_servidor_llega_con_su_codigo_de_aplicacion() {
    let (p, h) = servidor_ws(|ws| {
        let mut ws = ws.unwrap();
        let codigo = CodigoCierre::nuevo(4003).unwrap();
        let eco = ws.cerrar(codigo, "revocado", pronto()).unwrap();
        assert_eq!(eco.and_then(|c| c.codigo), Some(codigo));
    });
    let mut ws = conectar(p).unwrap();
    let Lectura::Cerrado(c) = ws.leer(pronto()).unwrap() else {
        panic!("se esperaba el cierre");
    };
    assert_eq!(c.codigo.map(CodigoCierre::valor), Some(4003));
    assert_eq!(c.motivo, "revocado");
    h.join().unwrap();
}

#[test]
fn el_servidor_rechaza_una_apertura_que_no_es_websocket() {
    let (p, h) = servidor_ws(|ws| {
        assert!(matches!(ws, Err(ErrorWebSocket::AceptacionInvalida { .. })));
    });
    let mut s = TcpStream::connect(("127.0.0.1", p)).unwrap();
    s.write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        .unwrap();
    let mut respuesta = String::new();
    s.read_to_string(&mut respuesta).unwrap();
    assert!(respuesta.starts_with("HTTP/1.1 400 "), "{respuesta}");
    h.join().unwrap();
}

#[test]
fn el_servidor_cierra_con_1002_una_trama_de_cliente_sin_mascara() {
    let (p, h) = servidor_ws(|ws| {
        let mut ws = ws.unwrap();
        match ws.leer(pronto()) {
            Err(ErrorWebSocket::Protocolo { codigo, .. }) => {
                assert_eq!(codigo, CodigoCierre::PROTOCOLO)
            }
            otro => panic!("se esperaba violación 1002: {otro:?}"),
        }
    });
    let mut s = TcpStream::connect(("127.0.0.1", p)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    s.write_all(
        b"GET / HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n",
    )
    .unwrap();
    let mut cabeza = Vec::new();
    let mut b = [0u8; 1];
    while !cabeza.ends_with(b"\r\n\r\n") {
        assert_eq!(s.read(&mut b).unwrap(), 1);
        cabeza.push(b[0]);
    }
    let cabeza = String::from_utf8(cabeza).unwrap();
    assert!(cabeza.starts_with("HTTP/1.1 101 "), "{cabeza}");
    assert!(cabeza.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n"));
    s.write_all(&[0x81, 0x05, 0x48, 0x65, 0x6c, 0x6c, 0x6f])
        .unwrap();
    // El cierre del servidor va SIN máscara: 0x88, longitud 2, código 1002.
    let mut cierre = [0u8; 4];
    s.read_exact(&mut cierre).unwrap();
    assert_eq!(cierre, [0x88, 0x02, 0x03, 0xEA]);
    h.join().unwrap();
}
