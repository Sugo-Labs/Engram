//! Carga en marcha de la biblioteca del controlador NVIDIA y resolución de sus funciones: es lo
//! único que este fichero hace, sin lógica de CUDA (esa vive en `controlador/`).
//!
//! Por qué en marcha y no enlazada al compilar (decisión 1 del dueño): el motor debe arrancar en
//! cualquier máquina, tenga o no NVIDIA, y usar el controlador que ya trae el usuario, sin CUDA
//! Toolkit. Si la biblioteca no está, [`abrir`] devuelve un error tipado y el reranker se queda
//! en el procesador.
//!
//! Abrir la biblioteca y buscar símbolos es de [`crate::biblioteca`], el dueño común de la carga
//! dinámica (solo en `System32` en Windows; `RTLD_NOW | RTLD_LOCAL` en POSIX; nunca se cierra).
//! Lo propio de la GPU (defecto del prototipo, que usaba `LoadLibraryA` con el nombre a secas):
//! - Windows: `nvcuda.dll`, que el controlador instala en la carpeta del sistema.
//! - Linux: `libcuda.so.1`. El nombre versionado es el que instala el controlador (el
//!   `libcuda.so` sin versión solo lo trae el kit de desarrollo). Exige un ejecutable enlazado
//!   con glibc (G-8).
//! - macOS: no se llega aquí (lo corta `controlador/`, §4.5), pero compila con la rama POSIX.
//!
//! `unsafe` aquí (cada bloque con su `SAFETY`): convertir las direcciones de los símbolos a
//! punteros a función con la firma de `cuda.h`.

#![expect(
    unsafe_code,
    reason = "frontera con el controlador NVIDIA: abre la biblioteca en marcha y convierte direcciones de símbolos en punteros a función de C"
)]

use crate::biblioteca::Biblioteca;
use crate::error::ErrorGpu;
use std::ffi::{c_char, c_int, c_uint, c_void, CString};

/// Biblioteca del controlador de NVIDIA en esta plataforma.
#[cfg(windows)]
pub(super) const BIBLIOTECA: &str = "nvcuda.dll";
/// Biblioteca del controlador de NVIDIA en esta plataforma.
#[cfg(not(windows))]
pub(super) const BIBLIOTECA: &str = "libcuda.so.1";

/// `CUresult`: enumeración de C, del tamaño de un `int`.
pub(super) type CuResultado = c_int;
/// `CUdevice`: ordinal de dispositivo (`int`).
pub(super) type CuDispositivo = c_int;
/// `CUdeviceptr`: dirección en memoria de vídeo (`unsigned long long` en 64 bits).
pub(super) type PunteroVideo = u64;
/// Manejador opaco del controlador (`CUcontext`, `CUmodule`, `CUfunction`, `CUstream`): punteros
/// a estructuras que solo el controlador conoce.
pub(super) type Manejador = *mut c_void;

// `cuda.h` define `CUdeviceptr` como `unsigned int` en plataformas de 32 bits: ahí las firmas de
// abajo no serían las del controlador. El motor solo se distribuye en 64 bits; esto lo garantiza.
const _: () = assert!(
    usize::BITS == 64,
    "la capa del controlador NVIDIA solo admite plataformas de 64 bits"
);

/// Declara la tabla de funciones del controlador y su resolución por nombre. Una sola lista:
/// no se puede declarar una función sin resolverla, ni resolverla con otra firma.
macro_rules! api {
    ($( $campo:ident = $simbolo:literal : fn($($t:ty),*); )*) => {
        /// Funciones del controlador, resueltas por nombre. Solo punteros a función: es `Send` y
        /// `Sync` por sí sola y vive en un `static` del proceso (`controlador/`).
        pub(super) struct Api {
            $( pub(super) $campo: unsafe extern "system" fn($($t),*) -> CuResultado, )*
        }

        impl Api {
            /// Resuelve todas las funciones; la primera que falte da
            /// [`ErrorGpu::SimboloAusente`] (controlador anterior a CUDA 11.0).
            fn resolver(biblioteca: &Biblioteca) -> Result<Api, ErrorGpu> {
                Ok(Api { $( $campo: {
                    let direccion = buscar(biblioteca, $simbolo)?;
                    // SAFETY: `direccion` no es nula y es la función que la biblioteca del
                    // controlador exporta con ese nombre. Los nombres son los símbolos REALES de
                    // `cuda.h` (con `_v2` donde la cabecera hace `#define cuX cuX_v2`, y sin los
                    // sufijos `_ptds`/`_ptsz` porque el motor usa la cola nula clásica), y cada
                    // firma de la lista calca la de la cabecera: `CUresult` e `int` y los enums
                    // como `c_int`, `unsigned int` como `c_uint`, `size_t` como `usize`,
                    // `CUdeviceptr` como `u64` (64 bits, ver arriba), `unsigned char` como `u8` y
                    // los manejadores como punteros. `CUDAAPI` es `__stdcall` en Windows y la
                    // convención de C en el resto, que es exactamente `extern "system"`. Un
                    // puntero a función y uno de datos miden lo mismo en estas plataformas.
                    unsafe {
                        std::mem::transmute::<
                            *mut c_void,
                            unsafe extern "system" fn($($t),*) -> CuResultado,
                        >(direccion)
                    }
                }, )* })
            }
        }
    };
}

