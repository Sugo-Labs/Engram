//! AEAD ChaCha20-Poly1305 (RFC 8439 §2.8): cifrado autenticado con datos asociados.
//!
//! La salida es cifrado || etiqueta de 16 bytes, el formato de `node:crypto` con
//! `authTagLength: 16` cuando se concatena `getAuthTag()`. Al descifrar, la etiqueta se compara
//! en tiempo constante con su dueño ([`super::comparar_tiempo_constante`]) y no se descifra nada
//! si no coincide.
//!
//! El nonce (12 bytes) no se repite NUNCA con la misma clave: repetirlo revela el XOR de los dos
//! textos y permite falsificar etiquetas. Es responsabilidad del protocolo que lo use (contador por
//! sentido, por ejemplo).
//!
//! Puerta pública: [`ClaveChaCha20Poly1305`].

use super::algoritmo::Algoritmo;
use super::chacha20::{aplicar, bloque};
use super::poly1305::poly1305;
use super::secreto::Secreto;
use super::tiempo_constante::comparar_tiempo_constante;
use crate::error::{ErrorAead, ErrorCifra};

/// Longitud de la etiqueta.
const ETIQUETA: usize = 16;

/// Tope del texto: el contador de 32 bits empieza en 1, quedan 2^32 - 1 bloques de 64 bytes
/// (RFC 8439 §2.8). Pasado eso el flujo se repetiría.
const MAXIMO: u64 = ((1u64 << 32) - 1) * 64;

/// Clave de ChaCha20-Poly1305 (256 bits). No se enseña en `Debug` y se borra al soltarse.
#[derive(Debug)]
pub struct ClaveChaCha20Poly1305(Secreto<32>);

impl ClaveChaCha20Poly1305 {
    /// Algoritmo de la clave.
    pub const ALGORITMO: Algoritmo = Algoritmo::ChaCha20Poly1305;

    /// Clave a partir de sus 32 bytes (lo normal: la salida de una derivación HKDF).
    pub fn desde_bytes(bytes: [u8; 32]) -> ClaveChaCha20Poly1305 {
        ClaveChaCha20Poly1305(Secreto::nuevo(bytes))
    }

    /// Clave a partir de un secreto ya derivado dentro de `cifra` (Noise): toma posesión de él
    /// sin dejar otra copia de los bytes que borrar.
    pub(crate) fn desde_secreto(secreto: Secreto<32>) -> ClaveChaCha20Poly1305 {
        ClaveChaCha20Poly1305(secreto)
    }

    /// Clave nueva con 32 bytes del generador del sistema.
    ///
    /// # Errors
    /// [`ErrorCifra::Aleatorio`] si el sistema no puede dar bytes aleatorios.
    pub fn generar() -> Result<ClaveChaCha20Poly1305, ErrorCifra> {
        Ok(ClaveChaCha20Poly1305(Secreto::nuevo(
            super::aleatorio::bytes_aleatorios_fijos::<32>()?,
        )))
    }

    /// Cifra `texto` con `datos_asociados` autenticados y devuelve cifrado || etiqueta.
    ///
    /// # Errors
    /// [`ErrorAead::DemasiadoLargo`] si `texto` pasa de 2^32 - 1 bloques de 64 bytes.
    pub fn cifrar(
        &self,
        nonce: &[u8; 12],
        datos_asociados: &[u8],
        texto: &[u8],
    ) -> Result<Vec<u8>, ErrorAead> {
        comprobar_longitud(texto.len())?;
        let mut salida = Vec::with_capacity(texto.len() + ETIQUETA);
        salida.extend_from_slice(texto);
        aplicar(self.0.exponer(), 1, nonce, &mut salida);
        let etiqueta = self.etiqueta(nonce, datos_asociados, &salida);
        salida.extend_from_slice(&etiqueta);
        Ok(salida)
    }

    /// Comprueba la etiqueta y, solo si coincide, descifra.
    ///
    /// # Errors
    /// [`ErrorAead::Truncado`] si no llega ni la etiqueta, [`ErrorAead::DemasiadoLargo`] si el
    /// cifrado pasa del tope y [`ErrorAead::EtiquetaInvalida`] si el mensaje, los datos asociados,
    /// el nonce o la clave no son los que se autenticaron.
    pub fn descifrar(
        &self,
        nonce: &[u8; 12],
        datos_asociados: &[u8],
        cifrado_con_etiqueta: &[u8],
    ) -> Result<Vec<u8>, ErrorAead> {
        let Some(corte) = cifrado_con_etiqueta.len().checked_sub(ETIQUETA) else {
            return Err(ErrorAead::Truncado {
                longitud: cifrado_con_etiqueta.len(),
            });
        };
        let (cifrado, recibida) = cifrado_con_etiqueta.split_at(corte);
        comprobar_longitud(cifrado.len())?;
        let calculada = self.etiqueta(nonce, datos_asociados, cifrado);
        if !comparar_tiempo_constante(&calculada, recibida) {
            return Err(ErrorAead::EtiquetaInvalida);
        }
        let mut texto = cifrado.to_vec();
        aplicar(self.0.exponer(), 1, nonce, &mut texto);
        Ok(texto)
    }

