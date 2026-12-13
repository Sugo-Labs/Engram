//! El flujo de `engram actualizar` (pieza P7; especificación del actualizador, 3.4 a 3.8): ÚNICO
//! dueño del ORDEN. No reimplementa nada: encadena a los dueños ya probados (canal y comprobación,
//! diario, cerrojo, intercambio de `bin/`, copia y restauración de la base, decisión de la
//! vuelta) en una máquina de estados explícita ([`maquina`]), con cada efecto externo detrás de un
//! puerto inyectable ([`Puertos`]).
//!
//! Orden de una actualización (cada paso solo si el anterior se cumplió):
//! 1. Precondiciones sin tocar nada ([`instalacion`]): raíz de una instalación (no un clon de
//!    desarrollo), el ejecutable en marcha es `bin/engram` (o idéntico por huella), `bin/` admite
//!    escritura. Después, el cerrojo: una segunda pasada a la vez se rechaza en el acto.
//! 2. RECUPERAR lo que dejara un corte: la restauración de la base primero y `bin/` después. Lo
//!    que la recuperación no sabe resolver se informa con la orden manual exacta y no se sigue.
//! 3. Comprobar: canal y firma; con la última release, el retroceso frente a la mayor versión ya
//!    vista se rechaza ANTES de anotar la vista; «ya al día»; release sin ejecutable para esta
//!    plataforma.
//! 4. Preparar: se anota la operación, se descarga a `bin/` con huella y longitud, y el nuevo
//!    tiene que decir EXACTAMENTE la versión del manifiesto.
//! 5. Parar el demonio (con una confirmación si hay terminal) y esperar a que termine.
//! 6. Si el esquema sube, copia previa obligatoria antes de colocar: sin copia no se coloca.
//! 7. Colocar conservando el anterior.
//! 8. Probar el nuevo: versión, migración de la base, demonio arrancado por el camino de siempre
//!    con la versión esperada.
//! 9. Confirmar (diario, caché, limpieza conservando una versión), soltar el cerrojo y lanzar
//!    `instalar --apply` con el ejecutable NUEVO (su fallo es un aviso).
//!
//! Cualquier fallo desde «colocar» VUELVE solo ([`volver`]): restaura la copia si hace falta,
//! devuelve el ejecutable anterior y arranca su demonio. Código 1 si la vuelta se completa y 2 si
//! no (con la orden manual).
//!
//! Puerta pública: [`ejecutar`], [`Modo`], [`Desenlace`], [`Instalacion`],
//! [`Puertos`], [`Hito`], [`Corte`] y los puertos del proceso ([`proceso`]).

#![warn(clippy::wildcard_enum_match_arm)]

mod ilegible;
pub mod instalacion;
pub mod maquina;
pub mod proceso;
pub mod puertos;
pub mod volver;

pub use instalacion::Instalacion;
pub use puertos::{Corte, Hito, Puertos};

use crate::actualizador::version::Version;

/// Qué se pide al flujo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modo {
    /// Actualizar a la última release o, con `Some`, a esa versión concreta (`--version`).
    Actualizar(Option<Version>),
    /// Volver a mano al ejecutable conservado (`--volver`); `confirmada` acepta restaurar la copia
    /// de la base y perder lo escrito desde entonces (`--confirmar-restauracion`).
    Volver {
        /// ¿Aceptó expresamente perder lo escrito desde la copia?
        confirmada: bool,
    },
    /// Solo recuperar lo que dejara un corte (`--recuperar`); funciona también lanzado desde un
    /// `engram-anterior-*` si falta `bin/engram`.
    Recuperar,
}

