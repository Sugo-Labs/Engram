//! Pruebas del servidor sobre TCP real en bucle local, con entrada hostil: nunca entra en pánico
//! y nunca se queda colgado sin plazo.

use super::*;
use std::io::{Read, Write};
use std::sync::atomic::AtomicUsize;

/// Manejador de prueba: describe la petición, entra en pánico en `/panico` y sirve 3 MiB en
/// `/grande`.
struct Eco {
    sucesos: AtomicUsize,
}

impl Manejador for Eco {
    fn atender(&self, c: &ContextoConexion, p: &PeticionHttp) -> RespuestaHttp {
        if p.ruta == "/panico" {
            std::panic::resume_unwind(Box::new("fallo inducido".to_string()));
        }
        if p.ruta == "/grande" {
            return RespuestaHttp::nueva(200, "application/octet-stream", vec![b'x'; 3 << 20]);
        }
        assert!(c.remoto.ip().is_loopback());
        let texto = format!(
            "{} {} limit={:?} cuerpo={}",
            p.metodo.nombre(),
            p.ruta,
            p.consulta.obtener("limit"),
            p.cuerpo.len()
        );
        RespuestaHttp::nueva(200, "text/plain", texto.into_bytes())
    }

    fn suceso(&self, _: &Suceso) {
        self.sucesos.fetch_add(1, Ordering::SeqCst);
    }
}

fn servidor(limites: LimitesServidor) -> (ServidorHttp, Arc<Eco>) {
    let eco = Arc::new(Eco {
        sucesos: AtomicUsize::new(0),
    });
    let s = ServidorHttp::iniciar(0, limites, eco.clone()).unwrap();
    (s, eco)
}

fn conectar(puerto: u16) -> TcpStream {
    let s = TcpStream::connect((Ipv4Addr::LOCALHOST, puerto)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    s
}

/// Envía bytes crudos y lee hasta que el servidor cierre (o venza el plazo del socket).
fn crudo(puerto: u16, bytes: &[u8]) -> Vec<u8> {
    let mut s = conectar(puerto);
    let _ = s.write_all(bytes);
    let mut fuera = Vec::new();
    let _ = s.read_to_end(&mut fuera);
    fuera
}

fn estado(respuesta: &[u8]) -> u16 {
    let t = String::from_utf8_lossy(respuesta);
    t.split(' ')
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0)
}

/// Lee UNA respuesta con `Content-Length` de un flujo persistente.
fn leer_una(s: &mut TcpStream) -> (u16, String) {
    let mut b = Vec::new();
    let mut un = [0u8; 1];
    while !b.ends_with(b"\r\n\r\n") {
        s.read_exact(&mut un).unwrap();
        b.push(un[0]);
    }
    let cabeza = String::from_utf8(b).unwrap();
    let n: usize = cabeza
        .lines()
        .find_map(|l| l.strip_prefix("Content-Length: "))
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut cuerpo = vec![0u8; n];
    s.read_exact(&mut cuerpo).unwrap();
    (
        estado(cabeza.as_bytes()),
        String::from_utf8(cuerpo).unwrap(),
    )
}

const GET: &str = "GET /mcp/stats?limit=7 HTTP/1.1\r\nHost: 127.0.0.1\r\n";

#[test]
fn atiende_una_peticion_normal_y_la_ruta_llega_normalizada() {
    let (s, _) = servidor(LimitesServidor::default());
    let r = crudo(
        s.puerto(),
        b"GET /panel/../x?limit=7 HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
    );
    let t = String::from_utf8(r).unwrap();
    assert!(t.starts_with("HTTP/1.1 200 OK\r\n"), "{t}");
    assert!(t.contains("Connection: close\r\n"));
    assert!(t.ends_with("GET /x limit=Some(\"7\") cuerpo=0"), "{t}");
}

#[test]
fn la_conexion_persistente_atiende_varias_peticiones_y_las_encadenadas() {
    let (s, _) = servidor(LimitesServidor::default());
    let mut c = conectar(s.puerto());
    let uno = format!("{GET}\r\n");
    c.write_all(uno.as_bytes()).unwrap();
    assert_eq!(leer_una(&mut c).0, 200);
    // Dos peticiones pegadas en una sola escritura (pipelining).
    let dos = format!("{uno}POST /b HTTP/1.1\r\nHost: h\r\nContent-Length: 3\r\n\r\nabc");
    c.write_all(dos.as_bytes()).unwrap();
    assert_eq!(
        leer_una(&mut c).1,
        "GET /mcp/stats limit=Some(\"7\") cuerpo=0"
    );
    assert_eq!(leer_una(&mut c).1, "POST /b limit=None cuerpo=3");
    assert_eq!(s.contadores().peticiones, 3);
    assert_eq!(s.contadores().aceptadas, 1);
}

