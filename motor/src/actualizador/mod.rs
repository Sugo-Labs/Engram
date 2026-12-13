//! Actualizador de Engram 5.0 (`engram actualizar`): en 5.0 se actualiza descargando un
//! ejecutable publicado, no por git ni con Node. Este módulo es la carpeta del actualizador, con
//! un fichero por cometido y un dueño por regla (especificación en
//! `_local/engram-rust-notas/actualizador-spec.md`).
//!
//! Piezas P1 a P7 de esa especificación:
//! - [`version`]: qué es una versión y cómo se comparan; de dónde sale la del ejecutable en marcha.
//! - [`objetivo`]: qué plataforma es un ejecutable y cómo se llama su artefacto de release (y la
//!   VSIX de la extensión de VS Code de esa plataforma: destino, id en el manifiesto y nombre).
//! - [`manifiesto`]: el formato del manifiesto de una release, su lector estricto, su escritor y
//!   la ÚNICA puerta de confianza para lo que llega de la red ([`Manifiesto::verificar`], que
//!   devuelve un [`ManifiestoVerificado`]). Las VSIX figuran como activos `vsix-<destino>`, sin
//!   cambiar el formato: un cliente anterior las ignora.
//! - [`firma`]: el formato del fichero de firma del manifiesto y qué bytes se firman.
//! - [`llavero`]: qué claves públicas se aceptan (lista cerrada incrustada; vacío = cerrado).
//! - [`publicacion`]: el lado del publicador (firmar un manifiesto y comprobar que se acepta); lo
//!   usa la herramienta interna `firmar_release` (ejemplo del motor), no el producto.
//! - [`emision`]: el otro lado del publicador (de la carpeta de ficheros construidos al manifiesto
//!   válido, con tamaño y huella de cada uno); lo usa `emitir_manifiesto` (ejemplo del motor).
//! - [`campos`]: las reglas de lectura estricta de JSON comunes al manifiesto y al diario.
//! - [`diario`]: el diario de la sustitución del ejecutable (fases y transiciones legales).
//! - [`intercambio`]: la sustitución del ejecutable en `bin/`, su vuelta, su limpieza y su
//!   recuperación tras un corte.
//! - [`cache`]: la caché de la comprobación de versión (`data/update-check.json`), con el formato de
//!   Node, TTL de 24 h y la regla de que un fallo no borra la última versión conocida.
//! - [`cerrojo`]: la exclusión entre dos pasadas sobre la misma instalación ([`Testigo`]).
//! - [`vuelta`]: la decisión pura de la vuelta atrás respecto a la base (dejarla, restaurar la
//!   copia o negarse) y la regla «si sube el esquema, copia obligatoria».
//! - [`restauracion`]: la restauración de la copia previa de la base, anotada en el diario, y su
//!   recuperación tras un corte (los ficheros los mueve el almacén).
//! - [`canal`]: dónde está la release (Releases de GitHub) y el único acceso a la red del
//!   actualizador: manifiesto y firma verificados, y el activo contra su huella y longitud.
//! - [`extension`]: `engram actualizar --extension`, la VSIX de la release que corresponde al motor,
//!   verificada por el mismo canal que el ejecutable.
//! - [`comprobar`]: la comprobación de versión (una función, tres llamadores) y su exclusión.
//! - [`aviso`]: la decisión de avisar de una versión nueva y su texto (puro; el hook solo lee la caché).
//! - [`flujo`]: el flujo de `engram actualizar` (P7), único dueño del ORDEN: máquina de estados que
//!   encadena a todos los anteriores, con los efectos externos detrás de puertos.
//!
//! Lo que usa de fuera y no reimplementa: la descarga reanudable con huella es
//! [`crate::red::descarga`]; la huella, [`crate::cifra::Huella`]; la firma Ed25519 y su
//! verificación estricta, [`crate::cifra::ClavePublicaEd25519`].
//!
//! El canal y el flujo solo reciben un [`ManifiestoVerificado`]; la regla anti-retroceso
//! ([`Diario::es_retroceso`]) la aplica el flujo sobre la versión de ese manifiesto.
//!
//! Puerta pública: [`Version`], [`Comprobacion`], [`aviso_de_version`], [`Canal`], [`comprobar_con`],
//! [`comprobar_del_proceso`], [`Resultado`], [`Objetivo`], [`NombreArtefacto`], [`Manifiesto`],
//! [`ManifiestoVerificado`], [`Activo`], [`Llavero`] con [`IdClave`] y [`Hueco`],
//! [`FirmaPublicada`],
//! [`Diario`] con sus [`Fase`], [`Operacion`], [`Conservado`] y [`Lectura`], el [`Testigo`] del
//! cerrojo, y sus errores; la vuelta y la restauración, por sus módulos.

pub mod aviso;
pub mod cache;
pub mod campos;
pub mod canal;
pub mod cerrojo;
pub mod comprobar;
pub mod diario;
pub mod emision;
pub mod extension;
pub mod firma;
pub mod flujo;
pub mod intercambio;
pub mod llavero;
pub mod manifiesto;
pub mod objetivo;
pub mod publicacion;
pub mod restauracion;
pub mod version;
pub mod vuelta;

pub use aviso::aviso_de_version;
pub use cache::Comprobacion;
pub use campos::ErrorCampo;
pub use canal::{Canal, ErrorCanal};
pub use cerrojo::{ErrorCerrojo, Testigo};
pub use comprobar::{comprobar_con, comprobar_del_proceso, Exclusion, Resultado};
pub use diario::{Conservado, Diario, ErrorDiario, Fase, Lectura, Operacion};
pub use firma::{ErrorFirmaPublicada, FirmaPublicada};
pub use llavero::{ErrorLlavero, Hueco, IdClave, Llavero};
pub use manifiesto::{
    Activo, ErrorManifiesto, ErrorVerificacion, Manifiesto, ManifiestoVerificado,
};
pub use objetivo::{ErrorNombreArtefacto, NombreArtefacto, Objetivo};
pub use version::{ErrorVersion, Version};

#[cfg(test)]
pub(crate) mod pruebas_canal;
#[cfg(test)]
mod pruebas_comprobar;
#[cfg(test)]
mod pruebas_firma;
#[cfg(test)]
mod pruebas_manifiesto;
