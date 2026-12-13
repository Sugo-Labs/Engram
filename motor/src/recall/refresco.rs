//! Refresco de Nivel 1 del recall (porte de `stageRefresh`, `ScoringPipeline.js:159-184`): cada
//! memoria SERVIDA del ranking primario cuenta una exposición. Los anexos de las expansiones no se
//! cuentan como expuestos (contrato publicado de `recall`, `expand_entities` y `expand_semantic`).
//!
//! «Servida» es lo que de verdad viaja al cliente: en la herramienta `recall`, cada fila primaria
//! de la respuesta, vaya completa, como índice o como stub ↻ (las tres llevan su trigger); en
//! `engram buscar`, lo que imprime. NO es servido lo que el motor descartó después de rankear: la
//! cola del pool del reranker que el recorte a `top_k` deja fuera, el brazo perdedor del juez
//! continuo, ni el recall de sombra del canario del turno (no inyecta nada). Node refrescaba dentro
//! del motor, antes de esos recortes, y contaba exposiciones que nadie vio (D-730).
//!
//! La escritura es del almacén (`uso::refrescar_por_exposicion`, que recalcula la utilidad por
//! exposición en la misma sentencia); aquí vive la regla (cuándo actúa y qué ids) y el reflejo en
//! las filas ya leídas, para que la respuesta muestre la exposición recién contada.
//! `interaction_richness` NO se toca en memoria: es la que puntuó este recall.
//!
//! Puerta pública: [`refrescar_servidas`].

use super::opciones::{EntornoRecall, OpcionesRecall};
use super::respuesta::FilaRecall;
use crate::almacen::modelo::Memoria;
use crate::almacen::uso::refrescar_por_exposicion;
use crate::almacen::{Almacen, IdMemoria};
use crate::compat_js::numero_nulable_js;
use crate::error::ErrorAlmacen;

/// Cuenta la exposición de las filas PRIMARIAS de `servidas` (lo que quien llama entrega al
/// cliente, ver la cabecera) y la refleja en ellas. No hace nada si las `opciones` piden
/// `refresh: false` o no hay primarias. `ahora` es el reloj del recall (una sola fuente de tiempo)
/// y el desacople de la recencia es el de la llamada ([`EntornoRecall::desacople_de`]). Devuelve
/// las filas tocadas en la base.
///
/// # Errors
///
/// El error del almacén al escribir.
pub fn refrescar_servidas(
    almacen: &mut Almacen,
    servidas: &mut [FilaRecall],
    opciones: &OpcionesRecall,
    entorno: &EntornoRecall,
    ahora: i64,
) -> Result<u64, ErrorAlmacen> {
    if opciones.refresco == Some(false) {
        return Ok(0);
    }
    let mut ids: Vec<IdMemoria> = Vec::new();
    for f in servidas.iter().filter(|f| f.es_primaria()) {
        if !ids.contains(&f.memoria.id) {
            ids.push(f.memoria.id);
        }
    }
    if ids.is_empty() {
        return Ok(0);
    }
    let desacople = entorno.desacople_de(opciones);
    #[cfg(test)]
    como_node::anotar_servidas(&ids);
    let tocadas = almacen.escribir(|t| refrescar_por_exposicion(t, &ids, ahora, desacople))?;
    if tocadas > 0 {
        for f in servidas.iter_mut().filter(|f| f.es_primaria()) {
            reflejar_exposicion(&mut f.memoria, ahora, desacople);
        }
    }
    Ok(tocadas)
}

/// Refleja en una fila ya leída la exposición contada: con desacople solo `last_seen_at` (no
/// re-ancla la recencia); sin él, `last_recalled_at`. `recall_count` sube uno (`null + 1` es 1 en
/// JavaScript).
fn reflejar_exposicion(m: &mut Memoria, ahora: i64, desacoplar_recencia: bool) {
    if desacoplar_recencia {
        m.last_seen_at = Some(ahora);
    } else {
        m.last_recalled_at = Some(ahora);
    }
    m.recall_count = Some(numero_nulable_js(m.recall_count) + 1.0);
}

/// Registro de PRUEBAS de lo que Node contaba como expuesto y Rust ya no (D-730): Node refrescaba
/// dentro del motor, en CADA llamada y antes de cualquier recorte. El motor anota aquí lo que Node
/// habría refrescado y [`refrescar_servidas`] lo que Rust refresca; el arnés diferencial resta lo
/// segundo de lo primero y aplica la diferencia a su base (`almacen::diferencial::emulacion`) para
/// que la base siga siendo la de Node y el resto del guion se pueda comparar. Por hilo: cada
/// prueba corre su guion en el suyo.
#[cfg(test)]
pub(crate) mod como_node {
    use crate::almacen::IdMemoria;
    use std::cell::RefCell;

    /// Lo que una llamada al motor habría refrescado en Node.
    #[derive(Debug, Clone)]
    pub(crate) struct ExposicionDeNode {
        /// Primarias devueltas por esa llamada.
        pub ids: Vec<IdMemoria>,
        /// Reloj de la llamada.
        pub ahora: i64,
        /// Desacople de la recencia de la llamada.
        pub desacople: bool,
    }

    thread_local! {
        static MOTOR: RefCell<Vec<ExposicionDeNode>> = const { RefCell::new(Vec::new()) };
        static SERVIDAS: RefCell<Vec<IdMemoria>> = const { RefCell::new(Vec::new()) };
    }

    /// La llamada al motor devolvió `ids` como primarias con el refresco pedido.
    pub(crate) fn anotar_motor(ids: &[IdMemoria], ahora: i64, desacople: bool) {
        MOTOR.with(|m| {
            m.borrow_mut().push(ExposicionDeNode {
                ids: ids.to_vec(),
                ahora,
                desacople,
            });
        });
    }

    /// Rust refrescó `ids` como servidas.
    pub(crate) fn anotar_servidas(ids: &[IdMemoria]) {
        SERVIDAS.with(|s| s.borrow_mut().extend_from_slice(ids));
    }

    /// Saca lo anotado desde la última vez: (lo de Node por llamada, lo servido por Rust).
    pub(crate) fn tomar() -> (Vec<ExposicionDeNode>, Vec<IdMemoria>) {
        (
            MOTOR.with(|m| std::mem::take(&mut *m.borrow_mut())),
            SERVIDAS.with(|s| std::mem::take(&mut *s.borrow_mut())),
        )
    }
}
