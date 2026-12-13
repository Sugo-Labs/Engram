//! Módulos PTX cargados y sus núcleos: carga con el registro del compilador, búsqueda de cada
//! núcleo con su firma, atributos y lanzamiento con los argumentos comprobados contra la firma
//! ([`Arg`]). Parte del envoltorio seguro de `controlador` (ver allí el diseño y la invariante
//! común de los bloques `unsafe`).

#![expect(
    unsafe_code,
    reason = "frontera con la API del controlador NVIDIA: carga de módulos PTX y lanzamiento de núcleos con punteros crudos comprobados contra su firma"
)]

use super::super::carga::{Manejador, PunteroVideo};
use super::super::ptx::{Firma, ModuloPtx, TipoParam};
use super::bufer::{Bufer, Elemento};
use super::{error_cuda, salida, Contexto, EXITO};
use crate::error::ErrorGpu;
use std::ffi::{c_int, c_void, CStr, CString};
use std::marker::PhantomData;
use std::sync::Arc;

// Valores de enumeraciones de `cuda.h` (CUDA 13.3; los mismos desde 11.0).
const CU_JIT_ERROR_LOG_BUFFER: c_int = 5;
const CU_JIT_ERROR_LOG_BUFFER_SIZE_BYTES: c_int = 6;

/// Bytes del registro de errores del compilador de PTX: sobra para un error y, si se queda
/// corto, el controlador lo trunca (con su terminador).
const TAMANO_REGISTRO: usize = 8 * 1024;

/// Módulo PTX cargado (traducido por el controlador a la gráfica concreta), con la firma de cada
/// núcleo que declara.
pub struct Modulo {
    contexto: Arc<Contexto>,
    manejador: Manejador,
    firmas: Vec<Firma>,
}

// SAFETY: el manejador del módulo es del contexto, no del hilo; con el contexto fijado,
// `cuModuleGetFunction` se admite desde cualquier hilo y en paralelo, y la descarga ocurre una
// sola vez, en `Drop`, cuando ya no queda ninguna `Funcion` (cada una guarda un `Arc<Modulo>`).
unsafe impl Send for Modulo {}
// SAFETY: ver `Send`; con `&Modulo` solo se buscan funciones.
unsafe impl Sync for Modulo {}

impl Modulo {
    /// Carga el módulo emitido por [`modulo`](crate::inferencia::gpu::ptx::modulo). Si el controlador lo rechaza, el
    /// error lleva el registro de su compilador ([`ErrorGpu::PtxRechazado`]), para el log.
    ///
    /// # Errors
    ///
    /// [`ErrorGpu::PtxRechazado`] si el controlador rechaza el módulo; [`ErrorGpu`] si falla su
    /// carga.
    pub fn cargar(contexto: &Arc<Contexto>, ptx: &ModuloPtx) -> Result<Arc<Modulo>, ErrorGpu> {
        let texto = CString::new(ptx.texto.as_str())
            .map_err(|_| ErrorGpu::uso("el texto PTX contiene un carácter nulo".to_string()))?;
        contexto.fijar()?;
        let mut registro = vec![0u8; TAMANO_REGISTRO];
        let mut opciones = [CU_JIT_ERROR_LOG_BUFFER, CU_JIT_ERROR_LOG_BUFFER_SIZE_BYTES];
        // El tamaño viaja en el propio hueco del puntero, como pide la API (`unsigned int`).
        let mut valores: [*mut c_void; 2] = [
            registro.as_mut_ptr().cast(),
            std::ptr::without_provenance_mut(TAMANO_REGISTRO),
        ];
        let mut manejador: Manejador = std::ptr::null_mut();
        // SAFETY: `texto` es el PTX terminado en cero, vivo durante la llamada; `opciones` y
        // `valores` tienen las 2 entradas declaradas y `registro` mide lo que dice la segunda
        // opción, así que el controlador escribe dentro. Con el contexto fijado, el módulo queda
        // en él.
        let r = unsafe {
            (contexto.api.cu_module_load_data_ex)(
                &mut manejador,
                texto.as_ptr().cast(),
                2,
                opciones.as_mut_ptr(),
                valores.as_mut_ptr(),
            )
        };
        if r != EXITO {
            let registro = match CStr::from_bytes_until_nul(&registro) {
                Ok(c) => c.to_string_lossy().into_owned(),
                Err(_) => String::from_utf8_lossy(&registro).into_owned(),
            };
            return Err(ErrorGpu::PtxRechazado {
                error: error_cuda(contexto.api, r, "cuModuleLoadDataEx"),
                registro,
            });
        }
        Ok(Arc::new(Modulo {
            contexto: Arc::clone(contexto),
            manejador,
            firmas: ptx.firmas.clone(),
        }))
    }

