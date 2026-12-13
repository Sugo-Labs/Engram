//! HKDF con HMAC-SHA-256 (RFC 5869): de un secreto (por ejemplo, el de un acuerdo X25519) saca
//! claves independientes para cada uso, separadas por `info`.
//!
//! Sobre el dueño de HMAC que ya existe ([`super::hmac_sha256`]); aquí solo vive la extracción y
//! la expansión.
//!
//! Puerta pública: [`hkdf_sha256`].

use super::hmac::hmac_sha256;
use super::secreto::Secreto;
use crate::error::ErrorCifra;

/// Bytes de un resumen SHA-256.
const RESUMEN: usize = 32;
/// Salida máxima de RFC 5869 §2.3: 255 bloques.
const MAXIMO: usize = 255 * RESUMEN;

/// Extracción (RFC 5869 §2.2): PRK = HMAC(sal, material). Una sal vacía equivale a 32 ceros (HMAC
/// rellena la clave con ceros, así que el resultado es el mismo).
fn extraer(sal: &[u8], material: &[u8]) -> Secreto<RESUMEN> {
    Secreto::nuevo(hmac_sha256(sal, material))
}

/// Expansión (RFC 5869 §2.3): T(i) = HMAC(PRK, T(i-1) || info || i), concatenados hasta llenar.
fn expandir(prk: &[u8; RESUMEN], info: &[u8], salida: &mut [u8]) {
    let mut anterior: Vec<u8> = Vec::new();
    for (i, trozo) in salida.chunks_mut(RESUMEN).enumerate() {
        let mut mensaje = Vec::with_capacity(anterior.len() + info.len() + 1);
        mensaje.extend_from_slice(&anterior);
        mensaje.extend_from_slice(info);
        // `salida` cabe en 255 bloques (lo comprueba quien llama): i + 1 <= 255.
        mensaje.push((i + 1) as u8);
        let t = hmac_sha256(prk, &mensaje);
        trozo.copy_from_slice(&t[..trozo.len()]);
        anterior.clear();
        anterior.extend_from_slice(&t);
        mensaje.fill(0);
    }
    anterior.fill(0);
}

/// HKDF-SHA-256 completo: llena `salida` (de 1 a 8160 bytes) con la clave derivada de `material`
/// con `sal` e `info`. El llamador es dueño del búfer de salida (y de borrarlo si guarda un
/// secreto).
///
/// # Errors
/// [`ErrorCifra::HkdfLongitud`] si `salida` está vacía (una clave de 0 bytes es un error del
/// llamador; `crypto.hkdfSync` también la rechaza) o pasa de 255 x 32 = 8160 bytes.
pub fn hkdf_sha256(
    sal: &[u8],
    material: &[u8],
    info: &[u8],
    salida: &mut [u8],
) -> Result<(), ErrorCifra> {
    if salida.is_empty() || salida.len() > MAXIMO {
        return Err(ErrorCifra::HkdfLongitud {
            pedida: salida.len(),
            maxima: MAXIMO,
        });
    }
    let prk = extraer(sal, material);
    expandir(prk.exponer(), info, salida);
    Ok(())
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::cifra::{hex_codificar, hex_decodificar};

    fn h(x: &str) -> Vec<u8> {
        hex_decodificar(x).unwrap()
    }

    /// Caso de RFC 5869 apéndice A: IKM, sal, info, longitud, PRK y OKM.
    fn caso(ikm: &[u8], sal: &[u8], info: &[u8], l: usize, prk: &str, okm: &str) {
        assert_eq!(hex_codificar(extraer(sal, ikm).exponer()), prk);
        let mut salida = vec![0u8; l];
        hkdf_sha256(sal, ikm, info, &mut salida).unwrap();
        assert_eq!(hex_codificar(&salida), okm);
    }

    // RFC 5869 apéndice A, casos 1 a 3 (los de SHA-256).
    #[test]
    fn vectores_rfc_5869() {
        caso(
            &[0x0b; 22],
            &h("000102030405060708090a0b0c"),
            &h("f0f1f2f3f4f5f6f7f8f9"),
            42,
            "077709362c2e32df0ddc3f0dc47bba6390b6c73bb50f9c3122ec844ad7c2b3e5",
            "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865",
        );
        let ikm: Vec<u8> = (0x00..=0x4f).collect();
        let sal: Vec<u8> = (0x60..=0xaf).collect();
        let info: Vec<u8> = (0xb0..=0xff).collect();
        caso(
            &ikm,
            &sal,
            &info,
            82,
            "06a6b88c5853361a06104c9ceb35b45cef760014904671014a193f40c15fc244",
            "b11e398dc80327a1c8e7f78c596a49344f012eda2d4efad8a050cc4c19afa97c59045a99cac7827271cb41c65e590e09da3275600c2f09b8367793a9aca3db71cc30c58179ec3e87c14c01d5c1f3434f1d87",
        );
        caso(
            &[0x0b; 22],
            &[],
            &[],
            42,
            "19ef24a32c717b167f33a91d6f648bdf96596776afdb6377ac434c1c293ccb04",
            "8da4e775a563c18f715f802a063c5a31b8a11f5c5ee1879ec3454e5f3c738d2d9d201395faa4b61a96c8",
        );
    }

    #[test]
    fn longitudes_limite() {
        let mut vacia = [0u8; 0];
        assert_eq!(
            hkdf_sha256(b"s", b"k", b"i", &mut vacia),
            Err(ErrorCifra::HkdfLongitud {
                pedida: 0,
                maxima: 8160
            })
        );
        let mut maxima = vec![0u8; 8160];
        assert!(hkdf_sha256(b"s", b"k", b"i", &mut maxima).is_ok());
        let mut excesiva = vec![0u8; 8161];
        assert_eq!(
            hkdf_sha256(b"s", b"k", b"i", &mut excesiva),
            Err(ErrorCifra::HkdfLongitud {
                pedida: 8161,
                maxima: 8160
            })
        );
    }
}
