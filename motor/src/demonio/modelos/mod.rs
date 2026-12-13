//! Ciclo de vida de los modelos DENTRO del demonio: cuándo se cargan, quién los usa y cuándo se
//! sueltan. Réplica de lo que hace hoy el demonio de Node (decisión del dueño, 05/12/2026):
//!
//! - Carga PEREZOSA y única: el embebedor se carga en la primera petición que embebe
//!   (`remember`, `correct`, `recall`...) y el reranker en el primer recall con la compuerta
//!   abierta (`warmupQwen`/`warmupReranker` memoizados de `qwen-embed.js` y `reranker.js`). El
//!   patrón es de [`crate::inferencia::carga_unica`]; aquí solo se enchufan los dos proveedores.
//! - Precalentamiento al arrancar (`precalentamiento`): el embebedor con `ENGRAM_WARMUP` y,
//!   detrás, el reranker con `ENGRAM_RERANKER` (`bin/engramd.js`), en segundo plano y sin
//!   bloquear el arranque ni el cierre.
//! - Descarga por inactividad: la mecánica ya era del demonio ([`super::descarga`]); aquí está la
//!   acción, soltar el reranker y luego el embebedor (`descargarModelosResidentes`), sin esperar a
//!   nada. La recarga es perezosa: la paga la siguiente petición.
//! - Modelo ausente: un fallo de carga que no queda memorizado (cada petición lo reintenta) y que
//!   la herramienta antepone con su nombre (`recall: …`); el recall degrada al orden denso. Node
//!   bajaba el GGUF DENTRO de la petición que lo necesitaba; aquí ninguna petición espera a una
//!   descarga (D-107). El embebedor lo baja el instalador; el reranker, además, el hilo del
//!   precalentamiento en segundo plano (`bajar_reranker_ausente`, D-570).
//!
//! Embeber y reordenar van fuera del cerrojo del almacén (lo garantizan las herramientas) y fuera
//! del cerrojo de la ranura del modelo (lo garantiza la carga única): nada de esto retiene el
//! bucle del demonio. El dispositivo del reranker lo elige su dueño (`inferencia::dispositivo`,
//! con la preferencia leída de la configuración del demonio, no del entorno del proceso) y su
//! presupuesto G-1 es el de `reranker::Ajustes`.
//!
//! Puerta pública: [`Modelos`].

mod precalentamiento;
#[cfg(test)]
mod pruebas;

use super::estado::Estado;
use super::opciones::{Consultas, Documentos, Opciones, Reordenador};
use crate::config::Config;
use crate::embeddings::proveedor::ProveedorEmbebedor;
use crate::inferencia::carga_unica::AvisoDeCarga;
use crate::inferencia::dispositivo::{EstadoDispositivo, PresupuestoProcesador};
use crate::modelos::{asegurar_reranker, Proveedores};
use crate::red::descarga::Resultado;
use crate::red::http::Opciones as OpcionesRed;
use crate::reranker::ajustes::reranker_activo;
use crate::reranker::ProveedorReranker;
use precalentamiento::Precalentamiento;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

/// Variable que pide precargar el embebedor al arrancar el demonio. Dueño único del nombre y del
/// valor con que los tres generadores de servicio la fijan y con que el demonio la lee, para que
/// no puedan discrepar (auditoría 09/12, M7-25).
pub const VARIABLE_PRECALENTAMIENTO: &str = "ENGRAM_WARMUP";
/// Valor con que los servicios del sistema encienden [`VARIABLE_PRECALENTAMIENTO`].
pub const VALOR_PRECALENTAMIENTO: &str = "1";

/// Los dos modelos del demonio y lo que se decide de ellos al arrancar.
pub struct Modelos {
    embebedor: Arc<ProveedorEmbebedor>,
    reranker: Arc<ProveedorReranker>,
    /// `ENGRAM_WARMUP`: precargar el embebedor al arrancar.
    precargar_embebedor: bool,
    /// `ENGRAM_RERANKER`: precargar el reranker al arrancar (detrás del embebedor).
    precargar_reranker: bool,
    /// Presupuesto G-1 del reranker: decide si el precalentamiento tiene sentido.
    presupuesto: PresupuestoProcesador,
    /// Configuración y raíz con las que se resolvió el modelo: la descarga de fondo del reranker
    /// debe leer las MISMAS variables que el proveedor (ruta y URI), no otras.
    config: Config,
    raiz: PathBuf,
    /// El demonio al que pertenecen (para su registro). Débil: el estado posee las opciones y,
    /// con ellas, estos modelos; se rellena al arrancar ([`Modelos::al_arrancar`]).
    demonio: Arc<OnceLock<Weak<Estado>>>,
    precalentamiento: Precalentamiento,
}

impl std::fmt::Debug for Modelos {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Modelos")
            .field("embebedor", &self.embebedor.ruta())
            .field("reranker", &self.reranker.ruta())
            .field("precargar_embebedor", &self.precargar_embebedor)
            .field("precargar_reranker", &self.precargar_reranker)
            .finish_non_exhaustive()
    }
}

