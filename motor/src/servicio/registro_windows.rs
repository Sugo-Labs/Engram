//! Lectura de un valor del registro de Windows con la API en UTF-16 (`RegGetValueW` de
//! `advapi32`): la que usa `SistemaReal` en producción. FFI directa, sin crates.
//!
//! Por qué la API y no `reg query`: `reg.exe` escribe por tubería en la página de códigos de la
//! consola (850 o 1252 en un Windows en español, no UTF-8), así que una ruta con «é» o «ñ» llegaba
//! con caracteres de sustitución y la entrada de arranque propia se tomaba por la de otra
//! instalación. La API devuelve el dato en UTF-16, sin página de códigos de por medio.
//!
//! El servicio por usuario escribe y borra su entrada con `reg add` y `reg delete` (ver
//! `windows.rs`): sus argumentos viajan en UTF-16 hasta `reg.exe` y su desenlace se mira por el
//! código de salida, nunca por su texto. La excepción es el PATH del usuario del instalador, que
//! NO puede ir por `reg add`: esa orden reescribe el valor entero como `REG_SZ` (pierde el tipo
//! `REG_EXPAND_SZ` y con él las `%variables%` de las entradas ajenas) y `setx` lo trunca a 1024
//! caracteres. De ahí [`leer_tipado`], [`escribir_texto`] y [`difundir_entorno`], que conservan el
//! tipo y no recortan.
//!
//! Solo se admite la raíz `HKCU`: jamás se toca nada de la máquina (`HKLM`).
//!
//! Puerta (para el resto del crate): [`leer_valor`], [`leer_tipado`], [`escribir_texto`],
//! [`difundir_entorno`].

#![expect(
    unsafe_code,
    reason = "frontera con el sistema operativo: lectura y escritura de valores del registro y difusión de cambios de entorno con la API de Windows"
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
const REG_SZ: u32 = 1;
const REG_EXPAND_SZ: u32 = 2;
/// Derecho de acceso para escribir valores de una clave.
const KEY_SET_VALUE: u32 = 0x0002;
const REG_OPTION_NON_VOLATILE: u32 = 0;
/// `HWND_BROADCAST`: a todas las ventanas de primer nivel.
const HWND_BROADCAST: isize = 0xFFFF;
const WM_SETTINGCHANGE: u32 = 0x001A;
/// No espera a una ventana colgada.
const SMTO_ABORTIFHUNG: u32 = 0x0002;
/// Espera máxima, por ventana, a que atienda el aviso de cambio de entorno. Corta a propósito: el
/// aviso es un cortesía para las terminales ya abiertas y una ventana lenta no debe frenar la
/// instalación (con `SMTO_ABORTIFHUNG` las colgadas se saltan sin esperar).
const ESPERA_DIFUSION_MS: u32 = 1_000;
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
    fn RegCreateKeyExW(
        clave: Hkey,
        subclave: *const u16,
        reservado: u32,
        clase: *const u16,
        opciones: u32,
        acceso: u32,
        seguridad: *const c_void,
        abierta: *mut Hkey,
        disposicion: *mut u32,
    ) -> i32;
    fn RegSetValueExW(
        clave: Hkey,
        valor: *const u16,
        reservado: u32,
        tipo: u32,
        datos: *const u8,
        bytes: u32,
    ) -> i32;
    fn RegCloseKey(clave: Hkey) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn SendMessageTimeoutW(
        ventana: *mut c_void,
        mensaje: u32,
        wparam: usize,
        lparam: isize,
        banderas: u32,
        espera_ms: u32,
        resultado: *mut usize,
    ) -> isize;
}

/// El valor `nombre` de `clave` (notación de `reg.exe`; solo la raíz `HKCU`, la única que usa el
/// servicio por usuario). Nunca falla: lo que no se pudo leer queda en
/// [`LecturaRegistro::SinLeer`].
pub(crate) fn leer_valor(clave: &str, nombre: &str) -> LecturaRegistro {
    leer_tipado(clave, nombre).0
}

