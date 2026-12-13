//! Envoltorio seguro de la API del controlador NVIDIA: inicio único por proceso, sondeo de las
//! gráficas (§4.3), contexto primario con espera bloqueante, módulos PTX con la firma de cada
//! núcleo, búferes de vídeo tipados y lanzamientos comprobados.
//!
//! Cómo impide el diseño los defectos del prototipo (por tipos, no por disciplina):
//! - Ningún manejador crudo sale de aquí. Toda llamada al controlador la hace un método del
//!   recurso dueño, que FIJA antes su contexto (`cuCtxSetCurrent`): un recurso no se puede usar
//!   ni soltar con otro contexto actual, en el hilo que sea.
//! - [`Bufer`] y [`Modulo`] guardan un `Arc<Contexto>` y [`Funcion`] un `Arc<Modulo>`: el
//!   contexto vive mientras viva cualquier recurso, se suelten en el orden que se suelten, y un
//!   núcleo no puede lanzarse con su módulo descargado. Cada `Drop` fija el contexto, espera el
//!   trabajo en vuelo y libera; un fallo ahí no se propaga (es `Drop`) pero se cuenta en
//!   [`fallos_al_liberar`].
//! - Cada recurso toma posesión de lo reservado en cuanto el controlador lo entrega: si un paso
//!   posterior de su construcción falla (la puesta a cero de un búfer), su `Drop` lo devuelve.
//! - [`Funcion::lanzar`] solo acepta [`Arg`], que se construye desde un `&Bufer` vivo o un
//!   entero, y lo compara con la firma que dio el emisor: número, tipo y contexto de cada
//!   argumento. Un desajuste es [`ErrorGpu::Uso`] antes de tocar el controlador.
//! - [`Bufer::subir`] y [`Bufer::bajar`] comprueban límites y devuelven error (el prototipo usaba
//!   `assert!`). Solo admiten tipos [`Elemento`], en los que TODO patrón de bits es válido: lo
//!   que la gráfica escriba, sea lo que sea, no puede producir un valor inválido en el
//!   procesador.
//! - Los errores que dejan el proceso inservible (G-7) salen marcados (`ErrorCuda::pegajoso`).
//!
//! Hilos (§5.5): todos los tipos son `Send + Sync` (ver cada uno). La API del controlador admite
//! llamadas desde varios hilos y un contexto puede estar fijado en varios a la vez; el turno del
//! reranker ya serializa las puntuaciones. Un contexto, la cola nula.
//!
//! `unsafe`: cada llamada al controlador y los punteros crudos de copias y argumentos, cada
//! bloque con su `SAFETY`. Invariante común: los manejadores que se pasan son los que el propio
//! tipo obtuvo del controlador y conserva vivos, y los punteros de salida apuntan a variables
//! locales vivas durante la llamada.
//!
//! Organización por responsabilidad (la frontera del `unsafe` es el directorio entero):
//! - este fichero: inicio único, errores, sondeo de las gráficas y [`Contexto`];
//! - `modulo`: [`Modulo`], [`Funcion`] y sus argumentos ([`Arg`]), con la comprobación de firma;
//! - `bufer`: [`Bufer`] y los tipos que admite ([`Elemento`]).
//!
//! Puerta pública: [`sondear`], [`Contexto`], [`Modulo`], [`Funcion`], [`AtributoFuncion`],
//! [`Bufer`], [`Elemento`], [`Arg`] y [`fallos_al_liberar`].

#![expect(
    unsafe_code,
    reason = "frontera con la API del controlador NVIDIA: cada llamada FFI y los punteros crudos viven aquí tras tipos que los protegen"
)]

mod bufer;
mod modulo;
pub use bufer::{Bufer, Elemento};
#[cfg(test)]
pub(super) use modulo::comprobar_firma;
pub use modulo::{Arg, AtributoFuncion, Funcion, Modulo};

