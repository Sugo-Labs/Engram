//! Las órdenes de `engram colmena` de punta a punta: la orden REAL (`engram_motor::consola::colmena`
//! con su puerta real al demonio, [`ClienteDelDemonio`]) contra demonios reales de Rust y el panel
//! falso del bróker de prueba.
//!
//! Aislamiento: cada demonio vive en su hogar temporal (base, testigo, registro e identidad); la
//! orden recibe la ruta de la identidad de ESE hogar y la base de ESE demonio, así que ni el
//! demonio ni la identidad del dueño se tocan, y el panel y el bróker son los de loopback.
//!
//! Qué se comprueba: el alta con el demonio en marcha deja el nodo conectado tras la recarga; un
//! `preguntar` en A trae lo que B comparte y omite lo que A ya tiene; el aval fuera de ventana se
//! dice; la baja para el enlace; y los fallos del alta (clave rechazada, panel caído, alta
//! repetida) no dejan identidad a medias ni sacan la clave de canje.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::{alta, esperar_hasta, Broker, PLAZO};
use crate::comun::armado::{vacio, Armado};
use crate::comun::herramientas::{con_variables, herramienta, UnCubo};
use engram_motor::colmena::consulta::RespuestaDeAval;
use engram_motor::compat_js::ZonaHoraria;
use engram_motor::config::Config;
use engram_motor::consola::colmena::{
    contar_compartidas, ejecutar, ClienteDelDemonio, Mundo, PuertaDelDemonio,
};
use engram_motor::demonio::{Consultas, Documentos};
use engram_motor::json::{objeto, Valor};
use std::time::Duration;

/// Un demonio con la Colmena encendida contra el bróker. `con_alta`: con su identidad ya dada de
/// alta en el panel falso (si no, arranca sin enlace, esperando un `unir`).
fn demonio(broker: &Broker, nombre: &str, owner: &str, con_alta: bool) -> Armado {
    let mut a = Armado::nuevo(nombre);
    if con_alta {
        alta(broker, &a.dir, owner, "equipo-e2e");
    }
    encender(broker, &mut a);
    arrancar(&mut a);
    a
}

/// Enciende la Colmena de un montaje contra el bróker (vale desde que se arranque).
fn encender(broker: &Broker, a: &mut Armado) {
    let url = broker.url_broker();
    a.config = con_variables(
        &a.config,
        &[("ENGRAM_HIVE", "1"), ("ENGRAM_HIVE_BROKER_URL", &url)],
    );
}

/// Arranca el demonio de un montaje con los modelos de mentira.
fn arrancar(a: &mut Armado) {
    let raiz = a.dir.clone();
    a.arrancar_con(|o| {
        o.raiz = raiz;
        o.documentos = Documentos(Arc::new(UnCubo));
        o.consultas = Consultas(Arc::new(UnCubo));
    });
}

fn hive(a: &Armado) -> Valor {
    let mut c = a.cruda_autenticada();
    let r = c.llamar(1.0, "admin.status", vacio());
    r.campo("result")
        .and_then(|v| v.campo("hive"))
        .cloned()
        .unwrap_or_else(|| panic!("admin.status sin hive: {r:?}"))
}

fn conectada(a: &Armado) -> bool {
    hive(a).campo("connected") == Some(&Valor::Booleano(true))
}

fn identidad_de(a: &Armado) -> PathBuf {
    a.dir.join("data").join("hive-identity.json")
}

/// Corre `engram colmena <args>` como lo haría el ejecutable, pero con la identidad y el demonio
/// del montaje `a`. `extra` añade variables al entorno de la orden (la URL del panel, por ejemplo).
fn orden(a: &Armado, extra: &[(&str, &str)], args: &[&str]) -> (i32, String, String) {
    let config = con_variables(&a.config, &[("ENGRAM_HIVE", "1")]);
    let config = con_variables(&config, extra);
    orden_con(&config, &a.bd, identidad_de(a), args)
}

