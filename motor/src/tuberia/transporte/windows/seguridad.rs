//! Descriptor de seguridad «solo el usuario actual» para la tubería del demonio y el fichero
//! del testigo de autenticación.
//!
//! POR QUÉ EXISTE: el demonio de Node crea la tubería sin descriptor explícito (libuv aplica
//! el DACL por defecto del proceso), así que en una máquina con varias cuentas, o con
//! procesos de otros usuarios con acceso de lectura a los objetos del espacio de nombres
//! de tuberías, un tercero podía conectar y recibir el saludo (nonce, versión). El saludo
//! mutuo con HMAC impide que ese tercero hable, pero «no puede hablar» no es «no puede
//! entrar»: con una lista de control de acceso explícita el sistema lo rechaza antes de
//! que exista conexión (un DoS local menos y menos superficie). Decisión D-50.
//!
//! Qué se construye: la cadena SDDL `D:P(A;;GA;;;<SID>)`: DACL protegido (no hereda
//! entradas del contenedor) con UNA sola entrada que concede acceso total al SID del usuario
//! del proceso. Nadie más tiene permiso, ni siquiera para abrir otra instancia de la tubería
//! (lo que además impide que otro usuario suplante el punto de conexión creando instancias
//! propias con el mismo nombre). El propietario conserva siempre el derecho de leer y
//! cambiar el descriptor.
//!
//! El SID se obtiene del token del PROCESO (`TokenUser`), no del nombre de usuario ni de una
//! variable de entorno: el nombre es ambiguo (dominios, cuentas locales homónimas) y el
//! entorno es manipulable.
//!
//! Puerta pública: [`DescriptorUsuario`]; y, dentro del crate, `sid_del_proceso` y `texto_de_sid`
//! (los usa la frontera de permisos de `crate::carpeta_privada`).

#![expect(
    unsafe_code,
    reason = "frontera con el sistema operativo: descriptores de seguridad y token del usuario de Windows"
)]

use super::ffi::{
    ultimo_error, utf16_nul, AtributosSeguridad, CloseHandle, ConvertSidToStringSidW,
    ConvertStringSecurityDescriptorToSecurityDescriptorW, CreateFileW, GetCurrentProcess,
    GetTokenInformation, Handle, LocalFree, OpenProcessToken, CREATE_NEW,
    ERROR_INSUFFICIENT_BUFFER, FILE_ATTRIBUTE_NORMAL, GENERIC_WRITE, INVALID_HANDLE_VALUE,
    SDDL_REVISION_1, TOKEN_QUERY, TOKEN_USER,
};
use crate::error::ErrorTuberia;
use std::ffi::c_void;
use std::fs::File;
use std::os::windows::io::FromRawHandle;
use std::path::Path;

/// `FILE_SHARE_READ`: mientras se escribe, otros pueden leer (nadie lo hará a medias porque el
/// contenido se escribe de una vez), pero no escribir ni borrar.
const FILE_SHARE_READ: u32 = 0x0000_0001;

/// Descriptor de seguridad propio: el de «solo el usuario del proceso» o el de un texto SDDL.
pub struct DescriptorUsuario {
    descriptor: *mut c_void,
}

// SAFETY: el descriptor se crea una vez, no se modifica nunca y solo se lee (se pasa por
// puntero a funciones que no lo mutan); `LocalFree` solo ocurre en `Drop`, cuando ya no
// queda nadie con una referencia. Compartirlo entre hilos no añade ningún acceso nuevo.
unsafe impl Send for DescriptorUsuario {}
// SAFETY: ver `Send`.
unsafe impl Sync for DescriptorUsuario {}

impl DescriptorUsuario {
    /// Construye el descriptor del usuario actual.
    ///
    /// # Errors
    ///
    /// [`ErrorTuberia::Internal`] si el sistema no da el token, el SID o no acepta el SDDL. Sin él
    /// NO se crea la tubería (restringirla a ciegas o dejarla abierta serían peores que no
    /// arrancar).
    pub fn del_usuario_actual() -> Result<Self, ErrorTuberia> {
        Self::desde_sddl(&format!("D:P(A;;GA;;;{})", sid_del_proceso()?))
    }

