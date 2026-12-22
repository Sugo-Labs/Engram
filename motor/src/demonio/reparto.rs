//! Reparto de métodos por TABLA: el nombre del método de la petición elige la función que la
//! atiende, como `HOOKS` en `motor::hooks` y `ORDENES` en la cáscara.
//!
//! Para añadir un método basta una función `fn(&Peticion) -> Resultado` en `metodos/` y una fila
//! en [`METODOS`]; el bucle de la conexión no cambia. Es la sustitución del `switch` del
//! `_router` de Node, y deja de un vistazo qué métodos existen y cuáles están todavía sin portar.
//!
//! Tabla de estado:
//!
//! | método | estado |
//! |---|---|
//! | `auth` | implementado (saludo mutuo: lo resuelve la propia conexión; ya autenticado, `bad_request`) |
//! | `oido.registrar` | implementado |
//! | `oido.despedir` | propio de Rust (lo pide el hook de fin de sesión: despide al oído de esa sesión; Node no lo tiene) |
//! | `admin.ping`, `admin.version`, `admin.reload`, `admin.shutdown`, `admin.tools` | implementados |
//! | `admin.status` | implementado (el bloque `hive` es el del puente con la Colmena; el puerto REST solo se dice si el panel está en marcha) |
//! | `admin.env`, `admin.envSet` | implementados |
//! | `tool.call` | implementado (las 17 herramientas anunciadas, `health` incluida desde P8) |
//! | `hook.event` | implementado: los ocho eventos del enum cerrado [`super::eventos::Evento`] (`user-prompt`, `session-start`, `subagent-start`, `post-model-switch`, `toque-limite`, `antigravity-session`, `antigravity-pre`, `guardas`); un nombre fuera del enum es `unknown_hook` |
//! | `admin.snapshot`, `admin.list`, `admin.share`, `admin.serves` | implementados (panel, sobre la base del demonio) |
//! | `admin.spark`, `admin.grafo`, `admin.grafoEntidad` | propios de Rust (detalle de un Spark por número y mapa del corpus; Node no los tiene) |
//! | `admin.pendientes` | propio de Rust (pendientes por proyecto y cerrados recientes, para las pantallas; Node no lo tiene) |
//! | `admin.preferenciasAplicar` | propio de Rust (puerta humana de las preferencias: la extensión escribe por aquí un plan con origen `extension`, sin repaso ni propuesta; Node no lo tiene) |
//! | `admin.panelVale` | propio de Rust (vale de un solo uso con el que se abre el panel; Node no lo tiene) |
//! | `admin.colmena.preguntar`,`admin.colmena.avalar`, `admin.colmena.reconectar` | propios de Rust (consola de la Colmena sobre el enlace único del demonio; Node no los tiene) |
//!
//! Los manejadores NO escriben en la conexión: devuelven el resultado y el bucle de la conexión
//! lo envuelve (`{id, result}` o `{id, error}`). Así el formato de respuesta vive en un solo
//! sitio y un manejador no puede olvidarse de contestar ni contestar dos veces. La única
//! consecuencia que un manejador puede pedir además de responder es un apagado
//! ([`Peticion::pedir_cierre`]), que se ejecuta DESPUÉS de enviar la respuesta.
//!
//! Puerta pública: [`Peticion`], [`Resultado`], [`Metodo`], [`METODOS`], [`buscar`].

use super::estado::Estado;
use super::metodos::{
    admin, colmena, entorno, evento, herramienta, mapa, oido, panel, pendientes, preferencias,
    status,
};
use crate::error::ErrorTuberia;
use crate::json::Valor;
use crate::tuberia::transporte::Conexion;
use std::cell::RefCell;
use std::sync::Arc;

/// Lo que un manejador devuelve: el `result` de la respuesta o el error tipado del protocolo.
pub type Resultado = Result<Valor, ErrorTuberia>;

/// Una petición ya validada (objeto con `id` y `method` de texto) de una conexión autenticada.
pub struct Peticion<'a> {
    /// Estado compartido del demonio.
    pub estado: &'a Estado,
    /// Identificador de la conexión de la que viene.
    pub conexion_id: u64,
    /// La conexión (los oídos la guardan para empujarle toques).
    pub conexion: &'a Arc<Conexion>,
    /// Nombre del método.
    pub metodo: &'a str,
    /// `params` (`Nulo` si no venían, como el `undefined` de JavaScript).
    pub params: &'a Valor,
    cierre: RefCell<Option<String>>,
    toques: std::cell::Cell<bool>,
}

impl<'a> Peticion<'a> {
    pub(super) fn nueva(
        estado: &'a Estado,
        conexion_id: u64,
        conexion: &'a Arc<Conexion>,
        metodo: &'a str,
        params: &'a Valor,
    ) -> Self {
        Self {
            estado,
            conexion_id,
            conexion,
            metodo,
            params,
            cierre: RefCell::new(None),
            toques: std::cell::Cell::new(false),
        }
    }

