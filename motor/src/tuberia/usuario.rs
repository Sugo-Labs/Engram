//! Nombre del usuario del sistema, igual que `os.userInfo().username` de Node.
//!
//! Por qué por FFI y no con variables de entorno (`USERNAME`, `USER`): el nombre
//! entra en el hash del extremo de la tubería y Node lo saca del sistema, no del
//! entorno. Un `USERNAME` alterado o ausente (servicios, sesiones sin perfil) haría
//! que cliente y demonio calcularan extremos distintos. Qué hace Node por debajo
//! (libuv, `uv_os_get_passwd`): en Windows `GetUserNameW`; en Unix `getpwuid_r` con
//! el UID EFECTIVO (`geteuid`), no con `$USER`.
//!
//! Puerta pública: [`nombre_usuario`].

#![expect(
    unsafe_code,
    reason = "frontera con el sistema operativo: identidad del usuario actual"
)]

use crate::error::ErrorTuberia;

/// Nombre del usuario efectivo del proceso.
///
/// # Errors
///
/// [`ErrorTuberia::Internal`] si el sistema no puede dar el nombre. Sin nombre no hay extremo
/// calculable y adivinarlo apuntaría a un demonio ajeno.
pub fn nombre_usuario() -> Result<String, ErrorTuberia> {
    nombre_usuario_sistema()
}

/// UID real del proceso (`process.getuid()` de Node). Solo Unix.
///
/// Por qué vive aquí: lo necesitan la validación del directorio del socket
/// ([`super::extremo`]) y el dominio `gui/<uid>` de `launchctl` (servicio de arranque de
/// macOS); una sola declaración FFI en vez de una por llamador.
#[cfg(unix)]
pub fn uid_real() -> u32 {
    extern "C" {
        fn getuid() -> u32;
    }
    // SAFETY: `getuid` no recibe argumentos, no toca memoria y no puede fallar.
    unsafe { getuid() }
}

#[cfg(windows)]
fn nombre_usuario_sistema() -> Result<String, ErrorTuberia> {
    #[link(name = "advapi32")]
    extern "system" {
        fn GetUserNameW(buffer: *mut u16, tamano: *mut u32) -> i32;
    }
    // UNLEN (256) + 1 para el terminador: el máximo documentado de un nombre de usuario.
    let mut buffer = [0u16; 257];
    let mut tamano: u32 = buffer.len() as u32;
    // SAFETY: `buffer` es un array vivo de `tamano` unidades u16 y `tamano` es un u32
    // válido; la API solo escribe hasta `tamano` unidades y actualiza `tamano` con la
    // longitud escrita INCLUIDO el terminador. No retiene ninguno de los punteros.
    let ok = unsafe { GetUserNameW(buffer.as_mut_ptr(), &mut tamano) };
    if ok == 0 || tamano == 0 || tamano as usize > buffer.len() {
        return Err(ErrorTuberia::Internal(
            "GetUserNameW no pudo dar el nombre de usuario".to_string(),
        ));
    }
    Ok(String::from_utf16_lossy(&buffer[..tamano as usize - 1]))
}

#[cfg(unix)]
fn nombre_usuario_sistema() -> Result<String, ErrorTuberia> {
    use std::ffi::{c_char, c_int, c_void, CStr};

    extern "C" {
        fn geteuid() -> u32;
        fn getpwuid_r(
            uid: u32,
            pwd: *mut c_void,
            buf: *mut c_char,
            buflen: usize,
            resultado: *mut *mut c_void,
        ) -> c_int;
    }

    // `struct passwd` difiere entre Linux y macOS, pero el primer campo (`pw_name`,
    // un `char *`) es común. Se reserva un bloque de sobra y alineado para que la
    // libc escriba entera la estructura sin que este código dependa de su diseño.
    #[repr(C, align(16))]
    struct BloquePasswd([u8; 512]);

    const ERANGE: c_int = 34;
    let mut tamano = 16 * 1024;
    loop {
        let mut bloque = BloquePasswd([0u8; 512]);
        let mut cadenas = vec![0 as c_char; tamano];
        let mut resultado: *mut c_void = std::ptr::null_mut();
        // SAFETY: `bloque` mide 512 bytes, de sobra para un `struct passwd` en las
        // plataformas soportadas, y `cadenas` es un búfer vivo de `tamano` bytes; la
        // libc guarda dentro de ellos todo lo que referencia `pw_name`. `resultado`
        // es un puntero válido donde se escribe nulo o la dirección de `bloque`.
        let estado = unsafe {
            getpwuid_r(
                geteuid(),
                bloque.0.as_mut_ptr().cast::<c_void>(),
                cadenas.as_mut_ptr(),
                tamano,
                &mut resultado,
            )
        };
        if estado == ERANGE && tamano < 1024 * 1024 {
            tamano *= 2;
            continue;
        }
        if estado != 0 || resultado.is_null() {
            return Err(ErrorTuberia::Internal(
                "getpwuid_r no encontró al usuario efectivo".to_string(),
            ));
        }
        // SAFETY: `getpwuid_r` devolvió 0 con `resultado` no nulo, así que `bloque`
        // empieza por un `pw_name` que apunta a una cadena terminada en nulo dentro
        // de `cadenas`, ambos vivos aquí; se copia antes de soltarlos. La lectura del
        // puntero es alineada: `BloquePasswd` está alineado a 16.
        let nombre = unsafe {
            let puntero = *bloque.0.as_ptr().cast::<*const c_char>();
            if puntero.is_null() {
                return Err(ErrorTuberia::Internal(
                    "getpwuid_r devolvió un nombre nulo".to_string(),
                ));
            }
            CStr::from_ptr(puntero).to_string_lossy().into_owned()
        };
        return Ok(nombre);
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn da_un_nombre_no_vacio() {
        assert!(!nombre_usuario().unwrap().is_empty());
    }
}