#[test]
fn entrada_malformada_recibe_su_estado_y_se_cierra() {
    let (s, _) = servidor(LimitesServidor::default());
    let p = s.puerto();
    let largo = format!("GET /{} HTTP/1.1\r\nHost: h\r\n\r\n", "a".repeat(9000));
    let muchas = format!(
        "{GET}{}\r\n",
        (0..101)
            .map(|i| format!("X-{i}: v\r\n"))
            .collect::<String>()
    );
    let enorme = format!("{GET}X-Gordo: {}\r\n\r\n", "v".repeat(40_000));
    let casos: Vec<(&str, Vec<u8>, u16)> = vec![
        ("basura", b"\x00\x01\x02 basura\r\n\r\n".to_vec(), 400),
        ("sin version", b"GET /\r\n\r\n".to_vec(), 400),
        ("objetivo sin barra", b"GET http://x/ HTTP/1.1\r\nHost: h\r\n\r\n".to_vec(), 400),
        ("metodo vacio", b" / HTTP/1.1\r\nHost: h\r\n\r\n".to_vec(), 400),
        ("version 2", b"GET / HTTP/2.0\r\nHost: h\r\n\r\n".to_vec(), 505),
        ("sin host", b"GET / HTTP/1.1\r\n\r\n".to_vec(), 400),
        ("dos host", b"GET / HTTP/1.1\r\nHost: a\r\nHost: b\r\n\r\n".to_vec(), 400),
        ("cabecera plegada", format!("{GET} plegada\r\n\r\n").into_bytes(), 400),
        ("cabecera sin dos puntos", format!("{GET}sin-dos-puntos\r\n\r\n").into_bytes(), 400),
        ("uri larga", largo.into_bytes(), 414),
        ("demasiadas cabeceras", muchas.into_bytes(), 431),
        ("cabecera enorme", enorme.into_bytes(), 431),
        ("longitud no numerica", format!("{GET}Content-Length: abc\r\n\r\n").into_bytes(), 400),
        ("longitud negativa", format!("{GET}Content-Length: -1\r\n\r\n").into_bytes(), 400),
        ("longitudes distintas", format!("{GET}Content-Length: 1\r\nContent-Length: 2\r\n\r\nab").into_bytes(), 400),
        ("cuerpo enorme", "POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 99999999999999999999\r\n\r\n".as_bytes().to_vec(), 413),
        ("cuerpo sobre el tope", format!("POST / HTTP/1.1\r\nHost: h\r\nContent-Length: {}\r\n\r\n", (1 << 20) + 1).into_bytes(), 413),
        ("troceado", "POST / HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n".as_bytes().to_vec(), 501),
        ("troceado y longitud", "POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 2\r\nTransfer-Encoding: chunked\r\n\r\nab".as_bytes().to_vec(), 501),
    ];
    for (nombre, bytes, esperado) in casos {
        let r = crudo(p, &bytes);
        assert_eq!(
            estado(&r),
            esperado,
            "{nombre}: {}",
            String::from_utf8_lossy(&r)
        );
        assert!(
            String::from_utf8_lossy(&r).contains("Connection: close"),
            "{nombre}"
        );
    }
    // El servidor sigue sano tras todo.
    assert_eq!(
        estado(&crudo(
            p,
            format!("{GET}Connection: close\r\n\r\n").as_bytes()
        )),
        200
    );
    assert!(s.contadores().rechazadas >= 19);
}

#[test]
fn http_1_0_cierra_y_head_no_envia_cuerpo() {
    let (s, _) = servidor(LimitesServidor::default());
    let r = crudo(s.puerto(), b"GET / HTTP/1.0\r\n\r\n");
    assert_eq!(estado(&r), 200);
    assert!(String::from_utf8_lossy(&r).contains("Connection: close"));
    let r = crudo(
        s.puerto(),
        b"HEAD /x HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
    );
    let t = String::from_utf8(r).unwrap();
    assert!(t.contains("Content-Length: "), "{t}");
    assert!(t.ends_with("\r\n\r\n"), "HEAD no lleva cuerpo: {t}");
}

