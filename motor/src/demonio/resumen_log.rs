//! Ficha del registro del demonio (`resumenLog` de `src/daemon/log.js`): ruta, tamaño y última
//! línea. La lee `engram servicio status`.
//!
//! Por qué existe: el demonio arranca oculto (sin consola) y su registro es la única pista de
//! por qué no está vivo; la ficha se pinta SIEMPRE, también con el demonio caído. Lee solo la
//! COLA del fichero (cargar 5 MiB para pintar una línea sería absurdo) y jamás falla: si no se
//! puede leer, la ficha dice `existe: false`, que ya es información.
//!
//! Puerta pública: [`FichaLog`], [`resumir`], [`COLA_BYTES`].

use crate::compat_js::recortar_js;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Bytes finales que se leen para extraer la última línea (como `colaBytes` de Node).
pub const COLA_BYTES: u64 = 8192;

/// Resumen del registro del demonio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FichaLog {
    /// Ruta del registro tal como se consultó.
    pub ruta: String,
    /// ¿Existe y se pudo consultar?
    pub existe: bool,
    /// Tamaño en bytes (0 si no existe).
    pub bytes: u64,
    /// Última línea no vacía, sin su salto; `None` si no hay.
    pub ultima: Option<String>,
    /// ¿Hay una generación previa (`<ruta>.1`) con contenido?
    pub rotado: bool,
}

/// Ficha del registro en `ruta`. Nunca falla (ver la cabecera del módulo).
pub fn resumir(ruta: &Path) -> FichaLog {
    let mut ficha = FichaLog {
        ruta: ruta.to_string_lossy().into_owned(),
        existe: false,
        bytes: 0,
        ultima: None,
        rotado: false,
    };
    let mut anterior = ruta.as_os_str().to_owned();
    anterior.push(".1");
    ficha.rotado = std::fs::metadata(&anterior).is_ok_and(|m| m.len() > 0);
    let Ok(meta) = std::fs::metadata(ruta) else {
        return ficha;
    };
    ficha.existe = true;
    ficha.bytes = meta.len();
    if meta.len() == 0 {
        return ficha;
    }
    ficha.ultima = ultima_linea(ruta, meta.len());
    ficha
}

/// Última línea no vacía de los últimos [`COLA_BYTES`] bytes. `None` si no se puede leer.
fn ultima_linea(ruta: &Path, tamano: u64) -> Option<String> {
    let largo = tamano.min(COLA_BYTES);
    let mut fichero = std::fs::File::open(ruta).ok()?;
    fichero.seek(SeekFrom::Start(tamano - largo)).ok()?;
    let mut cola = vec![0u8; largo as usize];
    fichero.read_exact(&mut cola).ok()?;
    // Puede haber cortado un carácter multibyte por la izquierda; da igual, solo interesa el
    // último renglón no vacío y el corte queda muy por delante de él.
    let texto = String::from_utf8_lossy(&cola);
    texto
        .split('\n')
        // `split(/\r?\n/)` de Node: el `\r` solo se quita si va pegado al salto.
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .rfind(|l| !recortar_js(l).is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn carpeta(nombre: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!(
            "engram-motor-ficha-{nombre}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn sin_fichero_la_ficha_dice_que_no_existe() {
        let d = carpeta("ausente");
        let f = resumir(&d.join("daemon.log"));
        assert!(!f.existe && f.bytes == 0 && f.ultima.is_none() && !f.rotado);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn vacio_existe_pero_no_tiene_ultima_linea() {
        let d = carpeta("vacio");
        std::fs::write(d.join("daemon.log"), "").unwrap();
        let f = resumir(&d.join("daemon.log"));
        assert!(f.existe && f.bytes == 0 && f.ultima.is_none());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn la_ultima_linea_ignora_saltos_finales_y_blancos() {
        let d = carpeta("ultima");
        std::fs::write(d.join("daemon.log"), "uno\r\ndos\r\n  \r\n\n").unwrap();
        std::fs::write(d.join("daemon.log.1"), "viejo").unwrap();
        let f = resumir(&d.join("daemon.log"));
        assert_eq!(f.ultima.as_deref(), Some("dos"));
        assert!(f.rotado);
        assert_eq!(f.bytes, 15);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn una_linea_mas_larga_que_la_cola_se_devuelve_cortada_por_la_izquierda() {
        let d = carpeta("larga");
        let larga = format!("{}fin", "x".repeat(10_000));
        std::fs::write(d.join("daemon.log"), &larga).unwrap();
        let f = resumir(&d.join("daemon.log"));
        let ultima = f.ultima.unwrap();
        assert_eq!(ultima.len(), COLA_BYTES as usize);
        assert!(ultima.ends_with("xfin"));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
