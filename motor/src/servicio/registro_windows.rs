//! Lectura de un valor del registro de Windows con la API en UTF-16 (`RegGetValueW` de
//! `advapi32`): la que usa `SistemaReal` en producción. FFI directa, sin crates.
//!
//! Por qué la API y no `reg query`: `reg.exe` escribe por tubería en la página de códigos de la
//! consola (850 o 1252 en un Windows en español, no UTF-8), así que una ruta con «é» o «ñ» llegaba
//! con caracteres de sustitución y la entrada de arranque propia se tomaba por la de otra
//! instalación. La API devuelve el dato en UTF-16, sin página de códigos de por medio.
//!
//! Solo lectura: escribir y borrar siguen con `reg add` y `reg delete` (ver `windows.rs`), porque
//! sus argumentos viajan en UTF-16 hasta `reg.exe` y su desenlace se mira por el código de salida,
//! nunca por su texto.
//!
//! Puerta (para el módulo padre): [`leer_valor`].

#![expect(
    unsafe_code,
    reason = "frontera con el sistema operativo: lectura de un valor del registro con la API de Windows"
)]

use super::sistema::LecturaRegistro;
use std::ffi::c_void;

type Hkey = *mut c_void;

/// `HKEY_CURRENT_USER` es `(HKEY)(ULONG_PTR)(LONG)0x80000001`: el `LONG` negativo se extiende con
/// signo al ancho del puntero.
const HKEY_CURRENT_USER: isize = 0x8000_0001_u32 as i32 as isize;
/// Solo valores de texto, sin expandir `%variables%`: se compara el dato tal como está guardado,
/// igual que lo enseñaba `reg query`. Un valor de otro tipo da `ERROR_UNSUPPORTED_TYPE`.
const BANDERAS: u32 = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
const RRF_RT_REG_SZ: u32 = 0x0000_0002;
const RRF_RT_REG_EXPAND_SZ: u32 = 0x0000_0004;
const RRF_NOEXPAND: u32 = 0x1000_0000;
const ERROR_SUCCESS: i32 = 0;
const ERROR_FILE_NOT_FOUND: i32 = 2;
const ERROR_MORE_DATA: i32 = 234;
const ERROR_UNSUPPORTED_TYPE: i32 = 1630;
/// Tope del dato que se acepta, en bytes. Lo leído de otro sitio es entrada no fiable (rust.md
/// B.9): una entrada de arranque mide unos cientos de bytes y un dato enorme no se carga.
const TOPE_BYTES: u32 = 64 * 1024;
/// Reintentos si el valor crece entre la consulta de su tamaño y su lectura (otro proceso lo
/// reescribe justo entonces): acotados, para no girar sin fin.
const INTENTOS: usize = 3;

#[link(name = "advapi32")]
extern "system" {
    fn RegGetValueW(
        clave: Hkey,
        subclave: *const u16,
        valor: *const u16,
        banderas: u32,
        tipo: *mut u32,
        datos: *mut c_void,
        bytes: *mut u32,
    ) -> i32;
}

/// El valor `nombre` de `clave` (notación de `reg.exe`; solo la raíz `HKCU`, la única que usa el
/// servicio por usuario). Nunca falla: lo que no se pudo leer queda en
/// [`LecturaRegistro::SinLeer`].
pub(super) fn leer_valor(clave: &str, nombre: &str) -> LecturaRegistro {
    let Some(subclave) = subclave_de_usuario(clave) else {
        return LecturaRegistro::SinLeer(format!("raíz del registro no admitida: {clave}"));
    };
    // Un NUL interior cortaría el texto en la API y se leería otra clave u otro valor.
    if subclave.contains('\0') || nombre.contains('\0') {
        return LecturaRegistro::SinLeer("nombre de clave o de valor con un carácter nulo".into());
    }
    let (subclave, nombre) = (ancho(subclave), ancho(nombre));
    for _ in 0..INTENTOS {
        let (codigo, bytes) = consultar(&subclave, &nombre, None);
        if codigo != ERROR_SUCCESS {
            return desenlace_de(codigo);
        }
        if bytes > TOPE_BYTES {
            return LecturaRegistro::SinLeer(format!(
                "el dato del valor mide {bytes} bytes, más que el tope de {TOPE_BYTES}"
            ));
        }
        // Al menos una unidad: con un búfer vacío el puntero no sería uno de verdad.
        let mut datos = vec![0u16; (bytes as usize).div_ceil(2).max(1)];
        match consultar(&subclave, &nombre, Some(&mut datos)) {
            (ERROR_SUCCESS, escritos) => {
                return LecturaRegistro::Existe(texto_de(&datos, escritos));
            }
            (ERROR_MORE_DATA, _) => continue,
            (otro, _) => return desenlace_de(otro),
        }
    }
    LecturaRegistro::SinLeer("el valor cambió de tamaño mientras se leía".into())
}