// Las 26 funciones de §5.2 de la especificación, con la firma de `cuda.h` (CUDA 13.3, que
// conserva las de 11.0 para estos símbolos).
api! {
    cu_init = "cuInit": fn(c_uint);
    cu_driver_get_version = "cuDriverGetVersion": fn(*mut c_int);
    cu_device_get_count = "cuDeviceGetCount": fn(*mut c_int);
    cu_device_get = "cuDeviceGet": fn(*mut CuDispositivo, c_int);
    cu_device_get_name = "cuDeviceGetName": fn(*mut c_char, c_int, CuDispositivo);
    cu_device_get_attribute = "cuDeviceGetAttribute": fn(*mut c_int, c_int, CuDispositivo);
    cu_device_total_mem = "cuDeviceTotalMem_v2": fn(*mut usize, CuDispositivo);
    cu_device_primary_ctx_set_flags = "cuDevicePrimaryCtxSetFlags_v2": fn(CuDispositivo, c_uint);
    cu_device_primary_ctx_retain = "cuDevicePrimaryCtxRetain": fn(*mut Manejador, CuDispositivo);
    cu_device_primary_ctx_release = "cuDevicePrimaryCtxRelease_v2": fn(CuDispositivo);
    cu_ctx_set_current = "cuCtxSetCurrent": fn(Manejador);
    cu_ctx_synchronize = "cuCtxSynchronize": fn();
    cu_module_load_data_ex = "cuModuleLoadDataEx":
        fn(*mut Manejador, *const c_void, c_uint, *mut c_int, *mut *mut c_void);
    cu_module_unload = "cuModuleUnload": fn(Manejador);
    cu_module_get_function = "cuModuleGetFunction": fn(*mut Manejador, Manejador, *const c_char);
    cu_func_set_attribute = "cuFuncSetAttribute": fn(Manejador, c_int, c_int);
    cu_func_get_attribute = "cuFuncGetAttribute": fn(*mut c_int, c_int, Manejador);
    cu_mem_alloc = "cuMemAlloc_v2": fn(*mut PunteroVideo, usize);
    cu_mem_free = "cuMemFree_v2": fn(PunteroVideo);
    cu_memcpy_htod = "cuMemcpyHtoD_v2": fn(PunteroVideo, *const c_void, usize);
    cu_memcpy_dtoh = "cuMemcpyDtoH_v2": fn(*mut c_void, PunteroVideo, usize);
    cu_memset_d8 = "cuMemsetD8_v2": fn(PunteroVideo, u8, usize);
    cu_mem_get_info = "cuMemGetInfo_v2": fn(*mut usize, *mut usize);
    cu_launch_kernel = "cuLaunchKernel": fn(
        Manejador, c_uint, c_uint, c_uint, c_uint, c_uint, c_uint, c_uint, Manejador,
        *mut *mut c_void, *mut *mut c_void
    );
    cu_get_error_string = "cuGetErrorString": fn(CuResultado, *mut *const c_char);
    cu_get_error_name = "cuGetErrorName": fn(CuResultado, *mut *const c_char);
}

/// Abre la biblioteca `nombre` y resuelve las funciones. El nombre llega como argumento para que
/// las pruebas comprueben el fallo limpio con uno inexistente; el producto pasa [`BIBLIOTECA`].
pub(super) fn abrir(nombre: &str) -> Result<Api, ErrorGpu> {
    let biblioteca =
        crate::biblioteca::abrir(nombre).map_err(|detalle| ErrorGpu::SinControlador { detalle })?;
    Api::resolver(&biblioteca)
}

/// Dirección de un símbolo, o [`ErrorGpu::SimboloAusente`].
fn buscar(biblioteca: &Biblioteca, simbolo: &'static str) -> Result<*mut c_void, ErrorGpu> {
    let ausente = ErrorGpu::SimboloAusente { simbolo };
    let nombre = CString::new(simbolo).map_err(|_| ausente.clone())?;
    let direccion = biblioteca.simbolo(&nombre);
    if direccion.is_null() {
        Err(ausente)
    } else {
        Ok(direccion)
    }
}
