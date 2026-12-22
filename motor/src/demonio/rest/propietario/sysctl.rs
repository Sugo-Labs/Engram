//! Lectura de un valor de `sysctl` de tamaño variable en macOS.
//!
//! Puerta pública (del módulo padre): [`leer`].

#![expect(unsafe_code, reason = "frontera con el sistema: sysctlbyname")]

use std::ffi::{c_char, c_int, c_void, CStr};
use std::io;

extern "C" {
    fn sysctlbyname(
        nombre: *const c_char,
        viejo: *mut c_void,
        largo_viejo: *mut usize,
        nuevo: *const c_void,
        largo_nuevo: usize,
    ) -> c_int;
}

/// El valor de `nombre`, entero.
///
/// # Errors
/// El del sistema, o que el valor no quepa en el tope de [`super::creciente::leer`].
pub(super) fn leer(nombre: &CStr) -> io::Result<Vec<u8>> {
    super::creciente::leer(|bufer| {
        let (puntero, mut largo) = match bufer {
            Some(b) => (b.as_mut_ptr().cast::<c_void>(), b.len()),
            None => (std::ptr::null_mut(), 0),
        };
        // SAFETY: `nombre` acaba en cero y vive durante la llamada; `puntero` es nulo o apunta a
        // `largo` bytes escribibles, y el sistema no escribe más de `largo` ni guarda los punteros.
        // Sin valor nuevo (nulo y cero) la llamada solo lee.
        let r = unsafe { sysctlbyname(nombre.as_ptr(), puntero, &mut largo, std::ptr::null(), 0) };
        if r == 0 {
            Ok(largo)
        } else {
            Err(io::Error::last_os_error())
        }
    })
}