    /// Etiqueta de RFC 8439 §2.8: Poly1305 con la clave del bloque 0 sobre
    /// datos asociados || relleno || cifrado || relleno || longitudes en 64 bits little endian.
    fn etiqueta(&self, nonce: &[u8; 12], datos_asociados: &[u8], cifrado: &[u8]) -> [u8; 16] {
        let mut clave_poly = [0u8; 32];
        clave_poly.copy_from_slice(&bloque(self.0.exponer(), 0, nonce)[..32]);
        let clave_poly = Secreto::nuevo(clave_poly);
        let relleno = |n: usize| (16 - n % 16) % 16;
        let mut datos = Vec::with_capacity(
            datos_asociados.len()
                + cifrado.len()
                + relleno(datos_asociados.len())
                + relleno(cifrado.len())
                + 16,
        );
        datos.extend_from_slice(datos_asociados);
        datos.resize(datos.len() + relleno(datos_asociados.len()), 0);
        datos.extend_from_slice(cifrado);
        datos.resize(datos.len() + relleno(cifrado.len()), 0);
        datos.extend_from_slice(&(datos_asociados.len() as u64).to_le_bytes());
        datos.extend_from_slice(&(cifrado.len() as u64).to_le_bytes());
        poly1305(clave_poly.exponer(), &datos)
    }
}

fn comprobar_longitud(longitud: usize) -> Result<(), ErrorAead> {
    if longitud as u64 > MAXIMO {
        return Err(ErrorAead::DemasiadoLargo { longitud });
    }
    Ok(())
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::cifra::hex_decodificar;
    use crate::cifra::vectores_rfc8439::{AEAD, CLAVES_POLY1305};

    fn fijo<const N: usize>(h: &str) -> [u8; N] {
        hex_decodificar(h).unwrap().try_into().unwrap()
    }

    // RFC 8439 §2.8.2 y A.5: cifrado y etiqueta exactos, y vuelta atrás.
    #[test]
    fn vectores_rfc_8439_2_8_2_y_a5() {
        for (clave, nonce, aad, texto, cifrado, etiqueta) in AEAD {
            let k = ClaveChaCha20Poly1305::desde_bytes(fijo(clave));
            let nonce = fijo::<12>(nonce);
            let aad = hex_decodificar(aad).unwrap();
            let mut esperado = hex_decodificar(cifrado).unwrap();
            esperado.extend(hex_decodificar(etiqueta).unwrap());
            let texto = hex_decodificar(texto).unwrap();
            assert_eq!(k.cifrar(&nonce, &aad, &texto).unwrap(), esperado);
            assert_eq!(k.descifrar(&nonce, &aad, &esperado).unwrap(), texto);
        }
    }

    // RFC 8439 A.4: la clave de un solo uso de Poly1305 es el principio del bloque 0.
    #[test]
    fn claves_poly1305_rfc_8439_a4() {
        for (clave, nonce, esperada) in CLAVES_POLY1305 {
            assert_eq!(
                bloque(&fijo(clave), 0, &fijo(nonce))[..32].to_vec(),
                hex_decodificar(esperada).unwrap()
            );
        }
    }

    #[test]
    fn rechazos() {
        let k = ClaveChaCha20Poly1305::desde_bytes([3; 32]);
        let nonce = [9u8; 12];
        let c = k.cifrar(&nonce, b"cabecera", b"hola mundo").unwrap();
        for i in 0..c.len() {
            let mut alterado = c.clone();
            alterado[i] ^= 0x40;
            assert_eq!(
                k.descifrar(&nonce, b"cabecera", &alterado),
                Err(ErrorAead::EtiquetaInvalida),
                "byte {i}"
            );
        }
        assert_eq!(
            k.descifrar(&nonce, b"cabecerA", &c),
            Err(ErrorAead::EtiquetaInvalida)
        );
        assert_eq!(
            k.descifrar(&[8; 12], b"cabecera", &c),
            Err(ErrorAead::EtiquetaInvalida)
        );
        assert_eq!(
            k.descifrar(&nonce, b"", &c[..15]),
            Err(ErrorAead::Truncado { longitud: 15 })
        );
        // Solo la etiqueta (texto vacío) es válido.
        let vacio = k.cifrar(&nonce, b"", b"").unwrap();
        assert_eq!(vacio.len(), 16);
        assert_eq!(k.descifrar(&nonce, b"", &vacio).unwrap(), b"");
        assert!(format!("{k:?}").contains("oculto"));
    }
}
