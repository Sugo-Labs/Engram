//! La vida del enlace frente a un bróker y un panel reales: caída y reconexión a mitad de una
//! entrega, backoff, re-autenticación con la conexión abierta, apagado acotado (con entrega en
//! curso, con el bróker mudo y con el bróker caído), pánico del hilo, revocación, renovación del
//! carnet y rotación de la clave del panel.

use super::*;
use engram_motor::colmena::enlace::FalloDeRespuesta;

/// Lo que puede tardar como mucho una parada con la configuración de prueba: la espera de red en
/// curso que no se puede interrumpir (conectar, 1 s) más el cierre del WebSocket
/// (`plazo_de_cierre`, 500 ms), con holgura de máquina.
const PARADA_ACOTADA: Duration = Duration::from_secs(3);

#[test]
fn una_caida_a_mitad_de_la_entrega_reconecta_y_la_siguiente_pregunta_llega() {
    let broker = Broker::lanzar();
    let a = Nodo::conectado(&broker, "a@e2e.test", "7", false);
    let b = Nodo::conectado(&broker, "b@e2e.test", "7", true);

    // El bróker se cae al ver el primer `datos` de la entrega y vuelve a los 400 ms.
    broker.orden(Orden::CaerEnDatos(Duration::from_millis(400)));
    let pa = a.peer_id();
    let r = a.preguntar();
    nada_adoptado_por(&broker, &pa, &a, &r);
    assert!(broker.esperar_n(1, "levantado", |_| true));

    // Los dos vuelven a saludar por su cuenta (con backoff) y la siguiente pregunta llega entera.
    assert!(
        broker.esperar_n(4, "hello", |h| h.campo("ok").and_then(Valor::como_booleano)
            == Some(true))
    );
    assert!(a.esperar_conexion() && b.esperar_conexion());
    assert!(a.estado().contadores.intentos_de_conexion >= 2);
    assert!(b.estado().contadores.intentos_de_conexion >= 2);
    let r = a.preguntar();
    assert_eq!(recibidos(&r), 3);
    // Tras reconectar nada se escribe por el socket viejo: cada `hello` llegó por el nuevo.
    assert_eq!(a.estado().contadores.envios_fallidos, 0);
}

#[test]
fn con_el_broker_caido_reintenta_con_backoff() {
    let broker = Broker::lanzar();
    let a = Nodo::conectado(&broker, "a@e2e.test", "7", false);
    // El bróker corta cada conexión nueva en el acto: cada intento falla en microsegundos, así que
    // el ritmo de intentos lo pone solo el backoff (con el puerto cerrado, Windows tarda ~2 s en
    // rechazar y lo taparía).
    broker.orden(Orden::Rechazar(Duration::from_secs(60)));
    assert!(esperar_hasta(PLAZO, || !a.estado().conectado()));
    let antes = broker.sucesos_de("rechazada").len();
    // Ventana de medida: con base 100 ms y tope 500 ms caben unos pocos intentos en 1,5 s; sin
    // backoff serían cientos.
    thread::sleep(Duration::from_millis(1_500));
    let hechos = broker.sucesos_de("rechazada").len() - antes;
    assert!(
        (1..=10).contains(&hechos),
        "intentos en 1,5 s con el bróker rechazando: {hechos}"
    );
}

#[test]
fn un_reauth_con_la_conexion_abierta_resaluda_sin_reconectar() {
    let broker = Broker::con(Ajustes {
        plazo_reauth: Duration::from_millis(2000),
        ..Ajustes::default()
    });
    let a = Nodo::conectado(&broker, "a@e2e.test", "7", false);
    let b = Nodo::conectado(&broker, "b@e2e.test", "7", true);

    broker.orden(Orden::Reauth);
    assert!(broker.esperar_n(2, "rehello", |h| h
        .campo("ok")
        .and_then(Valor::como_booleano)
        == Some(true)));
    assert!(esperar_hasta(PLAZO, || {
        a.estado().contadores.reautenticaciones == 1 && b.estado().contadores.reautenticaciones == 1
    }));
    assert_eq!(a.eventos("reauth_ok"), 1);
    // La conexión sigue siendo la misma (mismo `peer_id`, ningún intento nuevo) y sirve.
    assert_eq!(a.estado().contadores.intentos_de_conexion, 1);
    assert!(broker.sucesos_de("cierre").is_empty());
    let r = a.preguntar();
    assert_eq!(recibidos(&r), 3);
}

#[test]
fn el_apagado_con_una_entrega_en_curso_es_acotado_y_suelta_la_respuesta() {
    // `trunca` deja la entrega a medias: la sesión vive hasta el presupuesto (20 s).
    let broker = Broker::en_modo(Modo::Trunca);
    let mut a = Nodo::conectado(&broker, "a@e2e.test", "7", false);
    let _b = Nodo::conectado(&broker, "b@e2e.test", "7", true);
    let en_curso = a.preguntar_en_curso(Duration::from_secs(20));
    assert!(esperar_hasta(PLAZO, || a
        .estado()
        .nodo
        .is_some_and(|n| n.sesiones_iniciadoras == 1)));
    let t = Instant::now();
    assert!(a.parar(PARADA_ACOTADA), "el hilo no terminó en plazo");
    assert!(t.elapsed() < PARADA_ACOTADA);
    // Quien esperaba la respuesta no se queda colgado: o el núcleo la resolvió sin resultados al
    // desconectarse, o el canal se soltó con el hilo. Nunca `Vencida`.
    match en_curso.recoger(Duration::from_secs(1)) {
        Ok(r) => assert_eq!(recibidos(&r), 0),
        Err(f) => assert_eq!(f, FalloDeRespuesta::SinEnlace),
    }
}

