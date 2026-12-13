//! Pruebas del cliente HTTP contra un servidor de guion en bucle local (TCP llano).

use super::*;
use std::io::Read;
use std::net::{TcpListener, TcpStream};
use std::thread::{self, JoinHandle};

/// Un paso del guion de una conexión del servidor de prueba.
enum Paso {
    Enviar(Vec<u8>),
    Esperar(Duration),
    /// Se queda parado hasta que la prueba lo suelte (o hasta un tope de seguridad): para
    /// comprobar que el cliente corta SIN que el servidor haya vuelto a hablar, sin medir tiempo.
    Hasta(std::sync::mpsc::Receiver<()>),
}

fn enviar(texto: &str) -> Paso {
    Paso::Enviar(texto.as_bytes().to_vec())
}

/// Servidor que atiende una conexión por guion, en orden, y devuelve lo que recibió en cada una
/// (cabeza y cuerpo de la petición).
fn servidor(guiones: Vec<Vec<Paso>>) -> (u16, JoinHandle<Vec<String>>) {
    let oyente = TcpListener::bind("127.0.0.1:0").unwrap();
    let puerto = oyente.local_addr().unwrap().port();
    let hilo = thread::spawn(move || {
        let mut recibidas = Vec::new();
        for guion in guiones {
            let (mut s, _) = oyente.accept().unwrap();
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            recibidas.push(leer_peticion(&mut s));
            for paso in guion {
                match paso {
                    Paso::Enviar(b) => {
                        // El cliente puede haber colgado ya (pruebas de corte y de plazo).
                        let _ = s.write_all(&b);
                        let _ = s.flush();
                    }
                    Paso::Esperar(d) => thread::sleep(d),
                    Paso::Hasta(r) => {
                        let _ = r.recv_timeout(Duration::from_secs(30));
                    }
                }
            }
        }
        recibidas
    });
    (puerto, hilo)
}

fn leer_peticion(s: &mut TcpStream) -> String {
    let mut datos = Vec::new();
    let mut b = [0u8; 1];
    while !datos.ends_with(b"\r\n\r\n") {
        if s.read(&mut b).unwrap_or(0) == 0 {
            break;
        }
        datos.push(b[0]);
    }
    let cabeza = String::from_utf8_lossy(&datos).into_owned();
    let longitud = cabeza
        .lines()
        .find_map(|l| l.strip_prefix("Content-Length: "))
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(0);
    let mut cuerpo = vec![0u8; longitud];
    s.read_exact(&mut cuerpo).unwrap();
    cabeza + &String::from_utf8_lossy(&cuerpo)
}

fn opciones() -> Opciones {
    Opciones {
        plazos: Plazos {
            conexion: Duration::from_secs(5),
            inactividad: Duration::from_secs(2),
        },
        plazo_total: Some(Duration::from_secs(10)),
        max_redirecciones: 3,
        tope_respuesta: 1024,
        agente: "prueba/1".to_string(),
    }
}

fn url(puerto: u16, ruta: &str) -> Url {
    Url::leer(&format!("http://127.0.0.1:{puerto}{ruta}")).unwrap()
}

#[test]
fn get_con_longitud_y_cabeceras_del_cliente() {
    let (p, h) = servidor(vec![vec![enviar(
        "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nX-Algo: si\r\n\r\nhola!",
    )]]);
    let peticion = Peticion::get(url(p, "/api/v1/jwks?x=1"))
        .unwrap()
        .con_cabecera("Accept", "application/json")
        .unwrap();
    let r = pedir(&peticion, &opciones()).unwrap();
    assert_eq!((r.estado, r.cuerpo.as_slice()), (200, &b"hola!"[..]));
    assert!(r.es_exito());
    assert_eq!(r.cabeceras.obtener("x-algo"), Some("si"));
    let recibida = &h.join().unwrap()[0];
    assert!(
        recibida.starts_with("GET /api/v1/jwks?x=1 HTTP/1.1\r\n"),
        "{recibida}"
    );
    for linea in [
        format!("Host: 127.0.0.1:{p}"),
        "User-Agent: prueba/1".to_string(),
        "Accept-Encoding: identity".to_string(),
        "Connection: close".to_string(),
        "Accept: application/json".to_string(),
    ] {
        assert!(
            recibida.contains(&format!("{linea}\r\n")),
            "{linea} en {recibida}"
        );
    }
}

