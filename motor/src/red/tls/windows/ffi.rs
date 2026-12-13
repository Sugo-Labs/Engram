//! Declaraciones de SSPI/SChannel (`secur32`) y los manejadores con liberación automática.
//!
//! Solo tipos, constantes y funciones externas; la lógica y el `SAFETY` de cada llamada viven en
//! quien las usa ([`super::apreton`] y [`super::registro`]). Se usan las variantes `A` de las
//! funciones: el nombre del servidor ya llega validado como ASCII, así que no hace falta pasarlo
//! a UTF-16.

#![expect(
    unsafe_code,
    reason = "frontera con el sistema operativo: SSPI/SChannel de Windows"
)]

use std::ffi::{c_char, c_void};

/// `SECURITY_STATUS` de SSPI.
pub(super) type CodigoSspi = i32;

/// `SecHandle` (también `CredHandle` y `CtxtHandle`): dos enteros opacos, no punteros.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct SecHandle {
    pub(super) bajo: usize,
    pub(super) alto: usize,
}

/// `SecBuffer`.
#[repr(C)]
pub(super) struct SecBuffer {
    pub(super) tamano: u32,
    pub(super) tipo: u32,
    pub(super) datos: *mut c_void,
}

impl SecBuffer {
    pub(super) fn nuevo(tipo: u32, tamano: u32, datos: *mut c_void) -> SecBuffer {
        SecBuffer {
            tamano,
            tipo,
            datos,
        }
    }

    pub(super) fn vacio() -> SecBuffer {
        SecBuffer::nuevo(SECBUFFER_EMPTY, 0, std::ptr::null_mut())
    }
}

/// `SecBufferDesc`.
#[repr(C)]
pub(super) struct SecBufferDesc {
    pub(super) version: u32,
    pub(super) cuantos: u32,
    pub(super) buferes: *mut SecBuffer,
}

impl SecBufferDesc {
    /// Descriptor de los búferes de `lista`, que debe seguir viva y sin moverse mientras se use.
    pub(super) fn de(lista: &mut [SecBuffer]) -> SecBufferDesc {
        SecBufferDesc {
            version: SECBUFFER_VERSION,
            cuantos: u32::try_from(lista.len()).unwrap_or(0),
            buferes: lista.as_mut_ptr(),
        }
    }
}

/// `SecPkgContext_StreamSizes`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct TamanosFlujo {
    pub(super) cabecera: u32,
    pub(super) cola: u32,
    pub(super) maximo_mensaje: u32,
    pub(super) buferes: u32,
    pub(super) bloque: u32,
}

/// `SCHANNEL_CRED` (estructura clásica, solo hasta TLS 1.2): la alternativa en Windows anterior a
/// la 10 1809, que no entiende [`SchCredentials`].
#[repr(C)]
pub(super) struct SchannelCred {
    pub(super) version: u32,
    pub(super) num_certificados: u32,
    pub(super) certificados: *mut c_void,
    pub(super) almacen_raices: *mut c_void,
    pub(super) num_mapeadores: u32,
    pub(super) mapeadores: *mut c_void,
    pub(super) num_algoritmos: u32,
    pub(super) algoritmos: *mut c_void,
    pub(super) protocolos_activos: u32,
    pub(super) fuerza_minima: u32,
    pub(super) fuerza_maxima: u32,
    pub(super) vida_sesion: u32,
    pub(super) banderas: u32,
    pub(super) formato: u32,
}

/// `SCH_CREDENTIALS` (Windows 10 1809 y posteriores; la única que admite TLS 1.3).
#[repr(C)]
pub(super) struct SchCredentials {
    pub(super) version: u32,
    pub(super) formato: u32,
    pub(super) num_certificados: u32,
    pub(super) certificados: *mut c_void,
    pub(super) almacen_raices: *mut c_void,
    pub(super) num_mapeadores: u32,
    pub(super) mapeadores: *mut c_void,
    pub(super) vida_sesion: u32,
    pub(super) banderas: u32,
    pub(super) num_parametros: u32,
    pub(super) parametros: *mut TlsParameters,
}