use super::carga::{self, Api, CuDispositivo, CuResultado, Manejador};
use crate::error::{ErrorCuda, ErrorGpu};
use crate::inferencia::dispositivo::{DispositivoCuda, Plataforma, Sondeo, CONTROLADOR_MINIMO};
use std::ffi::{c_char, c_int, c_uint, CStr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

/// `CUDA_SUCCESS`.
const EXITO: CuResultado = 0;

// Valores de enumeraciones de `cuda.h` (CUDA 13.3; los mismos desde 11.0).
/// `CU_CTX_SCHED_BLOCKING_SYNC`: el hilo duerme mientras espera a la gráfica.
const CU_CTX_SCHED_BLOCKING_SYNC: c_uint = 0x04;
const ATRIBUTO_MULTIPROCESADORES: c_int = 16;
const ATRIBUTO_INTEGRADA: c_int = 18;
const ATRIBUTO_MODO_COMPUTO: c_int = 20;
const ATRIBUTO_CAPACIDAD_MAYOR: c_int = 75;
const ATRIBUTO_CAPACIDAD_MENOR: c_int = 76;

/// Bytes para el nombre de la gráfica (`cuDeviceGetName` trunca y termina en cero).
const TAMANO_NOMBRE: usize = 256;

/// Códigos `CUresult` que dejan el proceso inservible para CUDA: [`ErrorCuda::pegajoso`].
///
/// Fuente: la cabecera oficial `cuda.h` del CUDA Toolkit 13.3 (enumeración `CUresult`), valores
/// y textos. Entran los que según la cabecera «dejan el proceso en estado inconsistente» y hay
/// que «terminarlo y relanzarlo» (226, 700, 702, 714-719, 721, 810, y 911 en su caso asíncrono,
/// que no se distingue del síncrono por el código), más, por prudencia: 710 (aserción en la
/// gráfica: el contexto debe destruirse, y el primario es compartido), 214 y 220 (ECC y NVLink
/// no corregibles: avería de hardware), 4 (el controlador se está cerrando) y 999 (error
/// interno desconocido). Un código que el propio controlador no sepa nombrar también se trata
/// como pegajoso. Una prueba con GPU comprueba que el controlador instalado da estos nombres.
pub(super) const ERRORES_PEGAJOSOS: [(&str, CuResultado); 17] = [
    ("CUDA_ERROR_DEINITIALIZED", 4),
    ("CUDA_ERROR_ECC_UNCORRECTABLE", 214),
    ("CUDA_ERROR_NVLINK_UNCORRECTABLE", 220),
    ("CUDA_ERROR_CONTAINED", 226),
    ("CUDA_ERROR_ILLEGAL_ADDRESS", 700),
    ("CUDA_ERROR_LAUNCH_TIMEOUT", 702),
    ("CUDA_ERROR_ASSERT", 710),
    ("CUDA_ERROR_HARDWARE_STACK_ERROR", 714),
    ("CUDA_ERROR_ILLEGAL_INSTRUCTION", 715),
    ("CUDA_ERROR_MISALIGNED_ADDRESS", 716),
    ("CUDA_ERROR_INVALID_ADDRESS_SPACE", 717),
    ("CUDA_ERROR_INVALID_PC", 718),
    ("CUDA_ERROR_LAUNCH_FAILED", 719),
    ("CUDA_ERROR_TENSOR_MEMORY_LEAK", 721),
    ("CUDA_ERROR_MPS_CLIENT_TERMINATED", 810),
    ("CUDA_ERROR_EXTERNAL_DEVICE", 911),
    ("CUDA_ERROR_UNKNOWN", 999),
];

/// Liberaciones fallidas en `Drop` en este proceso (§5.4: no se propagan, se cuentan).
static FALLOS_AL_LIBERAR: AtomicU64 = AtomicU64::new(0);

/// Liberaciones de recursos de la GPU que han fallado en este proceso. Para el estado: un valor
/// distinto de cero es memoria de vídeo que el controlador solo recupera al reiniciarse el
/// contexto (al soltar el último recurso) o el proceso. Lo enseña `health` (comprobación `motor`).
pub fn fallos_al_liberar() -> u64 {
    FALLOS_AL_LIBERAR.load(Ordering::Relaxed)
}

fn anotar_fallo_al_liberar() {
    FALLOS_AL_LIBERAR.fetch_add(1, Ordering::Relaxed);
}

/// El código deja el proceso inservible para CUDA (ver [`ERRORES_PEGAJOSOS`]).
pub(super) fn es_pegajoso(codigo: CuResultado) -> bool {
    ERRORES_PEGAJOSOS.iter().any(|(_, c)| *c == codigo)
}

/// La API del controlador, abierta e iniciada UNA vez por proceso (§4.3, pasos 1 a 4).
///
/// El resultado, también el fallo, se guarda para todo el proceso: un `cuInit` fallido (por
/// ejemplo, tras actualizar el controlador sin reiniciar) devuelve el mismo error en cada
/// intento hasta relanzar el proceso, y la biblioteca no aparece sola a mitad de vida.
pub(super) fn api() -> Result<&'static Api, ErrorGpu> {
    static API: OnceLock<Result<Api, ErrorGpu>> = OnceLock::new();
    API.get_or_init(iniciar).as_ref().map_err(Clone::clone)
}