fn orden_con(
    config: &Config,
    bd: &Path,
    identidad: PathBuf,
    args: &[&str],
) -> (i32, String, String) {
    let puerta = ClienteDelDemonio {
        ruta_bd: bd,
        config,
    };
    let mundo = Mundo {
        config,
        ruta_identidad: identidad,
        ahora_ms: engram_motor::compat_js::ahora_ms,
        zona: ZonaHoraria::Fija { minutos: 0 },
        dispositivo: Some("equipo-e2e".to_owned()),
        demonio: &puerta,
        compartidas: &|| contar_compartidas(bd, config),
        orden: &|resto| format!("<engram> {resto}"),
    };
    let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
    let (mut o, mut e) = (Vec::new(), Vec::new());
    let c = ejecutar(&args, &mundo, &mut o, &mut e);
    (
        c,
        String::from_utf8(o).unwrap(),
        String::from_utf8(e).unwrap(),
    )
}

/// Una herramienta del asistente, que tiene que salir bien.
fn usar(a: &Armado, nombre: &str, args: &str) {
    let mut c = a.cruda_autenticada();
    let (t, error) = herramienta(&mut c, 1.0, "S", nombre, args);
    assert!(!error, "{nombre}: {t}");
}

fn recordar(a: &Armado, sesion: &str) {
    let mut c = a.cruda_autenticada();
    let (t, error) = herramienta(
        &mut c,
        1.0,
        sesion,
        "remember",
        r#"{"trigger":"riego por goteo","lesson":"leccion de B","evidence":"evidencia de B","force":true}"#,
    );
    assert!(!error, "{t}");
}

#[test]
fn el_alta_con_el_demonio_en_marcha_lo_conecta_tras_la_recarga() {
    let broker = Broker::lanzar();
    let a = demonio(&broker, "cons-alta", "ana", false);
    // Sin alta el demonio vive, con la colmena activada, pero sin enlace.
    assert!(!conectada(&a), "{:?}", hive(&a));
    let panel = broker.url_panel();
    let (c, o, e) = orden(
        &a,
        &[("ENGRAM_HIVE_PANEL_URL", &panel)],
        &["unir", "ana|equipo-e2e"],
    );
    assert_eq!(c, 0, "{o}\n{e}");
    assert!(o.contains("nodo dado de alta"), "{o}");
    assert!(
        o.contains("ha conectado la colmena"),
        "la recarga debe decir el resultado: {o}"
    );
    assert!(
        esperar_hasta(PLAZO, || conectada(&a)),
        "el demonio no conectó tras el alta: {:?}",
        hive(&a)
    );
    // La clave de canje no queda en ninguna salida.
    assert!(!o.contains("ana|equipo-e2e") && !e.contains("ana|equipo-e2e"));
    // Y `quien` cuenta el carnet del demonio vivo.
    let (c, o, _) = orden(&a, &[], &["quien"]);
    assert_eq!(c, 0);
    assert!(
        o.contains("carnet VIGENTE") && o.contains("demonio: "),
        "{o}"
    );
}

#[cfg(unix)]
#[test]
fn la_identidad_del_alta_queda_privada() {
    use std::os::unix::fs::PermissionsExt;
    let broker = Broker::lanzar();
    let a = Armado::nuevo("cons-permisos");
    let panel = broker.url_panel();
    let (c, _, e) = orden(&a, &[("ENGRAM_HIVE_PANEL_URL", &panel)], &["unir", "ana|t"]);
    assert_eq!(c, 0, "{e}");
    let modo = std::fs::metadata(identidad_de(&a))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(
        modo & 0o777,
        0o600,
        "la clave privada no puede ser legible por otros"
    );
}