/// `TLS_PARAMETERS`.
#[repr(C)]
pub(super) struct TlsParameters {
    pub(super) num_alpn: u32,
    pub(super) alpn: *mut c_void,
    pub(super) protocolos_desactivados: u32,
    pub(super) num_cifrados_desactivados: u32,
    pub(super) cifrados_desactivados: *mut c_void,
    pub(super) banderas: u32,
}

// Uso de credenciales y versiones de estructura.
pub(super) const SECPKG_CRED_OUTBOUND: u32 = 2;
pub(super) const SCHANNEL_CRED_VERSION: u32 = 4;
pub(super) const SCH_CREDENTIALS_VERSION: u32 = 5;
/// `UNISP_NAME_A`: el proveedor unificado de SChannel.
pub(super) const UNISP_NAME: &[u8] = b"Microsoft Unified Security Protocol Provider\0";

// Protocolos del lado cliente.
pub(super) const SP_PROT_TLS1_2_CLIENT: u32 = 0x0000_0800;
pub(super) const SP_PROT_TLS1_3_CLIENT: u32 = 0x0000_2000;

// Banderas de credenciales.
pub(super) const SCH_CRED_NO_DEFAULT_CREDS: u32 = 0x0000_0010;
pub(super) const SCH_CRED_AUTO_CRED_VALIDATION: u32 = 0x0000_0020;
pub(super) const SCH_CRED_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT: u32 = 0x0000_0400;
pub(super) const SCH_CRED_IGNORE_NO_REVOCATION_CHECK: u32 = 0x0000_0800;
pub(super) const SCH_CRED_IGNORE_REVOCATION_OFFLINE: u32 = 0x0000_1000;
pub(super) const SCH_USE_STRONG_CRYPTO: u32 = 0x0040_0000;

// Peticiones y respuestas de contexto.
pub(super) const ISC_REQ_REPLAY_DETECT: u32 = 0x0000_0004;
pub(super) const ISC_REQ_SEQUENCE_DETECT: u32 = 0x0000_0008;
pub(super) const ISC_REQ_CONFIDENTIALITY: u32 = 0x0000_0010;
pub(super) const ISC_REQ_ALLOCATE_MEMORY: u32 = 0x0000_0100;
pub(super) const ISC_REQ_STREAM: u32 = 0x0000_8000;
pub(super) const ISC_RET_CONFIDENTIALITY: u32 = 0x0000_0010;

// Búferes.
pub(super) const SECBUFFER_VERSION: u32 = 0;
pub(super) const SECBUFFER_EMPTY: u32 = 0;
pub(super) const SECBUFFER_DATA: u32 = 1;
pub(super) const SECBUFFER_TOKEN: u32 = 2;
pub(super) const SECBUFFER_MISSING: u32 = 4;
pub(super) const SECBUFFER_EXTRA: u32 = 5;
pub(super) const SECBUFFER_STREAM_TRAILER: u32 = 6;
pub(super) const SECBUFFER_STREAM_HEADER: u32 = 7;
pub(super) const SECBUFFER_ALERT: u32 = 17;

// Atributos y control.
pub(super) const SECPKG_ATTR_STREAM_SIZES: u32 = 4;
pub(super) const SCHANNEL_SHUTDOWN: u32 = 1;