#[test]
fn post_json_y_estado_de_error_no_es_fallo() {
    let (p, h) = servidor(vec![vec![enviar(
        "HTTP/1.1 403 Forbidden\r\nContent-Length: 17\r\n\r\n{\"error\":\"nope\"}\n",
    )]]);
    let peticion = Peticion::post(
        url(p, "/api/v1/nodes/redeem"),
        "application/json",
        b"{\"clave\":\"k\"}".to_vec(),
    )
    .unwrap();
    let r = pedir(&peticion, &opciones()).unwrap();
    assert_eq!(r.estado, 403);
    assert!(!r.es_exito());
    let recibida = &h.join().unwrap()[0];
    assert!(recibida.starts_with("POST /api/v1/nodes/redeem HTTP/1.1\r\n"));
    assert!(recibida.contains("Content-Type: application/json\r\n"));
    assert!(recibida.contains("Content-Length: 13\r\n"));
    assert!(
        recibida.ends_with("\r\n\r\n{\"clave\":\"k\"}"),
        "{recibida}"
    );
}

#[test]
fn troceado_con_extensiones_cola_y_trozos_partidos() {
    let (p, _h) = servidor(vec![vec![
        enviar("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4;ext=1\r\nWi"),
        Paso::Esperar(Duration::from_millis(50)),
        enviar("ki\r\n5\r\npedia\r\nE\r\n in\r\n\r\nchunks.\r\n"),
        Paso::Esperar(Duration::from_millis(50)),
        enviar("0\r\nX-Cola: 1\r\n\r\n"),
    ]]);
    let r = pedir(&Peticion::get(url(p, "/")).unwrap(), &opciones()).unwrap();
    assert_eq!(
        String::from_utf8(r.cuerpo).unwrap(),
        "Wikipedia in\r\n\r\nchunks."
    );
}

#[test]
fn cuerpo_hasta_el_cierre_y_respuestas_informativas() {
    let (p, _h) = servidor(vec![vec![enviar(
        "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.0 200 OK\r\n\r\nhasta el cierre",
    )]]);
    let r = pedir(&Peticion::get(url(p, "/")).unwrap(), &opciones()).unwrap();
    assert_eq!(r.cuerpo, b"hasta el cierre");
}

#[test]
fn sin_cuerpo_en_204() {
    let (p, _h) = servidor(vec![vec![enviar("HTTP/1.1 204 No Content\r\n\r\n")]]);
    let r = pedir(&Peticion::get(url(p, "/")).unwrap(), &opciones()).unwrap();
    assert_eq!((r.estado, r.cuerpo.len()), (204, 0));
}

#[test]
fn redireccion_relativa_y_303_pasa_a_get_sin_cuerpo() {
    let (p, h) = servidor(vec![
        vec![enviar(
            "HTTP/1.1 303 See Other\r\nLocation: ../fin?ok=1\r\nContent-Length: 0\r\n\r\n",
        )],
        vec![enviar("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")],
    ]);
    let peticion = Peticion::post(url(p, "/a/b"), "application/json", b"{}".to_vec()).unwrap();
    let r = pedir(&peticion, &opciones()).unwrap();
    assert_eq!(r.cuerpo, b"ok");
    assert_eq!(r.url.ruta(), "/fin?ok=1");
    let recibidas = h.join().unwrap();
    assert!(
        recibidas[1].starts_with("GET /fin?ok=1 HTTP/1.1\r\n"),
        "{}",
        recibidas[1]
    );
    assert!(!recibidas[1].contains("Content-Type"));
    assert!(!recibidas[1].contains("Content-Length"));
}

#[test]
fn redireccion_307_conserva_metodo_y_cuerpo() {
    let (p, h) = servidor(vec![
        vec![enviar(
            "HTTP/1.1 307 Temporary Redirect\r\nLocation: /otra\r\nContent-Length: 0\r\n\r\n",
        )],
        vec![enviar("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")],
    ]);
    let peticion = Peticion::post(url(p, "/una"), "text/plain", b"cuerpo".to_vec()).unwrap();
    pedir(&peticion, &opciones()).unwrap();
    let recibidas = h.join().unwrap();
    assert!(recibidas[1].starts_with("POST /otra HTTP/1.1\r\n"));
    assert!(recibidas[1].ends_with("\r\n\r\ncuerpo"));
}