#[test]
fn los_fallos_del_alta_no_dejan_identidad_ni_sacan_la_clave() {
    let broker = Broker::lanzar();
    let a = Armado::nuevo("cons-alta-fallos");
    let panel = broker.url_panel();
    // El panel falso rechaza (400) una clave sin «dueño|tenant».
    let (c, _, e) = orden(
        &a,
        &[("ENGRAM_HIVE_PANEL_URL", &panel)],
        &["unir", "claveinvalida"],
    );
    assert_eq!(c, 1);
    assert!(e.contains("rechazó la clave"), "{e}");
    assert!(
        !e.contains("claveinvalida"),
        "la clave de canje no debe salir: {e}"
    );
    assert!(!identidad_de(&a).exists());
    // Panel caído: puerto que nadie escucha (el 1 de loopback).
    let (c, _, e) = orden(
        &a,
        &[("ENGRAM_HIVE_PANEL_URL", "http://127.0.0.1:1")],
        &["unir", "ana|t"],
    );
    assert_eq!(c, 1);
    assert!(e.contains("no se pudo contactar con el panel"), "{e}");
    assert!(!identidad_de(&a).exists());
    // Transporte inseguro: ni se intenta (la clave no sale hacia un panel en claro).
    let (c, _, e) = orden(
        &a,
        &[("ENGRAM_HIVE_PANEL_URL", "http://panel.ejemplo.test")],
        &["unir", "ana|t"],
    );
    assert_eq!(c, 1, "{e}");
    assert!(!identidad_de(&a).exists());
}

#[test]
fn un_alta_repetida_sustituye_la_identidad_entera() {
    let broker = Broker::lanzar();
    let a = Armado::nuevo("cons-alta-repetida");
    let panel = broker.url_panel();
    let extra = [("ENGRAM_HIVE_PANEL_URL", panel.as_str())];
    assert_eq!(orden(&a, &extra, &["unir", "ana|t"]).0, 0);
    let primera = std::fs::read_to_string(identidad_de(&a)).unwrap();
    let (c, o, _) = orden(&a, &extra, &["unir", "ana|t"]);
    assert_eq!(c, 0);
    assert!(o.contains("no hay demonio en marcha"), "{o}");
    let segunda = std::fs::read_to_string(identidad_de(&a)).unwrap();
    // Otra clave y otro node_id (el panel da uno por canje): el alta nueva sustituye, no mezcla.
    assert_ne!(primera, segunda);
}

#[test]
fn preguntar_trae_lo_de_b_y_omite_lo_que_a_ya_tiene() {
    let broker = Broker::lanzar();
    let a = demonio(&broker, "cons-pregunta-a", "ana", true);
    let b = demonio(&broker, "cons-pregunta-b", "ana", true);
    assert!(esperar_hasta(PLAZO, || conectada(&a) && conectada(&b)));
    recordar(&b, "SB");

    let (c, o, e) = orden(
        &a,
        &[],
        &["preguntar", "riego por goteo", "--espera", "1500"],
    );
    assert_eq!(c, 0, "{o}\n{e}");
    assert!(o.contains("── De ana (1 Spark[s]) ──"), "{o}");
    assert!(o.contains("• riego por goteo [sim 1.000]"), "{o}");
    assert!(o.contains("→ leccion de B"), "{o}");

    // Con lo mismo ya en el corpus de A, la entrega se omite en vez de volver como ajena.
    recordar(&a, "SA");
    let (c, o, e) = orden(
        &a,
        &[],
        &["preguntar", "riego por goteo", "--espera", "1500"],
    );
    assert_eq!(c, 0, "{o}\n{e}");
    assert!(
        o.contains("no trajo nada que no tengas ya (1 Spark[s] omitido[s]"),
        "{o}"
    );
}

