//! Resolución de una llamada al recall: mezcla las [`OpcionesRecall`] con el [`EntornoRecall`] como
//! la cabecera de `Retrieval.recall` (`Retrieval.js:158-347` y `409-428`): la opción manda sobre la
//! variable y esta sobre el valor por defecto, y cada palanca que tiene dueño se la pide a él
//! (expansiones, profundidad automática, pool, componentes del blanqueo, piso adaptativo, orden).
//!
//! Errores, antes de tocar nada: `adaptive` con forma o rango inválidos y `order_by` fuera de la
//! lista, en ese orden y con el mensaje de Node.
//!
//! Puerta pública: [`Llamada`].

use super::blanqueo::resolver_componentes;
use super::combinada::{Pesos, PESOS_PREDETERMINADOS};
use super::dual::{AjustesDuales, Fusion};
use super::expansion::{resolver_expansion, AjustesExpansion};
use super::opciones::{EntornoRecall, OpcionesRecall};
use super::pata_negra::profundidad_elegible;
use super::piso_adaptativo::{normalizar_opcion_adaptativa, OpcionAdaptativa};
use super::pool::{vecinos_a_pedir, PeticionDeVecinos};
use super::profundidad_auto::{resolver_config_profundidad, ConfigProfundidad, EstadoPersistido};
use super::refuerzo_topic::RefuerzoTopic;
use super::reordenado::{OrdenDeSalida, Palancas, Reordenado};
use crate::almacen::recuperacion::FiltrosRecall;
use crate::compat_js::recortar_js;
use crate::error::ErrorOpcionRecall;
use std::num::NonZeroUsize;

/// Una llamada ya resuelta: lo que necesita cada etapa, sin más lectura de opciones ni entorno.
#[derive(Debug, Clone)]
pub struct Llamada<'o> {
    /// Resultados del ranking primario.
    pub top_k: NonZeroUsize,
    /// Umbral ordinario.
    pub umbral: f64,
    /// Corte relativo al mejor resultado (distancia máxima por debajo de él).
    pub corte_relativo: Option<f64>,
    /// Piso adaptativo.
    pub adaptativo: Option<OpcionAdaptativa>,
    /// Filtros duros (también los de las expansiones).
    pub filtros: FiltrosRecall<'o>,
    /// Puntuación combinada.
    pub pesos: Option<Pesos>,
    /// Refuerzo por topic (con algún topic tras normalizar).
    pub refuerzo: Option<RefuerzoTopic>,
    /// Recuperación dual.
    pub dual: Option<AjustesDuales>,
    /// Texto del canal léxico del RRF: `Some` solo con el RRF encendido.
    pub texto_rrf: Option<&'o str>,
    /// `query_text` tal cual (la profundidad automática lo usa aunque el RRF esté apagado).
    pub texto: Option<&'o str>,
    /// `K` del RRF.
    pub k_rrf: f64,
    /// Componentes que quita el blanqueo; `None` sin blanqueo.
    pub blanqueo: Option<usize>,
    /// Palancas encendidas (deciden si se reordena y cuánto pool se pide).
    pub palancas: Palancas,
    /// Criterio del reordenado final.
    pub criterio: Reordenado,
    /// Ancla de la recencia en el último uso (desacople).
    pub desacople: bool,
    /// Expansiones.
    pub expansion: AjustesExpansion,
    /// Profundidad automática.
    pub profundidad: ConfigProfundidad,
    /// ¿Puede disparar la profundidad automática?
    pub profundidad_elegible: bool,
    /// Vecinos que se piden al KNN (`fetchLimit`).
    pub vecinos: usize,
}

/// Elige el peso de la opción, si no el del entorno, si no el defecto (`a ?? b ?? c`).
fn peso(opcion: Option<f64>, entorno: Option<f64>, defecto: f64) -> f64 {
    opcion.or(entorno).unwrap_or(defecto)
}

