//! Frontera con Windows del nombre corto 8.3 de una ruta (`GetShortPathNameW` de `kernel32`).
//! FFI directa, sin crates, declarada aquí como en el resto de fronteras del motor.
//!
//! Por qué existe: el host de Antigravity parte la orden de un hook por espacios y no admite
//! comillas, así que una instalación bajo una carpeta con espacios (el nombre de usuario de Windows
//! suele llevarlos) no se podía cablear. El nombre corto designa el mismo fichero sin espacios.

#![expect(
    unsafe_code,
    reason = "frontera con el sistema operativo: nombre corto 8.3 de una ruta con la API de Windows"
)]

/// Tope del búfer, en unidades UTF-16: el máximo de una ruta ampliada de Windows. La ruta corta
/// nunca es más larga que la larga que la origina, así que con este tope la consulta no se queda
/// corta sin que la entrada sea ya absurda.
const TOPE_UNIDADES: usize = 32_768;
/// Tamaño inicial del búfer: lo normal (`MAX_PATH`); si se queda corto la API dice cuánto falta.
const INICIAL: usize = 260;

#[link(name = "kernel32")]
extern "system" {
    fn GetShortPathNameW(larga: *const u16, corta: *mut u16, capacidad: u32) -> u32;
}

/// Nombre corto 8.3 de una ruta que EXISTE. `None` si no existe, si el volumen no genera nombres
/// cortos (la API devuelve la ruta tal cual o falla), si la ruta lleva un NUL o es absurdamente
/// larga, o si el resultado no es UTF-16 válido.
pub(super) fn nombre_corto(ruta: &str) -> Option<String> {
    // Un NUL interior cortaría el texto en la API y se consultaría otra ruta.
    if ruta.contains('\0') {
        return None;
    }
    let entrada: Vec<u16> = ruta.encode_utf16().chain([0]).collect();
    let mut salida = vec![0u16; INICIAL];
    // Como mucho dos vueltas: la primera descubre el tamaño que hace falta y la segunda lo lee.
    for _ in 0..2 {
        let capacidad = u32::try_from(salida.len()).ok()?;
        // SAFETY: `entrada` termina en NUL y vive toda la llamada; `salida` es un búfer propio de
        // `capacidad` unidades, que es lo que se le declara, así que la función no escribe fuera.
        let escritas =
            unsafe { GetShortPathNameW(entrada.as_ptr(), salida.as_mut_ptr(), capacidad) };
        let escritas = usize::try_from(escritas).ok()?;
        match escritas {
            0 => return None,
            // Caben sin el NUL final: éxito.
            n if n < salida.len() => return String::from_utf16(salida.get(..n)?).ok(),
            // No caben: `n` es el tamaño necesario CON el NUL. Se amplía una vez, con tope.
            n if n <= TOPE_UNIDADES => salida = vec![0u16; n],
            _ => return None,
        }
    }
    None
}
