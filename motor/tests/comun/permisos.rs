//! Permisos de otras cuentas vistos desde fuera: los pone y los lee el sistema (`icacls`, `stat`),
//! nunca el código que se prueba. Gemelo del de `motor/src/carpeta_privada/pruebas.rs`, que vive en
//! otro crate de pruebas y no se alcanza desde aquí.

use std::path::Path;

/// Deja pasar a otras cuentas: en Windows, el grupo Usuarios por su SID, heredable.
#[cfg(windows)]
pub fn abrir_a_otros(ruta: &Path) {
    let h = if ruta.is_dir() { "(OI)(CI)" } else { "" };
    icacls(ruta, &["/grant", &format!("*S-1-5-32-545:{h}M")]);
}

/// Véase la versión de Windows.
#[cfg(unix)]
pub fn abrir_a_otros(ruta: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let modo = std::fs::metadata(ruta).unwrap().permissions().mode() | 0o044;
    let modo = if ruta.is_dir() { modo | 0o011 } else { modo };
    std::fs::set_permissions(ruta, std::fs::Permissions::from_mode(modo)).unwrap();
}

#[cfg(windows)]
fn icacls(ruta: &Path, args: &[&str]) -> String {
    let s = std::process::Command::new("icacls")
        .arg(ruta)
        .args(args)
        .output()
        .unwrap();
    assert!(s.status.success(), "icacls {args:?} falló en {ruta:?}");
    String::from_utf8_lossy(&s.stdout).into_owned()
}

/// ¿Entra el grupo Usuarios o Todos (en Unix, el grupo u otros)?
#[cfg(windows)]
pub fn entran_otros(ruta: &Path) -> bool {
    let nombre = ruta.file_name().unwrap().to_string_lossy().into_owned();
    ["*S-1-5-32-545", "*S-1-1-0"]
        .iter()
        .any(|sid| icacls(ruta, &["/findsid", sid]).contains(&nombre))
}

/// Véase la versión de Windows.
#[cfg(unix)]
pub fn entran_otros(ruta: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::symlink_metadata(ruta)
        .unwrap()
        .permissions()
        .mode()
        & 0o077
        != 0
}

/// Los permisos tal como los enseña el sistema, para comprobar que no cambian.
#[cfg(windows)]
pub fn permisos(ruta: &Path) -> String {
    icacls(ruta, &[])
}

/// Véase la versión de Windows.
#[cfg(unix)]
pub fn permisos(ruta: &Path) -> String {
    use std::os::unix::fs::PermissionsExt;
    format!(
        "{:o}",
        std::fs::metadata(ruta).unwrap().permissions().mode()
    )
}
