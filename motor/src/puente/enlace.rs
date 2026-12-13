//! Enlace del puente con el demonio: decide QUÉ conexión sirve cada petición.
//!
//! Dos modos, elegidos por petición (campo `arrancar`), porque el contrato de comportamiento de
//! la extensión los exige distintos:
//!
//! - SIN arranque (sondeo de estado): una conexión efímera, abierta y cerrada por petición, con
//!   un cliente que no puede lanzar el demonio. CAUSA RAÍZ de no reutilizar la conexión del otro
//!   modo: el cliente de la tubería reconecta CON arranque si su opción lo permite, así que un
//!   sondeo hecho por esa conexión resucitaría un demonio que el usuario paró. Un cliente
//!   efímero sin arranque no tiene ese camino. Es lo que hacía la extensión de Node (un cliente
//!   nuevo por sondeo) y su coste (un saludo cada 15 s) es despreciable.
//! - CON arranque (herramientas y administración): una conexión persistente y compartida, creada
//!   al primer uso bajo cerrojo para que peticiones simultáneas con el demonio parado lancen UN
//!   solo arranque. Si el demonio cae después, el propio cliente reconecta (con arranque) en la
//!   llamada siguiente.
//!
//! Este módulo no interpreta métodos ni parámetros: los pasa tal cual. Los dueños de las reglas
//! de conexión (extremo, saludo, arranque, reintentos, tiempos) son `tuberia`; los de la base de
//! datos, `Rutas`.
//!
//! Puerta pública: [`Enlace`].

use super::mensaje::Peticion;
use crate::error::ErrorTuberia;
use crate::hooks::{demonio, Contexto};
use crate::json::Valor;
use crate::mcp::orden::Turno;
use crate::sincro::bloquear;
use crate::tuberia::{Cliente, Opciones, TipoCliente};
use std::sync::{Arc, Mutex};

/// Conexiones con el demonio, compartibles entre los hilos que atienden peticiones.
pub struct Enlace {
    /// Base, raíz y entorno del contexto; `tipo` = `Cli`. El arranque se fija por modo.
    opciones: Opciones,
    /// `false` con `ENGRAM_DAEMON=0` (D-3): no se contacta con el demonio jamás.
    habilitado: bool,
    /// Conexión persistente del modo con arranque. El cerrojo cubre la conexión entera.
    persistente: Mutex<Option<Arc<Cliente>>>,
}

impl Enlace {
    /// Enlace sobre el contexto del proceso. NO conecta: la primera petición lo hace, y así un
    /// puente recién lanzado con el demonio parado no lo resucita.
    pub fn nuevo(ctx: &Contexto) -> Self {
        let mut opciones = demonio::opciones(ctx);
        opciones.tipo = TipoCliente::Cli;
        Self {
            opciones,
            habilitado: demonio::permitido(ctx),
            persistente: Mutex::new(None),
        }
    }

    /// Atiende una petición. `turno` se libera en cuanto la petición ha salido entera por la
    /// conexión (no espera la respuesta), para conservar el orden de envío sin serializar las
    /// respuestas; si no llega a salir, se libera al soltarlo.
    ///
    /// # Errors
    ///
    /// Los de la tubería: `sin_daemon` si no hay demonio y la petición no podía arrancarlo, o no
    /// arrancó a tiempo; el código remoto del demonio; `timeout`...
    pub fn atender(&self, peticion: &Peticion, turno: &Turno<'_>) -> Result<Valor, ErrorTuberia> {
        if !self.habilitado {
            return Err(ErrorTuberia::SinDaemon(
                "ENGRAM_DAEMON=0: el puente no contacta con el demonio".to_string(),
            ));
        }
        if peticion.arrancar {
            let cliente = self.persistente()?;
            self.llamar(&cliente, peticion, turno)
        } else {
            let mut opciones = self.opciones.clone();
            opciones.arrancar_demonio = false;
            let cliente = Cliente::conectar(opciones)?;
            let r = self.llamar(&cliente, peticion, turno);
            cliente.cerrar();
            r
        }
    }

    /// Cierra la conexión persistente. Idempotente.
    pub fn cerrar(&self) {
        if let Some(c) = bloquear(&self.persistente).take() {
            c.cerrar();
        }
    }

    /// La conexión persistente, creándola (con arranque del demonio si hace falta) la primera vez.
    fn persistente(&self) -> Result<Arc<Cliente>, ErrorTuberia> {
        let mut guardada = bloquear(&self.persistente);
        if let Some(c) = guardada.as_ref() {
            return Ok(Arc::clone(c));
        }
        let mut opciones = self.opciones.clone();
        opciones.arrancar_demonio = true;
        let cliente = Arc::new(Cliente::conectar(opciones)?);
        *guardada = Some(Arc::clone(&cliente));
        Ok(cliente)
    }

    /// Llama con el tiempo pedido o, sin él, con el del contrato (60 s para `hook.event` y la
    /// primera `tool.call`, que puede calentar el modelo; 30 s el resto).
    fn llamar(
        &self,
        cliente: &Cliente,
        peticion: &Peticion,
        turno: &Turno<'_>,
    ) -> Result<Valor, ErrorTuberia> {
        let params = peticion.params.clone();
        match peticion.tiempo {
            Some(t) => cliente.llamar_notificando(&peticion.metodo, params, t, &|| turno.liberar()),
            None => cliente
                .llamar_por_defecto_notificando(&peticion.metodo, params, &|| turno.liberar()),
        }
    }
}