#[test]
fn el_aval_dentro_de_ventana_sale_y_fuera_de_ventana_se_dice() {
    let broker = Broker::lanzar();
    let a = demonio(&broker, "cons-aval-a", "ana", true);
    let b = demonio(&broker, "cons-aval-b", "ana", true);
    assert!(esperar_hasta(PLAZO, || conectada(&a) && conectada(&b)));
    recordar(&b, "SB");

    let (c, o, e) = orden(
        &a,
        &[],
        &[
            "preguntar",
            "riego por goteo",
            "--avalar",
            "--espera",
            "1500",
        ],
    );
    assert_eq!(c, 0, "{o}\n{e}");
    assert!(
        o.contains("Avalado (ENDORSE + USAGE endorsed:true enviados)."),
        "{o}"
    );
    assert!(!o.contains('⚠'), "{o}");

    // Una entrega que el demonio no conoce (la de una ventana ya vencida) no se puede avalar.
    let puerta = ClienteDelDemonio {
        ruta_bd: &a.bd,
        config: &a.config,
    };
    let v = puerta
        .llamar(
            "admin.colmena.avalar",
            objeto([
                ("ask_id", Valor::Texto("ask-vencida".to_owned())),
                ("from_owner", Valor::Texto("ana".to_owned())),
            ]),
            Duration::from_secs(10),
            false,
        )
        .unwrap();
    let r = RespuestaDeAval::desde_json(&v).unwrap();
    assert!(!r.avalado);
    assert_eq!(r.motivo, Some("fuera_de_ventana"), "{v:?}");
    assert!(r
        .mensaje
        .unwrap()
        .contains("la ventana de aval es de 5 min"));
}

#[test]
fn la_baja_para_el_enlace_del_demonio() {
    let broker = Broker::lanzar();
    let a = demonio(&broker, "cons-baja", "ana", true);
    assert!(esperar_hasta(PLAZO, || conectada(&a)));
    let (c, o, e) = orden(&a, &[], &["salir"]);
    assert_eq!(c, 0, "{o}\n{e}");
    assert!(o.contains("identidad del nodo borrada"), "{o}");
    assert!(o.contains("sin enlace"), "{o}");
    assert!(!identidad_de(&a).exists());
    assert!(!conectada(&a), "{:?}", hive(&a));
    // El bróker ve cerrarse el socket: el enlace se paró de verdad, no solo se dejó de mirar.
    assert!(broker.esperar_n(1, "cierre", |_| true));
    // Una segunda baja no encuentra nada y no es un fallo.
    let (c, o, _) = orden(&a, &[], &["salir"]);
    assert_eq!(c, 0);
    assert!(o.contains("no estaba dado de alta"), "{o}");
}

/// Cuántos Sparks se sirven a la Colmena según el demonio.
fn en_equipo(a: &Armado) -> f64 {
    let mut c = a.cruda_autenticada();
    let r = c.llamar(1.0, "admin.snapshot", vacio());
    r.campo("result")
        .and_then(|v| v.campo("share"))
        .and_then(|v| v.campo("team"))
        .and_then(Valor::como_numero)
        .unwrap_or_else(|| panic!("snapshot sin share.team: {r:?}"))
}

#[test]
fn el_alta_dice_cuantos_se_ofrecen_y_como_ocultarlos() {
    let broker = Broker::lanzar();
    let a = demonio(&broker, "cons-alta-recuento", "ana", false);
    recordar(&a, "SA");
    usar(
        &a,
        "remember",
        r#"{"trigger":"poda","lesson":"en invierno","evidence":"e","force":true}"#,
    );
    assert_eq!(orden(&a, &[], &["ocultar", "1"]).0, 0);
    let panel = broker.url_panel();
    let extra = [("ENGRAM_HIVE_PANEL_URL", panel.as_str())];
    let (c, o, e) = orden(&a, &extra, &["unir", "ana|equipo-e2e"]);
    assert_eq!(c, 0, "{o}\n{e}");
    for trozo in [
        "ofreces 1 de 2",
        "`<engram> colmena ocultar <id>…`",
        "`<engram> buscar`",
        "`<engram> colmena preguntar`",
        "los puede leer cualquiera de tu empresa",
        "no borra las copias",
    ] {
        assert!(o.contains(trozo), "falta «{trozo}»: {o}");
    }
}