#[test]
fn una_peticion_a_medias_no_deja_la_conexion_colgada() {
    let limites = LimitesServidor {
        espera_primera_peticion: Duration::from_millis(300),
        plazo_peticion: Duration::from_millis(300),
        plazo_lectura: Duration::from_millis(200),
        ..LimitesServidor::default()
    };
    let (s, _) = servidor(limites);
    let t = Instant::now();
    // Cabeza a medias, sin terminar.
    let r = crudo(s.puerto(), b"GET / HTTP/1.1\r\nHost: h\r\nX-Pendiente: ");
    assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
    assert_eq!(estado(&r), 408, "{}", String::from_utf8_lossy(&r));
    // Cuerpo anunciado y nunca enviado.
    let r = crudo(
        s.puerto(),
        b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 50\r\n\r\nabc",
    );
    assert_eq!(estado(&r), 408);
    // Una conexión que no envía nada.
    let t = Instant::now();
    assert!(crudo(s.puerto(), b"").is_empty());
    assert!(t.elapsed() < Duration::from_secs(5));
    assert!(s.contadores().plazos_vencidos >= 2);
}

#[test]
fn el_goteo_lento_no_alarga_el_plazo_de_la_peticion() {
    let limites = LimitesServidor {
        plazo_peticion: Duration::from_millis(400),
        plazo_lectura: Duration::from_millis(300),
        ..LimitesServidor::default()
    };
    let (s, _) = servidor(limites);
    let mut c = conectar(s.puerto());
    let t = Instant::now();
    // Un byte cada 100 ms: cada lectura individual cabe en su plazo, pero la petición no termina.
    for b in b"GET / HTTP/1.1\r\nHost: h\r\nX-Lento: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".iter() {
        if c.write_all(&[*b]).is_err() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        if t.elapsed() > Duration::from_secs(4) {
            break;
        }
    }
    let mut r = Vec::new();
    let _ = c.read_to_end(&mut r);
    assert!(t.elapsed() < Duration::from_secs(4), "{:?}", t.elapsed());
}

#[test]
fn la_conexion_persistente_ociosa_se_cierra_por_inactividad() {
    let limites = LimitesServidor {
        inactividad: Duration::from_millis(200),
        ..LimitesServidor::default()
    };
    let (s, _) = servidor(limites);
    let mut c = conectar(s.puerto());
    c.write_all(format!("{GET}\r\n").as_bytes()).unwrap();
    assert_eq!(leer_una(&mut c).0, 200);
    let t = Instant::now();
    let mut resto = Vec::new();
    c.read_to_end(&mut resto).unwrap();
    assert!(resto.is_empty());
    assert!(t.elapsed() < Duration::from_secs(5));
}

#[test]
fn un_panico_del_manejador_da_500_y_el_servidor_sigue() {
    let (s, eco) = servidor(LimitesServidor::default());
    let previo = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let r = crudo(
        s.puerto(),
        b"GET /panico HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
    );
    std::panic::set_hook(previo);
    assert_eq!(estado(&r), 500);
    assert_eq!(s.contadores().panicos, 1);
    assert_eq!(eco.sucesos.load(Ordering::SeqCst), 1);
    assert_eq!(
        estado(&crudo(
            s.puerto(),
            format!("{GET}Connection: close\r\n\r\n").as_bytes()
        )),
        200
    );
}

#[test]
fn sirve_respuestas_de_varios_mib_enteras() {
    let (s, _) = servidor(LimitesServidor::default());
    let r = crudo(
        s.puerto(),
        b"GET /grande HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
    );
    let fin = r.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    assert_eq!(r.len() - fin, 3 << 20);
}