    /// Núcleo `nombre` con su firma. Un nombre que el módulo no declara es [`ErrorGpu::Uso`].
    ///
    /// # Errors
    ///
    /// [`ErrorGpu::Uso`] si el módulo no declara ese núcleo; [`ErrorGpu`] si el controlador falla.
    pub fn funcion(self: &Arc<Self>, nombre: &str) -> Result<Funcion, ErrorGpu> {
        let firma = self
            .firmas
            .iter()
            .find(|f| f.nombre == nombre)
            .cloned()
            .ok_or_else(|| ErrorGpu::uso(format!("el módulo no declara el núcleo `{nombre}`")))?;
        let c = CString::new(nombre).map_err(|_| {
            ErrorGpu::uso(format!("nombre de núcleo con un carácter nulo: {nombre:?}"))
        })?;
        self.contexto.fijar()?;
        let mut manejador: Manejador = std::ptr::null_mut();
        // SAFETY: `manejador` es local, `self.manejador` es un módulo cargado y vivo (lo retiene
        // `self`) y `c` es una cadena terminada en cero viva durante la llamada.
        let r = unsafe {
            (self.contexto.api.cu_module_get_function)(&mut manejador, self.manejador, c.as_ptr())
        };
        self.contexto.comprobar(r, "cuModuleGetFunction")?;
        Ok(Funcion {
            modulo: Arc::clone(self),
            manejador,
            firma,
        })
    }
}

impl Drop for Modulo {
    fn drop(&mut self) {
        let modulo = self.manejador;
        self.contexto.liberar(|api| {
            // SAFETY: `modulo` se cargó en este contexto (ya fijado), no queda ninguna `Funcion`
            // suya (guardan un `Arc` del módulo) y se descarga una sola vez.
            unsafe { (api.cu_module_unload)(modulo) }
        });
    }
}

/// Atributos de un núcleo que se consultan (enumeración `CUfunction_attribute`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AtributoFuncion {
    /// Registros por hilo (4).
    Registros,
    /// Memoria local por hilo, en bytes (3): distinta de cero es derrame de registros.
    MemoriaLocal,
    /// Memoria compartida dinámica máxima que admite el núcleo, en bytes (8).
    CompartidaDinamicaMaxima,
}

impl AtributoFuncion {
    fn codigo(self) -> c_int {
        match self {
            Self::MemoriaLocal => 3,
            Self::Registros => 4,
            Self::CompartidaDinamicaMaxima => 8,
        }
    }
}

/// Un núcleo del módulo, con su firma. Guarda el módulo vivo.
pub struct Funcion {
    modulo: Arc<Modulo>,
    manejador: Manejador,
    firma: Firma,
}

// SAFETY: el manejador del núcleo es del módulo, no del hilo, y es inmutable; el controlador
// admite consultarlo y lanzarlo desde varios hilos a la vez (cada lanzamiento copia sus
// argumentos al llamar). El `Arc<Modulo>` impide que el módulo se descargue antes.
unsafe impl Send for Funcion {}
// SAFETY: ver `Send`.
unsafe impl Sync for Funcion {}

impl Funcion {
    fn contexto(&self) -> &Contexto {
        &self.modulo.contexto
    }

    /// Valor de un atributo del núcleo traducido (registros y derrame, para el estado y las
    /// pruebas).
    ///
    /// # Errors
    ///
    /// [`ErrorGpu`] si el controlador rechaza la consulta del atributo.
    pub fn atributo(&self, atributo: AtributoFuncion) -> Result<i32, ErrorGpu> {
        let contexto = self.contexto();
        contexto.fijar()?;
        salida(contexto.api, "cuFuncGetAttribute", |v| {
            // SAFETY: `v` apunta a un `c_int` local vivo y `self.manejador` es un núcleo de un
            // módulo vivo de este contexto, ya fijado.
            unsafe { (contexto.api.cu_func_get_attribute)(v, atributo.codigo(), self.manejador) }
        })
    }

    /// Permite al núcleo hasta `bytes` de memoria compartida dinámica (más de 48 KB exige
    /// pedirlo así).
    ///
    /// # Errors
    ///
    /// [`ErrorGpu`] si el controlador rechaza el atributo (por ejemplo, más memoria de la que
    /// admite la gráfica).
    pub fn permitir_compartida_dinamica(&self, bytes: u32) -> Result<(), ErrorGpu> {
        let valor = c_int::try_from(bytes).map_err(|_| {
            ErrorGpu::uso(format!(
                "{bytes} bytes de memoria compartida no caben en un int"
            ))
        })?;
        let contexto = self.contexto();
        contexto.fijar()?;
        // SAFETY: `self.manejador` es un núcleo de un módulo vivo de este contexto, ya fijado; el
        // atributo es un `CUfunction_attribute` de `cuda.h` y un valor fuera de rango da error.
        let r = unsafe {
            (contexto.api.cu_func_set_attribute)(
                self.manejador,
                AtributoFuncion::CompartidaDinamicaMaxima.codigo(),
                valor,
            )
        };
        contexto.comprobar(r, "cuFuncSetAttribute")
    }

