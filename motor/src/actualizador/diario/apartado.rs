//! Apartar un diario que no se entiende, sin borrarlo.
//!
//! Por qué existe: un diario ilegible hace que el demonio se niegue a abrir la base (la guarda no
//! sabe en qué punto de una sustitución está la instalación) y, mientras nadie lo retire, esa
//! negativa es permanente. Borrarlo destruiría la única pista de lo que pasó; dejarlo dejaría la
//! instalación sin salida. Se RENOMBRA a un nombre fechado: el contenido sigue disponible para
//! quien quiera mirarlo y la instalación vuelve a estar en reposo (diario ausente). Quién decide
//! cuándo es seguro apartarlo (solo con `bin/engram` arrancando) es el flujo de recuperación; aquí
//! solo vive el nombre y el renombrado.
//!
//! Puerta pública: [`apartar_ilegible`].

use super::{error_io, ErrorDiario};
use crate::compat_js::iso_desde_ms;
use std::path::{Path, PathBuf};

/// Cota de intentos de nombre libre: llegar a ella significa un directorio absurdamente sucio.
const MAX_INTENTOS: u32 = 1000;

/// Renombra el diario `ruta` a `<ruta>.ilegible-<fecha>` (la fecha con `:` y `.` como `-`, válida
/// como nombre de fichero) y devuelve la ruta nueva. Si ese nombre existe (dos apartados en el
/// mismo milisegundo) añade `-2`, `-3`... para no pisar nada.
///
/// # Errors
/// [`ErrorDiario::Io`] si no se puede renombrar; el diario queda donde estaba.
pub fn apartar_ilegible(ruta: &Path, ahora_ms: i64) -> Result<PathBuf, ErrorDiario> {
    let sello = iso_desde_ms(ahora_ms).replace([':', '.'], "-");
    for n in 1..=MAX_INTENTOS {
        let mut nombre = ruta.as_os_str().to_owned();
        nombre.push(format!(".ilegible-{sello}"));
        if n > 1 {
            nombre.push(format!("-{n}"));
        }
        let destino = PathBuf::from(nombre);
        // `symlink_metadata`: un enlace roto también ocupa el nombre. Como `rename` sobre un
        // fichero existente lo sustituye en Windows y en Unix, comprobar antes es lo único que
        // impide perder un apartado anterior.
        if std::fs::symlink_metadata(&destino).is_ok() {
            continue;
        }
        std::fs::rename(ruta, &destino).map_err(|e| error_io(ruta, &e))?;
        return Ok(destino);
    }
    Err(error_io(
        ruta,
        &std::io::Error::other("no hay un nombre libre para apartar el diario"),
    ))
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::actualizador::diario::{ruta_en, Diario, Lectura};

    /// Un diario ilegible se aparta con su contenido intacto, el diario pasa a ausente y un
    /// segundo apartado en el mismo instante no pisa al primero.
    #[test]
    fn aparta_sin_borrar_y_sin_pisar() {
        let carpeta = crate::almacen::pruebas_comunes::Carpeta::nueva();
        let ruta = ruta_en(carpeta.ruta());
        std::fs::write(&ruta, b"{\"fase\":\"basura\"").unwrap();
        assert!(matches!(Diario::abrir(&ruta), Lectura::Ilegible(_)));

        let a = apartar_ilegible(&ruta, 0).unwrap();
        assert!(a
            .to_string_lossy()
            .ends_with("actualizador.json.ilegible-1970-01-01T00-00-00-000Z"));
        assert_eq!(std::fs::read(&a).unwrap(), b"{\"fase\":\"basura\"");
        assert_eq!(Diario::abrir(&ruta), Lectura::Ausente);

        std::fs::write(&ruta, b"otro").unwrap();
        let b = apartar_ilegible(&ruta, 0).unwrap();
        assert_ne!(a, b);
        assert_eq!(std::fs::read(&a).unwrap(), b"{\"fase\":\"basura\"");
        assert_eq!(std::fs::read(&b).unwrap(), b"otro");
    }

    #[test]
    fn sin_diario_es_un_error_y_no_crea_nada() {
        let carpeta = crate::almacen::pruebas_comunes::Carpeta::nueva();
        let ruta = ruta_en(carpeta.ruta());
        assert!(matches!(
            apartar_ilegible(&ruta, 0),
            Err(ErrorDiario::Io { .. })
        ));
    }
}
