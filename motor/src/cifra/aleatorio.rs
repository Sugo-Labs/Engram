//! Bytes aleatorios criptográficos del sistema operativo.
//!
//! Sin crates: Windows llama a `BCryptGenRandom` (RNG preferido del sistema, no
//! necesita abrir proveedor) y Unix lee `/dev/urandom` (en Linux y macOS nunca
//! bloquea una vez sembrado el núcleo, y evita depender de `getrandom(2)`, cuya
//! disponibilidad varía por versión de núcleo).
//!
//! Puerta pública: [`bytes_aleatorios`], [`uuid_v4`].

#![cfg_attr(
    windows,
    expect(
        unsafe_code,
        reason = "frontera con el sistema operativo: llamada a BCryptGenRandom, la fuente aleatoria de Windows"
    )
)]

use crate::error::ErrorCifra;

/// `n` bytes aleatorios del sistema operativo.
///
/// # Errors
///
/// [`ErrorCifra::Aleatorio`] si el sistema no puede darlos. Nunca se rellena con datos de baja
/// calidad: un token predecible es peor que un fallo.
pub fn bytes_aleatorios(n: usize) -> Result<Vec<u8>, ErrorCifra> {
    let mut buffer = vec![0u8; n];
    rellenar(&mut buffer)?;
    Ok(buffer)
}

/// `N` bytes aleatorios del sistema operativo en un arreglo fijo (para claves: sin pasar por un
/// `Vec` que se soltaría sin borrar).
///
/// # Errors
///
/// [`ErrorCifra::Aleatorio`] si el sistema no puede darlos.
pub(crate) fn bytes_aleatorios_fijos<const N: usize>() -> Result<[u8; N], ErrorCifra> {
    let mut buffer = [0u8; N];
    rellenar(&mut buffer)?;
    Ok(buffer)
}

/// Identificador UUID versión 4 en su forma textual canónica (minúsculas), como
/// `crypto.randomUUID()` de Node.
///
/// Por qué vive aquí: el servidor MCP necesita un identificador de sesión único por
/// proceso y el único requisito es que sea impredecible y sin colisiones, que es lo que
/// da el generador del sistema; no hace falta una pieza aparte para 16 bytes.
///
/// # Errors
///
/// [`ErrorCifra::Aleatorio`] si el sistema no puede dar bytes aleatorios.
pub fn uuid_v4() -> Result<String, ErrorCifra> {
    let mut b = [0u8; 16];
    rellenar(&mut b)?;
    Ok(uuid_v4_desde_bytes(b))
}

/// El UUID versión 4 que forman estos 16 bytes (se fijan los bits de versión y variante). Existe
/// aparte de [`uuid_v4`] para quien recibe el azar inyectado (el núcleo de la Colmena, que no
/// toca el generador del sistema): la regla de formato tiene un solo dueño.
pub fn uuid_v4_desde_bytes(mut b: [u8; 16]) -> String {
    // RFC 4122 §4.4: versión 4 en el nibble alto del byte 6 y variante 10xx en el byte 8.
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h = super::hex_codificar(&b);
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

#[cfg(windows)]
fn rellenar(buffer: &mut [u8]) -> Result<(), ErrorCifra> {
    #[link(name = "bcrypt")]
    extern "system" {
        fn BCryptGenRandom(
            algoritmo: *mut core::ffi::c_void,
            buffer: *mut u8,
            longitud: u32,
            banderas: u32,
        ) -> i32;
    }
    /// Pide el generador del sistema en vez de un proveedor de algoritmo.
    const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x0000_0002;

    // El parámetro de longitud es u32: se trocea para no truncar peticiones enormes.
    for trozo in buffer.chunks_mut(u32::MAX as usize) {
        // SAFETY: `trozo` es un bloque de memoria válido y exclusivo de `trozo.len()`
        // bytes (<= u32::MAX por el chunks_mut); con la bandera de RNG del sistema el
        // primer argumento debe ser nulo, y la función solo escribe dentro del bloque.
        let estado = unsafe {
            BCryptGenRandom(
                core::ptr::null_mut(),
                trozo.as_mut_ptr(),
                trozo.len() as u32,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        };
        if estado != 0 {
            return Err(ErrorCifra::Aleatorio {
                detalle: format!("BCryptGenRandom devolvió NTSTATUS {estado:#x}"),
            });
        }
    }
    Ok(())
}

#[cfg(unix)]
fn rellenar(buffer: &mut [u8]) -> Result<(), ErrorCifra> {
    use std::io::Read;
    let mut fuente = std::fs::File::open("/dev/urandom").map_err(|e| ErrorCifra::Aleatorio {
        detalle: format!("no se pudo abrir /dev/urandom: {e}"),
    })?;
    fuente
        .read_exact(buffer)
        .map_err(|e| ErrorCifra::Aleatorio {
            detalle: format!("lectura de /dev/urandom: {e}"),
        })
}

#[cfg(not(any(windows, unix)))]
fn rellenar(_buffer: &mut [u8]) -> Result<(), ErrorCifra> {
    Err(ErrorCifra::Aleatorio {
        detalle: "plataforma sin fuente aleatoria soportada".to_string(),
    })
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn longitudes() {
        assert_eq!(bytes_aleatorios(0).unwrap().len(), 0);
        assert_eq!(bytes_aleatorios(1).unwrap().len(), 1);
        assert_eq!(bytes_aleatorios(4096).unwrap().len(), 4096);
    }

    #[test]
    fn dos_llamadas_difieren() {
        // 32 bytes iguales dos veces seguidas tendrían probabilidad 2^-256.
        assert_ne!(bytes_aleatorios(32).unwrap(), bytes_aleatorios(32).unwrap());
    }

    #[test]
    fn uuid_tiene_forma_canonica_v4() {
        let u = uuid_v4().unwrap();
        assert_eq!(u.len(), 36);
        let partes: Vec<&str> = u.split('-').collect();
        assert_eq!(
            partes.iter().map(|p| p.len()).collect::<Vec<_>>(),
            [8, 4, 4, 4, 12]
        );
        assert!(partes[2].starts_with('4'));
        assert!(matches!(partes[3].as_bytes()[0], b'8' | b'9' | b'a' | b'b'));
        assert!(u
            .bytes()
            .all(|c| c == b'-' || (c.is_ascii_hexdigit() && !c.is_ascii_uppercase())));
        assert_ne!(u, uuid_v4().unwrap());
    }

    #[test]
    fn no_es_constante() {
        let datos = bytes_aleatorios(1024).unwrap();
        assert!(datos.iter().any(|&b| b != datos[0]));
    }
}