    /// Lanza el núcleo en la cola nula: `rejilla` bloques de `hilos` hilos (una dimensión) con
    /// `compartida` bytes de memoria compartida dinámica. Es ASÍNCRONO: el resultado se ve al
    /// sincronizar o al bajar un búfer.
    ///
    /// Antes de llamar al controlador comprueba los argumentos contra la firma
    /// ([`ErrorGpu::Uso`] si no casan). Las formas (que M, N y K cuadren con los búferes) las
    /// valida quien lanza, que es quien las conoce.
    ///
    /// # Errors
    ///
    /// [`ErrorGpu::Uso`] si los argumentos no casan con la firma del núcleo; [`ErrorGpu`] si el
    /// controlador rechaza el lanzamiento.
    pub fn lanzar(
        &self,
        rejilla: [u32; 3],
        hilos: u32,
        compartida: u32,
        args: &[Arg<'_>],
    ) -> Result<(), ErrorGpu> {
        let contexto = self.contexto();
        comprobar_firma(&self.firma, contexto.manejador, args)?;
        // Una ranura por argumento con el tamaño EXACTO de su parámetro (u64 o u32): el
        // controlador copia de cada puntero tantos bytes como declara el núcleo. El vector no se
        // toca después de tomar los punteros, así que no se mueve.
        let mut valores: Vec<Valor> = args.iter().map(|a| a.valor).collect();
        let mut punteros: Vec<*mut c_void> = valores
            .iter_mut()
            .map(|v| match v {
                Valor::Bufer { puntero, .. } => (puntero as *mut PunteroVideo).cast(),
                Valor::U32(n) => (n as *mut u32).cast(),
            })
            .collect();
        contexto.fijar()?;
        // SAFETY: `self.manejador` es un núcleo vivo de este contexto, ya fijado. `punteros`
        // tiene una entrada por parámetro (comprobado contra la firma) y cada una apunta a una
        // ranura viva del tipo y tamaño del parámetro; los punteros a memoria de vídeo son
        // búferes vivos de este mismo contexto (los presta `Arg` durante la llamada). Cola nula
        // y sin `extra`.
        let r = unsafe {
            (contexto.api.cu_launch_kernel)(
                self.manejador,
                rejilla[0],
                rejilla[1],
                rejilla[2],
                hilos,
                1,
                1,
                compartida,
                std::ptr::null_mut(),
                punteros.as_mut_ptr(),
                std::ptr::null_mut(),
            )
        };
        contexto.comprobar(r, "cuLaunchKernel")
    }
}

/// Comprueba número, tipo y contexto de los argumentos frente a la firma del núcleo.
pub(in super::super) fn comprobar_firma(
    firma: &Firma,
    contexto: Manejador,
    args: &[Arg<'_>],
) -> Result<(), ErrorGpu> {
    if args.len() != firma.parametros.len() {
        return Err(ErrorGpu::uso(format!(
            "`{}` recibe {} argumentos y se le pasan {}",
            firma.nombre,
            firma.parametros.len(),
            args.len()
        )));
    }
    for (i, ((nombre, tipo), arg)) in firma.parametros.iter().zip(args).enumerate() {
        let fallo = match (tipo, arg.valor) {
            (TipoParam::U64, Valor::Bufer { contexto: c, .. }) if c == contexto => continue,
            (TipoParam::U32, Valor::U32(_)) => continue,
            (TipoParam::U64, Valor::Bufer { .. }) => "es un búfer de otro contexto",
            (TipoParam::U64, Valor::U32(_)) => "debe ser un búfer y es un entero",
            (TipoParam::U32, Valor::Bufer { .. }) => "debe ser un entero y es un búfer",
        };
        return Err(ErrorGpu::uso(format!(
            "argumento {i} (`{nombre}`) de `{}`: {fallo}",
            firma.nombre
        )));
    }
    Ok(())
}

/// Argumento de un lanzamiento: un búfer vivo (prestado durante la llamada) o un entero.
#[derive(Clone, Copy)]
pub struct Arg<'a> {
    valor: Valor,
    _prestamo: PhantomData<&'a ()>,
}

#[derive(Clone, Copy)]
enum Valor {
    Bufer {
        puntero: PunteroVideo,
        contexto: Manejador,
    },
    U32(u32),
}

impl<'a> Arg<'a> {
    /// Un búfer de vídeo. El préstamo impide soltarlo antes de que el lanzamiento lo copie.
    pub fn bufer<T: Elemento>(b: &'a Bufer<T>) -> Self {
        Arg {
            valor: Valor::Bufer {
                puntero: b.puntero(),
                contexto: b.contexto_crudo(),
            },
            _prestamo: PhantomData,
        }
    }

    /// Un entero de 32 bits.
    pub fn u32(valor: u32) -> Self {
        Arg {
            valor: Valor::U32(valor),
            _prestamo: PhantomData,
        }
    }
}