#[test]
fn redireccion_a_otro_origen_no_arrastra_credenciales() {
    let (p2, h2) = servidor(vec![vec![enviar(
        "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n",
    )]]);
    let (p1, h1) = servidor(vec![vec![enviar(&format!(
        "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{p2}/destino\r\nContent-Length: 0\r\n\r\n"
    ))]]);
    let peticion = Peticion::get(url(p1, "/"))
        .unwrap()
        .con_cabecera("Authorization", "Bearer secreto")
        .unwrap()
        .con_cabecera("X-Normal", "1")
        .unwrap();
    pedir(&peticion, &opciones()).unwrap();
    assert!(h1.join().unwrap()[0].contains("Authorization: Bearer secreto\r\n"));
    let segunda = &h2.join().unwrap()[0];
    assert!(!segunda.contains("Authorization"), "{segunda}");
    assert!(segunda.contains("X-Normal: 1\r\n"));
}

#[test]
fn redireccion_307_con_cuerpo_a_otro_origen_se_rechaza_sin_conectar() {
    let (p, _h) = servidor(vec![vec![enviar(
        "HTTP/1.1 307 Temporary Redirect
Location: http://127.0.0.1:9/robo
Content-Length: 0

",
    )]]);
    let peticion = Peticion::post(
        url(p, "/alta"),
        "application/json",
        b"{\"clave\":1}".to_vec(),
    )
    .unwrap();
    let r = pedir(&peticion, &opciones());
    assert!(
        matches!(r, Err(ErrorHttp::RedireccionConCuerpoAOtroOrigen { .. })),
        "{r:?}"
    );
}

#[test]
fn tope_de_redirecciones() {
    let bucle = || {
        vec![enviar(
            "HTTP/1.1 302 Found\r\nLocation: /\r\nContent-Length: 0\r\n\r\n",
        )]
    };
    let (p, _h) = servidor(vec![bucle(), bucle(), bucle(), bucle()]);
    let r = pedir(&Peticion::get(url(p, "/")).unwrap(), &opciones());
    assert!(
        matches!(r, Err(ErrorHttp::DemasiadasRedirecciones { tope: 3 })),
        "{r:?}"
    );
}

#[test]
fn nunca_baja_de_https_a_http() {
    let cabeza = |ubicacion: &str| Cabeza {
        estado: 301,
        cabeceras: Cabeceras(vec![("Location".to_string(), ubicacion.to_string())]),
    };
    let segura = Url::leer("https://a.test/x").unwrap();
    assert!(matches!(
        destino_de_redireccion(&cabeza("http://a.test/y"), &segura),
        Err(ErrorHttp::RedireccionInsegura { .. })
    ));
    assert!(matches!(
        destino_de_redireccion(&cabeza("wss://a.test/y"), &segura),
        Err(ErrorHttp::EsquemaNoHttp { .. })
    ));
    let destino = destino_de_redireccion(&cabeza("https://b.test/y"), &segura).unwrap();
    assert_eq!(destino.unwrap().to_string(), "https://b.test/y");
    let llana = Url::leer("http://a.test/x").unwrap();
    assert!(destino_de_redireccion(&cabeza("https://a.test/y"), &llana).is_ok());
    let sin_destino = Cabeza {
        estado: 302,
        cabeceras: Cabeceras::default(),
    };
    assert!(matches!(
        destino_de_redireccion(&sin_destino, &llana),
        Err(ErrorHttp::RedireccionSinDestino { estado: 302 })
    ));
}

#[test]
fn tope_de_respuesta_en_memoria() {
    let (p, _h) = servidor(vec![vec![
        enviar("HTTP/1.1 200 OK\r\nContent-Length: 2000\r\n\r\n"),
        Paso::Enviar(vec![b'x'; 2000]),
    ]]);
    let r = pedir(&Peticion::get(url(p, "/")).unwrap(), &opciones());
    assert!(
        matches!(r, Err(ErrorHttp::RespuestaDemasiadoGrande { tope: 1024 })),
        "{r:?}"
    );
}