/// La subclave bajo `HKEY_CURRENT_USER` de una clave escrita como `HKCU\...` o
/// `HKEY_CURRENT_USER\...` (como la acepta `reg.exe`, sin distinguir mayúsculas).
fn subclave_de_usuario(clave: &str) -> Option<&str> {
    let (raiz, resto) = clave.split_once('\\')?;
    (raiz.eq_ignore_ascii_case("HKCU") || raiz.eq_ignore_ascii_case("HKEY_CURRENT_USER"))
        .then_some(resto)
}

/// `texto` en UTF-16 terminado en NUL, como lo piden las funciones `...W`.
fn ancho(texto: &str) -> Vec<u16> {
    texto.encode_utf16().chain([0]).collect()
}

/// Una llamada a `RegGetValueW` sobre `HKEY_CURRENT_USER`. Sin `datos` solo pregunta el tamaño.
/// Devuelve el código y los bytes que mide (o que escribió) el dato.
fn consultar(subclave: &[u16], nombre: &[u16], datos: Option<&mut [u16]>) -> (i32, u32) {
    let (puntero, mut bytes) = match datos {
        // Si el búfer midiera más de lo que cabe en un `u32`, se declara de menos: nunca de más.
        Some(b) => (
            b.as_mut_ptr().cast::<c_void>(),
            u32::try_from(b.len().saturating_mul(2)).unwrap_or(u32::MAX),
        ),
        None => (std::ptr::null_mut(), 0),
    };
    // SAFETY: `subclave` y `nombre` terminan en NUL (los construye `ancho`) y viven toda la
    // llamada; `puntero` es nulo (solo se pide el tamaño) o un búfer propio de al menos `bytes`
    // bytes, que es el tamaño que se le declara, así que la función no escribe fuera de él; el
    // tipo no se pide (puntero nulo, admitido por la API).
    let codigo = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER as Hkey,
            subclave.as_ptr(),
            nombre.as_ptr(),
            BANDERAS,
            std::ptr::null_mut(),
            puntero,
            &mut bytes,
        )
    };
    (codigo, bytes)
}

/// El dato de texto de los `bytes` escritos en `datos`, sin los NUL finales. `None` si no es
/// UTF-16 válido: un dato así no es ninguna ruta con la que comparar.
fn texto_de(datos: &[u16], bytes: u32) -> Option<String> {
    let mut unidades = datos.get(..(bytes as usize / 2).min(datos.len()))?;
    while let [resto @ .., 0] = unidades {
        unidades = resto;
    }
    String::from_utf16(unidades).ok()
}