fn iniciar() -> Result<Api, ErrorGpu> {
    // §4.5: no hay controlador NVIDIA para macOS actual; no se intenta cargar nada.
    if Plataforma::actual() == Plataforma::MacOs {
        return Err(ErrorGpu::SinControlador {
            detalle: "macOS: sin GPU NVIDIA".to_string(),
        });
    }
    let api = carga::abrir(carga::BIBLIOTECA)?;
    // SAFETY: `cuInit` exige 0 en las banderas, no exige nada previo y admite repetirse (si otra
    // biblioteca del proceso ya lo hizo, no pasa nada).
    comprobar(&api, unsafe { (api.cu_init)(0) }, "cuInit")?;
    Ok(api)
}

/// Nombre o descripción de un código según el controlador (`cuGetErrorName` o
/// `cuGetErrorString`); `None` si no lo reconoce.
fn texto_del_controlador(
    funcion: unsafe extern "system" fn(CuResultado, *mut *const c_char) -> CuResultado,
    codigo: CuResultado,
) -> Option<String> {
    let mut texto: *const c_char = std::ptr::null();
    // SAFETY: `texto` es una variable local viva. Con éxito, el controlador apunta a una cadena
    // estática terminada en cero que vive tanto como la biblioteca, que no se cierra nunca; se
    // copia en el acto. Si no reconoce el código devuelve error y deja el puntero nulo.
    unsafe {
        (funcion(codigo, &mut texto) == EXITO && !texto.is_null())
            .then(|| CStr::from_ptr(texto).to_string_lossy().into_owned())
    }
}

/// Error tipado de un código distinto de éxito.
pub(super) fn error_cuda(api: &Api, codigo: CuResultado, llamada: &'static str) -> ErrorCuda {
    let nombre = texto_del_controlador(api.cu_get_error_name, codigo);
    ErrorCuda {
        llamada,
        codigo,
        // Un código que ni el controlador sabe nombrar: no se puede saber en qué estado queda
        // el proceso, así que se trata como pegajoso (desactivar la GPU es lo seguro).
        pegajoso: nombre.is_none() || es_pegajoso(codigo),
        nombre: nombre.unwrap_or_else(|| format!("CUresult {codigo}")),
        descripcion: texto_del_controlador(api.cu_get_error_string, codigo).unwrap_or_default(),
    }
}

fn comprobar(api: &Api, codigo: CuResultado, llamada: &'static str) -> Result<(), ErrorGpu> {
    if codigo == EXITO {
        Ok(())
    } else {
        Err(ErrorGpu::Cuda(error_cuda(api, codigo, llamada)))
    }
}

/// Lee un valor que el controlador escribe por un puntero de salida.
fn salida<T: Default>(
    api: &Api,
    llamada: &'static str,
    llamar: impl FnOnce(*mut T) -> CuResultado,
) -> Result<T, ErrorGpu> {
    let mut valor = T::default();
    comprobar(api, llamar(&mut valor), llamada)?;
    Ok(valor)
}

/// Sondeo del controlador y de las gráficas (§4.3, pasos 1 a 6), sin crear ningún contexto. Lo
/// que falle queda en `Sondeo::error` con el texto para el usuario; decidir es de
/// [`crate::inferencia::dispositivo::elegir`].
pub fn sondear() -> Sondeo {
    let mut sondeo = Sondeo::default();
    if let Err(e) = rellenar(&mut sondeo) {
        sondeo.error = Some(e.to_string());
    }
    sondeo
}

fn rellenar(sondeo: &mut Sondeo) -> Result<(), ErrorGpu> {
    let api = api()?;
    let version = salida(api, "cuDriverGetVersion", |v| {
        // SAFETY: `v` apunta a un `c_int` local vivo.
        unsafe { (api.cu_driver_get_version)(v) }
    })?;
    sondeo.version_controlador = Some(version);
    // Un controlador anterior al mínimo no se interroga más: `elegir` ya explica el motivo y no
    // se le hacen llamadas que quizá no entiende.
    if version < CONTROLADOR_MINIMO {
        return Ok(());
    }
    let cuantos = salida(api, "cuDeviceGetCount", |v| {
        // SAFETY: `v` apunta a un `c_int` local vivo.
        unsafe { (api.cu_device_get_count)(v) }
    })?;
    for indice in 0..cuantos {
        sondeo.dispositivos.push(describir(api, indice)?);
    }
    Ok(())
}

