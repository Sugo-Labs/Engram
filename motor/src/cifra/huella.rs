//! Huella SHA-256 como tipo: dueño de «qué es una huella válida» (32 bytes, texto de 64 dígitos
//! hexadecimales en minúscula) y de calcularla sobre bytes o sobre un fichero.
//!
//! Por qué un tipo y no `[u8; 32]` suelto: la huella viaja entre el manifiesto de una release, la
//! descarga y la verificación de lo ya presente; con arrays y textos sueltos cada sitio decidía
//! por su cuenta si aceptaba mayúsculas o longitudes raras. El texto canónico es el que escribe
//! [`hex_codificar`]: solo minúsculas, para que dos manifiestos con la misma huella sean idénticos
//! byte a byte.
//!
//! Puerta pública: [`Huella`], [`ErrorHuella`].

use super::hex::{hex_canonico_en, ErrorHexCanonico};
use super::{hex_codificar, sha256, Sha256};
use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

/// Largo en caracteres del texto de una huella.
const LARGO_TEXTO: usize = 64;

/// Tamaño del trozo con el que se lee un fichero: un ejecutable o un modelo no cabe cómodo en
/// memoria entero.
const TROZO: usize = 1 << 20;

/// Por qué un texto no es una huella.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorHuella {
    /// No tiene 64 caracteres.
    Longitud {
        /// Caracteres (bytes) recibidos.
        encontrada: usize,
    },
    /// Hay un carácter que no es un dígito hexadecimal en minúscula.
    Caracter {
        /// Posición del primero, en bytes.
        posicion: usize,
    },
}

impl fmt::Display for ErrorHuella {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Longitud { encontrada } => write!(
                f,
                "una huella SHA-256 tiene {LARGO_TEXTO} caracteres hexadecimales (recibidos {encontrada})"
            ),
            Self::Caracter { posicion } => write!(
                f,
                "la huella solo admite dígitos hexadecimales en minúscula (fallo en la posición {posicion})"
            ),
        }
    }
}

impl std::error::Error for ErrorHuella {}

/// SHA-256 de un contenido. Sin invariante que proteger más allá de «son 32 bytes», pero el tipo
/// impide confundirla con otro array de 32 bytes (claves, secretos).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Huella([u8; 32]);

impl Huella {
    /// Huella ya calculada.
    pub const fn desde_bytes(bytes: [u8; 32]) -> Huella {
        Huella(bytes)
    }

    /// Huella de un contenido en memoria.
    pub fn de_contenido(datos: &[u8]) -> Huella {
        Huella(sha256(datos))
    }

    /// Huella de un fichero, leído en trozos.
    ///
    /// # Errors
    /// El error de E/S al abrir o leer.
    pub fn de_fichero(ruta: &Path) -> io::Result<Huella> {
        let mut f = File::open(ruta)?;
        let mut sha = Sha256::new();
        let mut trozo = vec![0u8; TROZO];
        loop {
            let n = f.read(&mut trozo)?;
            if n == 0 {
                return Ok(Huella(sha.finalizar()));
            }
            sha.actualizar(trozo.get(..n).unwrap_or(&[]));
        }
    }

    /// Lee la forma de texto: 64 dígitos hexadecimales en minúscula, sin espacios.
    ///
    /// # Errors
    /// [`ErrorHuella`] si la longitud no es 64 o hay otro carácter.
    pub fn leer(texto: &str) -> Result<Huella, ErrorHuella> {
        // `hex_decodificar` admite mayúsculas; aquí no: una sola forma de escribir cada huella.
        let mut bytes = [0u8; 32];
        hex_canonico_en(texto.as_bytes(), &mut bytes).map_err(|e| match e {
            ErrorHexCanonico::Longitud { encontrada } => ErrorHuella::Longitud { encontrada },
            ErrorHexCanonico::Caracter { posicion } => ErrorHuella::Caracter { posicion },
        })?;
        Ok(Huella(bytes))
    }

    /// Los 32 bytes.
    pub fn bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Display for Huella {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&hex_codificar(&self.0))
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    const VACIA: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

    #[test]
    fn texto_y_contenido_coinciden_y_ida_y_vuelta() {
        let h = Huella::de_contenido(b"");
        assert_eq!(h.to_string(), VACIA);
        assert_eq!(Huella::leer(VACIA).unwrap(), h);
    }

    #[test]
    fn rechaza_longitud_mayusculas_y_basura() {
        assert_eq!(
            Huella::leer(""),
            Err(ErrorHuella::Longitud { encontrada: 0 })
        );
        assert_eq!(
            Huella::leer(&VACIA[..63]),
            Err(ErrorHuella::Longitud { encontrada: 63 })
        );
        assert_eq!(
            Huella::leer(&VACIA.to_uppercase()),
            Err(ErrorHuella::Caracter { posicion: 0 })
        );
        let mala = format!("{}g", &VACIA[..63]);
        assert_eq!(
            Huella::leer(&mala),
            Err(ErrorHuella::Caracter { posicion: 63 })
        );
        // 64 bytes pero no 64 caracteres ASCII: no es hexadecimal.
        let acentos = "é".repeat(32);
        assert_eq!(
            Huella::leer(&acentos),
            Err(ErrorHuella::Caracter { posicion: 0 })
        );
    }

    #[test]
    fn de_fichero_da_lo_mismo_que_de_contenido() {
        let ruta = std::env::temp_dir().join(format!("engram-huella-{}", std::process::id()));
        // Más de un trozo de lectura, para que el bucle se recorra varias veces.
        let datos: Vec<u8> = (0..(TROZO * 2 + 17)).map(|i| (i % 253) as u8).collect();
        std::fs::write(&ruta, &datos).unwrap();
        let leido = Huella::de_fichero(&ruta);
        let _ = std::fs::remove_file(&ruta);
        assert_eq!(leido.unwrap(), Huella::de_contenido(&datos));
        assert!(Huella::de_fichero(&ruta).is_err());
    }
}
