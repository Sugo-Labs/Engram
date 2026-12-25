//! Dos DEMONIOS reales de Rust (cada uno con su hogar, su base y su identidad dada de alta en el
//! panel falso) hablando por el bróker de prueba: lo que el puente del demonio añade a lo que ya
//! prueban `flujo` y `vida` sobre el enlace suelto.
//!
//! Qué se comprueba de extremo a extremo: un `recall` en A trae la sección «De la Colmena» con el
//! Spark que B comparte (y B lo anota como entregado), `admin.status` de los dos dice `hive`
//! conectada con su bloque `rele`, y el apagado de ambos cierra el enlace dentro del plazo.
//! Reutiliza el banco (`Broker`, `alta`, `esperar_hasta`) y el montaje de demonios de `comun`: ningún
//! arnés propio.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{alta, esperar_hasta, Broker, PLAZO};
use crate::comun::armado::{vacio, Armado};
use crate::comun::herramientas::{con_variables, herramienta, UnCubo};
use engram_motor::almacen::sqlite::{Conexion, ModoApertura, Sincronizacion};
use engram_motor::demonio::{Consultas, Documentos};
use engram_motor::json::Valor;

/// Arranca un demonio con la Colmena encendida contra el bróker, con su identidad ya dada de alta
/// en `<hogar>/data` (la raíz del montaje es su carpeta temporal: jamás la del repositorio).
fn demonio(broker: &Broker, nombre: &str, owner: &str) -> Armado {
    let mut a = Armado::nuevo(nombre);
    alta(broker, &a.dir, owner, "equipo-e2e");
    let url = broker.url_broker();
    a.config = con_variables(
        &a.config,
        &[("ENGRAM_HIVE", "1"), ("ENGRAM_HIVE_BROKER_URL", &url)],
    );
    let raiz = a.dir.clone();
    a.arrancar_con(|o| {
        o.raiz = raiz;
        o.documentos = Documentos(Arc::new(UnCubo));
        o.consultas = Consultas(Arc::new(UnCubo));
    });
    a
}

/// El bloque `hive` de `admin.status`.
fn hive(a: &Armado) -> Valor {
    let mut c = a.cruda_autenticada();
    let r = c.llamar(1.0, "admin.status", vacio());
    r.campo("result")
        .and_then(|v| v.campo("hive"))
        .cloned()
        .unwrap_or_else(|| panic!("admin.status sin hive: {r:?}"))
}

/// Entregas que el corpus de `a` tiene anotadas (`admin.snapshot.hive_activity.total_serves`).
fn servidas_por(a: &Armado) -> f64 {
    let mut c = a.cruda_autenticada();
    let r = c.llamar(1.0, "admin.snapshot", vacio());
    r.campo("result")
        .and_then(|v| v.campo("hive_activity"))
        .and_then(|v| v.campo("total_serves"))
        .and_then(Valor::como_numero)
        .unwrap_or_else(|| panic!("snapshot sin hive_activity: {r:?}"))
}

fn conectada(a: &Armado) -> bool {
    hive(a).campo("connected") == Some(&Valor::Booleano(true))
}

#[test]
fn un_recall_en_a_trae_de_la_colmena_lo_que_comparte_b() {
    let broker = Broker::lanzar();
    let mut a = demonio(&broker, "dem-colmena-a", "ana@e2e.test");
    let mut b = demonio(&broker, "dem-colmena-b", "beto@e2e.test");
    assert!(
        esperar_hasta(PLAZO, || conectada(&a) && conectada(&b)),
        "los dos demonios deben saludar al bróker: {:?} / {:?}",
        hive(&a),
        hive(&b)
    );

    // B guarda un Spark (visibilidad por defecto: el equipo) y A no tiene nada propio.
    let mut cb = b.cruda_autenticada();
    let (t, error) = herramienta(
        &mut cb,
        1.0,
        "SB",
        "remember",
        r#"{"trigger":"riego por goteo","lesson":"leccion de B","evidence":"evidencia de B","force":true}"#,
    );
    assert!(!error, "{t}");

    let mut ca = a.cruda_autenticada();
    let (t, error) = herramienta(
        &mut ca,
        1.0,
        "SA",
        "recall",
        r#"{"query":"riego por goteo"}"#,
    );
    assert!(!error, "{t}");
    assert!(
        t.contains("De la Colmena"),
        "falta la sección de colmena: {t}"
    );
    assert!(t.contains("leccion de B"), "falta el Spark de B: {t}");

    // B anota la entrega en SU corpus (el anfitrión real escribe `hive_serves`): sin esto el
    // Spark compartido no dejaría rastro de quién lo consultó.
    assert!(
        esperar_hasta(PLAZO, || servidas_por(&b) >= 1.0),
        "B no registró la entrega en su corpus"
    );

    // `admin.status` de ambos: conectados y con el bloque del núcleo del relé.
    for d in [&a, &b] {
        let h = hive(d);
        assert_eq!(h.campo("enabled"), Some(&Valor::Booleano(true)), "{h:?}");
        assert_eq!(h.campo("connected"), Some(&Valor::Booleano(true)), "{h:?}");
        assert!(h.campo("rele").is_some(), "falta rele: {h:?}");
    }

    // Apagado limpio de los dos dentro del plazo (el del demonio: espera de hilos + cierre).
    let inicio = Instant::now();
    a.apagar();
    b.apagar();
    // El demonio dejó dicho que paró el enlace él mismo, ordenadamente (no que se soltó al morir).
    for d in [&a, &b] {
        assert!(
            d.log().contains("Colmena: enlace parado"),
            "falta la línea de parada: {}",
            d.log()
        );
    }
    // Y el bróker ve cerrarse los dos sockets: el enlace se paró de verdad, no solo se soltó.
    assert!(
        broker.esperar_n(2, "cierre", |_| true),
        "el bróker no vio cerrarse los enlaces de los dos demonios"
    );
    assert!(
        inicio.elapsed() < Duration::from_secs(15),
        "el apagado tardó {:?}",
        inicio.elapsed()
    );

    // Al apagarse, cada demonio volcó su tráfico en SU base, sin correos ni texto de la pregunta.
    for (d, cuenta) in [(&a, "enviadas"), (&b, "recibidas")] {
        let filas = trafico_de(d);
        assert!(
            filas.iter().any(|(c, _, n)| c == cuenta && *n == 1),
            "falta {cuenta}: {filas:?}"
        );
        let todo = format!("{filas:?}");
        for prohibido in ["ana@e2e.test", "beto@e2e.test", "riego por goteo"] {
            assert!(!todo.contains(prohibido), "{prohibido} en {todo}");
        }
    }
    assert!(trafico_de(&a)
        .iter()
        .any(|(c, par, n)| c == "memorias_recibidas" && par.len() == 16 && *n == 1));
}

/// Las filas de `colmena_trafico` de la base de `a` (con el demonio ya apagado).
fn trafico_de(a: &Armado) -> Vec<(String, String, i64)> {
    let c = Conexion::abrir(&a.bd, ModoApertura::SoloLectura, Sincronizacion::Completa).unwrap();
    let filas = c
        .preparar("SELECT cuenta, par, n FROM colmena_trafico")
        .unwrap()
        .filas(&[], |f| {
            Ok((f.texto(0)?.to_owned(), f.texto(1)?.to_owned(), f.entero(2)?))
        })
        .unwrap();
    filas
}