/// Como [`leer_valor`], y además dice si el dato es `REG_EXPAND_SZ` (con `%variables%` sin
/// expandir) en vez de `REG_SZ`. Quien reescribe el valor necesita el tipo para no degradarlo.
/// Un valor que no es de texto da `(Existe(None), false)`.
pub(crate) fn leer_tipado(clave: &str, nombre: &str) -> (LecturaRegistro, bool) {
    let Some(subclave) = subclave_de_usuario(clave) else {
        return (
            LecturaRegistro::SinLeer(format!("raíz del registro no admitida: {clave}")),
            false,
        );
    };
    // Un NUL interior cortaría el texto en la API y se leería otra clave u otro valor.
    if subclave.contains('\0') || nombre.contains('\0') {
        return (
            LecturaRegistro::SinLeer("nombre de clave o de valor con un carácter nulo".into()),
            false,
        );
    }
    let (subclave, nombre) = (ancho(subclave), ancho(nombre));
    for _ in 0..INTENTOS {
        let (codigo, bytes, _) = consultar(&subclave, &nombre, None);
        if codigo != ERROR_SUCCESS {
            return (desenlace_de(codigo), false);
        }
        if bytes > TOPE_BYTES {
            return (
                LecturaRegistro::SinLeer(format!(
                    "el dato del valor mide {bytes} bytes, más que el tope de {TOPE_BYTES}"
                )),
                false,
            );
        }
        // Al menos una unidad: con un búfer vacío el puntero no sería uno de verdad.
        let mut datos = vec![0u16; (bytes as usize).div_ceil(2).max(1)];
        match consultar(&subclave, &nombre, Some(&mut datos)) {
            (ERROR_SUCCESS, escritos, tipo) => {
                return (
                    LecturaRegistro::Existe(texto_de(&datos, escritos)),
                    tipo == REG_EXPAND_SZ,
                );
            }
            (ERROR_MORE_DATA, _, _) => continue,
            (otro, _, _) => return (desenlace_de(otro), false),
        }
    }
    (
        LecturaRegistro::SinLeer("el valor cambió de tamaño mientras se leía".into()),
        false,
    )
}

/// Escribe `texto` como valor de texto `nombre` de `clave` (solo `HKCU`), con el tipo pedido
/// (`REG_EXPAND_SZ` si `expandible`, `REG_SZ` si no). Crea la clave si falta. La escritura de un
/// valor es atómica para el registro: un lector ve el dato anterior o el nuevo, nunca a medias.
///
/// # Errors
///
/// El motivo legible si la raíz no es `HKCU`, algún nombre lleva un carácter nulo, el dato no cabe
/// en el tipo de longitud de la API o el sistema rechaza la apertura o la escritura.
pub(crate) fn escribir_texto(
    clave: &str,
    nombre: &str,
    texto: &str,
    expandible: bool,
) -> Result<(), String> {
    let subclave = subclave_de_usuario(clave)
        .ok_or_else(|| format!("raíz del registro no admitida: {clave}"))?;
    if subclave.contains('\0') || nombre.contains('\0') || texto.contains('\0') {
        return Err("clave, valor o dato con un carácter nulo".into());
    }
    let (subclave, nombre, datos) = (ancho(subclave), ancho(nombre), ancho(texto));
    let bytes = u32::try_from(datos.len().saturating_mul(2))
        .map_err(|_| "el dato es demasiado largo para el registro".to_string())?;
    let mut abierta: Hkey = std::ptr::null_mut();
    // SAFETY: `subclave` termina en NUL y vive toda la llamada; los punteros opcionales (clase,
    // seguridad, disposición) son nulos, admitido por la API; `abierta` es una variable local
    // donde la función deja el manejador que abre.
    let codigo = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER as Hkey,
            subclave.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            std::ptr::null(),
            &mut abierta,
            std::ptr::null_mut(),
        )
    };
    if codigo != ERROR_SUCCESS {
        return Err(motivo_de(codigo, "abrir la clave"));
    }
    let tipo = if expandible { REG_EXPAND_SZ } else { REG_SZ };
    // SAFETY: `abierta` es el manejador válido que acaba de dar `RegCreateKeyExW`; `nombre`
    // termina en NUL; `datos` es un búfer propio de exactamente `bytes` bytes (incluye el NUL
    // final que el registro exige en los tipos de texto) que vive toda la llamada.
    let escrito = unsafe {
        RegSetValueExW(
            abierta,
            nombre.as_ptr(),
            0,
            tipo,
            datos.as_ptr().cast::<u8>(),
            bytes,
        )
    };
    // SAFETY: `abierta` es un manejador válido y propio, que no se vuelve a usar tras cerrarlo.
    unsafe {
        RegCloseKey(abierta);
    }
    if escrito == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(motivo_de(escrito, "escribir el valor"))
    }
}

