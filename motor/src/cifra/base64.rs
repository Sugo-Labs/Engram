//! Base64 (RFC 4648): alfabeto estándar con relleno (§4) y `base64url` sin relleno (§5, el de los
//! JWT y las JWK).
//!
//! Por qué vive en `cifra`: es una codificación de bytes como `hex`, y la necesitan el apretón del
//! WebSocket, las claves PEM, los JWT y las firmas de la colmena. Un único dueño para que los
//! alfabetos y el relleno no se dupliquen.
//!
//! De tiempo constante respecto al CONTENIDO: el paso de valor a símbolo y de símbolo a valor es
//! aritmético, sin tabla indexada por el dato ni ramas, porque por aquí pasan claves privadas (el
//! PEM del PKCS#8). La longitud y la posición del relleno no son secretas.
//!
//! Decodificación ESTRICTA (más que `Buffer.from(x, 'base64')`, que se salta lo que no entiende):
//! solo los símbolos del alfabeto pedido, el relleno exacto que exige cada variante, nada de
//! espacios ni saltos de línea, y los bits sobrantes del último símbolo a cero (una sola
//! codificación por cada secuencia de bytes, así nadie cuela dos textos distintos para lo mismo).
//!
//! Puerta pública: [`base64_codificar`], [`base64_decodificar`], [`base64url_codificar`],
//! [`base64url_decodificar`].

use crate::error::ErrorCifra;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Alfabeto {
    /// `+` y `/`, con relleno `=`.
    Estandar,
    /// `-` y `_`, sin relleno.
    Url,
}

/// 0xFF si `a >= b` y 0x00 si no, sin ramas.
fn mayor_igual(a: u8, b: u8) -> u8 {
    ((i16::from(b) - 1 - i16::from(a)) >> 8) as u8
}

/// 0xFF si `lo <= a <= hi`, sin ramas.
fn entre(a: u8, lo: u8, hi: u8) -> u8 {
    mayor_igual(a, lo) & !mayor_igual(a, hi.wrapping_add(1))
}

/// Símbolo de un valor de 6 bits.
fn simbolo(v: u8, alfabeto: Alfabeto) -> u8 {
    // A-Z, luego a-z (+6), 0-9 (-75) y los dos últimos, que cambian con el alfabeto.
    let (ajuste_62, ajuste_63) = match alfabeto {
        Alfabeto::Estandar => (15u8, 3u8), // '+' = 43, '/' = 47
        Alfabeto::Url => (13u8, 49u8),     // '-' = 45, '_' = 95
    };
    let mut c = v.wrapping_add(b'A');
    c = c.wrapping_add(mayor_igual(v, 26) & 6);
    c = c.wrapping_sub(mayor_igual(v, 52) & 75);
    c = c.wrapping_sub(mayor_igual(v, 62) & ajuste_62);
    c.wrapping_add(mayor_igual(v, 63) & ajuste_63)
}

/// Valor de un símbolo y 0xFF si es del alfabeto (0x00 si no).
fn valor(c: u8, alfabeto: Alfabeto) -> (u8, u8) {
    let (s62, s63) = match alfabeto {
        Alfabeto::Estandar => (b'+', b'/'),
        Alfabeto::Url => (b'-', b'_'),
    };
    let mayuscula = entre(c, b'A', b'Z');
    let minuscula = entre(c, b'a', b'z');
    let digito = entre(c, b'0', b'9');
    let es_62 = entre(c, s62, s62);
    let es_63 = entre(c, s63, s63);
    let v = (mayuscula & c.wrapping_sub(b'A'))
        | (minuscula & c.wrapping_sub(b'a' - 26))
        | (digito & c.wrapping_add(52 - b'0'))
        | (es_62 & 62)
        | (es_63 & 63);
    (v, mayuscula | minuscula | digito | es_62 | es_63)
}

