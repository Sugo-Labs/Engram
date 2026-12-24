#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Pruebas de la cáscara `engram`: reparto de órdenes, códigos de salida y la lectura de
//! entrada con tope (un cliente que no cierra la entrada no debe colgar al hook).

#[path = "../../motor/tests/comun/mod.rs"]
mod comun;

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;

/// Cajón propio de una prueba (se borra al soltarlo).
fn cajon() -> comun::Limpieza {
    let c = comun::Limpieza(comun::dir_temporal("ordenes"));
    std::fs::create_dir_all(c.0.join("tmp")).unwrap();
    c
}

/// `engram` con el entorno aislado del cajón. Por qué no el heredado: estas órdenes confían en
/// salir antes de tocar nada (ayuda, uso erróneo), pero si una regresión las hiciera avanzar
/// leerían el HOME, el `.env` y el demonio reales de quien lance la batería.
fn engram(cajon: &comun::Limpieza) -> Command {
    let mut orden =
        comun::entorno::aislada(env!("CARGO_BIN_EXE_engram"), &cajon.0, &cajon.0.join("tmp"));
    orden.current_dir(&cajon.0);
    orden
}

#[test]
fn version_del_espacio_de_trabajo() {
    let cajon = cajon();
    let s = comun::proceso::ejecutar_con_plazo(
        engram(&cajon).arg("--version"),
        None,
        comun::proceso::PLAZO_ORDEN,
    );
    assert_eq!(
        String::from_utf8_lossy(&s.stdout),
        format!("engram {}\n", env!("CARGO_PKG_VERSION"))
    );
    assert_eq!(s.status.code(), Some(0));
}

#[test]
fn preparar_vscode_atiende_help_y_rechaza_opciones_sin_escribir() {
    let cajon = cajon();
    // Ambos caminos salen antes de buscar la raíz: no pueden tocar ningún `settings.json`.
    let s = comun::proceso::ejecutar_con_plazo(
        engram(&cajon).args(["preparar-vscode", "--help"]),
        None,
        comun::proceso::PLAZO_ORDEN,
    );
    assert_eq!(s.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&s.stdout).contains("engram preparar-vscode"));
    let s = comun::proceso::ejecutar_con_plazo(
        engram(&cajon).args(["preparar-vscode", "--dry-run"]),
        None,
        comun::proceso::PLAZO_ORDEN,
    );
    assert_eq!(s.status.code(), Some(2));
    assert!(s.stdout.is_empty());
}

#[test]
fn ordenes_y_hooks_desconocidos_dan_su_codigo_y_stderr() {
    let cajon = cajon();
    // El uso erróneo (sin orden, orden desconocida, `hook` sin nombre) sale con 2 como el de
    // cualquier orden; un hook con nombre que el motor no conoce sigue saliendo con 1 y lista los
    // disponibles.
    for (args, codigo) in [
        (vec![], 2),
        (vec!["nada"], 2),
        (vec!["hook"], 2),
        (vec!["hook", "no-existe"], 1),
    ] {
        let s = comun::proceso::ejecutar_con_plazo(
            engram(&cajon).args(&args),
            None,
            comun::proceso::PLAZO_ORDEN,
        );
        assert_eq!(s.status.code(), Some(codigo), "{args:?}");
        assert!(s.stdout.is_empty(), "{args:?}");
        assert!(!s.stderr.is_empty(), "{args:?}");
    }
}

#[test]
fn la_entrada_sin_cerrar_no_cuelga_al_hook() {
    // Entrada con datos pero sin cerrar: a los 200 ms se trabaja con lo recibido.
    // Cajón propio con el aislamiento de su único dueño: antes el hook heredaba el entorno de la
    // batería y escribía su cerrojo en la carpeta temporal REAL del usuario.
    let cajon = cajon();
    let mut hijo = engram(&cajon)
        .args(["hook", "pretooluse"])
        .env("ENGRAM_TAP_REARM_MIN", "0")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut entrada = hijo.stdin.take().unwrap();
    entrada
        .write_all(b"{\"session_id\":\"abierta\",\"tool_name\":\"Write\"}")
        .unwrap();
    entrada.flush().unwrap();
    // La entrada sigue abierta a propósito (`entrada` no se suelta hasta el final): el hook debe
    // terminar por su propio plazo de lectura, y si no lo hace se mata en vez de colgar la batería.
    comun::proceso::esperar_o_matar(
        &mut hijo,
        Duration::from_secs(5),
        "el hook con entrada abierta",
    );
    let s = hijo.wait_with_output().unwrap();
    assert_eq!(String::from_utf8_lossy(&s.stdout), "{}");
    assert_eq!(s.status.code(), Some(0));
    drop(entrada);
}

/// `engram servicio` solo se prueba con lo que NO toca el sistema (ayuda y errores de uso): las
/// órdenes que paran o arrancan el demonio real del usuario nunca se ejecutan desde una prueba; su
/// secuencia se verifica con un doble en `motor/tests/servicio_secuencias.rs`.
#[test]
fn servicio_sin_orden_o_con_orden_desconocida_da_uso_y_codigo_2() {
    let cajon = cajon();
    // El uso erróneo va por stderr (nada por stdout) con la línea que remite a la ayuda.
    let s = comun::proceso::ejecutar_con_plazo(
        engram(&cajon).arg("servicio"),
        None,
        comun::proceso::PLAZO_ORDEN,
    );
    assert_eq!(s.status.code(), Some(2));
    assert!(s.stdout.is_empty());
    assert!(String::from_utf8_lossy(&s.stderr).contains("falta la suborden"));

    let s = comun::proceso::ejecutar_con_plazo(
        engram(&cajon).args(["servicio", "Borrar"]),
        None,
        comun::proceso::PLAZO_ORDEN,
    );
    assert_eq!(s.status.code(), Some(2));
    assert!(s.stdout.is_empty());
    let err = String::from_utf8_lossy(&s.stderr);
    assert!(err.contains("suborden desconocida «Borrar»"), "{err}");
    assert!(err.contains("engram servicio --help"), "{err}");
}

#[test]
fn servicio_help_sale_con_0() {
    let cajon = cajon();
    let s = comun::proceso::ejecutar_con_plazo(
        engram(&cajon).args(["servicio", "--help"]),
        None,
        comun::proceso::PLAZO_ORDEN,
    );
    assert_eq!(s.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&s.stdout).contains("No hay arranque al iniciar sesión"));
}

/// La orden de limpia manda teclear `almacen proyectos`: lo que cita tiene que existir en ella.
#[test]
fn la_limpia_cita_una_orden_de_unir_nombres_que_existe() {
    let cajon = cajon();
    let s = comun::proceso::ejecutar_con_plazo(
        engram(&cajon).args(["almacen", "proyectos", "--help"]),
        None,
        comun::proceso::PLAZO_ORDEN,
    );
    assert_eq!(s.status.code(), Some(0));
    let ayuda = String::from_utf8_lossy(&s.stdout);
    let limpia = include_str!("../../.claude/skills/engram-limpia/SKILL.md");
    assert!(limpia.contains("`engram almacen proyectos --unir <viejo> <nuevo>`"));
    for opcion in ["--unir <viejo> <nuevo>", "--separar <viejo>", "--aplicar"] {
        assert!(limpia.contains(opcion), "la limpia no cita {opcion}");
        assert!(ayuda.contains(opcion), "{ayuda}");
    }
}
