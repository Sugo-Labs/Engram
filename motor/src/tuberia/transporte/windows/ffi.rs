//! Declaraciones de Win32 compartidas por el transporte de Windows: el lado cliente
//! ([`super::Conexion`]), el lado servidor ([`super::escucha`]) y la seguridad
//! ([`super::seguridad`]); y por la frontera de permisos de `crate::carpeta_privada`. FFI directa a `kernel32` y `advapi32`, sin crates.
//!
//! Por qué un fichero aparte: antes las declaraciones vivían en el módulo del cliente y el
//! servidor las habría duplicado. Aquí solo hay tipos, constantes y funciones externas; la
//! lógica (y el comentario `SAFETY` de cada uso) vive en quien las llama.

#![expect(
    unsafe_code,
    reason = "frontera con el sistema operativo: manejadores y eventos de la API de Windows"
)]

use std::ffi::c_void;
use std::time::Instant;

pub type Handle = *mut c_void;

pub const GENERIC_READ: u32 = 0x8000_0000;
pub const GENERIC_WRITE: u32 = 0x4000_0000;
pub const OPEN_EXISTING: u32 = 3;
pub const CREATE_NEW: u32 = 1;
pub const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;
pub const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
// Nivel de suplantación mínimo: el servidor puede identificarnos pero no actuar como
// nosotros. Un proceso que ocupara el nombre de la tubería (derivable) no debe poder
// suplantar al usuario aunque el saludo posterior lo desenmascare.
pub const SECURITY_SQOS_PRESENT: u32 = 0x0010_0000;
pub const SECURITY_IDENTIFICATION: u32 = 0x0001_0000;
pub const INVALID_HANDLE_VALUE: isize = -1;

// Tubería con nombre del lado servidor.
pub const PIPE_ACCESS_DUPLEX: u32 = 0x0000_0003;
pub const FILE_FLAG_FIRST_PIPE_INSTANCE: u32 = 0x0008_0000;
pub const PIPE_TYPE_BYTE: u32 = 0x0000_0000;
pub const PIPE_READMODE_BYTE: u32 = 0x0000_0000;
pub const PIPE_WAIT: u32 = 0x0000_0000;
pub const PIPE_REJECT_REMOTE_CLIENTS: u32 = 0x0000_0008;
pub const PIPE_UNLIMITED_INSTANCES: u32 = 255;

pub const ERROR_FILE_NOT_FOUND: i32 = 2;
pub const ERROR_PATH_NOT_FOUND: i32 = 3;
pub const ERROR_ACCESS_DENIED: i32 = 5;
pub const ERROR_BROKEN_PIPE: i32 = 109;
pub const ERROR_INSUFFICIENT_BUFFER: i32 = 122;
pub const ERROR_NO_DATA: i32 = 232;
pub const ERROR_PIPE_NOT_CONNECTED: i32 = 233;
pub const ERROR_PIPE_BUSY: i32 = 231;
pub const ERROR_PIPE_CONNECTED: i32 = 535;
pub const ERROR_IO_PENDING: i32 = 997;
pub const ERROR_OPERATION_ABORTED: i32 = 995;

pub const WAIT_OBJECT_0: u32 = 0;
pub const WAIT_TIMEOUT: u32 = 258;
pub const INFINITE: u32 = 0xFFFF_FFFF;

// Seguridad.
pub const TOKEN_QUERY: u32 = 0x0008;
pub const TOKEN_USER: u32 = 1;
pub const SDDL_REVISION_1: u32 = 1;
/// `SE_FILE_OBJECT`: el manejador es de un fichero o una carpeta.
pub const SE_FILE_OBJECT: u32 = 1;
pub const OWNER_SECURITY_INFORMATION: u32 = 0x1;
pub const DACL_SECURITY_INFORMATION: u32 = 0x4;
pub const PROTECTED_DACL_SECURITY_INFORMATION: u32 = 0x8000_0000;
pub const UNPROTECTED_DACL_SECURITY_INFORMATION: u32 = 0x2000_0000;

/// `OVERLAPPED` de Win32 (los dos desplazamientos no se usan en tuberías).
#[repr(C)]
pub struct Overlapped {
    pub interno: usize,
    pub interno_alto: usize,
    pub desplazamiento: u32,
    pub desplazamiento_alto: u32,
    pub evento: Handle,
}

