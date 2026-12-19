//! Dueño de «cargar los modelos desde la configuración»: de dónde salen los GGUF, con qué
//! contexto, instrucción y dispositivo se abren y qué presupuesto lleva el reranker. Lo usan el
//! demonio (que añade encima su ciclo de vida: precalentamiento y descarga por inactividad,
//! [`crate::demonio::Modelos`]) y las órdenes de consola que cargan el modelo en su propio
//! proceso (`buscar`, `almacen reindexar`, `importar`...).
//!
//! Por qué un dueño aparte y no el del demonio: el demonio y la consola deben leer EXACTAMENTE
//! las mismas variables (`ENGRAM_QWEN_GGUF`, `ENGRAM_QWEN_CTX`, `ENGRAM_QWEN_TASK`,
//! `ENGRAM_RERANKER_GGUF`, `ENGRAM_DEVICE`...) con las mismas reglas; si cada uno las leyera por
//! su cuenta, el vector que escribe la consola podría diferir del que busca el demonio.
//!
//! Nada se carga aquí: los proveedores son perezosos y cargan en la primera petición. Un modelo
//! ausente o ilegible es un fallo de carga que no queda memorizado: la petición jamás espera a una
//! descarga (D-107). El embebedor lo baja el instalador y el reranker, además, el demonio en
//! segundo plano (D-570).
//!
//! Puerta pública: [`Proveedores`] y, en [`descarga`], la descarga de los GGUF ([`descarga::Modelo`]).

use crate::config::Config;
use crate::embeddings::proveedor::ProveedorEmbebedor;
use crate::embeddings::{self, TAREA_CONSULTA};
use crate::inferencia::carga_unica::AvisoDeCarga;
use crate::inferencia::dispositivo::{preferencia, PresupuestoProcesador};
use crate::inferencia::hilos::hilos_por_defecto;
use crate::inferencia::nucleos::Tope;
use crate::modelos::descarga::{asegurar, ErrorDescarga, Modelo};
use crate::red::descarga::Resultado;
use crate::red::http::Opciones as OpcionesRed;
use crate::reranker::ajustes::Ajustes;
use crate::reranker::{self, proveedor::ProveedorReranker};
use crate::rutas::Rutas;
use std::path::Path;
use std::sync::Arc;

pub mod descarga;
pub(crate) mod oficial;
mod sello;

#[cfg(test)]
mod pruebas;

/// Los dos modelos de producción, sin cargar, y el presupuesto con el que se reordena en el
/// procesador.
pub struct Proveedores {
    /// Embebedor de documentos y consultas.
    pub embebedor: Arc<ProveedorEmbebedor>,
    /// Reranker del recall.
    pub reranker: Arc<ProveedorReranker>,
    /// Presupuesto G-1 del reranker en el procesador (decide también si precalentarlo).
    pub presupuesto: PresupuestoProcesador,
}

/// Deja el GGUF del reranker en su sitio SI merece la pena tenerlo, o no hace nada (`Ok(None)`)
/// cuando G-1 sabe que no reordenará nunca (no se bajan 650 MB para nada). Dueño único de esa
/// decisión y de la URI/ruta que usa (las de [`Modelo::Reranker`], las mismas que carga el
/// proveedor): la piden el hilo de fondo del demonio y `engram preparar`.
///
/// Causa raíz de que viva aquí (H9): solo el demonio bajaba el reranker, así que una instalación
/// sin red al arrancarlo recalaba en orden denso y en silencio. Quien llama decide si el
/// interruptor `ENGRAM_RERANKER` lo permite y qué hace con un fallo (el recall funciona sin él).
///
/// # Errors
/// [`ErrorDescarga`]: URI inválida, red, disco o huella.
pub fn asegurar_reranker(
    reranker: &ProveedorReranker,
    presupuesto: PresupuestoProcesador,
    config: &Config,
    raiz: &Path,
    red: &OpcionesRed,
    linea: &mut dyn FnMut(&str),
) -> Result<Option<Resultado>, ErrorDescarga> {
    if !reranker.merece_cargarse(presupuesto) {
        return Ok(None);
    }
    asegurar(Modelo::Reranker, config, raiz, red, linea).map(|(_, r)| Some(r))
}

/// `ENGRAM_QWEN_CTX` por el lector único ([`Config::numero`]): un entero del rango del catálogo
/// (512 a 32768) o, ausente o no válido, 4096 con aviso. Antes un cero o un negativo llegaban a la
/// carga, que los rechazaba y dejaba el demonio sin embebedor.
fn contexto_embebedor(config: &Config) -> usize {
    config
        .numero("ENGRAM_QWEN_CTX")
        .map_or(embeddings::CONTEXTO_POR_DEFECTO, |v| v as usize)
}

impl Proveedores {
    /// Los proveedores según `config`, con los GGUF bajo `raiz` (la raíz de la instalación)
    /// salvo que las variables de ruta digan otra cosa. `aviso`, si lo hay, recibe una línea por
    /// cada carga terminada (el registro del demonio); la consola no pasa ninguno.
    pub fn desde_config(config: &Config, raiz: &Path, aviso: Option<AvisoDeCarga>) -> Proveedores {
        let tarea = config
            .texto("ENGRAM_QWEN_TASK")
            .filter(|t| !t.is_empty())
            .unwrap_or(TAREA_CONSULTA)
            .to_string();
        let mut embebedor = ProveedorEmbebedor::nuevo(
            Modelo::Embebedor.ruta(config, raiz),
            embeddings::Opciones {
                hilos: hilos_por_defecto(),
                contexto: contexto_embebedor(config),
                tope: Tope::Ninguno,
            },
            tarea,
        );
        let mut reranker = ProveedorReranker::nuevo(
            Modelo::Reranker.ruta(config, raiz),
            reranker::Opciones {
                hilos: hilos_por_defecto(),
                contexto: reranker::CONTEXTO_POR_DEFECTO,
                lote: 0,
                tope: Tope::Ninguno,
                dispositivo: preferencia(config),
            },
        );
        if let Some(a) = aviso {
            embebedor = embebedor.con_aviso(Arc::clone(&a));
            reranker = reranker.con_aviso(a);
        }
        Proveedores {
            embebedor: Arc::new(embebedor),
            reranker: Arc::new(reranker),
            presupuesto: Ajustes::desde_config(config).presupuesto_cpu,
        }
    }

    /// Los proveedores de un proceso de consola: la raíz es la de la instalación que contiene el
    /// ejecutable ([`Rutas::detectar`]), sin avisos.
    ///
    /// Si la raíz no se localiza (ejecutable suelto, sin instalación al lado) se usa la carpeta
    /// actual: las variables de ruta siguen mandando y, sin ellas, la carga falla con un error que
    /// nombra la ruta buscada, que es lo que necesita quien lo lee.
    pub fn de_consola(config: &Config) -> Proveedores {
        let raiz = Rutas::detectar()
            .map(|r| r.raiz().to_path_buf())
            .unwrap_or_default();
        Proveedores::desde_config(config, &raiz, None)
    }
}