    /// Construye el descriptor que describe `sddl` (la notación de texto de Windows).
    ///
    /// # Errors
    ///
    /// [`ErrorTuberia::Internal`] si el sistema no acepta el texto.
    pub(crate) fn desde_sddl(sddl: &str) -> Result<Self, ErrorTuberia> {
        let texto = utf16_nul(sddl);
        let mut descriptor: *mut c_void = std::ptr::null_mut();
        // SAFETY: `texto` es una cadena UTF-16 terminada en nulo y viva durante la llamada;
        // `descriptor` es un puntero válido donde el sistema deja la dirección de un bloque
        // reservado con LocalAlloc (que liberamos en `Drop`); el tamaño no se pide (nulo).
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                texto.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || descriptor.is_null() {
            return Err(ErrorTuberia::Internal(format!(
                "no se pudo construir el descriptor de seguridad (error {})",
                ultimo_error()
            )));
        }
        Ok(Self { descriptor })
    }

    /// `SECURITY_ATTRIBUTES` que apunta a este descriptor (no heredable). Vale mientras
    /// viva `self`: quien la usa no debe retener el puntero más allá de la llamada.
    pub fn atributos(&self) -> AtributosSeguridad {
        AtributosSeguridad {
            tamano: std::mem::size_of::<AtributosSeguridad>() as u32,
            descriptor: self.descriptor,
            heredable: 0,
        }
    }
}