/// Manejador del dispositivo de ese ordinal.
fn dispositivo(api: &Api, indice: i32) -> Result<CuDispositivo, ErrorGpu> {
    salida(api, "cuDeviceGet", |d| {
        // SAFETY: `d` apunta a un `CUdevice` local vivo; un ordinal fuera de rango da error.
        unsafe { (api.cu_device_get)(d, indice) }
    })
}

fn describir(api: &Api, indice: i32) -> Result<DispositivoCuda, ErrorGpu> {
    let d = dispositivo(api, indice)?;
    let atributo = |a: c_int| {
        salida(api, "cuDeviceGetAttribute", |v| {
            // SAFETY: `v` apunta a un `c_int` local vivo, `d` salió de `cuDeviceGet` y `a` es un
            // `CUdevice_attribute` de `cuda.h`.
            unsafe { (api.cu_device_get_attribute)(v, a, d) }
        })
    };
    let mut nombre = [0u8; TAMANO_NOMBRE];
    // SAFETY: el búfer es local y mide lo que se declara; el controlador escribe como mucho
    // `TAMANO_NOMBRE` bytes, terminador incluido.
    let r =
        unsafe { (api.cu_device_get_name)(nombre.as_mut_ptr().cast(), TAMANO_NOMBRE as c_int, d) };
    comprobar(api, r, "cuDeviceGetName")?;
    let nombre = match CStr::from_bytes_until_nul(&nombre) {
        Ok(c) => c.to_string_lossy().into_owned(),
        Err(_) => String::from_utf8_lossy(&nombre).into_owned(),
    };
    let memoria_total = salida(api, "cuDeviceTotalMem_v2", |v| {
        // SAFETY: `v` apunta a un `usize` local vivo (`size_t`) y `d` salió de `cuDeviceGet`.
        unsafe { (api.cu_device_total_mem)(v, d) }
    })?;
    Ok(DispositivoCuda {
        indice,
        nombre,
        capacidad: (
            atributo(ATRIBUTO_CAPACIDAD_MAYOR)?,
            atributo(ATRIBUTO_CAPACIDAD_MENOR)?,
        ),
        multiprocesadores: atributo(ATRIBUTO_MULTIPROCESADORES)?,
        memoria_total,
        modo_computo: atributo(ATRIBUTO_MODO_COMPUTO)?,
        integrada: atributo(ATRIBUTO_INTEGRADA)? != 0,
    })
}

/// Contexto primario de una gráfica, retenido mientras viva (se comparte con `Arc`).
///
/// Por qué el primario y no uno propio: es el que comparten todas las bibliotecas del proceso y
/// el que el controlador reinicia solo al soltar la última referencia, lo que devuelve TODA su
/// memoria de vídeo (descarga por inactividad, §6.6).
pub struct Contexto {
    api: &'static Api,
    dispositivo: CuDispositivo,
    manejador: Manejador,
}

// SAFETY: `manejador` identifica un contexto del proceso, no del hilo: la API del controlador
// admite llamadas desde cualquier hilo y que un contexto esté fijado en varios a la vez (el
// contexto actual es estado POR HILO del controlador, por eso cada operación lo fija antes). El
// tipo no tiene mutabilidad interior y la referencia retenida se suelta una sola vez, en `Drop`,
// que con `Arc` corre cuando nadie más puede usarlo.
unsafe impl Send for Contexto {}
// SAFETY: ver `Send`; con `&Contexto` solo se fija el contexto en el hilo que llama y se hacen
// llamadas que el controlador admite en paralelo.
unsafe impl Sync for Contexto {}