#[test]
fn lo_ocultado_con_la_colmena_apagada_no_se_sirve_al_encenderla() {
    let broker = Broker::lanzar();
    let a = demonio(&broker, "cons-apagada-a", "ana", true);
    let mut b = Armado::nuevo("cons-apagada-b");
    alta(&broker, &b.dir, "ana", "equipo-e2e");
    arrancar(&mut b);
    recordar(&b, "SB");
    usar(
        &b,
        "remember",
        r#"{"trigger":"poda","lesson":"en invierno","evidence":"e","force":true}"#,
    );
    assert_eq!(en_equipo(&b), 2.0, "los Sparks nacen compartidos");
    // La orden y el demonio, los dos con la Colmena apagada.
    let (c, o, e) = orden_con(&b.config, &b.bd, identidad_de(&b), &["ocultar", "1"]);
    assert_eq!(c, 0, "{o}\n{e}");
    b.apagar();
    encender(&broker, &mut b);
    arrancar(&mut b);
    assert!(esperar_hasta(PLAZO, || conectada(&a) && conectada(&b)));
    let preguntar = |t: &str| orden(&a, &[], &["preguntar", t, "--espera", "1500"]).1;
    let o = preguntar("riego por goteo");
    assert!(!o.contains("leccion de B"), "{o}");
    let o = preguntar("poda");
    assert!(
        o.contains("en invierno"),
        "el que sigue compartido sí llega: {o}"
    );
}

/// Las herramientas del asistente que hacen que un Spark salga de otro.
#[test]
fn ninguna_herramienta_saca_a_la_luz_lo_oculto() {
    let mut a = Armado::nuevo("cons-herencia");
    arrancar(&mut a);
    recordar(&a, "S");
    let ocultar = |id: &str| {
        let (c, _, e) = orden_con(&a.config, &a.bd, identidad_de(&a), &["ocultar", id]);
        assert_eq!(c, 0, "{e}");
    };
    ocultar("1");
    usar(&a, "correct", r#"{"id":1,"lesson":"corregida"}"#);
    assert_eq!(en_equipo(&a), 0.0, "correct");
    usar(
        &a,
        "remember",
        r#"{"trigger":"riego nuevo","lesson":"dos","evidence":"e","supersedes":1}"#,
    );
    assert_eq!(en_equipo(&a), 0.0, "remember con supersedes");
    usar(
        &a,
        "remember",
        r#"{"trigger":"poda","lesson":"tres","evidence":"e","force":true}"#,
    );
    assert_eq!(en_equipo(&a), 1.0, "una nueva nace compartida");
    usar(&a, "supersede", r#"{"old_id":2,"new_id":3,"reason":"r"}"#);
    assert_eq!(en_equipo(&a), 0.0, "supersede");
}

#[test]
fn compartir_y_ocultar_cambian_la_visibilidad_por_el_demonio() {
    let broker = Broker::lanzar();
    let a = demonio(&broker, "cons-compartir", "ana", true);
    recordar(&a, "SA");
    let en_equipo = || en_equipo(&a);
    let (c, o, e) = orden(&a, &[], &["ocultar", "1", "999"]);
    assert_eq!(c, 0, "{o}\n{e}");
    assert!(o.contains("1 Spark(s) devueltos a privado"), "{o}");
    assert!(e.contains("1 id(s) no se tocaron"), "{e}");
    assert_eq!(en_equipo(), 0.0, "ocultar debe dejarlo privado");
    let (c, o, _) = orden(&a, &[], &["compartir", "1"]);
    assert_eq!(c, 0);
    assert!(o.contains("1 Spark(s) compartidos con la Colmena"), "{o}");
    assert_eq!(en_equipo(), 1.0, "compartir debe dejarlo en el equipo");
}
