//! Marca de «descargado de internet» de un ejecutable recién copiado: dueño ÚNICO de retirarla.
//!
//! Causa raíz: copiar el ejecutable nuevo a `bin/` puede arrastrar la marca con la que el sistema
//! señala lo que viene de fuera (en Windows el flujo alternativo `:Zone.Identifier`, que `CopyFile`
//! conserva; en macOS el atributo `com.apple.quarantine`). Con ella, el sistema bloquea el
//! ejecutable o pregunta al usuario justo en la actualización, que debe ser silenciosa. Invariante:
//! tras [`quitar_marca_de_descarga`] el fichero copiado no lleva marca. En Linux no existe tal
//! marca y no hace nada.
//!
//! Es de mejor esfuerzo a propósito: que no haya marca (el caso normal), que el sistema de ficheros
//! no admita flujos (FAT) o que `xattr` falle no debe tumbar una actualización cuyo ejecutable ya
//! está copiado y verificado; en el peor caso el sistema pregunta una vez, como antes.
//!
//! Puerta pública: [`quitar_marca_de_descarga`].

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

/// Nombre del flujo alternativo de Windows que guarda la zona de origen de un fichero.
const FLUJO_ZONA: &str = ":Zone.Identifier";
/// Atributo extendido de macOS que marca un fichero como descargado.
const ATRIBUTO_CUARENTENA: &str = "com.apple.quarantine";
/// `xattr` por ruta completa: sin ella se buscaría en `PATH`, y este paso corre con permisos del
/// usuario sobre un ejecutable que acabamos de poner.
const XATTR: &str = "/usr/bin/xattr";
/// Tope de `xattr`: es instantáneo sobre un fichero local; uno que tarda más está atascado.
const TOPE_XATTR: Duration = Duration::from_secs(10);

/// La ruta del flujo de zona de `fichero` (`<fichero>:Zone.Identifier`). Aparte para probarla en
/// cualquier sistema: solo Windows la usa de verdad.
fn ruta_del_flujo_de_zona(fichero: &Path) -> OsString {
    let mut ruta = fichero.as_os_str().to_owned();
    ruta.push(FLUJO_ZONA);
    ruta
}

/// Retira de `fichero` la marca de descarga del sistema, si la lleva. Nunca falla (ver cabecera).
pub fn quitar_marca_de_descarga(fichero: &Path) {
    if cfg!(windows) {
        // Borrar el flujo no toca el contenido del fichero; `NotFound` es el caso normal.
        let _ = std::fs::remove_file(ruta_del_flujo_de_zona(fichero));
    } else if cfg!(target_os = "macos") {
        // Sin el atributo `xattr -d` sale con error: también es el caso normal.
        let _ = crate::proceso::lanzar(
            XATTR,
            [ATRIBUTO_CUARENTENA.as_ref(), fichero.as_os_str()],
            None,
            TOPE_XATTR,
        );
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;

    #[test]
    fn el_flujo_de_zona_cuelga_del_fichero() {
        let r = ruta_del_flujo_de_zona(Path::new("bin/.engram-nuevo-1.2.3"));
        assert_eq!(r, OsString::from("bin/.engram-nuevo-1.2.3:Zone.Identifier"));
    }

    /// Sin marca (lo normal, y siempre en Linux) no falla ni toca el contenido.
    #[test]
    fn sin_marca_no_falla_ni_toca_el_fichero() {
        let c = Carpeta::nueva();
        let f = c.fichero("engram");
        std::fs::write(&f, b"contenido").unwrap();
        quitar_marca_de_descarga(&f);
        quitar_marca_de_descarga(&c.fichero("no-existe"));
        assert_eq!(std::fs::read(&f).unwrap(), b"contenido");
    }

    /// Windows: el flujo que arrastra la copia se retira y el contenido queda igual.
    #[cfg(windows)]
    #[test]
    fn en_windows_retira_el_flujo_zone_identifier() {
        let c = Carpeta::nueva();
        let f = c.fichero("engram.exe");
        std::fs::write(&f, b"contenido").unwrap();
        let flujo = ruta_del_flujo_de_zona(&f);
        std::fs::write(&flujo, b"[ZoneTransfer]\r\nZoneId=3\r\n").unwrap();
        assert!(std::fs::metadata(&flujo).is_ok());
        quitar_marca_de_descarga(&f);
        assert!(std::fs::metadata(&flujo).is_err());
        assert_eq!(std::fs::read(&f).unwrap(), b"contenido");
    }
}