#[test]
fn corte_a_media_respuesta() {
    let (p, _h) = servidor(vec![
        vec![enviar(
            "HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n0123456789",
        )],
        vec![enviar(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\na\r\n01234",
        )],
        vec![enviar(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\n01234\r\n",
        )],
        vec![enviar("HTTP/1.1 200 OK\r\nContent-Le")],
    ]);
    let r = pedir(&Peticion::get(url(p, "/")).unwrap(), &opciones());
    assert!(
        matches!(r, Err(ErrorHttp::CuerpoCortado { recibidos: 10 })),
        "{r:?}"
    );
    let r = pedir(&Peticion::get(url(p, "/")).unwrap(), &opciones());
    assert!(
        matches!(r, Err(ErrorHttp::CuerpoCortado { recibidos: 5 })),
        "{r:?}"
    );
    let r = pedir(&Peticion::get(url(p, "/")).unwrap(), &opciones());
    assert!(
        matches!(r, Err(ErrorHttp::CuerpoCortado { recibidos: 5 })),
        "{r:?}"
    );
    let r = pedir(&Peticion::get(url(p, "/")).unwrap(), &opciones());
    assert!(
        matches!(r, Err(ErrorHttp::RespuestaMalFormada { .. })),
        "{r:?}"
    );
}

#[test]
fn plazo_de_inactividad_y_plazo_total() {
    // Causa de la fragilidad: «cortó a tiempo» se medía con el reloj (`elapsed < 1,4 s` contra un
    // silencio de 1,5 s) y con la máquina cargada el margen se perdía. El silencio del servidor
    // dura hasta que la prueba lo suelta, así que lo único que puede terminar la petición antes
    // es el plazo de inactividad del cliente.
    let (soltar, silencio) = std::sync::mpsc::channel();
    let (p, _h) = servidor(vec![
        vec![
            enviar("HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n01"),
            Paso::Hasta(silencio),
        ],
        vec![
            enviar("HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n01"),
            Paso::Esperar(Duration::from_millis(400)),
            enviar("23"),
            Paso::Esperar(Duration::from_millis(400)),
            enviar("45"),
            Paso::Esperar(Duration::from_millis(400)),
            enviar("6789"),
        ],
    ]);
    let mut o = opciones();
    o.plazos.inactividad = Duration::from_millis(300);
    let r = pedir(&Peticion::get(url(p, "/")).unwrap(), &o);
    assert!(matches!(r, Err(ErrorHttp::PlazoVencido)), "{r:?}");
    // Libera al servidor para que atienda la segunda conexión.
    soltar.send(()).unwrap();

    // Cada trozo llega antes de la inactividad, pero el total se pasa.
    let mut o = opciones();
    o.plazos.inactividad = Duration::from_secs(2);
    o.plazo_total = Some(Duration::from_millis(600));
    let r = pedir(&Peticion::get(url(p, "/")).unwrap(), &o);
    assert!(matches!(r, Err(ErrorHttp::PlazoVencido)), "{r:?}");
}

#[test]
fn respuestas_mal_formadas_o_ambiguas() {
    let (p, _h) = servidor(vec![
        vec![enviar("HTTP/2 200 OK\r\n\r\n")],
        vec![enviar(
            "HTTP/1.1 200 OK\r\nContent-Length: 3\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n\r\n",
        )],
        vec![enviar("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n")],
        vec![enviar("HTTP/1.1 200 OK\r\nX: a\r\n b\r\n\r\n")],
    ]);
    let r = pedir(&Peticion::get(url(p, "/")).unwrap(), &opciones());
    assert!(
        matches!(r, Err(ErrorHttp::RespuestaMalFormada { .. })),
        "{r:?}"
    );
    let r = pedir(&Peticion::get(url(p, "/")).unwrap(), &opciones());
    assert!(matches!(r, Err(ErrorHttp::CuerpoAmbiguo)), "{r:?}");
    let r = pedir(&Peticion::get(url(p, "/")).unwrap(), &opciones());
    assert!(
        matches!(r, Err(ErrorHttp::RespuestaMalFormada { .. })),
        "{r:?}"
    );
    let r = pedir(&Peticion::get(url(p, "/")).unwrap(), &opciones());
    assert!(
        matches!(r, Err(ErrorHttp::RespuestaMalFormada { .. })),
        "{r:?}"
    );
}

#[test]
fn cabeceras_que_no_se_pueden_fijar() {
    let p = Peticion::get(Url::leer("http://a.test/").unwrap()).unwrap();
    assert!(matches!(
        p.clone().con_cabecera("Content-Length", "1"),
        Err(ErrorHttp::CabeceraReservada { .. })
    ));
    assert!(matches!(
        p.clone().con_cabecera("host", "otro"),
        Err(ErrorHttp::CabeceraReservada { .. })
    ));
    assert!(matches!(
        p.con_cabecera("X", "a\r\nB: c"),
        Err(ErrorHttp::CabeceraNoValida { .. })
    ));
    assert!(matches!(
        Peticion::get(Url::leer("ws://a.test/").unwrap()),
        Err(ErrorHttp::EsquemaNoHttp { .. })
    ));
}

