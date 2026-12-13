//! Codificación y decodificación hexadecimal.
//!
//! Puerta pública: [`hex_codificar`], [`hex_decodificar`]. Interna al crate:
//! [`hex_canonico_en`] con su [`ErrorHexCanonico`], la lectura de la forma CANÓNICA (solo
//! minúsculas, longitud exacta) de huellas, firmas y claves.

use crate::error::ErrorCifra;

const DIGITOS: &[u8; 16] = b"0123456789abcdef";

/// Bytes a hexadecimal en minúscula (el formato de `Buffer.toString('hex')`).
pub fn hex_codificar(bytes: &[u8]) -> String {
    let mut salida = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        salida.push(DIGITOS[(b >> 4) as usize] as char);
        salida.push(DIGITOS[(b & 15) as usize] as char);
    }
    salida
}

/// Hexadecimal (mayúsculas o minúsculas) a bytes.
///
/// # Errors
///
/// [`ErrorCifra`] si la longitud es impar o hay algún carácter no hexadecimal. A diferencia de
/// `Buffer.from(x, 'hex')`, que trunca en silencio en el primer fallo, aquí se rechaza: un token
/// mal copiado no debe validarse a medias.
pub fn hex_decodificar(texto: &str) -> Result<Vec<u8>, ErrorCifra> {
    let b = texto.as_bytes();
    if !b.len().is_multiple_of(2) {
        return Err(ErrorCifra::HexLongitudImpar { longitud: b.len() });
    }
    let mut salida = Vec::with_capacity(b.len() / 2);
    for (i, par) in b.as_chunks::<2>().0.iter().enumerate() {
        let alto = nibble(par[0], i * 2)?;
        let bajo = nibble(par[1], i * 2 + 1)?;
        salida.push((alto << 4) | bajo);
    }
    Ok(salida)
}

/// Por qué un texto no es la forma hexadecimal canónica de `N` bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ErrorHexCanonico {
    /// No mide `2 N` bytes.
    Longitud {
        /// Bytes recibidos.
        encontrada: usize,
    },
    /// Hay un byte que no es `0-9` ni `a-f`.
    Caracter {
        /// Posición del primero, en bytes.
        posicion: usize,
    },
}

/// Lee la forma hexadecimal CANÓNICA (solo minúsculas, exactamente `2 * destino.len()` bytes, sin
/// espacios) y la escribe en `destino`. Por qué no [`hex_decodificar`]: aquel admite mayúsculas,
/// y en lo que se compara o se firma como texto (huellas, firmas, identificadores de clave) cada
/// valor debe tener UNA sola forma escrita. Escribe en el sitio para que quien lee un secreto lo
/// deje directamente en su contenedor que se borra, sin un `Vec` intermedio que nadie borraría.
/// Si falla, `destino` puede quedar a medias: quien llama lo descarta.
pub(crate) fn hex_canonico_en(texto: &[u8], destino: &mut [u8]) -> Result<(), ErrorHexCanonico> {
    if texto.len() != destino.len() * 2 {
        return Err(ErrorHexCanonico::Longitud {
            encontrada: texto.len(),
        });
    }
    if let Some(posicion) = texto
        .iter()
        .position(|b| !matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(ErrorHexCanonico::Caracter { posicion });
    }
    for (d, par) in destino.iter_mut().zip(texto.as_chunks::<2>().0) {
        *d = (valor_minuscula(par[0]) << 4) | valor_minuscula(par[1]);
    }
    Ok(())
}

/// Valor de un dígito ya comprobado como `0-9` o `a-f`.
fn valor_minuscula(c: u8) -> u8 {
    if c.is_ascii_digit() {
        c - b'0'
    } else {
        c - b'a' + 10
    }
}

fn nibble(c: u8, posicion: usize) -> Result<u8, ErrorCifra> {
    (c as char)
        .to_digit(16)
        .map(|d| d as u8)
        .ok_or(ErrorCifra::HexCaracterInvalido { posicion })
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn codificar() {
        assert_eq!(hex_codificar(&[]), "");
        assert_eq!(hex_codificar(&[0x00, 0x0f, 0xa5, 0xff]), "000fa5ff");
    }

    #[test]
    fn decodificar_ambas_cajas() {
        assert_eq!(
            hex_decodificar("000fA5fF").unwrap(),
            [0x00, 0x0f, 0xa5, 0xff]
        );
        assert_eq!(hex_decodificar("").unwrap(), Vec::<u8>::new());
    }

    #[test]
    fn rechaza_invalidos() {
        assert_eq!(
            hex_decodificar("abc"),
            Err(ErrorCifra::HexLongitudImpar { longitud: 3 })
        );
        assert_eq!(
            hex_decodificar("0g"),
            Err(ErrorCifra::HexCaracterInvalido { posicion: 1 })
        );
        assert_eq!(
            hex_decodificar("zz"),
            Err(ErrorCifra::HexCaracterInvalido { posicion: 0 })
        );
        // Un carácter multibyte no es hexadecimal ni rompe el recorrido por bytes.
        assert!(hex_decodificar("\u{e9}").is_err());
    }

    #[test]
    fn canonico_exige_minusculas_y_longitud_exacta() {
        let mut d = [0u8; 2];
        assert_eq!(hex_canonico_en(b"0fa5", &mut d), Ok(()));
        assert_eq!(d, [0x0f, 0xa5]);
        assert_eq!(
            hex_canonico_en(b"0fA5", &mut d),
            Err(ErrorHexCanonico::Caracter { posicion: 2 })
        );
        assert_eq!(
            hex_canonico_en(b"0fa", &mut d),
            Err(ErrorHexCanonico::Longitud { encontrada: 3 })
        );
        assert_eq!(
            hex_canonico_en(b"0fa5 ", &mut d),
            Err(ErrorHexCanonico::Longitud { encontrada: 5 })
        );
        assert_eq!(
            hex_canonico_en(b"0f a", &mut d),
            Err(ErrorHexCanonico::Caracter { posicion: 2 })
        );
        let datos: Vec<u8> = (0..=255).collect();
        let mut vuelta = vec![0u8; 256];
        assert_eq!(
            hex_canonico_en(hex_codificar(&datos).as_bytes(), &mut vuelta),
            Ok(())
        );
        assert_eq!(vuelta, datos);
    }

    #[test]
    fn ida_y_vuelta() {
        let datos: Vec<u8> = (0..=255).collect();
        assert_eq!(hex_decodificar(&hex_codificar(&datos)).unwrap(), datos);
    }
}
