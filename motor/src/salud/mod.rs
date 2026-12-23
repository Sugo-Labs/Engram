//! Autodiagnóstico de INTEGRACIÓN (`health`, porte de `src/health.js`): «¿está todo bien montado
//! o falta algo?» para el cliente que pregunta. Es una comprobación BAJO DEMANDA (la pide el
//! usuario, el panel o el instalador), no un chequeo que el agente corra cada turno.
//!
//! ALCANCE HONESTO: ve la base y el disco (configuración de los clientes, genoma, canario), NO el
//! contexto del modelo. Para el ADN y las preferencias informa de la PRECONDICIÓN (fuente
//! presente y el hook que la inyecta cableado): si las dos están, el agente las recibe.
//!
//! Distinto de `stats` (distribución del corpus) y de `doctor` (entorno y GPU): esto mide si la
//! integración está completa. Es una pieza de LIBRERÍA: la usan la herramienta MCP (adaptador en
//! `herramientas::consulta`) y la orden `engram verificar` (`consola::verificar`).
//!
//! Troceado por responsabilidad, cada trozo pidiendo las reglas a su dueño:
//! - [`informe`]: forma del resultado y veredicto.
//! - [`mundo`]: lo de fuera del almacén, inyectable.
//! - [`corpus`]: base, integridad, backend, preferencias y tareas de mantenimiento del corpus
//!   (topics casi duplicados, Sparks mal guardados: solo informan), Sparks compartidos que sustituyen
//!   a uno privado (solo avisa), hechos leídos de una vez.
//! - `instalacion`: modelo, anclajes, genoma y canario.
//! - `motor`: contadores internos (GPU, tokenizador, anclajes, tubería), solo si no son cero.
//! - `cableado` y `clientes`: configuración de los clientes, órdenes propias y ejecutable.
//! - `traslado`: lo que queda de la 4.x tras un traslado (clientes que la siguen arrancando).
//! - `arranque`: el programa que ejecuta el lanzador del arranque automático (solo Windows).
//! - `skills_enlazadas`: skills de un proyecto enlazadas para todos (solo si las hay).
//! - `privacidad`: si otras cuentas del equipo pueden entrar en la carpeta.
//! - `disco`: la base en un disco de Windows usada desde Linux (solo si es así).
//! - `medicion`: los turnos que el demonio dejó sin medir (solo en `engram verificar`).
//!
//! Uso: leer [`HechosCorpus`] dentro de la lectura del almacén y llamar a [`diagnosticar`] FUERA
//! (lee ficheros y puede interrogar al ejecutable con tope de 10 s: no debe retener el cerrojo).
//!
//! Divergencias con Node: D-112 (backend activo del dueño), D-113 (ruta del GGUF del dueño), D-114
//! (genoma ilegible como fallo del informe) y D-366 (anclaje semilla en uso). Desde la 5.1.0,
//! `hooks_migrar` (y `clientes_en_node`, que Node no tiene) es FALLO y no aviso: una orden que aún
//! lanza la 4.x guarda en su base vieja y parte la memoria; la diferencial la traduce sin tocar el
//! oráculo.
//!
//! Puerta pública: [`diagnosticar`], [`HechosCorpus`], [`Mundo`], [`LectorDeVersion`], [`LectorDeMedicion`],
//! [`LectorDePermisos`], [`Informe`], [`Comprobacion`], [`Estado`], [`Remedio`].

pub mod arranque;
mod cableado;
mod clientes;
pub mod corpus;
mod disco;
pub mod informe;
mod instalacion;
pub mod medicion;
mod motor;
pub mod mundo;
mod origen_trasladado;
pub mod privacidad;
mod skills_enlazadas;
mod traslado;

pub use arranque::{Arranque, LectorDeArranque};
pub use corpus::HechosCorpus;
pub use informe::{Comprobacion, Estado, Informe, Remedio};
pub use medicion::LectorDeMedicion;
pub use mundo::{LectorDeTraslado, LectorDeVersion, Mundo, Traslado};
pub use privacidad::LectorDePermisos;

use crate::recall::anclajes::backend_activo;

/// El diagnóstico completo, en el orden de Node. `ahora` es el instante en ms (edad del canario).
///
/// Divergencia D-112: el backend activo es el del dueño ([`backend_activo`], `qwen-gguf` por
/// defecto). Node lo recalculaba aquí con otro defecto (`e5`, el de antes del cambio de modelo),
/// y sin la variable daba «corpus sellado en qwen-gguf pero env activo e5 → recall BASURA» en una
/// instalación sana: justo la bifurcación de una regla con dos dueños.
pub fn diagnosticar(hechos: &HechosCorpus, mundo: &Mundo, ahora: i64) -> Informe {
    let mut informe = Informe::default();
    // Si este código corre, el proceso y la conexión responden.
    informe.anadir(
        "servidor",
        "Servidor MCP + conexión",
        Estado::Ok,
        "el proceso responde a la tool → stdio MCP operativo".to_string(),
        None,
    );
    let activo = backend_activo(&mundo.config);
    hechos.comprobar_almacen(&activo, &mut informe);
    instalacion::modelo(mundo, &activo, &mut informe);
    instalacion::anclajes(mundo, &activo, &mut informe);
    instalacion::adn(mundo, &mut informe);
    hechos.comprobar_preferencias(mundo, &mut informe);
    hechos.comprobar_mantenimiento(&mut informe);
    hechos.comprobar_privacidad(&mut informe);
    clientes::clientes(mundo, &mut informe);
    traslado::traslado(mundo, &mut informe);
    skills_enlazadas::skills_enlazadas(mundo, &mut informe);
    arranque::arranque(mundo, &mut informe);
    medicion::medicion(mundo, &mut informe);
    instalacion::canario(mundo, ahora, &mut informe);
    instalacion::actualizador(mundo, &mut informe);
    privacidad::privacidad(mundo, &mut informe);
    disco::disco(mundo, &mut informe);
    motor::contadores(&mut informe);
    informe
}
