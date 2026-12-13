//! Estado de cifrado y estado simétrico de Noise (especificación, secciones 5.1 y 5.2): único
//! dueño de `ck`, de `h`, de las claves de cifrado y de sus contadores de nonce.

use super::super::secreto::Secreto;
use super::super::{hkdf_sha256, ClaveChaCha20Poly1305, Sha256};
use crate::error::ErrorNoise;

/// Nonce de Noise para ChaCha20-Poly1305: 4 bytes a cero y el contador en 64 bits LITTLE endian
/// (especificación, sección 12.3). En big endian el primer mensaje cifrado (n = 0) coincidiría y
/// el segundo no: el fallo solo se ve a partir de n = 1.
pub(super) fn nonce(n: u64) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[4..].copy_from_slice(&n.to_le_bytes());
    nonce
}

/// HKDF de Noise con dos salidas = HKDF de RFC 5869 con `sal = ck`, `info` vacía y 64 bytes
/// (`temp = HMAC(ck, ikm)`, `o1 = HMAC(temp, 0x01)`, `o2 = HMAC(temp, o1 || 0x02)` es exactamente
/// extraer y expandir). La salida se escribe dentro de un `Secreto` para que se borre al soltarse.
fn hkdf2(ck: &[u8; 32], ikm: &[u8]) -> Result<(Secreto<32>, Secreto<32>), ErrorNoise> {
    let mut salida = Secreto::nuevo([0u8; 64]);
    hkdf_sha256(ck, ikm, b"", salida.exponer_mut())?;
    let mut primera = Secreto::nuevo([0u8; 32]);
    let mut segunda = Secreto::nuevo([0u8; 32]);
    let (a, b) = salida.exponer().split_at(32);
    primera.exponer_mut().copy_from_slice(a);
    segunda.exponer_mut().copy_from_slice(b);
    Ok((primera, segunda))
}

/// Estado de cifrado (`CipherState`): clave opcional y contador de nonces. Sin clave, cifrar y
/// descifrar devuelven el texto tal cual (así viajan las cargas del principio del apretón).
pub(super) struct EstadoCifrado {
    clave: Option<ClaveChaCha20Poly1305>,
    n: u64,
}

impl EstadoCifrado {
    /// Sin clave.
    fn vacio() -> EstadoCifrado {
        EstadoCifrado { clave: None, n: 0 }
    }

    /// Con la clave `k` y el contador a cero.
    fn con_clave(k: Secreto<32>) -> EstadoCifrado {
        EstadoCifrado {
            clave: Some(ClaveChaCha20Poly1305::desde_secreto(k)),
            n: 0,
        }
    }

    /// Estado con clave y contador elegidos: solo para probar el agotamiento sin cifrar 2^64
    /// mensajes.
    #[cfg(test)]
    pub(super) fn de_prueba(k: [u8; 32], n: u64) -> EstadoCifrado {
        EstadoCifrado {
            clave: Some(ClaveChaCha20Poly1305::desde_bytes(k)),
            n,
        }
    }

    /// El contador vigente (pruebas).
    #[cfg(test)]
    pub(super) fn contador(&self) -> u64 {
        self.n
    }

    fn tiene_clave(&self) -> bool {
        self.clave.is_some()
    }

    /// Noise reserva `n = 2^64 - 1`: con él no se cifra ni se descifra nada.
    fn comprobar_nonce(&self) -> Result<(), ErrorNoise> {
        if self.n == u64::MAX {
            return Err(ErrorNoise::NoncesAgotados);
        }
        Ok(())
    }

    /// `EncryptWithAd`: cifra con el nonce del contador y lo avanza.
    ///
    /// # Errors
    /// [`ErrorNoise::NoncesAgotados`] si el contador llegó a `2^64 - 1`.
    pub(super) fn cifrar(&mut self, ad: &[u8], texto: &[u8]) -> Result<Vec<u8>, ErrorNoise> {
        let Some(clave) = &self.clave else {
            return Ok(texto.to_vec());
        };
        self.comprobar_nonce()?;
        let cifrado = clave.cifrar(&nonce(self.n), ad, texto)?;
        self.n += 1;
        Ok(cifrado)
    }