/// `SECURITY_ATTRIBUTES` de Win32.
#[repr(C)]
pub struct AtributosSeguridad {
    pub tamano: u32,
    pub descriptor: *mut c_void,
    pub heredable: i32,
}

#[link(name = "kernel32")]
extern "system" {
    pub fn CreateFileW(
        nombre: *const u16,
        acceso: u32,
        compartir: u32,
        seguridad: *mut c_void,
        disposicion: u32,
        banderas: u32,
        plantilla: Handle,
    ) -> Handle;
    pub fn CloseHandle(h: Handle) -> i32;
    pub fn ReadFile(
        h: Handle,
        destino: *mut c_void,
        cuantos: u32,
        leidos: *mut u32,
        ov: *mut Overlapped,
    ) -> i32;
    pub fn WriteFile(
        h: Handle,
        origen: *const c_void,
        cuantos: u32,
        escritos: *mut u32,
        ov: *mut Overlapped,
    ) -> i32;
    pub fn GetOverlappedResult(
        h: Handle,
        ov: *mut Overlapped,
        transferidos: *mut u32,
        esperar: i32,
    ) -> i32;
    pub fn CancelIoEx(h: Handle, ov: *mut Overlapped) -> i32;
    pub fn CreateEventW(
        seguridad: *mut c_void,
        manual: i32,
        inicial: i32,
        nombre: *const u16,
    ) -> Handle;
    pub fn SetEvent(h: Handle) -> i32;
    pub fn WaitForMultipleObjects(n: u32, handles: *const Handle, todos: i32, ms: u32) -> u32;
    pub fn WaitNamedPipeW(nombre: *const u16, ms: u32) -> i32;
    pub fn CreateNamedPipeW(
        nombre: *const u16,
        modo_apertura: u32,
        modo_tuberia: u32,
        instancias_max: u32,
        tamano_salida: u32,
        tamano_entrada: u32,
        espera_defecto: u32,
        seguridad: *mut AtributosSeguridad,
    ) -> Handle;
    pub fn ConnectNamedPipe(h: Handle, ov: *mut Overlapped) -> i32;
    pub fn GetCurrentProcess() -> Handle;
    pub fn LocalFree(h: *mut c_void) -> *mut c_void;
    pub fn CreateDirectoryW(nombre: *const u16, seguridad: *mut AtributosSeguridad) -> i32;
    pub fn GetVolumeInformationByHandleW(
        h: Handle,
        etiqueta: *mut u16,
        largo_etiqueta: u32,
        serie: *mut u32,
        largo_componente: *mut u32,
        banderas: *mut u32,
        sistema: *mut u16,
        largo_sistema: u32,
    ) -> i32;
}

#[link(name = "advapi32")]
extern "system" {
    pub fn OpenProcessToken(proceso: Handle, acceso: u32, token: *mut Handle) -> i32;
    pub fn GetTokenInformation(
        token: Handle,
        clase: u32,
        informacion: *mut c_void,
        longitud: u32,
        devuelta: *mut u32,
    ) -> i32;
    pub fn ConvertSidToStringSidW(sid: *mut c_void, texto: *mut *mut u16) -> i32;
    pub fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
        sddl: *const u16,
        revision: u32,
        descriptor: *mut *mut c_void,
        tamano: *mut u32,
    ) -> i32;
    pub fn GetSecurityInfo(
        h: Handle,
        tipo_objeto: u32,
        informacion: u32,
        propietario: *mut *mut c_void,
        grupo: *mut *mut c_void,
        dacl: *mut *mut c_void,
        sacl: *mut *mut c_void,
        descriptor: *mut *mut c_void,
    ) -> u32;
    pub fn SetSecurityInfo(
        h: Handle,
        tipo_objeto: u32,
        informacion: u32,
        propietario: *mut c_void,
        grupo: *mut c_void,
        dacl: *mut c_void,
        sacl: *mut c_void,
    ) -> u32;
    pub fn GetSecurityDescriptorDacl(
        descriptor: *mut c_void,
        presente: *mut i32,
        dacl: *mut *mut c_void,
        por_defecto: *mut i32,
    ) -> i32;
    pub fn GetSecurityDescriptorControl(
        descriptor: *mut c_void,
        control: *mut u16,
        revision: *mut u32,
    ) -> i32;
    pub fn GetAce(lista: *mut c_void, indice: u32, entrada: *mut *mut c_void) -> i32;
    pub fn LookupAccountSidW(
        equipo: *const u16,
        sid: *mut c_void,
        nombre: *mut u16,
        largo_nombre: *mut u32,
        dominio: *mut u16,
        largo_dominio: *mut u32,
        uso: *mut u32,
    ) -> i32;
}

