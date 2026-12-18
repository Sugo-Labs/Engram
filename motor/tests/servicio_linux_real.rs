#![cfg_attr(
    not(target_os = "linux"),
    expect(
        missing_docs,
        reason = "fuera de Linux el `cfg` de abajo vacía el crate y se lleva su `//!`"
    )
)]
#![cfg(target_os = "linux")]

//! El servicio de Linux contra el systemd de usuario de VERDAD.
//!
//! - `la_unidad_generada_la_valida_systemd_analyze`: genera la unidad con `HOME` y carpeta de
//!   configuración temporales y se la da a `systemd-analyze verify`. No instala nada ni toca la
//!   configuración del usuario; si `systemd-analyze` no existe, lo dice y no comprueba (un
//!   contenedor sin systemd no puede verificar nada).
//! - `ciclo_completo_con_una_unidad_de_prueba` (`#[ignore]`: se pide a propósito con `--ignored`):
//!   instala, para, arranca, reinicia y desinstala una unidad de PRUEBA de nombre distinto del de
//!   producción (`engram-prueba-servicio`) que lanza `sleep`, y la retira al acabar aunque falle.
//!   Necesita `systemctl --user` operativo; escribe en `~/.config/systemd/user` (el manager de
//!   systemd solo busca allí), por eso no corre con un `cargo test` normal.

mod comun;
mod doble_servicio;

use comun::dir_temporal;
use doble_servicio::definicion;
use engram_motor::config::Config;
use engram_motor::servicio::linux::{artefactos, artefactos_de, ServicioLinux};
use engram_motor::servicio::{Mensaje, OrdenLanzada, Servicio, Sistema, SistemaReal};
use std::path::Path;
use std::process::Command;

const UNIDAD_DE_PRUEBA: &str = "engram-prueba-servicio";

fn sistema(raiz: &Path) -> SistemaReal {
    SistemaReal::nuevo(
        raiz.to_path_buf(),
        raiz.join("memories.db"),
        Config::desde_proceso(),
    )
}

#[test]
fn la_unidad_generada_la_valida_systemd_analyze() {
    let raiz = dir_temporal("linux-real-analyze");
    let home = dir_temporal("linux-real-home");
    let cfg = dir_temporal("linux-real-cfg");
    let orden = OrdenLanzada::demonio_de_rust("/usr/bin/true");

    // Sin XDG_CONFIG_HOME la unidad cuelga de `<home>/.config`; con él, de esa carpeta.
    let sin_xdg = definicion(
        &raiz.to_string_lossy(),
        &home.to_string_lossy(),
        None,
        orden.clone(),
        "",
    );
    let a = artefactos(&sin_xdg);
    assert_eq!(
        Path::new(&a.ruta_unidad),
        home.join(".config/systemd/user/engram.service")
    );
    let con_xdg = definicion(
        &raiz.to_string_lossy(),
        &home.to_string_lossy(),
        Some(&cfg.to_string_lossy()),
        orden,
        "",
    );
    let b = artefactos(&con_xdg);
    assert_eq!(
        Path::new(&b.ruta_unidad),
        cfg.join("systemd/user/engram.service")
    );

    // La escribe el sistema real (en las carpetas temporales) y se la da a systemd.
    let sis = sistema(&raiz);
    let unidad = Path::new(&b.ruta_unidad);
    sis.crear_carpetas(unidad.parent().unwrap()).unwrap();
    sis.escribir_fichero(unidad, &b.contenido_unidad).unwrap();
    assert_eq!(std::fs::read_to_string(unidad).unwrap(), b.contenido_unidad);

    match Command::new("systemd-analyze")
        .args(["--user", "verify"])
        .arg(unidad)
        .output()
    {
        Ok(s) => {
            let texto = format!(
                "{}{}",
                String::from_utf8_lossy(&s.stdout),
                String::from_utf8_lossy(&s.stderr)
            );
            // `verify` avisa de lo que no puede comprobar fuera de una sesión (p. ej. el bus), pero
            // un error de SINTAXIS de la unidad aparece citando su fichero y la palabra que falla.
            assert!(
                !texto.contains("Unknown key")
                    && !texto.contains("Missing '='")
                    && !texto.contains("Invalid"),
                "systemd-analyze rechaza la unidad:\n{texto}\n{}",
                b.contenido_unidad
            );
            eprintln!(
                "systemd-analyze verify: código {:?}\n{texto}",
                s.status.code()
            );
        }
        Err(e) => eprintln!("systemd-analyze no disponible ({e}): la unidad NO se ha verificado"),
    }
    for d in [raiz, home, cfg] {
        std::fs::remove_dir_all(d).unwrap();
    }
}

/// Retira la unidad de prueba al salir, aunque la prueba falle a medias.
struct LimpiezaUnidad {
    ruta: std::path::PathBuf,
}