    /// Pide apagar el demonio una vez enviada la respuesta (`admin.shutdown`). Responder PRIMERO
    /// y cerrar DESPUÉS es el contrato: el cliente que pidió el apagado recibe su `{ok: true}`.
    pub fn pedir_cierre(&self, motivo: String) {
        *self.cierre.borrow_mut() = Some(motivo);
    }

    pub(super) fn cierre_pedido(&self) -> Option<String> {
        self.cierre.borrow_mut().take()
    }

    /// Pide disparar el reloj de toques DESPUÉS de enviar la respuesta (alta de un oído: el
    /// empuje no puede adelantarse a la respuesta de `oido.registrar`).
    pub fn pedir_toques(&self) {
        self.toques.set(true);
    }

    pub(super) fn toques_pedidos(&self) -> bool {
        self.toques.replace(false)
    }
}

/// Un método del protocolo.
pub struct Metodo {
    /// Nombre tal cual llega en `method`.
    pub nombre: &'static str,
    /// Función que lo atiende.
    pub ejecutar: fn(&Peticion) -> Resultado,
}

/// Los métodos de una conexión AUTENTICADA, en el orden de la tabla del contrato.
pub const METODOS: &[Metodo] = &[
    Metodo {
        nombre: "auth",
        ejecutar: admin::ya_autenticado,
    },
    Metodo {
        nombre: "tool.call",
        ejecutar: herramienta::tool_call,
    },
    Metodo {
        nombre: "hook.event",
        ejecutar: evento::hook_event,
    },
    Metodo {
        nombre: "oido.registrar",
        ejecutar: oido::registrar,
    },
    Metodo {
        nombre: "oido.despedir",
        ejecutar: oido::despedir,
    },
    Metodo {
        nombre: "admin.ping",
        ejecutar: admin::ping,
    },
    Metodo {
        nombre: "admin.status",
        ejecutar: status::status,
    },
    Metodo {
        nombre: "admin.snapshot",
        ejecutar: panel::snapshot,
    },
    Metodo {
        nombre: "admin.list",
        ejecutar: panel::list,
    },
    Metodo {
        nombre: "admin.share",
        ejecutar: panel::share,
    },
    Metodo {
        nombre: "admin.serves",
        ejecutar: panel::serves,
    },
    Metodo {
        nombre: "admin.spark",
        ejecutar: panel::spark,
    },
    Metodo {
        nombre: "admin.grafo",
        ejecutar: mapa::grafo,
    },
    Metodo {
        nombre: "admin.grafoEntidad",
        ejecutar: mapa::grafo_entidad,
    },
    Metodo {
        nombre: "admin.pendientes",
        ejecutar: pendientes::pendientes,
    },
    Metodo {
        nombre: "admin.preferenciasAplicar",
        ejecutar: preferencias::aplicar,
    },
    Metodo {
        nombre: "admin.panelVale",
        ejecutar: admin::panel_vale,
    },
    Metodo {
        nombre: "admin.colmena.preguntar",
        ejecutar: colmena::preguntar,
    },
    Metodo {
        nombre: "admin.colmena.avalar",
        ejecutar: colmena::avalar,
    },
    Metodo {
        nombre: "admin.colmena.reconectar",
        ejecutar: colmena::reconectar,
    },
    Metodo {
        nombre: "admin.env",
        ejecutar: entorno::env,
    },
    Metodo {
        nombre: "admin.envSet",
        ejecutar: entorno::env_set,
    },
    Metodo {
        nombre: "admin.tools",
        ejecutar: admin::tools,
    },
    Metodo {
        nombre: "admin.version",
        ejecutar: admin::version,
    },
    Metodo {
        nombre: "admin.reload",
        ejecutar: admin::reload,
    },
    Metodo {
        nombre: "admin.shutdown",
        ejecutar: admin::shutdown,
    },
];

/// Busca un método por nombre.
pub fn buscar(nombre: &str) -> Option<&'static Metodo> {
    METODOS.iter().find(|m| m.nombre == nombre)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn la_tabla_tiene_los_veintiseis_metodos_sin_repetir() {
        assert_eq!(METODOS.len(), 26);
        for (i, m) in METODOS.iter().enumerate() {
            assert!(
                METODOS[i + 1..].iter().all(|o| o.nombre != m.nombre),
                "método repetido: {}",
                m.nombre
            );
        }
        assert!(buscar("admin.ping").is_some());
        assert!(buscar("foo.bar").is_none());
        // R-6: el método vacío es un método desconocido, no un caso especial.
        assert!(buscar("").is_none());
    }
}