#[test]
fn el_apagado_con_el_broker_mudo_es_acotado() {
    let broker = Broker::en_modo(Modo::Mudo);
    let mut a = Nodo::conectado(&broker, "a@e2e.test", "7", false);
    assert!(broker.esperar_n(1, "mudo", |_| true));
    // Una pregunta que nadie contesta y un cierre que nadie va a confirmar.
    let _en_curso = a.preguntar_en_curso(Duration::from_secs(20));
    let t = Instant::now();
    assert!(a.parar(PARADA_ACOTADA), "el hilo no terminó en plazo");
    assert!(t.elapsed() < PARADA_ACOTADA);
}

#[test]
fn el_apagado_con_el_broker_caido_es_acotado() {
    let broker = Broker::lanzar();
    let mut a = Nodo::conectado(&broker, "a@e2e.test", "7", false);
    broker.orden(Orden::Caer(Duration::from_secs(60)));
    assert!(esperar_hasta(PLAZO, || !a.estado().conectado()));
    let t = Instant::now();
    assert!(a.parar(PARADA_ACOTADA), "el hilo no terminó en plazo");
    assert!(t.elapsed() < PARADA_ACOTADA);
}

#[test]
fn un_panico_en_el_hilo_deja_el_enlace_caido_y_los_demas_siguen() {
    let broker = Broker::lanzar();
    let a = Nodo::conectado(&broker, "a@e2e.test", "7", false);
    let mut b = Nodo::conectado(&broker, "b@e2e.test", "7", true);
    b.diario().panico = true;

    // B entra en pánico al emparejar; A no se queda esperando a B.
    let r = a.preguntar();
    assert_eq!(recibidos(&r), 0);
    assert!(esperar_hasta(PLAZO, || b.estado().caido.is_some()));
    let e = b.estado();
    assert!(!e.conectado());
    assert!(e.terminado);
    assert!(e.caido.unwrap().contains("pánico de prueba"));
    let json = b.estado().a_json();
    assert_eq!(
        json.campo("connected").and_then(Valor::como_booleano),
        Some(false)
    );
    assert!(b.parar(PARADA_ACOTADA));
    // El bróker vio irse a B; A sigue conectado.
    assert!(broker.esperar_n(1, "cierre", |_| true));
    assert!(a.estado().conectado());
}

#[test]
fn un_nodo_revocado_no_conecta_y_lo_dice() {
    // Carnets de 100 s: menos que la vida mínima de firma (120 s), así que el primer saludo
    // obliga a renovar contra el panel, que contesta 403.
    let broker = Broker::con(Ajustes {
        ttl_carnet_s: 100,
        ..Ajustes::default()
    });
    let mut b = Nodo::nuevo(&broker, "b@e2e.test", "7");
    broker.orden(Orden::Revocar(b.alta.node_id.clone()));
    assert!(broker.esperar_n(1, "orden", |o| texto(o, "nombre") == "revocar"));
    b.arrancar(config(&broker.url_broker()));
    assert!(esperar_hasta(PLAZO, || b.estado().supervisor.revocado));
    assert!(
        broker.esperar_n(1, "panel", |p| texto(p, "ruta") == "refresh"
            && p.campo("estado").and_then(Valor::como_numero) == Some(403.0))
    );
    let e = b.estado();
    assert_eq!(e.contadores.intentos_de_conexion, 0);
    assert!(!e.conectado());
    let carnet = e.a_json();
    assert_eq!(
        carnet
            .campo("carnet")
            .and_then(|c| c.campo("motivo"))
            .and_then(Valor::como_texto),
        Some("revocado")
    );
}

#[test]
fn el_carnet_se_renueva_de_verdad_contra_el_panel() {
    let broker = Broker::con(Ajustes {
        ttl_carnet_s: 100,
        ..Ajustes::default()
    });
    let a = Nodo::conectado(&broker, "a@e2e.test", "7", false);
    assert!(
        broker.esperar_n(1, "panel", |p| texto(p, "ruta") == "refresh"
            && texto(p, "node_id") == a.alta.node_id
            && p.campo("estado").and_then(Valor::como_numero) == Some(200.0))
    );
    // El carnet renovado quedó en disco (escritura atómica de `Identidad`), distinto del del alta.
    let en_disco = Identidad::cargar(&a.alta.ruta).unwrap().unwrap();
    assert_ne!(en_disco.carnet(), a.alta.carnet);
    let carnet = a.estado().carnet.unwrap();
    assert!(carnet.ok);
}

#[test]
fn una_clave_nueva_del_panel_se_aprende_por_el_jwks() {
    let broker = Broker::lanzar();
    // A se da de alta con la clave 1; el panel rota y B nace con un carnet firmado con la 2.
    let mut a = Nodo::nuevo(&broker, "a@e2e.test", "7");
    broker.orden(Orden::RotarClave);
    assert!(broker.esperar_n(1, "orden", |o| texto(o, "nombre") == "rotar_clave"));
    let b = Nodo::conectado(&broker, "b@e2e.test", "7", true);
    a.arrancar(config(&broker.url_broker()));
    assert!(a.esperar_conexion());

    let r = a.preguntar();
    assert_eq!(
        recibidos(&r),
        3,
        "A verificó el carnet de B tras traer el JWKS"
    );
    assert!(broker.esperar_n(1, "panel", |p| texto(p, "ruta") == "jwks"));
    // El JWKS nuevo quedó guardado en la identidad de A.
    let en_disco = Identidad::cargar(&a.alta.ruta).unwrap().unwrap();
    let claves = en_disco
        .panel_jwks()
        .and_then(|j| j.campo("keys"))
        .and_then(Valor::como_lista)
        .map_or(0, <[Valor]>::len);
    assert_eq!(claves, 2);
    drop(b);
}