impl DescriptorUsuario {
    /// Crea `ruta` EN EXCLUSIVA (falla si existe) con este descriptor y la abre para escribir.
    ///
    /// Es el equivalente de `O_CREAT|O_EXCL` con modo 0600 de Unix: la creación y la
    /// restricción ocurren en la misma llamada, sin una ventana en la que el fichero exista
    /// con los permisos heredados de la carpeta. Se usa para el testigo de autenticación.
    ///
    /// # Errors
    ///
    /// El error de E/S del sistema (`AlreadyExists` si el fichero ya estaba).
    pub fn crear_fichero_exclusivo(&self, ruta: &Path) -> std::io::Result<File> {
        let nombre = utf16_nul(&ruta.to_string_lossy());
        let mut atributos = self.atributos();
        // SAFETY: `nombre` es una cadena UTF-16 terminada en nulo viva durante la llamada;
        // `atributos` apunta a un descriptor vivo que el sistema copia al crear el fichero;
        // el resto son valores por valor o nulos permitidos. Devuelve un HANDLE propio o
        // INVALID_HANDLE_VALUE.
        let h = unsafe {
            CreateFileW(
                nombre.as_ptr(),
                GENERIC_WRITE,
                FILE_SHARE_READ,
                (&mut atributos as *mut AtributosSeguridad).cast::<c_void>(),
                CREATE_NEW,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        if h as isize == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: `h` es un manejador de fichero válido y propio recién creado; `File` pasa a
        // ser su único dueño y lo cierra al soltarse.
        Ok(unsafe { File::from_raw_handle(h) })
    }
}

impl Drop for DescriptorUsuario {
    fn drop(&mut self) {
        // SAFETY: `descriptor` lo reservó el sistema con LocalAlloc en `desde_sddl` y
        // nadie más lo libera; tras `Drop` no se vuelve a usar.
        unsafe {
            LocalFree(self.descriptor);
        }
    }
}

/// SID del usuario del proceso en forma de texto (`S-1-5-21-...`).
pub(crate) fn sid_del_proceso() -> Result<String, ErrorTuberia> {
    let fallo = |que: &str| {
        ErrorTuberia::Internal(format!(
            "no se pudo identificar al usuario actual ({que}, error {})",
            ultimo_error()
        ))
    };
    let mut token: Handle = std::ptr::null_mut();
    // SAFETY: `GetCurrentProcess` devuelve un seudomanejador que no hay que cerrar;
    // `token` es un puntero válido donde se deja un manejador propio, que se cierra abajo.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(fallo("OpenProcessToken"));
    }
    let resultado = sid_del_token(token, &fallo);
    // SAFETY: `token` es el manejador abierto arriba y no se vuelve a usar.
    unsafe {
        CloseHandle(token);
    }
    resultado
}

fn sid_del_token(
    token: Handle,
    fallo: &dyn Fn(&str) -> ErrorTuberia,
) -> Result<String, ErrorTuberia> {
    // Primera llamada con búfer nulo: el sistema contesta con el tamaño necesario.
    let mut necesario: u32 = 0;
    // SAFETY: búfer nulo de longitud 0 está permitido para consultar el tamaño; `necesario` es
    // un u32 válido. Se espera que falle con ERROR_INSUFFICIENT_BUFFER.
    unsafe {
        GetTokenInformation(token, TOKEN_USER, std::ptr::null_mut(), 0, &mut necesario);
    }
    if ultimo_error() != ERROR_INSUFFICIENT_BUFFER || necesario == 0 {
        return Err(fallo("GetTokenInformation (tamaño)"));
    }
    // Vec<u64> para garantizar alineación de 8 bytes (la estructura contiene punteros).
    let mut bloque = vec![0u64; (necesario as usize).div_ceil(8)];
    // SAFETY: `bloque` mide al menos `necesario` bytes y vive durante la llamada; `necesario`
    // es un u32 válido donde el sistema deja la longitud escrita.
    let ok = unsafe {
        GetTokenInformation(
            token,
            TOKEN_USER,
            bloque.as_mut_ptr().cast::<c_void>(),
            necesario,
            &mut necesario,
        )
    };
    if ok == 0 {
        return Err(fallo("GetTokenInformation"));
    }
    // SAFETY: tras el éxito, `bloque` empieza por una TOKEN_USER cuyo primer campo es el
    // puntero al SID, que apunta dentro del mismo `bloque` (vivo y alineado).
    let sid = unsafe { *bloque.as_ptr().cast::<*mut c_void>() };
    // SAFETY: `sid` es válido y su `bloque` sigue vivo durante la llamada.
    unsafe { texto_de_sid(sid) }.ok_or_else(|| fallo("ConvertSidToStringSid"))
}

/// El SID en su forma de texto; `None` si el sistema no lo reconoce como tal.
///
/// # Safety
///
/// `sid` apunta a un SID bien formado que sigue vivo durante la llamada.
pub(crate) unsafe fn texto_de_sid(sid: *mut c_void) -> Option<String> {
    let mut texto: *mut u16 = std::ptr::null_mut();
    // SAFETY: `sid` es válido por contrato; `texto` es un puntero válido donde el sistema deja
    // una cadena UTF-16 terminada en nulo reservada con LocalAlloc (se libera abajo).
    if unsafe { ConvertSidToStringSidW(sid, &mut texto) } == 0 || texto.is_null() {
        return None;
    }
    // SAFETY: `texto` apunta a una cadena terminada en nulo; se mide y se copia antes de liberarla.
    unsafe {
        let mut n = 0usize;
        while *texto.add(n) != 0 {
            n += 1;
        }
        let copia = String::from_utf16_lossy(std::slice::from_raw_parts(texto, n));
        LocalFree(texto.cast::<c_void>());
        Some(copia)
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn el_sid_tiene_forma_de_sid() {
        let sid = sid_del_proceso().unwrap();
        assert!(sid.starts_with("S-1-"), "{sid}");
    }

    #[test]
    fn el_fichero_exclusivo_no_se_crea_dos_veces() {
        use std::io::Write;
        let ruta =
            std::env::temp_dir().join(format!("engram-seguridad-{}.tmp", std::process::id()));
        let _ = std::fs::remove_file(&ruta);
        let d = DescriptorUsuario::del_usuario_actual().unwrap();
        let mut f = d.crear_fichero_exclusivo(&ruta).unwrap();
        f.write_all(b"hola").unwrap();
        drop(f);
        let segundo = d.crear_fichero_exclusivo(&ruta);
        assert_eq!(
            segundo.unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert_eq!(std::fs::read(&ruta).unwrap(), b"hola");
        std::fs::remove_file(&ruta).unwrap();
    }

    #[test]
    fn el_descriptor_se_construye_y_se_libera() {
        let d = DescriptorUsuario::del_usuario_actual().unwrap();
        let a = d.atributos();
        assert!(!a.descriptor.is_null());
        assert_eq!(a.heredable, 0);
    }
}
