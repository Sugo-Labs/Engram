//! Familia de INSPECCIÓN y MANTENIMIENTO del corpus: el listado (`list_memories`), los agregados
//! (`stats`), la reparación (`repair`) y el autodiagnóstico de integración (`health`, adaptador
//! fino sobre `crate::salud`). Las dos primeras ni embeben ni escriben: son adaptadores
//! finos sobre sus dueños (`crate::listado` y `almacen::estadisticas`), como lo eran los
//! manejadores de Node (`handleListMemories`, `handleStats`); `repair` orquesta a los dueños de
//! cada arreglo.
//!
//! Los errores de `list_memories` y `stats` salen como `Error en tool <nombre>: <mensaje>`: en Node
//! esos manejadores no capturaban nada y el texto lo ponía el despacho (`dispatch`) con lo que
//! lanzara la consulta. `repair` capturaba los suyos: `repair: <mensaje>`.
//!
//! Puerta pública: [`list_memories`], [`stats`], [`repair`], [`health`].

mod estadisticas;
mod listado;
mod reparacion;
mod salud;

pub use estadisticas::{estadisticas_json, stats};
pub use listado::{list_memories, listado};
pub use reparacion::repair;
pub(crate) use reparacion::reparar_corpus;
pub use salud::{health, informe};
