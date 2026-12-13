//! De punta a punta como proceso: en una instalación 5.0 SIN repositorio (marcador y ejecutable en
//! `<raíz>/bin/`, sin `package.json` ni Node), una orden de cliente que necesita demonio auto-arranca
//! el demonio de RUST desde ese ejecutable, le responde y se apaga limpio por la tubería.
//!
//! Prueba de que no se lanza `node`: el `PATH` del cliente (que el demonio hereda) es una carpeta
//! vacía del cajón, así que un intento de `node` acabaría en `sin_daemon` y el hook avisaría. Todo
//! ocurre en un cajón temporal aislado (hogar, temporal, base y tubería propios): el demonio real
//! del dueño no se toca ni se le envía nada.

mod demonio_proceso;

use demonio_proceso::comun::cajon::Cajon;
use demonio_proceso::comun::cruda::{json, texto};
use demonio_proceso::comun::entorno;
use demonio_proceso::{entorno_aislado, Proceso};
use engram_motor::json::Valor;
use std::time::Duration;

const EXE: &str = env!("CARGO_BIN_EXE_engram");

/// Demonio auto-arrancado por el cliente: no hay manejador del proceso (nace desligado), así que
/// se apaga por `admin.shutdown` a SU tubería; solo si no obedece se para por el PID que él mismo
/// declaró en `admin.status`.
struct DemonioArrancado {
    p: Proceso,
}

impl Drop for DemonioArrancado {
    fn drop(&mut self) {
        demonio_proceso::comun::demonio::apagar_por_extremo(
            &self.p.extremo,
            &self.p.bd,
            Duration::from_secs(15),
        );
    }
}

#[test]
fn una_orden_cliente_arranca_el_demonio_de_rust_desde_la_raiz_sin_repositorio() {
    // Declarado ANTES que el demonio: se suelta después y borra la carpeta cuando nada la usa.
    let c = Cajon::nuevo("demonio-raiz-5");
    let cajon = c.cajon.clone();
    let sin_node = cajon.join("path-vacio");
    std::fs::create_dir_all(&sin_node).unwrap();
    let exe = c.instalar(EXE);
    assert!(!c.raiz().join("package.json").exists());

    let bd = cajon.join("memorias.db");
    let p = Proceso::adoptar(None, cajon.clone(), bd.clone());
    let demonio = DemonioArrancado { p };
    assert!(
        !demonio.p.ruta_testigo().exists(),
        "no debe haber demonio antes"
    );

    // Un hook: la orden de cliente más barata que necesita demonio y lo auto-arranca.
    // Sin `ENGRAM_DAEMON=0` de `Cajon::orden`: la prueba exige que el hook auto-arranque el demonio.
    let mut orden = entorno::aislada(&exe, &cajon, &c.tmp());
    orden
        .args(["hook", "user-prompt"])
        .envs(entorno_aislado(
            &cajon,
            &bd,
            &[("PATH", sin_node.to_str().unwrap())],
        ))
        .current_dir(c.ws());
    let s = c.ejecutar(orden, Some(br#"{"prompt":"hola","session_id":"r5"}"#));
    let err = String::from_utf8_lossy(&s.stderr);
    assert_eq!(s.status.code(), Some(0), "stderr: {err}");
    assert!(
        !err.contains("no disponible"),
        "el demonio debía arrancar sin node: {err}"
    );

    // El demonio existe, es de Rust y responde: su registro lo dice y su estado lo confirma.
    assert!(demonio.p.ruta_testigo().exists());
    let mut c = demonio.p.sesion();
    let estado = c.llamar(1.0, "admin.status", json("{}"));
    let r = estado.campo("result").unwrap();
    assert_eq!(
        r.campo("version").and_then(Valor::como_texto),
        Some(env!("CARGO_PKG_VERSION")),
        "{}",
        texto(&estado)
    );
    assert!(r.campo("pid").and_then(Valor::como_numero).is_some());
    let log = demonio.p.log();
    assert!(log.contains("[engramd] listo · endpoint"), "{log}");
    // La sesión del hook llegó a ESTE demonio.
    assert!(
        r.campo("sessions")
            .and_then(Valor::como_numero)
            .is_some_and(|n| n >= 1.0),
        "{}",
        texto(&estado)
    );

    // Apagado limpio por la tubería propia: el testigo se retira.
    c.llamar(2.0, "admin.shutdown", json(r#"{"reason":"prueba"}"#));
    demonio_proceso::comun::proceso::esperar_hasta(Duration::from_secs(15), || {
        !demonio.p.ruta_testigo().exists()
    });
    assert!(!demonio.p.ruta_testigo().exists(), "cierre limpio");
    assert!(
        demonio
            .p
            .log()
            .contains("cierre limpio (admin.shutdown:prueba)"),
        "{}",
        demonio.p.log()
    );
}