impl Drop for LimpiezaUnidad {
    fn drop(&mut self) {
        let _ = Command::new("systemctl")
            .args(["--user", "disable", "--now", UNIDAD_DE_PRUEBA])
            .output();
        let _ = std::fs::remove_file(&self.ruta);
        let _ = Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .output();
    }
}

fn consulta(sis: &SistemaReal, args: &[&str]) -> String {
    let mut todos = vec!["--user".to_string()];
    todos.extend(args.iter().map(|a| a.to_string()));
    sis.ejecutar("systemctl", &todos).stdout.trim().to_string()
}

#[test]
#[ignore = "toca el systemd de usuario real: se ejecuta a propósito con --ignored"]
fn ciclo_completo_con_una_unidad_de_prueba() {
    let config = Config::desde_proceso();
    let sleep = std::env::split_paths(config.texto("PATH").expect("PATH"))
        .map(|d| d.join("sleep"))
        .find(|c| c.is_file())
        .expect("`sleep` en el PATH");
    let raiz = dir_temporal("linux-real-ciclo");
    // La unidad redirige su salida a `<raíz>/data/daemon-service.log`: systemd no crea la carpeta.
    std::fs::create_dir_all(raiz.join("data")).unwrap();
    let home = config.texto("HOME").expect("HOME").to_string();
    let xdg = config.texto("XDG_CONFIG_HOME").filter(|v| !v.is_empty());
    let def = definicion(
        &raiz.to_string_lossy(),
        &home,
        xdg,
        OrdenLanzada::nueva(sleep.to_string_lossy(), vec!["600".to_string()]),
        &raiz.join("data/daemon.log").to_string_lossy(),
    );
    let ruta = artefactos_de(&def, UNIDAD_DE_PRUEBA).ruta_unidad;
    assert!(
        !Path::new(&ruta).exists(),
        "ya existe {ruta}: no se pisa una unidad ajena"
    );
    let _limpieza = LimpiezaUnidad {
        ruta: ruta.clone().into(),
    };
    let svc = ServicioLinux::con_unidad(def, UNIDAD_DE_PRUEBA).unwrap();
    let sis = sistema(&raiz);
    let mut dicho = Vec::new();
    let mut emitir = |m: Mensaje| dicho.push(m.texto);

    // Antes: sin unidad.
    assert!(!svc.esta_registrado(&sis).registrado);

    // Instalar: unidad en disco, habilitada y arrancada.
    svc.instalar(&sis, &mut emitir).expect("instalar");
    assert!(Path::new(&ruta).is_file());
    assert_eq!(consulta(&sis, &["is-active", UNIDAD_DE_PRUEBA]), "active");
    assert_eq!(consulta(&sis, &["is-enabled", UNIDAD_DE_PRUEBA]), "enabled");
    let registro = svc.esta_registrado(&sis);
    assert!(registro.registrado);
    assert_eq!(
        registro.detalle,
        format!("unit «{UNIDAD_DE_PRUEBA}.service» (enabled)")
    );
    let pid1 = consulta(
        &sis,
        &["show", "-p", "MainPID", "--value", UNIDAD_DE_PRUEBA],
    );
    assert_ne!(pid1, "0");

    // Parar: queda inactiva (parada manual: systemd no la relanza).
    // Se usan los PEDIR: la unidad de prueba lanza `sleep`, que jamás responde por la tubería, y
    // `parar`/`arrancar` esperan a que el demonio responda o salga de verdad.
    svc.pedir_parada(&sis).expect("parar");
    assert_eq!(consulta(&sis, &["is-active", UNIDAD_DE_PRUEBA]), "inactive");

    // Arrancar y reiniciar: vuelve a estar activa y con otro proceso.
    svc.pedir_arranque(&sis).expect("arrancar");
    assert_eq!(consulta(&sis, &["is-active", UNIDAD_DE_PRUEBA]), "active");
    svc.pedir_parada(&sis).expect("parar para reiniciar");
    svc.pedir_arranque(&sis).expect("arrancar tras parar");
    assert_eq!(consulta(&sis, &["is-active", UNIDAD_DE_PRUEBA]), "active");
    let pid2 = consulta(
        &sis,
        &["show", "-p", "MainPID", "--value", UNIDAD_DE_PRUEBA],
    );
    assert_ne!(pid2, "0");

    // Desinstalar: ni fichero ni unidad conocida.
    svc.desinstalar(&sis, &mut emitir).expect("desinstalar");
    assert!(!Path::new(&ruta).exists());
    assert!(!svc.esta_registrado(&sis).registrado);
    assert_ne!(consulta(&sis, &["is-enabled", UNIDAD_DE_PRUEBA]), "enabled");
    // Desinstalar otra vez es inocuo (idempotente).
    svc.desinstalar(&sis, &mut emitir)
        .expect("desinstalar de nuevo");

    assert!(dicho
        .iter()
        .any(|m| m.contains("instalada, habilitada y arrancada")));
    std::fs::remove_dir_all(raiz).unwrap();
}