fn codificar(datos: &[u8], alfabeto: Alfabeto) -> String {
    let mut salida = String::with_capacity(datos.len().div_ceil(3) * 4);
    for trozo in datos.chunks(3) {
        let b0 = trozo.first().copied().unwrap_or(0);
        let b1 = trozo.get(1).copied().unwrap_or(0);
        let b2 = trozo.get(2).copied().unwrap_or(0);
        let grupo = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        // Cada símbolo lleva 6 bits; los que no aportan bytes reales son relleno (o nada).
        for i in 0..=trozo.len() {
            let v = ((grupo >> (18 - 6 * i)) & 0x3f) as u8;
            salida.push(char::from(simbolo(v, alfabeto)));
        }
        if alfabeto == Alfabeto::Estandar {
            for _ in trozo.len()..3 {
                salida.push('=');
            }
        }
    }
    salida
}

fn decodificar(texto: &str, alfabeto: Alfabeto) -> Result<Vec<u8>, ErrorCifra> {
    let b = texto.as_bytes();
    // Estructura (pública): cuántos símbolos útiles hay.
    let utiles = match alfabeto {
        Alfabeto::Estandar => {
            if !b.len().is_multiple_of(4) {
                return Err(ErrorCifra::Base64Longitud { longitud: b.len() });
            }
            let relleno = b.iter().rev().take(2).take_while(|&&c| c == b'=').count();
            b.len() - relleno
        }
        Alfabeto::Url => {
            if b.len() % 4 == 1 {
                return Err(ErrorCifra::Base64Longitud { longitud: b.len() });
            }
            b.len()
        }
    };
    let mut salida = Vec::with_capacity(utiles * 3 / 4);
    let mut validos = 0xffu8;
    let mut acumulado = 0u32;
    let mut bits = 0u32;
    for &c in &b[..utiles] {
        let (v, ok) = valor(c, alfabeto);
        validos &= ok;
        acumulado = (acumulado << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            salida.push((acumulado >> bits) as u8);
            acumulado &= (1 << bits) - 1;
        }
    }
    if validos != 0xff {
        // Camino de error (no secreto): se busca el primer símbolo malo para el mensaje.
        let posicion = b[..utiles]
            .iter()
            .position(|&c| valor(c, alfabeto).1 != 0xff)
            .unwrap_or(0);
        return Err(ErrorCifra::Base64Invalido { posicion });
    }
    if acumulado != 0 {
        return Err(ErrorCifra::Base64NoCanonico);
    }
    Ok(salida)
}

/// Codifica `datos` en base64 estándar con relleno `=`.
pub fn base64_codificar(datos: &[u8]) -> String {
    codificar(datos, Alfabeto::Estandar)
}

/// Decodifica base64 estándar con relleno obligatorio.
///
/// # Errors
/// [`ErrorCifra::Base64Longitud`] si la longitud no es múltiplo de 4 (o el relleno deja un grupo
/// imposible), [`ErrorCifra::Base64Invalido`] ante cualquier símbolo fuera del alfabeto (también
/// `=` fuera del final, espacios o saltos de línea) y [`ErrorCifra::Base64NoCanonico`] si los
/// bits sobrantes del último símbolo no son cero.
pub fn base64_decodificar(texto: &str) -> Result<Vec<u8>, ErrorCifra> {
    decodificar(texto, Alfabeto::Estandar)
}

/// Codifica `datos` en `base64url` sin relleno (RFC 7515 §2, el de los JWT).
pub fn base64url_codificar(datos: &[u8]) -> String {
    codificar(datos, Alfabeto::Url)
}

