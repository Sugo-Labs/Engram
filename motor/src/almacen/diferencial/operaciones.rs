//! Registro de las OPERACIONES de Rust que el arnés sabe reproducir. Hoy están las del paso 7
//! entero (memorias, pendientes, despertares, preferencias, handoff, `entidades`, uso,
//! estadísticas, sesiones, experimentos y colmena), las de grafo y ciclo de vida de la primera
//! mitad del paso 8 (más `vecinos`, `olvidar_arbol` y `sabotaje`, de apoyo a DA-1 y DA-4) y las de
//! recuperación de la segunda (`recall` neutro, topics, duplicados, hermanas obsoletas, rango
//! léxico y puentes).
//!
//! Contrato de una operación: recibe el almacén, los argumentos del guion tal cual (los vectores
//! siguen como `{"vs": [semilla, dim]}`; [`vector_de_arg`] los resuelve) y el reloj del paso, y
//! devuelve EXACTAMENTE el JSON que devuelve la de Node (`operaciones_node.mjs` documenta cada
//! una). Si falla, devuelve un [`ErrorOperacion`]; el jugador lo escribe como
//! `{"error": {"mensaje": ..., "tipo": ...}}`, que es la forma en que Node deja constancia de un
//! error (`mensaje`; el `tipo` solo lo trae Rust, y solo cuando la divergencia lo exige: DA-5).
//!
//! Cómo se enchufa una operación nueva: una función con esa firma en un fichero del dominio
//! (`memorias`, `pendientes`... que viven en `diferencial/operaciones/` cuando existan) y una
//! línea `.con("nombre", funcion)` en [`registro_del_almacen`]. El nombre debe ser el mismo que
//! usa Node. Nada más cambia.

mod ciclo;
mod colmena;
mod comun;
mod estadisticas;
mod experimentos;
pub(super) mod grafo;
mod memorias;
mod pendientes;
mod recuperacion;
mod sesiones;
mod uso;

use std::collections::BTreeMap;

use crate::almacen::pruebas_comunes::vector_de_semilla;
use crate::almacen::Almacen;
use crate::json::Valor as Json;

/// Fallo de una operación de Rust (lo que en Node sería una excepción).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ErrorOperacion {
    /// Mensaje; si la operación reproduce un error de Node, el mismo texto.
    pub mensaje: String,
    /// Clase del error cuando el catálogo la necesita (`vector_invalido` para DA-5).
    pub tipo: Option<&'static str>,
}

impl ErrorOperacion {
    /// Error con solo mensaje (lo que Node deja constancia).
    pub(super) fn con_mensaje(mensaje: impl Into<String>) -> ErrorOperacion {
        ErrorOperacion {
            mensaje: mensaje.into(),
            tipo: None,
        }
    }
}

/// Una operación de Rust (ver la cabecera del módulo).
pub(super) type Operacion = fn(&mut Almacen, &Json, i64) -> Result<Json, ErrorOperacion>;

/// Operaciones registradas por nombre.
#[derive(Debug, Default)]
pub(super) struct Registro {
    ops: BTreeMap<&'static str, Operacion>,
}

impl Registro {
    /// Registro sin ninguna operación.
    pub(super) fn vacio() -> Registro {
        Registro::default()
    }

    /// Añade una operación (si el nombre ya estaba, la sustituye: es un error de quien registra y
    /// lo vería enseguida en el diferencial).
    pub(super) fn con(mut self, nombre: &'static str, op: Operacion) -> Registro {
        self.ops.insert(nombre, op);
        self
    }

    /// La operación de ese nombre, si está registrada.
    pub(super) fn obtener(&self, nombre: &str) -> Option<Operacion> {
        self.ops.get(nombre).copied()
    }
}

/// El registro del almacén de Rust: cada dominio registra las suyas en su fichero.
pub(super) fn registro_del_almacen() -> Registro {
    let r = pendientes::registrar(memorias::registrar(Registro::vacio()));
    let r = sesiones::registrar(experimentos::registrar(uso::registrar(r)));
    let r = colmena::registrar(estadisticas::registrar(r));
    recuperacion::registrar(ciclo::registrar(grafo::registrar(r)))
}

/// Resuelve un vector de los argumentos: `{"vs": [semilla, dim]}` -> sus componentes `f32`.
pub(super) fn vector_de_arg(j: &Json) -> Result<Vec<f32>, ErrorOperacion> {
    let par = j.campo("vs").and_then(Json::como_lista).ok_or_else(|| {
        ErrorOperacion::con_mensaje("el argumento no es un vector {\"vs\": [semilla, dim]}")
    })?;
    match par {
        [semilla, dim] => match (semilla.como_numero(), dim.como_numero()) {
            (Some(s), Some(d)) if d >= 0.0 => Ok(vector_de_semilla(s as i64, d as usize)),
            _ => Err(ErrorOperacion::con_mensaje(
                "semilla o dimensión no numéricas",
            )),
        },
        _ => Err(ErrorOperacion::con_mensaje(
            "el vector no tiene forma [semilla, dim]",
        )),
    }
}
