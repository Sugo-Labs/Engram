//! Bytes secretos de tamaño fijo: no se enseñan en `Debug` y se borran al soltarse.
//!
//! Único dueño del borrado: semillas, escalares, claves de AEAD y secretos compartidos guardan
//! aquí sus bytes y nadie más reimplementa el `Drop`. El borrado es «lo mejor posible sin
//! `unsafe`»: se escriben ceros y `black_box` impide que el optimizador elimine esa escritura por
//! inútil; las copias que el compilador haya dejado en la pila o en registros no se pueden alcanzar
//! desde Rust seguro.
//!
//! Puerta pública: [`MaterialPrivado`]. Interna al crate: [`Secreto`] (la usa también el secreto
//! de la pregunta del relé, `colmena::rele::suite`).

use std::fmt;

/// `N` bytes secretos. Sin `Clone` ni `Copy` a propósito: cada copia sería otra que borrar.
pub(crate) struct Secreto<const N: usize>([u8; N]);

impl<const N: usize> Secreto<N> {
    /// Toma posesión de los bytes.
    pub(crate) fn nuevo(bytes: [u8; N]) -> Secreto<N> {
        Secreto(bytes)
    }

    /// Los bytes, prestados.
    pub(crate) fn exponer(&self) -> &[u8; N] {
        &self.0
    }

    /// Los bytes, para escribirlos en su sitio: quien deriva un secreto (HKDF de Noise) lo
    /// escribe directamente aquí, sin búfer intermedio que tuviera que borrar por su cuenta.
    pub(crate) fn exponer_mut(&mut self) -> &mut [u8; N] {
        &mut self.0
    }
}

impl<const N: usize> Drop for Secreto<N> {
    fn drop(&mut self) {
        self.0.fill(0);
        std::hint::black_box(&mut self.0);
    }
}

impl<const N: usize> fmt::Debug for Secreto<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Secreto<{N}>(oculto)")
    }
}

/// Bytes secretos de longitud variable que salen de `cifra` (una clave privada serializada en
/// DER o PEM, para guardarla). Se borran al soltarse y no se enseñan en `Debug`.
pub struct MaterialPrivado(Vec<u8>);

impl MaterialPrivado {
    /// Toma posesión de los bytes.
    pub(crate) fn nuevo(bytes: Vec<u8>) -> MaterialPrivado {
        MaterialPrivado(bytes)
    }

    /// Los bytes, prestados.
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    /// El `Vec`, para leer directamente en él (la semilla de la clave de releases que lee
    /// `actualizador::publicacion`). Quien escribe reserva antes la capacidad: si el `Vec` crece
    /// y se realoja, el bloque viejo se libera sin borrar.
    pub(crate) fn vec_mut(&mut self) -> &mut Vec<u8> {
        &mut self.0
    }

    /// Los bytes como texto, si lo son (el PEM siempre lo es: ASCII).
    pub fn como_texto(&self) -> Option<&str> {
        std::str::from_utf8(&self.0).ok()
    }
}

impl Drop for MaterialPrivado {
    fn drop(&mut self) {
        self.0.fill(0);
        std::hint::black_box(&mut self.0);
    }
}

impl fmt::Debug for MaterialPrivado {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "MaterialPrivado({} bytes, oculto)", self.0.len())
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn no_se_muestra_en_debug() {
        let s = Secreto::nuevo([0xabu8; 4]);
        assert_eq!(format!("{s:?}"), "Secreto<4>(oculto)");
        assert_eq!(s.exponer(), &[0xab; 4]);
        let m = MaterialPrivado::nuevo(b"abc".to_vec());
        assert_eq!(format!("{m:?}"), "MaterialPrivado(3 bytes, oculto)");
        assert_eq!(m.como_texto(), Some("abc"));
    }
}
