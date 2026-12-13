//! Vocabulario de casado del motor: cómo se normalizan, comparan y agrupan los textos cortos
//! (topics, ámbitos de proyecto, entidades del grafo) para que «SUGO-IA» y «sugo-ia», o
//! «Camión» y «camion», sean el mismo concepto.
//!
//! Por qué un módulo propio: la regla «normalizar para CASAR, mostrar la forma original» tiene
//! UNA sola implementación (la clave de casado) de la que cuelgan el boost por topic del recall,
//! el casado de ámbitos de handoff/pendientes y las entidades del grafo. Con una copia por
//! consumidor la regla se bifurca al primer retoque (incidente de 27/07/2026 en Node).
//!
//! Sin E/S ni base de datos: son las partes PURAS de `src/topic-boost.js`, `src/topics.js` y
//! `src/project-scope.js`. Lo que de `topics.js` toca la base de datos (canonicalizar los
//! topics del corpus, contarlos, fusionarlos) llega con el almacén.
//!
//! Puerta pública: [`normalizar_texto`], [`clave_de_casado`], [`clave_de_ambito`] (en
//! [`clave`]); [`tokenizar`], [`detectar_topics_activos`] (en [`topic_boost`]);
//! [`normalizar_topic`], [`resolver_ajuste_de_topic`], [`detectar_clusters_de_topics`] (en
//! [`topics`]).

pub mod clave;
pub mod topic_boost;
pub mod topics;

pub use clave::{clave_de_ambito, clave_de_casado, normalizar_texto};
pub use topic_boost::{
    construir_indice_de_topics, detectar_topics_activos, tokenizar, IndiceDeTopics, OpcionesBoost,
    TopicActivo,
};
pub use topics::{
    coeficiente_dice, detectar_clusters_de_topics, normalizar_topic, resolver_ajuste_de_topic,
    temas_relacionados, AjusteDeTopic, ClusterDeTopics, ConteoDeTopic,
};
