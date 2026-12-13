//! Lo que se sabe de la máquina, como datos y sin FFI: el sistema operativo y lo que contestó
//! el controlador. Lo rellena `inferencia/gpu`; aquí no se decide nada, para que la elección se
//! pruebe con cualquier combinación sin gráfica.

/// Sistema operativo, pasado como dato para probar la rama de macOS desde cualquier sitio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plataforma {
    /// Windows.
    Windows,
    /// Linux.
    Linux,
    /// macOS: sin CUDA.
    MacOs,
    /// Cualquier otro sistema.
    Otra,
}

impl Plataforma {
    /// La plataforma para la que se ha compilado el motor.
    pub fn actual() -> Self {
        if cfg!(target_os = "windows") {
            Self::Windows
        } else if cfg!(target_os = "linux") {
            Self::Linux
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Otra
        }
    }
}

/// Una gráfica tal como la describe el controlador (valores crudos de `cuDeviceGetAttribute`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DispositivoCuda {
    /// Índice del dispositivo en el controlador.
    pub indice: i32,
    /// Nombre comercial.
    pub nombre: String,
    /// Capacidad de cómputo (mayor, menor).
    pub capacidad: (i32, i32),
    /// Multiprocesadores.
    pub multiprocesadores: i32,
    /// Memoria de vídeo total, en bytes.
    pub memoria_total: usize,
    /// Modo de cómputo crudo (`CU_COMPUTEMODE_*`); uno prohíbe abrir contexto.
    pub modo_computo: i32,
    /// Comparte memoria con el procesador (no es una gráfica dedicada).
    pub integrada: bool,
}

/// Lo que se averiguó del controlador, ya sin FFI. `error` lleva el motivo de un fallo del
/// propio sondeo (biblioteca que no abre, símbolo ausente, `cuInit` fallido) con el texto que
/// verá el usuario.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sondeo {
    /// Versión del controlador CUDA, codificada `mayor * 1000 + menor * 10`.
    pub version_controlador: Option<i32>,
    /// Gráficas que el controlador enumeró, de la más rápida a la más lenta.
    pub dispositivos: Vec<DispositivoCuda>,
    /// Motivo de un fallo del propio sondeo.
    pub error: Option<String>,
}
