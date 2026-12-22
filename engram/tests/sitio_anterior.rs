//! Esta versión y las 5.0 y 5.1 se encuentran en Unix aunque el socket haya cambiado de sitio
//! (`tuberia::extremo::anterior`), sin `XDG_RUNTIME_DIR`: el caso en que los dos sitios difieren.
#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

mod demonio_proceso;

use demonio_proceso::{comun, orden, Proceso};
use engram_motor::config::Config;
use engram_motor::json::{leer, objeto, Valor};
use engram_motor::servicio::{Sistema, SistemaReal};
use engram_motor::tuberia::extremo::{resolver_instancia, Instancia};
use engram_motor::tuberia::usuario::nombre_usuario;
use engram_motor::tuberia::ContextoRutas;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn configuracion(dir: &Path) -> Config {
    Config::desde_pares([("TMPDIR", dir.join("tmp").to_string_lossy())])
}

fn instancia(dir: &Path, bd: &Path) -> Instancia {
    resolver_instancia(
        &ContextoRutas::del_proceso(),
        &nombre_usuario().unwrap(),
        &bd.to_string_lossy(),
        &configuracion(dir),
    )
    .unwrap()
}

/// Lanza el demonio de verdad en `dir`, sin `XDG_RUNTIME_DIR` y sin esperarlo.
fn lanzar(dir: PathBuf) -> (Proceso, PathBuf) {
    let bd = dir.join("memorias.db");
    std::fs::create_dir_all(dir.join("tmp")).unwrap();
    let hijo = orden(&dir, &bd, &[])
        .env_remove("XDG_RUNTIME_DIR")
        .spawn()
        .unwrap();
    let i = instancia(&dir, &bd);
    let mut p = Proceso::adoptar(Some(hijo), dir, bd);
    p.extremo = i.extremo;
    (p, i.anterior.unwrap().into())
}

#[test]
fn el_demonio_atiende_tambien_en_el_sitio_anterior_y_al_cerrar_lo_retira() {
    let (mut p, anterior) = lanzar(comun::dir_temporal("anterior-demonio"));
    p.esperar_listo();
    assert_eq!(anterior.parent(), Some(&*p.dir.join("tmp/sugo-engram")));
    let nuevo = std::mem::replace(&mut p.extremo, anterior.to_string_lossy().into_owned());
    drop(p.sesion());
    // Un cliente de aquellas versiones también lo para por ahí.
    assert!(p.apagar().is_some_and(|e| e.success()), "{}", p.log());
    assert!(std::fs::symlink_metadata(&anterior).is_err());
    assert!(std::fs::symlink_metadata(nuevo).is_err());
}

#[test]
fn un_sitio_anterior_que_no_vale_se_dice_en_el_registro_y_no_impide_arrancar() {
    let dir = comun::dir_temporal("anterior-ajeno");
    let vieja = dir.join("tmp/sugo-engram");
    std::fs::create_dir_all(&vieja).unwrap();
    std::fs::set_permissions(&vieja, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (mut p, anterior) = lanzar(dir);
    p.esperar_listo();
    let registro = p.log();
    assert_eq!(
        registro.matches("Engram 5.0 o 5.1").count(),
        1,
        "{registro}"
    );
    assert!(std::fs::symlink_metadata(anterior).is_err());
    assert!(p.apagar().is_some_and(|e| e.success()));
}

#[test]
fn si_el_arranque_falla_despues_no_queda_el_enlace() {
    let dir = comun::dir_temporal("anterior-fallo");
    std::fs::write(dir.join("memorias.db"), "esto no es una base").unwrap();
    let (mut p, anterior) = lanzar(dir);
    let estado = p.esperar_salida(Duration::from_secs(15)).unwrap();
    assert!(!estado.success(), "{}", p.log());
    assert!(anterior.parent().unwrap().is_dir(), "llegó a ponerlo");
    assert!(std::fs::symlink_metadata(anterior).is_err());
}

/// Un demonio de aquellas versiones, vivo: consultar su estado y pararlo es lo que hacen
/// `instalar`, `relevo`, `actualizar` y `servicio stop`.
#[test]
fn se_ve_y_se_para_a_un_demonio_de_aquellas_versiones() {
    let dir = comun::dir_temporal("anterior-vivo");
    let bd = dir.join("memorias.db");
    std::fs::create_dir_all(dir.join("tmp/sugo-engram")).unwrap();
    std::fs::set_permissions(
        dir.join("tmp/sugo-engram"),
        std::fs::Permissions::from_mode(0o700),
    )
    .unwrap();
    let i = instancia(&dir, &bd);
    let viejo = Instancia {
        extremo: i.anterior.clone().unwrap(),
        ..i.clone()
    };
    let falso = comun::falso::Falso::lanzar(&viejo, |mut c, _, _| {
        while let comun::cruda::Lectura::Mensaje(m) = c.leer(Duration::from_secs(20)) {
            c.enviar(&objeto([
                ("id", m.campo("id").cloned().unwrap_or(Valor::Nulo)),
                ("result", leer(r#"{"version":"5.1.0","ok":true}"#).unwrap()),
            ]));
        }
    });
    let sistema = SistemaReal::nuevo(dir.clone(), bd, configuracion(&dir));
    let estado = sistema.consultar_demonio().unwrap();
    assert_eq!(
        estado.campo("version").and_then(Valor::como_texto),
        Some("5.1.0")
    );
    assert!(sistema.apagar_demonio("prueba"));
    drop(falso);
    assert!(sistema.consultar_demonio().is_none());
    let _ = std::fs::remove_dir_all(dir);
}