impl<'o> Llamada<'o> {
    /// Resuelve `o` con el entorno `e`. `persistido` es el estado autorregulado de la profundidad
    /// que guarda la base; `dimension`, la de los vectores (tope de componentes del blanqueo).
    ///
    /// # Errors
    ///
    /// [`ErrorOpcionRecall`] si `adaptive` o `order_by` no son válidos (el mensaje de Node).
    pub fn resolver(
        o: &'o OpcionesRecall,
        e: &EntornoRecall,
        persistido: &EstadoPersistido,
        dimension: usize,
    ) -> Result<Llamada<'o>, ErrorOpcionRecall> {
        let adaptativo = normalizar_opcion_adaptativa(
            o.adaptativo.as_ref(),
            e.organicos().map(|u| u.recall.estricto_adaptativo),
        )?;
        let orden = OrdenDeSalida::desde_opcion(o.orden.as_deref())?;
        let ep = e.pesos();
        let pesos = o.pesos.map(|p| Pesos {
            alfa: peso(p.alfa, ep.alfa, PESOS_PREDETERMINADOS.alfa),
            beta: peso(p.beta, ep.beta, PESOS_PREDETERMINADOS.beta),
            gamma: peso(p.gamma, ep.gamma, PESOS_PREDETERMINADOS.gamma),
            delta: peso(p.delta, ep.delta, PESOS_PREDETERMINADOS.delta),
        });
        let refuerzo = o
            .refuerzo
            .as_ref()
            .and_then(|r| RefuerzoTopic::nuevo(r.topics.iter().map(String::as_str), r.delta));
        let dual = o.dual.as_ref().map(|d| {
            AjustesDuales::nuevos(
                d.peso_leccion,
                d.peso_trigger,
                Fusion::desde_opcion(d.fusion.as_deref()),
                e.k_sigmoide(),
            )
        });
        let texto = o.texto.as_deref();
        let rrf = (o.rrf || e.rrf()) && texto.is_some_and(|t| !recortar_js(t).is_empty());
        let bandas = o.bandas || e.bandas();
        let blanqueo = (o.blanqueo || e.blanqueo())
            .then(|| resolver_componentes(o.componentes_blanqueo, e.config(), dimension));
        let palancas = Palancas {
            pesos: pesos.is_some(),
            refuerzo_topic: refuerzo.is_some(),
            dual: dual.is_some(),
            rrf,
            bandas,
            blanqueo: blanqueo.is_some(),
        };
        let filtros = FiltrosRecall {
            sector: o.sector.as_deref(),
            topic: o.topic.as_deref(),
            project_scope: o.project_scope.as_deref(),
            incluir_supersedidas: o.incluir_supersedidas,
            creada_desde: o.creada_desde,
            creada_hasta: o.creada_hasta,
        };
        let top_k = o.top_k.unwrap_or(e.top_k());
        let profundidad = resolver_config_profundidad(&o.profundidad, e.config(), persistido);
        let vecinos = vecinos_a_pedir(&PeticionDeVecinos {
            top_k,
            reordena: palancas.reordenan(),
            hay_filtro_de_usuario: filtros.hay_filtro_de_usuario(),
            incluir_supersedidas: filtros.incluir_supersedidas,
            pool_del_reordenado: e.pool_del_reordenado(),
            pool_de_profundidad: profundidad.activa.then(|| profundidad.vecinos_del_pool()),
        });
        Ok(Llamada {
            top_k,
            umbral: o.umbral.unwrap_or(e.umbral()),
            corte_relativo: o.corte_relativo,
            profundidad_elegible: profundidad_elegible(
                &profundidad,
                palancas.reordenan(),
                adaptativo.is_some(),
                texto,
            ),
            adaptativo,
            filtros,
            pesos,
            refuerzo,
            dual,
            texto_rrf: texto.filter(|_| rrf),
            texto,
            k_rrf: e.k_rrf(),
            blanqueo,
            criterio: Reordenado::elegir(bandas, e.ancho_banda(), &palancas, orden),
            palancas,
            desacople: e.desacople_de(o),
            expansion: resolver_expansion(&o.expansion, e.config()),
            profundidad,
            vecinos,
        })
    }
}