/// Avisa a las ventanas abiertas (el Explorador, que es quien lanza las terminales nuevas) de que
/// el entorno del usuario cambió, para que las terminales que se abran DESPUÉS lo vean sin cerrar
/// sesión. Con tope de tiempo por ventana y saltándose las colgadas: no bloquea.
///
/// # Errors
///
/// El motivo si el sistema no entregó el aviso a ninguna ventana (nada grave: el cambio queda
/// guardado y se verá al volver a iniciar sesión).
pub(crate) fn difundir_entorno() -> Result<(), String> {
    let entorno = ancho("Environment");
    let mut resultado: usize = 0;
    // SAFETY: `HWND_BROADCAST` es el valor especial que la API documenta para esta llamada;
    // `entorno` termina en NUL y vive toda la llamada (el `LPARAM` es su puntero, como exige
    // `WM_SETTINGCHANGE`); `resultado` es una variable local donde la API deja la respuesta.
    let devuelto = unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST as *mut c_void,
            WM_SETTINGCHANGE,
            0,
            entorno.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            ESPERA_DIFUSION_MS,
            &mut resultado,
        )
    };
    if devuelto == 0 {
        Err(format!(
            "no se pudo avisar de la variación del entorno a las ventanas abiertas: {}",
            std::io::Error::last_os_error()
        ))
    } else {
        Ok(())
    }
}

/// Texto legible de un código de error de la API para la operación `que`.
fn motivo_de(codigo: i32, que: &str) -> String {
    format!(
        "no se pudo {que}: {}",
        std::io::Error::from_raw_os_error(codigo)
    )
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
/// Devuelve el código, los bytes que mide (o que escribió) el dato y su tipo de registro.
fn consultar(subclave: &[u16], nombre: &[u16], datos: Option<&mut [u16]>) -> (i32, u32, u32) {
    let (puntero, mut bytes) = match datos {
        // Si el búfer midiera más de lo que cabe en un `u32`, se declara de menos: nunca de más.
        Some(b) => (
            b.as_mut_ptr().cast::<c_void>(),
            u32::try_from(b.len().saturating_mul(2)).unwrap_or(u32::MAX),
        ),
        None => (std::ptr::null_mut(), 0),
    };
    let mut tipo: u32 = 0;
    // SAFETY: `subclave` y `nombre` terminan en NUL (los construye `ancho`) y viven toda la
    // llamada; `puntero` es nulo (solo se pide el tamaño) o un búfer propio de al menos `bytes`
    // bytes, que es el tamaño que se le declara, así que la función no escribe fuera de él; `tipo`
    // es una variable local donde la API deja el tipo del valor.
    let codigo = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER as Hkey,
            subclave.as_ptr(),
            nombre.as_ptr(),
            BANDERAS,
            &mut tipo,
            puntero,
            &mut bytes,
        )
    };
    (codigo, bytes, tipo)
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

    /// Clave propia de pruebas `HKCU\Software\SUGO-Engram-Pruebas\<pid>-<prueba>`, que se borra al
    /// soltarla (también si la prueba falla a medias) junto con la madre si quedó vacía.
    struct ClaveDePruebas {
        subclave: String,
    }

    impl ClaveDePruebas {
        /// `prueba` distingue la clave de cada prueba: corren como hilos del mismo proceso, y con
        /// una clave solo por PID el borrado de una dejaba la de la otra marcada para eliminarse.
        fn nueva(prueba: &str) -> Self {
            let c = Self {
                subclave: format!(r"{MADRE}\{}-{prueba}", std::process::id()),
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
        let reg = crate::programas_sistema::ruta(crate::programas_sistema::REG).unwrap();
        let r = lanzar(reg.to_str().unwrap(), args, None, TOPE);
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
        let c = ClaveDePruebas::nueva("lectura");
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

    /// La puerta de escritura del PATH del usuario, sobre la clave propia de pruebas (jamás sobre
    /// `Environment`, y sin difundir el cambio): el tipo `REG_EXPAND_SZ` o `REG_SZ` pedido es el
    /// que se lee, un dato con `%variables%` y acentos vuelve íntegro, la clave se crea si falta,
    /// reescribir cambia el tipo y lo que no es `HKCU` se rechaza.
    #[test]
    fn escribir_texto_conserva_el_tipo_y_el_dato_y_solo_admite_hkcu() {
        let c = ClaveDePruebas::nueva("escritura");
        let dato = r"%USERPROFILE%\bin;C:\Ruta con ñ y espacios\bin";
        escribir_texto(&c.clave(), "Path", dato, true).unwrap();
        assert_eq!(
            leer_tipado(&c.clave(), "Path"),
            (LecturaRegistro::Existe(Some(dato.to_string())), true)
        );
        escribir_texto(&c.clave(), "Path", "C:\\x", false).unwrap();
        assert_eq!(
            leer_tipado(&c.clave(), "Path"),
            (LecturaRegistro::Existe(Some("C:\\x".to_string())), false)
        );
        assert!(escribir_texto(r"HKLM\Software\X", "Path", "x", false).is_err());
        assert!(escribir_texto(&c.clave(), "Pa\0th", "x", false).is_err());
    }
}
