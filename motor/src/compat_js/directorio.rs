//! `fs.readdirSync(dir)` de Node: nombres de las entradas de una carpeta, en el orden de Node.
//!
//! Por qué importa el orden: varios módulos recorren carpetas y se quedan con la primera
//! coincidencia (definiciones de agente por `name`, transcripts con la misma hora). El orden que
//! devuelve Node lo decide libuv: en Unix lo ordena alfabéticamente por bytes (`scandir` con
//! `alphasort`) y en Windows entrega el de NTFS (por nombre, sin distinguir mayúsculas), que es
//! también el de `ReadDir` de Rust. Por eso se ordena SOLO en Unix: ordenar en Windows por bytes
//! pondría `Z` antes que `r`, al contrario que Node.
//!
//! Los nombres que no son texto válido se omiten (en Node serían cadenas con sustitutos sueltos).
//! Una carpeta ausente, ilegible o que no es carpeta es un error, como la excepción de `fs`, y
//! también lo es una entrada cuya lectura falla a mitad de recorrido.
//!
//! Puerta pública: [`nombres_de_carpeta`].

use std::path::Path;

/// Nombres de las entradas de `dir` en el orden de `readdirSync`.
///
/// # Errors
///
/// El error de E/S del sistema si la carpeta no existe o no se puede listar.
pub fn nombres_de_carpeta(dir: &Path) -> std::io::Result<Vec<String>> {
    let mut nombres: Vec<String> = Vec::new();
    for entrada in std::fs::read_dir(dir)? {
        // Un error de lectura de UNA entrada se propaga (como la excepción de `readdirSync`):
        // saltarla en silencio daba un listado incompleto que parecía completo.
        if let Ok(nombre) = entrada?.file_name().into_string() {
            nombres.push(nombre);
        }
    }
    // `readdirSync` ordena en Unix; en Windows el orden es el del sistema de ficheros (NTFS ya
    // lo da por nombre), así que no se toca.
    #[cfg(unix)]
    nombres.sort();
    Ok(nombres)
}