/// Cómo terminó el flujo. Cada desenlace tiene un código de salida fijo ([`Desenlace::codigo`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Desenlace {
    /// Instalada y probada la versión `nueva`.
    Actualizada {
        /// Versión que había.
        anterior: Version,
        /// Versión instalada.
        nueva: Version,
        /// ¿Cambia el protocolo entre cliente y demonio? Entonces reiniciar el cliente MCP es
        /// obligatorio, no una recomendación.
        proto_cambia: bool,
        /// Avisos que no deshacen nada (p. ej. `instalar --apply` falló).
        avisos: Vec<String>,
    },
    /// La última release no es mayor que la instalada.
    AlDia(Version),
    /// `--recuperar`: la instalación quedó consistente.
    Recuperada,
    /// `--recuperar` con el diario ilegible: se apartó (sin borrarlo) y la instalación queda en
    /// reposo.
    RecuperadaSinDiario {
        /// Dónde quedó el diario apartado.
        diario: std::path::PathBuf,
    },
    /// `--volver`: el ejecutable anterior está en su sitio.
    VueltaManual {
        /// Versión que se retiró.
        desde: Version,
        /// Versión a la que se volvió.
        a: Version,
        /// Avisos que no deshacen nada.
        avisos: Vec<String>,
    },
    /// No se tocó nada (precondición, comprobación, descarga, cancelación...).
    SinTocar(String),
    /// Algo falló tras colocar y la vuelta automática se completó.
    Vuelta {
        /// Por qué se volvió.
        motivo: String,
        /// Avisos de la vuelta (p. ej. el demonio anterior no arrancó).
        avisos: Vec<String>,
    },
    /// Hace falta intervenir a mano: vuelta incompleta o algo que la recuperación no resuelve.
    Manual {
        /// Qué pasó.
        motivo: String,
        /// La orden exacta que hay que lanzar.
        orden: String,
    },
    /// Corte simulado por un puerto de prueba (nunca en producción).
    Cortada,
}

impl Desenlace {
    /// La versión que queda instalada si el propio desenlace la declara: la nueva tras actualizar,
    /// a la que se volvió tras `--volver` y la vigente cuando ya estaba al día. `None` cuando el
    /// desenlace no cambia ni afirma nada (vuelta automática, nada tocado, intervención manual,
    /// recuperación): ahí quien llama sigue con la que conoce.
    ///
    /// Causa raíz (H17): el JSON de `actualizar` rellenaba `instalada` con la versión del
    /// proceso que ejecuta, que tras actualizar o volver es justo la anterior; quien sabe cuál
    /// quedó es el desenlace, no el proceso.
    pub fn version_instalada(&self) -> Option<Version> {
        match self {
            Self::Actualizada { nueva, .. } => Some(*nueva),
            Self::VueltaManual { a, .. } => Some(*a),
            Self::AlDia(v) => Some(*v),
            Self::Recuperada
            | Self::RecuperadaSinDiario { .. }
            | Self::SinTocar(_)
            | Self::Vuelta { .. }
            | Self::Manual { .. }
            | Self::Cortada => None,
        }
    }

    /// Código de salida (especificación 3.4): 0 bien o al día · 1 fallo con vuelta completa ·
    /// 2 vuelta fallida o intervención manual · 3 nada tocado.
    pub fn codigo(&self) -> i32 {
        match self {
            Self::Actualizada { .. }
            | Self::AlDia(_)
            | Self::Recuperada
            | Self::RecuperadaSinDiario { .. }
            | Self::VueltaManual { .. } => 0,
            Self::Vuelta { .. } => 1,
            Self::Manual { .. } | Self::Cortada => 2,
            Self::SinTocar(_) => 3,
        }
    }
}

/// Ejecuta el flujo pedido sobre la instalación `inst` con los efectos de `puertos`.
pub fn ejecutar(inst: &Instalacion, modo: Modo, puertos: &mut dyn Puertos) -> Desenlace {
    maquina::recorrer(inst, modo, puertos)
}

#[cfg(test)]
mod pruebas;
#[cfg(test)]
mod pruebas_comunes;
#[cfg(test)]
mod pruebas_cortes;