#[test]
fn descarga_en_flujo_con_progreso() {
    let mut cuerpo = Vec::new();
    for i in 0..(3 * 1024 * 1024 + 7) {
        cuerpo.push((i % 251) as u8);
    }
    let mut respuesta = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
        cuerpo.len()
    )
    .into_bytes();
    respuesta.extend_from_slice(&cuerpo);
    let (p, _h) = servidor(vec![vec![Paso::Enviar(respuesta)]]);
    let mut destino = Vec::new();
    let mut avisos = Vec::new();
    let d = descargar(
        &Peticion::get(url(p, "/modelo.gguf")).unwrap(),
        0,
        &mut destino,
        &mut |pr| avisos.push(pr),
        &opciones(),
        None,
    )
    .unwrap();
    assert_eq!(destino, cuerpo);
    assert_eq!(
        (d.escritos, d.total),
        (cuerpo.len() as u64, Some(cuerpo.len() as u64))
    );
    assert_eq!(avisos.first().unwrap().recibidos, 0);
    assert_eq!(avisos.last().unwrap().recibidos, cuerpo.len() as u64);
    assert!(avisos.len() >= 4, "{}", avisos.len());
}

#[test]
fn descarga_reanudada_con_rango() {
    let (p, h) = servidor(vec![
        vec![enviar("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 4-9/10\r\nContent-Length: 6\r\n\r\n456789")],
        // Servidor que ignora el rango: manda todo y se saltan los 4 primeros.
        vec![enviar("HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n0123456789")],
        // Ya estaba completo.
        vec![enviar("HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */10\r\nContent-Length: 0\r\n\r\n")],
        // Rango que no casa con lo pedido.
        vec![enviar("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-9/10\r\nContent-Length: 10\r\n\r\n0123456789")],
        vec![enviar("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")],
    ]);
    let peticion = Peticion::get(url(p, "/f")).unwrap();
    let mut nada = |_: Progreso| {};

    let mut destino = b"0123".to_vec();
    let d = descargar(&peticion, 4, &mut destino, &mut nada, &opciones(), None).unwrap();
    assert_eq!(
        (destino.as_slice(), d.escritos, d.total),
        (&b"0123456789"[..], 6, Some(10))
    );

    let mut destino = b"0123".to_vec();
    let d = descargar(&peticion, 4, &mut destino, &mut nada, &opciones(), None).unwrap();
    assert_eq!((destino.as_slice(), d.escritos), (&b"0123456789"[..], 6));

    let mut destino = b"0123456789".to_vec();
    let d = descargar(&peticion, 10, &mut destino, &mut nada, &opciones(), None).unwrap();
    assert_eq!((d.escritos, d.total), (0, Some(10)));

    let mut destino = Vec::new();
    let r = descargar(&peticion, 4, &mut destino, &mut nada, &opciones(), None);
    assert!(matches!(r, Err(ErrorHttp::RangoNoValido { .. })), "{r:?}");
    assert!(destino.is_empty());

    let r = descargar(&peticion, 0, &mut destino, &mut nada, &opciones(), None);
    assert!(
        matches!(r, Err(ErrorHttp::EstadoNoExitoso { estado: 404 })),
        "{r:?}"
    );

    let recibidas = h.join().unwrap();
    assert!(recibidas[0].contains("Range: bytes=4-\r\n"));
    assert!(!recibidas[4].contains("Range:"));
}

#[test]
fn descarga_cortada_deja_lo_escrito_para_reanudar() {
    let (p, _h) = servidor(vec![vec![enviar(
        "HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n01234",
    )]]);
    let mut destino = Vec::new();
    let r = descargar(
        &Peticion::get(url(p, "/f")).unwrap(),
        0,
        &mut destino,
        &mut |_| {},
        &opciones(),
        None,
    );
    assert!(
        matches!(r, Err(ErrorHttp::CuerpoCortado { recibidos: 5 })),
        "{r:?}"
    );
    assert_eq!(destino, b"01234");
}