/// Decodifica `base64url` sin relleno.
///
/// # Errors
/// Los de [`base64_decodificar`]; aquí `=` es un símbolo inválido.
pub fn base64url_decodificar(texto: &str) -> Result<Vec<u8>, ErrorCifra> {
    decodificar(texto, Alfabeto::Url)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    const RFC_4648: [(&str, &str); 7] = [
        ("", ""),
        ("f", "Zg=="),
        ("fo", "Zm8="),
        ("foo", "Zm9v"),
        ("foob", "Zm9vYg=="),
        ("fooba", "Zm9vYmE="),
        ("foobar", "Zm9vYmFy"),
    ];

    // RFC 4648 §10.
    #[test]
    fn vectores_del_rfc_4648() {
        for (entrada, esperado) in RFC_4648 {
            assert_eq!(base64_codificar(entrada.as_bytes()), esperado, "{entrada}");
            assert_eq!(base64_decodificar(esperado).unwrap(), entrada.as_bytes());
            let sin_relleno = esperado.trim_end_matches('=');
            assert_eq!(base64url_codificar(entrada.as_bytes()), sin_relleno);
            assert_eq!(
                base64url_decodificar(sin_relleno).unwrap(),
                entrada.as_bytes()
            );
        }
    }

    #[test]
    fn los_dos_ultimos_simbolos_de_cada_alfabeto() {
        assert_eq!(base64_codificar(&[0xfb, 0xff, 0xbf]), "+/+/");
        assert_eq!(base64url_codificar(&[0xfb, 0xff, 0xbf]), "-_-_");
        assert_eq!(base64_codificar(&[0x00, 0x00, 0x00]), "AAAA");
        assert_eq!(base64_decodificar("+/+/").unwrap(), [0xfb, 0xff, 0xbf]);
        assert_eq!(base64url_decodificar("-_-_").unwrap(), [0xfb, 0xff, 0xbf]);
    }

    #[test]
    fn todos_los_valores_ida_y_vuelta() {
        let datos: Vec<u8> = (0..=255).collect();
        for n in 0..datos.len() {
            let d = &datos[..n];
            assert_eq!(base64_decodificar(&base64_codificar(d)).unwrap(), d);
            assert_eq!(base64url_decodificar(&base64url_codificar(d)).unwrap(), d);
        }
        // Cada símbolo y su valor: simbolo y valor son inversos en los 64 valores.
        for v in 0..64u8 {
            for a in [Alfabeto::Estandar, Alfabeto::Url] {
                assert_eq!(valor(simbolo(v, a), a), (v, 0xff));
            }
        }
    }

    #[test]
    fn rechazos_estrictos() {
        use ErrorCifra::*;
        assert_eq!(
            base64_decodificar("Zg="),
            Err(Base64Longitud { longitud: 3 })
        );
        assert_eq!(
            base64_decodificar("Zg"),
            Err(Base64Longitud { longitud: 2 })
        );
        assert_eq!(
            base64_decodificar("Z==="),
            Err(Base64Invalido { posicion: 1 })
        );
        assert_eq!(base64_decodificar("Zh=="), Err(Base64NoCanonico));
        assert_eq!(
            base64_decodificar("Zm9=v"),
            Err(Base64Longitud { longitud: 5 })
        );
        assert_eq!(
            base64_decodificar("Zm=v"),
            Err(Base64Invalido { posicion: 2 })
        );
        assert_eq!(
            base64_decodificar("Zm9v\n"),
            Err(Base64Longitud { longitud: 5 })
        );
        assert_eq!(
            base64_decodificar("Zm 9"),
            Err(Base64Invalido { posicion: 2 })
        );
        assert_eq!(
            base64_decodificar("-_-_"),
            Err(Base64Invalido { posicion: 0 })
        );
        assert_eq!(
            base64url_decodificar("Zg=="),
            Err(Base64Invalido { posicion: 2 })
        );
        assert_eq!(
            base64url_decodificar("+/+/"),
            Err(Base64Invalido { posicion: 0 })
        );
        assert_eq!(
            base64url_decodificar("Z"),
            Err(Base64Longitud { longitud: 1 })
        );
        assert_eq!(base64url_decodificar("Zh"), Err(Base64NoCanonico));
        assert_eq!(base64url_decodificar("Zm9"), Err(Base64NoCanonico));
        assert_eq!(
            base64url_decodificar("\u{e9}A"),
            Err(Base64Invalido { posicion: 0 })
        );
    }
}