#[link(name = "secur32")]
extern "system" {
    pub(super) fn AcquireCredentialsHandleA(
        principal: *const c_char,
        paquete: *const c_char,
        uso: u32,
        sesion: *mut c_void,
        datos: *mut c_void,
        funcion_clave: *mut c_void,
        argumento_clave: *mut c_void,
        credencial: *mut SecHandle,
        caducidad: *mut i64,
    ) -> CodigoSspi;
    pub(super) fn FreeCredentialsHandle(credencial: *mut SecHandle) -> CodigoSspi;
    pub(super) fn InitializeSecurityContextA(
        credencial: *mut SecHandle,
        contexto: *mut SecHandle,
        destino: *const c_char,
        peticion: u32,
        reservado1: u32,
        representacion: u32,
        entrada: *mut SecBufferDesc,
        reservado2: u32,
        contexto_nuevo: *mut SecHandle,
        salida: *mut SecBufferDesc,
        atributos: *mut u32,
        caducidad: *mut i64,
    ) -> CodigoSspi;
    pub(super) fn DeleteSecurityContext(contexto: *mut SecHandle) -> CodigoSspi;
    pub(super) fn FreeContextBuffer(buffer: *mut c_void) -> CodigoSspi;
    pub(super) fn QueryContextAttributesA(
        contexto: *mut SecHandle,
        atributo: u32,
        destino: *mut c_void,
    ) -> CodigoSspi;
    pub(super) fn ApplyControlToken(
        contexto: *mut SecHandle,
        entrada: *mut SecBufferDesc,
    ) -> CodigoSspi;
    pub(super) fn EncryptMessage(
        contexto: *mut SecHandle,
        calidad: u32,
        mensaje: *mut SecBufferDesc,
        secuencia: u32,
    ) -> CodigoSspi;
    pub(super) fn DecryptMessage(
        contexto: *mut SecHandle,
        mensaje: *mut SecBufferDesc,
        secuencia: u32,
        calidad: *mut u32,
    ) -> CodigoSspi;
}

/// Credencial de SChannel; se libera al soltarse.
#[derive(Debug)]
pub(super) struct Credenciales(pub(super) SecHandle);

impl Credenciales {
    pub(super) fn puntero(&mut self) -> *mut SecHandle {
        &mut self.0
    }
}

impl Drop for Credenciales {
    fn drop(&mut self) {
        // SAFETY: el manejador lo dio `AcquireCredentialsHandleA` con éxito (solo así se
        // construye `Credenciales`), es exclusivo de esta estructura y tras `Drop` no se usa.
        unsafe {
            FreeCredentialsHandle(&mut self.0);
        }
    }
}

/// Contexto de seguridad ya creado por el primer `InitializeSecurityContextA`; se borra al
/// soltarse. Se declara ANTES que las credenciales en quien los guarda para soltarse primero.
#[derive(Debug)]
pub(super) struct Contexto(pub(super) SecHandle);

impl Contexto {
    pub(super) fn puntero(&mut self) -> *mut SecHandle {
        &mut self.0
    }
}

impl Drop for Contexto {
    fn drop(&mut self) {
        // SAFETY: el manejador lo creó `InitializeSecurityContextA` (solo así se construye
        // `Contexto`), es exclusivo de esta estructura y tras `Drop` no se usa.
        unsafe {
            DeleteSecurityContext(&mut self.0);
        }
    }
}

/// Búfer de salida que reserva SChannel (`ISC_REQ_ALLOCATE_MEMORY`); se libera al soltarse.
pub(super) struct SalidaToken {
    pub(super) bufer: [SecBuffer; 1],
}

impl SalidaToken {
    pub(super) fn nueva() -> SalidaToken {
        SalidaToken {
            bufer: [SecBuffer::nuevo(SECBUFFER_TOKEN, 0, std::ptr::null_mut())],
        }
    }

    /// Los bytes que dejó SChannel (vacío si no dejó nada).
    pub(super) fn bytes(&self) -> &[u8] {
        let [b] = &self.bufer;
        if b.datos.is_null() || b.tamano == 0 {
            return &[];
        }
        // SAFETY: con `ISC_REQ_ALLOCATE_MEMORY`, SChannel reservó `tamano` bytes en `datos` y
        // siguen siendo nuestros hasta `FreeContextBuffer` (en `Drop`); la vida del préstamo
        // está atada a `self`.
        unsafe { std::slice::from_raw_parts(b.datos.cast::<u8>(), b.tamano as usize) }
    }
}

impl Drop for SalidaToken {
    fn drop(&mut self) {
        let [b] = &mut self.bufer;
        if !b.datos.is_null() {
            // SAFETY: el puntero lo reservó SChannel para este búfer y nadie más lo libera.
            unsafe {
                FreeContextBuffer(b.datos);
            }
            b.datos = std::ptr::null_mut();
        }
    }
}