/// Qué significa un código de error de la API.
fn desenlace_de(codigo: i32) -> LecturaRegistro {
    match codigo {
        // Falta la clave o falta el valor: los dos son un «no existe».
        ERROR_FILE_NOT_FOUND => LecturaRegistro::NoExiste,
        // Existe, pero no es texto: no hay dato con el que comparar.
        ERROR_UNSUPPORTED_TYPE => LecturaRegistro::Existe(None),
        otro => LecturaRegistro::SinLeer(format!(
            "no se pudo leer el registro: {}",
            std::io::Error::from_raw_os_error(otro)
        )),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::servicio::proceso::{lanzar, TOPE};

    #[link(name = "advapi32")]
    extern "system" {
        fn RegDeleteKeyW(clave: Hkey, subclave: *const u16) -> i32;
    }

    /// Madre de las claves de prueba: NUNCA la clave `Run` real del usuario.
    const MADRE: &str = r"Software\SUGO-Engram-Pruebas";

    /// Clave propia de pruebas `HKCU\Software\SUGO-Engram-Pruebas\<pid>`, que se borra al soltarla
    /// (también si la prueba falla a medias) junto con la madre si quedó vacía.
    struct ClaveDePruebas {
        subclave: String,
    }

    impl ClaveDePruebas {
        fn nueva() -> Self {
            let c = Self {
                subclave: format!(r"{MADRE}\{}", std::process::id()),
            };
            // Restos de una ejecución anterior con el mismo PID.
            borrar_clave(&c.subclave);
            c
        }

        fn clave(&self) -> String {
            format!(r"HKCU\{}", self.subclave)
        }
    }

    impl Drop for ClaveDePruebas {
        fn drop(&mut self) {
            borrar_clave(&self.subclave);
            // `RegDeleteKeyW` no borra una clave con subclaves: la madre solo se va si nadie más
            // la está usando.
            borrar_clave(MADRE);
        }
    }

    fn borrar_clave(subclave: &str) {
        let s = ancho(subclave);
        // SAFETY: `s` termina en NUL y vive toda la llamada; borra solo una clave de pruebas
        // propia bajo `HKCU\Software\SUGO-Engram-Pruebas` (o esa misma, si está vacía).
        unsafe {
            RegDeleteKeyW(HKEY_CURRENT_USER as Hkey, s.as_ptr());
        }
    }

    fn reg(args: &[String]) {
        let r = lanzar("reg", args, None, TOPE);
        assert!(r.ok(), "reg {args:?}: {r:?}");
    }

    #[test]
    fn las_raices_admitidas_son_las_del_usuario() {
        assert_eq!(subclave_de_usuario(r"HKCU\Software\X"), Some(r"Software\X"));
        assert_eq!(
            subclave_de_usuario(r"hkey_current_user\Software"),
            Some("Software")
        );
        assert_eq!(subclave_de_usuario(r"HKLM\Software"), None);
        assert_eq!(subclave_de_usuario("HKCU"), None);
        assert!(matches!(
            leer_valor(r"HKLM\Software", "x"),
            LecturaRegistro::SinLeer(_)
        ));
    }

    #[test]
    fn el_texto_se_corta_en_los_nul_finales_y_rechaza_utf16_roto() {
        let datos: Vec<u16> = "ab".encode_utf16().chain([0, 0]).collect();
        assert_eq!(texto_de(&datos, 8).as_deref(), Some("ab"));
        // Bytes de más que el búfer: se queda en el búfer.
        assert_eq!(texto_de(&datos, 400).as_deref(), Some("ab"));
        assert_eq!(texto_de(&[0xD800, 0], 4), None);
        assert_eq!(texto_de(&[0], 2).as_deref(), Some(""));
    }

    /// Causa raíz del defecto: el valor se leía como texto de `reg query` en la página de códigos
    /// de la consola y una ruta con «é» o «ñ» llegaba rota. Escrito con los MISMOS argumentos de
    /// `reg add` que usa `servicio install` (así se prueba también que la escritura los conserva) y
    /// leído con la API, el dato vuelve íntegro.
    #[test]
    fn una_ruta_no_ascii_escrita_con_reg_add_se_lee_integra_y_lo_ausente_no_existe() {
        let c = ClaveDePruebas::nueva();
        let nombre = super::super::windows::NOMBRE_VALOR;
        // Clave inexistente: «no existe», no un fallo.
        assert_eq!(leer_valor(&c.clave(), nombre), LecturaRegistro::NoExiste);
        let valor = r#"wscript.exe "C:\Users\José Peña\AppData\Local\Engram\servicio.vbs""#;
        reg(&super::super::windows::args_reg_add(
            &c.clave(),
            nombre,
            valor,
        ));
        assert_eq!(
            leer_valor(&c.clave(), nombre),
            LecturaRegistro::Existe(Some(valor.to_string()))
        );
        // Clave existente, valor inexistente.
        assert_eq!(
            leer_valor(&c.clave(), "Otro valor"),
            LecturaRegistro::NoExiste
        );
        // Un valor que no es de texto existe, pero sin dato.
        let clave = c.clave();
        reg(&[
            "add",
            clave.as_str(),
            "/v",
            "Numero",
            "/t",
            "REG_DWORD",
            "/d",
            "1",
            "/f",
        ]
        .map(String::from));
        assert_eq!(
            leer_valor(&c.clave(), "Numero"),
            LecturaRegistro::Existe(None)
        );
    }
}