#[test]
fn el_tope_de_conexiones_cierra_las_que_sobran_y_las_cuenta() {
    let limites = LimitesServidor {
        max_conexiones: 2,
        ..LimitesServidor::default()
    };
    let (s, _) = servidor(limites);
    let (a, b) = (conectar(s.puerto()), conectar(s.puerto()));
    // Se espera a que el aceptador las haya registrado antes de pasar del tope.
    while s.contadores().aceptadas < 2 {
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut tercera = conectar(s.puerto());
    let mut resto = Vec::new();
    let _ = tercera.read_to_end(&mut resto);
    assert!(resto.is_empty());
    assert_eq!(s.contadores().rechazadas_por_tope, 1);
    drop((a, b));
}

#[test]
fn cerrar_con_conexiones_persistentes_vivas_no_se_cuelga() {
    let (s, _) = servidor(LimitesServidor::default());
    let mut c = conectar(s.puerto());
    c.write_all(format!("{GET}\r\n").as_bytes()).unwrap();
    assert_eq!(leer_una(&mut c).0, 200);
    // Y otra que ni siquiera empezó una petición.
    let _ociosa = conectar(s.puerto());
    let t = Instant::now();
    assert!(s.cerrar());
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    // Idempotente.
    assert!(s.cerrar());
    // Ya nadie escucha.
    assert!(TcpStream::connect_timeout(
        &SocketAddr::from((Ipv4Addr::LOCALHOST, s.puerto())),
        Duration::from_millis(500)
    )
    .is_err());
}

#[test]
fn un_puerto_ocupado_es_un_error_tipado() {
    let (s, _) = servidor(LimitesServidor::default());
    let eco = Arc::new(Eco {
        sucesos: AtomicUsize::new(0),
    });
    match ServidorHttp::iniciar(s.puerto(), LimitesServidor::default(), eco) {
        Err(ErrorServidor::Enlazar(e)) => assert_eq!(e.kind(), std::io::ErrorKind::AddrInUse),
        otro => panic!("{:?}", otro.err()),
    }
}

#[test]
fn bytes_al_azar_nunca_tumban_el_servidor() {
    let limites = LimitesServidor {
        plazo_peticion: Duration::from_millis(300),
        plazo_lectura: Duration::from_millis(200),
        ..LimitesServidor::default()
    };
    let (s, _) = servidor(limites);
    // xorshift de semilla fija: la prueba es reproducible.
    let mut x: u64 = 0x2545_F491_4F6C_DD1D;
    let mut siguiente = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let plantillas: [&[u8]; 3] = [
        b"GET / HTTP/1.1\r\nHost: h\r\n",
        b"POST /a HTTP/1.1\r\nContent-Length: ",
        b"",
    ];
    for i in 0..150 {
        let mut bytes = plantillas[i % 3].to_vec();
        let n = (siguiente() % 200) as usize;
        for _ in 0..n {
            bytes.push((siguiente() & 0xff) as u8);
        }
        let _ = crudo(s.puerto(), &bytes);
    }
    assert_eq!(
        estado(&crudo(
            s.puerto(),
            format!("{GET}Connection: close\r\n\r\n").as_bytes()
        )),
        200
    );
}

/// Manejador cuyo aviso de «rechazada por tope» entra en pánico (una sola vez): el pánico ocurre
/// DENTRO de `admitir`, o sea en la cima de una vuelta del hilo aceptador.
struct AvisoQueExplota {
    ya_exploto: AtomicBool,
    avisos_de_panico: AtomicUsize,
}

impl Manejador for AvisoQueExplota {
    fn atender(&self, _: &ContextoConexion, _: &PeticionHttp) -> RespuestaHttp {
        RespuestaHttp::texto(200, "ok")
    }

    fn suceso(&self, s: &Suceso) {
        match s {
            Suceso::RechazadaPorTope { .. } => {
                if !self.ya_exploto.swap(true, Ordering::SeqCst) {
                    std::panic::resume_unwind(Box::new("aviso inducido".to_string()));
                }
            }
            Suceso::AceptadorEnPanico { .. } => {
                self.avisos_de_panico.fetch_add(1, Ordering::SeqCst);
            }
            _ => {}
        }
    }
}

#[test]
fn un_panico_en_la_vuelta_del_aceptador_no_deja_el_servidor_sordo() {
    let manejador = Arc::new(AvisoQueExplota {
        ya_exploto: AtomicBool::new(false),
        avisos_de_panico: AtomicUsize::new(0),
    });
    let limites = LimitesServidor {
        max_conexiones: 1,
        ..LimitesServidor::default()
    };
    let s = ServidorHttp::iniciar(0, limites, manejador.clone()).unwrap();
    // Una conexión persistente ocupa el único hueco.
    let mut a = conectar(s.puerto());
    a.write_all(format!("{GET}\r\n").as_bytes()).unwrap();
    assert_eq!(leer_una(&mut a).0, 200);

    // La segunda se rechaza por tope y su aviso explota dentro del aceptador.
    let previo = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let _ = crudo(s.puerto(), b"GET / HTTP/1.1\r\nHost: h\r\n\r\n");
    let limite = Instant::now() + Duration::from_secs(10);
    while s.contadores().panicos == 0 && Instant::now() < limite {
        std::thread::sleep(Duration::from_millis(10));
    }
    std::panic::set_hook(previo);
    assert_eq!(s.contadores().panicos, 1);
    assert_eq!(manejador.avisos_de_panico.load(Ordering::SeqCst), 1);

    // El hilo sigue vivo: libre el hueco, acepta y sirve.
    drop(a);
    let limite = Instant::now() + Duration::from_secs(10);
    loop {
        let r = crudo(
            s.puerto(),
            format!("{GET}Connection: close\r\n\r\n").as_bytes(),
        );
        if r.starts_with(b"HTTP/1.1 200") {
            break;
        }
        assert!(Instant::now() < limite, "el aceptador quedó sordo");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn una_conexion_muda_se_cierra_tras_la_espera_de_la_primera_peticion() {
    let limites = LimitesServidor {
        espera_primera_peticion: Duration::from_millis(200),
        ..LimitesServidor::default()
    };
    let (s, _) = servidor(limites);
    let mut c = conectar(s.puerto());
    let t = Instant::now();
    let mut resto = Vec::new();
    // Sin mandar nada: el servidor la cierra sin esperar el plazo entero de una petición (30 s).
    let _ = c.read_to_end(&mut resto);
    assert!(resto.is_empty());
    assert!(t.elapsed() < Duration::from_secs(5));
}

#[test]
fn un_cliente_que_no_lee_no_retiene_el_hilo_mas_del_plazo_total_de_escritura() {
    let limites = LimitesServidor {
        plazo_total_escritura: Duration::from_millis(300),
        ..LimitesServidor::default()
    };
    let (s, _) = servidor(limites);
    let mut c = conectar(s.puerto());
    // Dos peticiones encadenadas y no se lee nada. En Windows el primer `send` en bucle local se
    // acepta entero aunque nadie lea; el segundo ya se bloquea. Cada `write` del servidor tiene
    // 30 s, pero la respuesta entera solo 300 ms.
    c.write_all(b"GET /grande HTTP/1.1\r\nHost: h\r\n\r\nGET /grande HTTP/1.1\r\nHost: h\r\n\r\n")
        .unwrap();
    let t = Instant::now();
    while s.contadores().plazos_vencidos == 0 && t.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(s.contadores().plazos_vencidos, 1);
    assert!(t.elapsed() < Duration::from_secs(20));
    drop(c);
    assert!(s.cerrar());
}

/// Manejador cuyo aviso de pánico también entra en pánico: el segundo pánico sale del hilo de la
/// conexión, fuera de la captura de `atender`.
struct PanicoDoble;

impl Manejador for PanicoDoble {
    fn atender(&self, _: &ContextoConexion, p: &PeticionHttp) -> RespuestaHttp {
        if p.ruta == "/panico" {
            std::panic::resume_unwind(Box::new("fallo inducido".to_string()));
        }
        RespuestaHttp::texto(200, "ok")
    }

    fn suceso(&self, s: &Suceso) {
        if matches!(s, Suceso::ManejadorEnPanico { .. }) {
            std::panic::resume_unwind(Box::new("aviso inducido".to_string()));
        }
    }
}

#[test]
fn un_panico_fuera_del_manejador_se_cuenta_y_devuelve_el_hueco_de_la_conexion() {
    let limites = LimitesServidor {
        max_conexiones: 1,
        ..LimitesServidor::default()
    };
    let s = ServidorHttp::iniciar(0, limites, Arc::new(PanicoDoble)).unwrap();
    let previo = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let r = crudo(
        s.puerto(),
        b"GET /panico HTTP/1.1\r\nHost: h\r\nConnection: close\r\n\r\n",
    );
    // El pánico del aviso salió antes de escribir la respuesta: la conexión se cierra sin ella.
    assert!(r.is_empty());
    // Con un solo hueco, si la conexión muerta no se diera de baja el servidor rechazaría todo.
    let limite = Instant::now() + Duration::from_secs(10);
    loop {
        let r = crudo(
            s.puerto(),
            format!("{GET}Connection: close\r\n\r\n").as_bytes(),
        );
        if r.starts_with(b"HTTP/1.1 200") {
            break;
        }
        assert!(Instant::now() < limite, "el hueco de la conexión no volvió");
        std::thread::sleep(Duration::from_millis(20));
    }
    std::panic::set_hook(previo);
    // El de `atender` y el de su aviso, que ya escapó a la cima del hilo.
    assert_eq!(s.contadores().panicos, 2);
}