/// Baja el GGUF del reranker si falta, SIN que ninguna petición lo espere: se llama desde el hilo
/// del precalentamiento. Mientras el fichero no esté completo (solo aparece con su nombre final al
/// terminar, `red::descarga`) cada recall falla la carga y degrada al orden denso; cuando aparece,
/// la siguiente petición lo carga sola (la carga única no memoriza fallos). No baja nada si G-1
/// sabe que no reordenará nunca. Un fallo se registra y no se reintenta hasta el próximo arranque:
/// el parcial queda para reanudar.
///
/// `config` y `raiz` son los del demonio: la descarga lee las MISMAS variables que el proveedor.
/// Devuelve `true` si había que bajarlo y se bajó.
fn bajar_reranker_ausente(
    reranker: &ProveedorReranker,
    presupuesto: PresupuestoProcesador,
    config: &Config,
    raiz: &Path,
    red: &OpcionesRed,
    log: &dyn Fn(&str),
) -> bool {
    let resultado = asegurar_reranker(reranker, presupuesto, config, raiz, red, &mut |t| {
        log(&format!("[engramd] reranker: {}", t.trim_start()));
    });
    match resultado {
        Ok(Some(Resultado::Descargado { .. })) => true,
        Ok(Some(Resultado::YaPresente) | None) => false,
        Err(e) => {
            log(&format!(
                "[engramd] descarga del reranker falló (no crítico; recall en orden denso hasta que esté): {e}"
            ));
            false
        }
    }
}

impl Modelos {
    /// Los modelos de producción según la configuración del demonio: rutas del dueño de rutas
    /// ([`Rutas::modelo_embebedor`](crate::rutas::Rutas::modelo_embebedor), [`Rutas::modelo_reranker`](crate::rutas::Rutas::modelo_reranker)), contexto e instrucción del
    /// embebedor, preferencia de dispositivo y presupuesto del reranker, e interruptores del
    /// precalentamiento. No carga nada.
    pub fn reales(config: &Config, raiz: &Path) -> Arc<Modelos> {
        let demonio: Arc<OnceLock<Weak<Estado>>> = Arc::new(OnceLock::new());
        let enlace = Arc::clone(&demonio);
        let aviso: AvisoDeCarga = Arc::new(move |linea: &str| {
            if let Some(e) = enlace.get().and_then(Weak::upgrade) {
                e.log(linea);
            }
        });
        // La carga (rutas, contexto, dispositivo) la decide el dueño compartido con la consola.
        let Proveedores {
            embebedor,
            reranker,
            presupuesto,
        } = Proveedores::desde_config(config, raiz, Some(aviso));
        Arc::new(Modelos {
            embebedor,
            reranker,
            precargar_embebedor: config.booleano(VARIABLE_PRECALENTAMIENTO, false),
            precargar_reranker: reranker_activo(config),
            presupuesto,
            config: config.clone(),
            raiz: raiz.to_path_buf(),
            demonio,
            precalentamiento: Precalentamiento::default(),
        })
    }

    /// Enchufa estos modelos en las opciones del demonio: quien embebe documentos y consultas,
    /// quien reordena, la acción de la descarga por inactividad y el propio dueño (para
    /// `admin.status` y el precalentamiento).
    pub fn enchufar(self: &Arc<Self>, opciones: &mut Opciones) {
        opciones.documentos = Documentos(self.embebedor.clone());
        opciones.consultas = Consultas(self.embebedor.clone());
        opciones.reordenador = Reordenador(self.reranker.clone());
        let modelos = Arc::clone(self);
        opciones.descarga.descargar = Arc::new(move || modelos.liberar());
        opciones.modelos = Some(Arc::clone(self));
    }

    /// Suelta los dos modelos (`descargarModelosResidentes`): primero el reranker y después el
    /// embebedor, el orden de Node. Sin esperas: una carga en curso no se toca y un cálculo en
    /// curso termina con su propia referencia.
    pub fn liberar(&self) {
        self.reranker.liberar();
        self.embebedor.liberar();
    }

    /// ¿Está el embebedor en memoria? (`embedderLoaded()` de `admin.status`.)
    pub fn embebedor_cargado(&self) -> bool {
        self.embebedor.esta_cargado()
    }

    /// Estado del dispositivo del reranker (GPU o procesador y el porqué), `None` si no está en
    /// memoria: `admin.status` lo enseña sin cargarlo.
    pub fn estado_reranker(&self) -> Option<EstadoDispositivo> {
        self.reranker.estado_dispositivo()
    }

    /// ¿Está el reranker en memoria?
    pub fn reranker_cargado(&self) -> bool {
        self.reranker.esta_cargado()
    }

    /// Lo que se hace con el demonio ya en marcha: enlazar su registro (las cargas dejan su línea)
    /// y lanzar el precalentamiento si la configuración lo pide.
    pub(super) fn al_arrancar(&self, estado: &Arc<Estado>) {
        let _ = self.demonio.set(Arc::downgrade(estado));
        self.precalentamiento.lanzar(self, estado);
    }

    /// Apagado: pide parar al precalentamiento y lo espera como mucho `tope` (una carga no se
    /// puede interrumpir; si sigue, se abandona y el cierre continúa).
    pub(super) fn al_apagar(&self, estado: &Estado, tope: Duration) {
        self.precalentamiento.detener(estado, tope);
    }
}