impl Contexto {
    /// Retiene el contexto primario de la gráfica `indice` (el de [`DispositivoCuda::indice`]).
    ///
    /// Fija ANTES la espera bloqueante (`CU_CTX_SCHED_BLOCKING_SYNC`): por defecto el controlador
    /// puede tener un núcleo del procesador girando al 100 % mientras espera a la gráfica, y el
    /// demonio debe dejarlo libre. Cuesta unos microsegundos más de latencia por espera.
    ///
    /// # Errors
    ///
    /// [`ErrorGpu`] si no se encuentra la biblioteca del controlador, no existe la gráfica `indice`
    /// o el controlador no puede retener su contexto.
    pub fn abrir(indice: i32) -> Result<Arc<Contexto>, ErrorGpu> {
        let api = api()?;
        let dispositivo = dispositivo(api, indice)?;
        // SAFETY: `dispositivo` salió de `cuDeviceGet` y la bandera es un `CUctx_flags` válido.
        // La versión `_v2` admite cambiar las banderas con el primario ya activo.
        let r = unsafe {
            (api.cu_device_primary_ctx_set_flags)(dispositivo, CU_CTX_SCHED_BLOCKING_SYNC)
        };
        comprobar(api, r, "cuDevicePrimaryCtxSetFlags_v2")?;
        let mut manejador: Manejador = std::ptr::null_mut();
        // SAFETY: `manejador` es una variable local viva; `dispositivo` salió de `cuDeviceGet`.
        let r = unsafe { (api.cu_device_primary_ctx_retain)(&mut manejador, dispositivo) };
        comprobar(api, r, "cuDevicePrimaryCtxRetain")?;
        // Con éxito, el controlador entrega un contexto válido y una referencia que desde aquí
        // tiene dueño: se suelta en `Drop`.
        Ok(Arc::new(Contexto {
            api,
            dispositivo,
            manejador,
        }))
    }

    fn comprobar(&self, codigo: CuResultado, llamada: &'static str) -> Result<(), ErrorGpu> {
        comprobar(self.api, codigo, llamada)
    }

    /// Hace este contexto el actual del hilo que llama. TODA operación lo hace antes de tocar el
    /// controlador: el último recurso puede soltarse en cualquier hilo (`proveedor.rs`), y sin
    /// esto el prototipo liberaba memoria sin contexto y la perdía.
    fn fijar(&self) -> Result<(), ErrorGpu> {
        // SAFETY: `manejador` es el contexto que `self` retiene y sigue vivo mientras viva `self`.
        let r = unsafe { (self.api.cu_ctx_set_current)(self.manejador) };
        self.comprobar(r, "cuCtxSetCurrent")
    }

    /// Espera a que termine todo lo lanzado en este contexto (y devuelve el error de un
    /// lanzamiento asíncrono, si lo hubo).
    ///
    /// # Errors
    ///
    /// [`ErrorGpu`] si la sincronización falla o un lanzamiento asíncrono previo falló.
    pub fn sincronizar(&self) -> Result<(), ErrorGpu> {
        self.fijar()?;
        // SAFETY: sin argumentos; actúa sobre el contexto actual, que acaba de fijarse.
        let r = unsafe { (self.api.cu_ctx_synchronize)() };
        self.comprobar(r, "cuCtxSynchronize")
    }

    /// Memoria de vídeo `(libre, total)` en bytes, de toda la gráfica (incluye lo que ocupan
    /// otros procesos).
    ///
    /// # Errors
    ///
    /// [`ErrorGpu`] si el controlador no puede consultar la memoria.
    pub fn memoria(&self) -> Result<(usize, usize), ErrorGpu> {
        self.fijar()?;
        let (mut libre, mut total) = (0usize, 0usize);
        // SAFETY: los dos punteros apuntan a `usize` locales vivos (`size_t`).
        let r = unsafe { (self.api.cu_mem_get_info)(&mut libre, &mut total) };
        self.comprobar(r, "cuMemGetInfo_v2")?;
        Ok((libre, total))
    }

    /// Libera un recurso de este contexto desde un `Drop`: fija el contexto, espera el trabajo en
    /// vuelo (`cuMemFree` y `cuModuleUnload` no garantizan esperarlo) y llama a `liberar`. Si no
    /// se puede fijar NO toca el controlador: liberar con otro contexto actual es justo el
    /// defecto que se evita; la memoria vuelve al reiniciarse el contexto.
    fn liberar(&self, liberar: impl FnOnce(&Api) -> CuResultado) {
        if self.fijar().is_err() {
            anotar_fallo_al_liberar();
            return;
        }
        // SAFETY: sin argumentos; actúa sobre el contexto actual, que acaba de fijarse.
        let espera = unsafe { (self.api.cu_ctx_synchronize)() };
        let r = liberar(self.api);
        if espera != EXITO || r != EXITO {
            anotar_fallo_al_liberar();
        }
    }
}

impl Drop for Contexto {
    fn drop(&mut self) {
        // SAFETY: suelta la única referencia que tomó `abrir`, una sola vez. No hace falta fijar
        // el contexto (la llamada nombra el dispositivo). Todo recurso de este contexto guarda un
        // `Arc` suyo, así que aquí ya están liberados tras esperar su trabajo en vuelo.
        let r = unsafe { (self.api.cu_device_primary_ctx_release)(self.dispositivo) };
        if r != EXITO {
            anotar_fallo_al_liberar();
        }
    }
}