/// Manejador de Windows que se puede compartir entre hilos y se cierra al soltarlo.
pub struct Manejador(pub Handle);

// SAFETY: un HANDLE de Windows es un número opaco que el núcleo valida en cada uso;
// las funciones que lo reciben (leer, escribir, esperar, señalar, cerrar) son seguras
// para llamarse desde cualquier hilo. Aquí además el acceso concurrente a la tubería
// lo ordenan los dos `Mutex` de `Conexion` (un lector y un escritor a la vez) y el
// cierre solo ocurre en `Drop`, cuando ya no queda ningún hilo con la conexión.
unsafe impl Send for Manejador {}
// SAFETY: ver `Send` arriba; compartir la referencia no añade ningún acceso que el
// sistema no admita ya de forma concurrente.
unsafe impl Sync for Manejador {}

impl Drop for Manejador {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 as isize != INVALID_HANDLE_VALUE {
            // SAFETY: el manejador es de esta estructura y nadie más lo cierra; tras
            // `Drop` no se vuelve a usar.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

pub fn ultimo_error() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

pub fn nuevo_overlapped(evento: Handle) -> Overlapped {
    Overlapped {
        interno: 0,
        interno_alto: 0,
        desplazamiento: 0,
        desplazamiento_alto: 0,
        evento,
    }
}

/// Milisegundos que quedan hasta `limite` (redondeando hacia arriba para no quedarse
/// cortos), o `INFINITE` sin límite. Nunca devuelve `INFINITE` con límite.
pub fn restante_ms(limite: Option<Instant>) -> u32 {
    match limite {
        None => INFINITE,
        Some(t) => {
            let d = t.saturating_duration_since(Instant::now());
            let ms = d.as_millis() + u128::from(d.subsec_nanos() % 1_000_000 != 0);
            ms.min(u128::from(INFINITE - 1)) as u32
        }
    }
}

/// Evento de reinicio manual, no señalado.
pub fn crear_evento() -> Result<Manejador, crate::error::ErrorTuberia> {
    // SAFETY: todos los punteros son nulos (atributos de seguridad y nombre opcionales);
    // evento de reinicio manual (2.º argumento) y no señalado (3.º). Devuelve un
    // HANDLE propio que `Manejador` cerrará, o nulo si falla.
    let h = unsafe { CreateEventW(std::ptr::null_mut(), 1, 0, std::ptr::null()) };
    if h.is_null() {
        return Err(crate::error::ErrorTuberia::Internal(format!(
            "no se pudo crear un evento de Windows (error {})",
            ultimo_error()
        )));
    }
    Ok(Manejador(h))
}

/// Cadena UTF-16 terminada en nulo para las API `W`.
pub fn utf16_nul(texto: &str) -> Vec<u16> {
    texto.encode_utf16().chain(std::iter::once(0)).collect()
}

// Solo para las pruebas: el descriptor en texto, para leer lo que de verdad quedó puesto, y los
// privilegios del proceso.
#[cfg(test)]
#[link(name = "advapi32")]
extern "system" {
    pub fn ConvertSecurityDescriptorToStringSecurityDescriptorW(
        descriptor: *mut c_void,
        revision: u32,
        informacion: u32,
        texto: *mut *mut u16,
        tamano: *mut u32,
    ) -> i32;
    pub fn AdjustTokenPrivileges(
        token: Handle,
        quitar_todos: i32,
        nuevos: *const c_void,
        largo_anteriores: u32,
        anteriores: *mut c_void,
        devuelto: *mut u32,
    ) -> i32;
}
