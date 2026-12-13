//! Errores de la GPU NVIDIA: generación de PTX, llamadas al controlador y uso del envoltorio.
//!
//! Familia propia porque todo se degrada a la vía del procesador en vez de tumbar el demonio,
//! y `pegajoso` decide por CÓDIGO cuándo la GPU se desactiva hasta reiniciar.

use std::fmt;

/// Fallo al generar PTX para la GPU (`inferencia::gpu::ptx`).
///
/// Por qué un error y no un pánico: el emisor corre en el proceso del demonio al cargar el
/// reranker, y un fallo debe degradar a la vía del procesador, no tumbarlo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorPtx {
    /// El texto emitido incumple el contrato numérico (operación de reales sin `.rn`,
    /// instrucción aproximada, registro sin declarar...). Cada elemento es un incumplimiento.
    ContratoIncumplido(Vec<String>),
}

impl fmt::Display for ErrorPtx {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorPtx::ContratoIncumplido(fallos) => {
                write!(
                    f,
                    "el PTX emitido incumple el contrato: {}",
                    fallos.join("; ")
                )
            }
        }
    }
}

impl std::error::Error for ErrorPtx {}

/// Fallo de una llamada a la API del controlador NVIDIA (`inferencia::gpu`).
///
/// `pegajoso` es lo que decide la conducta (G-7): ciertos errores dejan el proceso inservible
/// para CUDA hasta reiniciarlo, y entonces la GPU debe desactivarse en vez de reintentarse en
/// cada recall. Se clasifica por el CÓDIGO, nunca por el texto, que es del controlador y
/// cambia entre versiones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorCuda {
    /// Función del controlador que falló, con el nombre que exporta (`cuMemAlloc_v2`...).
    pub llamada: &'static str,
    /// Código `CUresult`.
    pub codigo: i32,
    /// Nombre del código según el propio controlador (`cuGetErrorName`), o `CUresult N` si
    /// no lo reconoce.
    pub nombre: String,
    /// Descripción del controlador (`cuGetErrorString`), en inglés; vacía si no la da.
    pub descripcion: String,
    /// El proceso queda inservible para CUDA hasta reiniciarlo.
    pub pegajoso: bool,
}

impl fmt::Display for ErrorCuda {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {} ({})", self.llamada, self.nombre, self.codigo)?;
        if !self.descripcion.is_empty() {
            write!(f, ": {}", self.descripcion)?;
        }
        if self.pegajoso {
            write!(
                f,
                " [la GPU queda inservible en este proceso hasta reiniciarlo]"
            )?;
        }
        Ok(())
    }
}

impl std::error::Error for ErrorCuda {}

/// Fallo de la GPU NVIDIA (`inferencia::gpu`): carga del controlador, llamadas a su API y uso
/// incorrecto del envoltorio.
///
/// Por qué un error y no un pánico (como [`ErrorPtx`]): todo esto ocurre en el proceso del
/// demonio, y cualquier fallo debe degradar a la vía del procesador, no tumbarlo. Las tres
/// primeras variantes son el motivo que se enseña al usuario cuando la GPU no se usa.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorGpu {
    /// No hay biblioteca del controlador que abrir (no instalado, o plataforma sin NVIDIA).
    SinControlador {
        /// Qué biblioteca se intentó abrir y por qué falló.
        detalle: String,
    },
    /// La biblioteca no exporta una función que el motor necesita: controlador anterior a
    /// CUDA 11.0.
    SimboloAusente {
        /// Nombre del símbolo que falta.
        simbolo: &'static str,
    },
    /// Una llamada al controlador devolvió error.
    Cuda(ErrorCuda),
    /// El controlador rechazó el módulo PTX; `registro` es lo que escribió su compilador.
    PtxRechazado {
        /// Código que devolvió el controlador.
        error: ErrorCuda,
        /// Registro del compilador de PTX.
        registro: String,
    },
    /// Uso incorrecto detectado ANTES de llamar al controlador (copia fuera del búfer,
    /// argumentos que no casan con la firma del núcleo, núcleo que el módulo no declara...):
    /// llegar al controlador con eso sería un acceso fuera de límites en la gráfica, que
    /// además deja el proceso inservible.
    Uso {
        /// Qué uso incorrecto se detectó.
        detalle: String,
    },
    /// El emisor de PTX falló al generar el módulo: no se llega al controlador.
    Ptx(ErrorPtx),
    /// No cabe en la memoria de vídeo libre la pasada mínima (§6.4 de la especificación del
    /// reranker en GPU): `filas` es el tope que salía y `minimo` lo que hace falta.
    SinMemoriaDeVideo {
        /// Memoria de vídeo libre, en MiB.
        libre_mb: usize,
        /// Filas que salían como tope.
        filas: usize,
        /// Mínimo de filas que hace falta poder pasar.
        minimo: usize,
    },
}

impl ErrorGpu {
    /// Uso incorrecto de la GPU (formas que no cuadran, nombre de núcleo inexistente...).
    ///
    /// Único dueño de la construcción: había cuatro funciones `uso` privadas idénticas (controlador,
    /// operaciones, pesos y red del reranker) que podían divergir en el variante o el texto.
    pub fn uso(detalle: impl Into<String>) -> ErrorGpu {
        ErrorGpu::Uso {
            detalle: detalle.into(),
        }
    }

    /// El error deja el proceso inservible para CUDA hasta reiniciarlo (G-7).
    pub fn pegajoso(&self) -> bool {
        match self {
            ErrorGpu::Cuda(e) | ErrorGpu::PtxRechazado { error: e, .. } => e.pegajoso,
            ErrorGpu::SinControlador { .. }
            | ErrorGpu::SimboloAusente { .. }
            | ErrorGpu::Uso { .. }
            | ErrorGpu::Ptx(_)
            | ErrorGpu::SinMemoriaDeVideo { .. } => false,
        }
    }
}

impl fmt::Display for ErrorGpu {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorGpu::SinControlador { detalle } => {
                write!(f, "sin controlador NVIDIA ({detalle})")
            }
            ErrorGpu::SimboloAusente { simbolo } => write!(
                f,
                "controlador NVIDIA demasiado antiguo: no exporta {simbolo} (hace falta el de CUDA 11.0 o posterior)"
            ),
            ErrorGpu::Cuda(e) => write!(f, "{e}"),
            ErrorGpu::PtxRechazado { error, registro } => write!(
                f,
                "el controlador rechazó el PTX ({error}); registro del compilador: {registro}"
            ),
            ErrorGpu::Uso { detalle } => write!(f, "uso incorrecto de la GPU: {detalle}"),
            ErrorGpu::Ptx(e) => write!(f, "{e}"),
            ErrorGpu::SinMemoriaDeVideo {
                libre_mb,
                filas,
                minimo,
            } => write!(
                f,
                "memoria de vídeo insuficiente: con {libre_mb} MB libres caben {filas} filas por pasada y hacen falta {minimo}"
            ),
        }
    }
}

impl std::error::Error for ErrorGpu {}

impl From<ErrorPtx> for ErrorGpu {
    fn from(e: ErrorPtx) -> Self {
        ErrorGpu::Ptx(e)
    }
}