    /// `DecryptWithAd`: descifra con el nonce del contador. El contador avanza SOLO si la
    /// etiqueta casa: un mensaje alterado no puede desincronizar al receptor.
    ///
    /// # Errors
    /// [`ErrorNoise::NoncesAgotados`], [`ErrorNoise::MensajeCorto`] (sin etiqueta completa) o
    /// [`ErrorNoise::Etiqueta`].
    pub(super) fn descifrar(&mut self, ad: &[u8], cifrado: &[u8]) -> Result<Vec<u8>, ErrorNoise> {
        let Some(clave) = &self.clave else {
            return Ok(cifrado.to_vec());
        };
        self.comprobar_nonce()?;
        let texto = clave.descifrar(&nonce(self.n), ad, cifrado)?;
        self.n += 1;
        Ok(texto)
    }
}

/// Estado simétrico (`SymmetricState`) del apretón: `ck`, `h` y el estado de cifrado vigente.
pub(super) struct EstadoSimetrico {
    ck: Secreto<32>,
    h: [u8; 32],
    cifrado: EstadoCifrado,
}

impl EstadoSimetrico {
    /// `InitializeSymmetric` con un nombre de 32 bytes justos (`h = nombre`, `ck = h`), seguido
    /// de `MixHash(prologo)`.
    pub(super) fn nuevo(nombre: &[u8; 32], prologo: &[u8]) -> EstadoSimetrico {
        let mut estado = EstadoSimetrico {
            ck: Secreto::nuevo(*nombre),
            h: *nombre,
            cifrado: EstadoCifrado::vacio(),
        };
        estado.mezclar_hash(prologo);
        estado
    }

    /// El `h` vigente.
    pub(super) fn hash(&self) -> &[u8; 32] {
        &self.h
    }

    /// Si ya hay clave de cifrado (decide si una `s` viaja con etiqueta).
    pub(super) fn tiene_clave(&self) -> bool {
        self.cifrado.tiene_clave()
    }

    /// `MixHash`: `h = SHA-256(h || datos)`.
    pub(super) fn mezclar_hash(&mut self, datos: &[u8]) {
        let mut resumen = Sha256::new();
        resumen.actualizar(&self.h);
        resumen.actualizar(datos);
        self.h = resumen.finalizar();
    }

    /// `MixKey`: `(ck, k) = HKDF(ck, ikm)`; la clave nueva empieza con `n = 0`.
    pub(super) fn mezclar_clave(&mut self, ikm: &[u8]) -> Result<(), ErrorNoise> {
        let (ck, k) = hkdf2(self.ck.exponer(), ikm)?;
        self.ck = ck;
        self.cifrado = EstadoCifrado::con_clave(k);
        Ok(())
    }

    /// `EncryptAndHash`: cifra con `h` como dato asociado y mezcla el resultado en `h`. Sin clave,
    /// mezcla el texto en claro: también con un texto vacío (`MixHash(b"")` de la carga del
    /// primer mensaje), sin el que no casan los vectores.
    pub(super) fn cifrar_y_hash(&mut self, texto: &[u8]) -> Result<Vec<u8>, ErrorNoise> {
        let cifrado = self.cifrado.cifrar(&self.h, texto)?;
        self.mezclar_hash(&cifrado);
        Ok(cifrado)
    }

    /// `DecryptAndHash`: descifra con `h` como dato asociado y mezcla lo RECIBIDO en `h`.
    pub(super) fn descifrar_y_hash(&mut self, cifrado: &[u8]) -> Result<Vec<u8>, ErrorNoise> {
        let texto = self.cifrado.descifrar(&self.h, cifrado)?;
        self.mezclar_hash(cifrado);
        Ok(texto)
    }

    /// `Split`: `(k1, k2) = HKDF(ck, b"")`, dos estados de cifrado con `n = 0`. `k1` cifra del
    /// iniciador al respondedor y `k2` al revés; el reparto por rol es del apretón.
    pub(super) fn dividir(self) -> Result<(EstadoCifrado, EstadoCifrado), ErrorNoise> {
        let (k1, k2) = hkdf2(self.ck.exponer(), b"")?;
        Ok((EstadoCifrado::con_clave(k1), EstadoCifrado::con_clave(k2)))
    }
}
