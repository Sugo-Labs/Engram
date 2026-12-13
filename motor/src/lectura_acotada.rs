//! Lectura de un fichero entero con tope de tamaño: único dueño de la regla «lo leído de disco es
//! entrada no fiable y se acota antes de cargarlo».
//!
//! Un `std::fs::read` a pelo reserva lo que el fichero diga que mide: un `.env`, un JSON de
//! configuración o un transcript corrupto o ajeno de varios GiB agotaban la memoria (la reserva
//! fallida ABORTA el proceso, no devuelve error) y, si el demonio es quien lee, tumbaban a todos
//! los clientes. Aquí se rechaza por la longitud que declara el fichero ANTES de reservar, se
//! reserva con `try_reserve_exact` (un fallo es un error, no un aborto) y se lee con `take(tope + 1)`
//! para cubrir un fichero que crece entre la comprobación y la lectura (carrera) o uno especial
//! que no declara longitud.
//!
//! El tope es de quien llama (cada fichero sabe lo que puede medir); aquí solo viven los dos
//! genéricos que comparten los ficheros pequeños de configuración y los de usuario ajenos.
//!
//! Puerta pública: [`leer_acotado`], [`leer_acotado_de`], [`leer_texto_estricto`],
//! [`leer_texto_laxo`], [`TOPE_CONFIGURACION`], [`TOPE_FICHERO_DE_USUARIO`].

use std::io::{self, Read};
use std::path::Path;

/// Tope de los ficheros pequeños de configuración o estado propios (`.env`, diarios, sellos,
/// anclajes, genoma): miden decenas de KiB; 1 MiB deja holgura sin dejar cargar un fichero ajeno.
pub const TOPE_CONFIGURACION: u64 = 1024 * 1024;

/// Tope de los ficheros de configuración o instrucciones DEL USUARIO que no escribimos nosotros
/// (`~/.claude.json`, `CLAUDE.md`, `AGENTS.md`, `settings.json`): los de uso intenso llegan a
/// varios MiB, así que el tope es generoso y solo corta lo patológico.
pub const TOPE_FICHERO_DE_USUARIO: u64 = 64 * 1024 * 1024;

fn demasiado_grande(max: u64) -> io::Error {
    io::Error::new(
        io::ErrorKind::FileTooLarge,
        format!("el fichero supera el tope de {max} bytes"),
    )
}

/// Lee `ruta` entera si mide como mucho `max` bytes.
///
/// # Errors
/// El `io::Error` de abrir o leer (`NotFound` incluido: el llamador decide si ausente es normal);
/// `FileTooLarge` si supera `max`; `OutOfMemory` si no hay memoria para reservarlo.
pub fn leer_acotado(ruta: impl AsRef<Path>, max: u64) -> io::Result<Vec<u8>> {
    let fichero = std::fs::File::open(ruta)?;
    // La longitud declarada solo es una pista (puede mentir o ser 0 en ficheros especiales): la
    // garantía real es el `take` de más abajo.
    let declarada = fichero.metadata().map(|m| m.len()).unwrap_or(0);
    if declarada > max {
        return Err(demasiado_grande(max));
    }
    leer_con_pista(fichero, max, declarada)
}

/// Como [`leer_acotado`] sobre un lector ya abierto.
///
/// # Errors
/// El `io::Error` de leer, `FileTooLarge` si supera `max` y `OutOfMemory` si no hay memoria.
pub fn leer_acotado_de(lector: impl Read, max: u64) -> io::Result<Vec<u8>> {
    leer_con_pista(lector, max, 0)
}

fn leer_con_pista(lector: impl Read, max: u64, pista: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    // `+ 1` por el byte de más con el que se detecta el exceso; `usize::try_from` falla solo donde
    // un fichero así no cabría en memoria de todos modos.
    let reserva = usize::try_from(pista.min(max).saturating_add(1)).unwrap_or(usize::MAX);
    bytes
        .try_reserve_exact(reserva)
        .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
    lector.take(max.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(demasiado_grande(max));
    }
    Ok(bytes)
}

/// Lee `ruta` como UTF-8 ESTRICTO (con tope): un fichero que no lo es devuelve `InvalidData`.
///
/// # Errors
/// Los de [`leer_acotado`] más `InvalidData` si no es UTF-8.
pub fn leer_texto_estricto(ruta: impl AsRef<Path>, max: u64) -> io::Result<String> {
    String::from_utf8(leer_acotado(ruta, max)?)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Lee `ruta` como texto con los bytes inválidos sustituidos por U+FFFD (como `readFileSync(.., 'utf8')`
/// de Node), con tope.
///
/// # Errors
/// Los de [`leer_acotado`].
pub fn leer_texto_laxo(ruta: impl AsRef<Path>, max: u64) -> io::Result<String> {
    Ok(String::from_utf8_lossy(&leer_acotado(ruta, max)?).into_owned())
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn fichero(nombre: &str, contenido: &[u8]) -> std::path::PathBuf {
        let ruta = std::env::temp_dir().join(format!(
            "engram-lectura-acotada-{nombre}-{}",
            std::process::id()
        ));
        std::fs::write(&ruta, contenido).unwrap();
        ruta
    }

    #[test]
    fn lee_justo_en_el_tope_y_rechaza_uno_mas() {
        let f = fichero("tope", b"12345");
        assert_eq!(leer_acotado(&f, 5).unwrap(), b"12345");
        let e = leer_acotado(&f, 4).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::FileTooLarge);
        let _ = std::fs::remove_file(f);
    }

    #[test]
    fn un_lector_sin_longitud_declarada_tambien_se_acota() {
        let datos = [7u8; 10];
        assert_eq!(leer_acotado_de(&datos[..], 10).unwrap().len(), 10);
        let e = leer_acotado_de(&datos[..], 9).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::FileTooLarge);
    }

    #[test]
    fn ausente_conserva_not_found_y_el_texto_estricto_rechaza_no_utf8() {
        let f = std::env::temp_dir().join("engram-lectura-acotada-no-existe");
        assert_eq!(
            leer_acotado(&f, 8).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        let malo = fichero("latin", &[0x66, 0xff, 0x6f]);
        assert_eq!(
            leer_texto_estricto(&malo, 8).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(leer_texto_laxo(&malo, 8).unwrap(), "f\u{fffd}o");
        let _ = std::fs::remove_file(malo);
    }
}
