//! Estado de sesión del demonio, por `session_id` (volátil: se pierde al reiniciar).
//!
//! Porte de `_nuevaSesionRec`, `_resolverSesion` y `_sweepSesiones` de `src/daemon/servidor.js`.
//! El demonio sirve a N clientes a la vez, así que lo que antes era el estado único de un
//! servidor MCP (los Sparks ya servidos completos en el render escalonado, la cabecera ya
//! mostrada, el tope anti-cascada del auto-supersede) vive aquí por sesión.
//!
//! Caducidad: 24 h desde el último uso, con purga PEREZOSA (cada vez que se resuelve una
//! sesión se barre el mapa). Sin temporizador a propósito: no todos los clientes avisan de que
//! una sesión termina, y un barrido periódico sería un hilo más para algo que se puede hacer
//! de paso al tocar el mapa.
//!
//! En Node el registro de la petición viaja con `AsyncLocalStorage` porque los manejadores
//! ceden el control con `await`; aquí se pasa explícito (cada manejador recibe lo que necesita).
//!
//! Puerta pública: [`Sesiones`], [`Sesion`], [`Ambito`], [`Origen`], [`nombre_de_cliente`], [`AutoSupersede`], [`TTL_SESION_MS`].

use crate::almacen::preferencias::Repaso;
use crate::almacen::IdMemoria;
use crate::compat_js::ahora_ms;
use crate::sincro::bloquear;
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

/// Caducidad de una sesión desde su último uso: 24 h.
pub const TTL_SESION_MS: i64 = 24 * 60 * 60 * 1000;

/// Scope del workspace del cliente (`client_scope`).
///
/// La distinción entre los dos primeros es deliberada (era `undefined` frente a `null` en
/// Node): `SinInformar` es un cliente anterior a 4.10.0 que no manda el campo, y el valor se
/// resuelve con el respaldo del entorno; `SinProyecto` es el cliente AFIRMANDO «sin proyecto»
/// (sesión abierta desde el home) y debe respetarse tal cual, sin adivinar nada.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Ambito {
    /// El canal aún no ha informado.
    #[default]
    SinInformar,
    /// El cliente dijo «sin proyecto».
    SinProyecto,
    /// Proyecto declarado por el cliente (recortado, no vacío).
    Proyecto(String),
}

impl Ambito {
    /// De `normalizarClientScope`: cadena no vacía recortada, o «sin proyecto».
    pub fn desde_normalizado(scope: Option<String>) -> Self {
        match scope {
            Some(s) => Ambito::Proyecto(s),
            None => Ambito::SinProyecto,
        }
    }

    /// `project_scope` EFECTIVO de una llamada a herramienta (`resolveCallScope` de Node), dueño
    /// único de la precedencia para que `remember`, `pending` y `handoff` de la misma sesión no
    /// acaben en proyectos distintos: (1) el explícito si es texto no vacío tras recortar; (2) el
    /// que informó el canal, también «sin proyecto»; (3) la resolución local (`local`), que solo
    /// se calcula si hace falta.
    pub fn scope_de_llamada(
        &self,
        explicito: Option<&crate::json::Valor>,
        local: impl FnOnce() -> Option<String>,
    ) -> Option<String> {
        if let Some(crate::json::Valor::Texto(t)) = explicito {
            let recortado = crate::compat_js::recortar_js(t);
            if !recortado.is_empty() {
                return Some(recortado.to_string());
            }
        }
        match self {
            Ambito::Proyecto(p) => Some(p.clone()),
            Ambito::SinProyecto => None,
            Ambito::SinInformar => local(),
        }
    }
}

/// Desde dónde y con qué trabaja una sesión, según el canal. Un cliente anterior no lo manda y queda
/// sin saber: nada lo exige.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Origen {
    /// Carpeta de trabajo de la sesión (`client_cwd`), ya aceptada por
    /// [`crate::rutas::ajena::carpeta_ajena`].
    pub carpeta: Option<String>,
    /// Programa cliente (`client_id`), en kebab-case: `claude-code`, `antigravity`...
    pub cliente: Option<String>,
}

/// Máximo de caracteres de un nombre de cliente.
const MAX_NOMBRE_DE_CLIENTE: usize = 40;

/// El nombre de un cliente en kebab-case («Claude Code» y «claude-code» son el mismo), acotado:
/// acaba en líneas que lee un modelo y lo manda otro programa. `None` si no queda nada.
pub fn nombre_de_cliente(crudo: &str) -> Option<String> {
    let mut nombre = String::new();
    for c in crudo.chars() {
        if nombre.chars().count() >= MAX_NOMBRE_DE_CLIENTE {
            break;
        }
        if c.is_alphanumeric() {
            nombre.extend(c.to_lowercase());
        } else if !nombre.is_empty() && !nombre.ends_with('-') {
            nombre.push('-');
        }
    }
    let nombre = nombre.trim_end_matches('-');
    (!nombre.is_empty()).then(|| nombre.to_owned())
}

/// Tope anti-cascada del auto-supersede de una sesión.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoSupersede {
    /// Cuántos se han aplicado en la sesión.
    pub aplicados: u32,
    /// Máximo por sesión.
    pub max: u32,
    /// Mínimo de verdad terreno que exige el auto-supersede.
    pub verdad_minima: u32,
}

impl Default for AutoSupersede {
    fn default() -> Self {
        Self {
            aplicados: 0,
            max: 10,
            verdad_minima: 12,
        }
    }
}

/// Registro de una sesión. Los campos de lo servido en la sesión (`ids_servidos`,
/// `cabecera_mostrada`, `auto_supersede`...) los lee `metodos/herramienta.rs` para que `recall` no
/// repita lo ya enseñado; el registro tiene la forma del contrato de Node.
#[derive(Debug, Clone, Default)]
pub struct Sesion {
    /// Ids de Sparks ya servidos completos en esta sesión (render escalonado del recall).
    pub ids_servidos: HashSet<IdMemoria>,
    /// ¿Ya se mostró la cabecera?
    pub cabecera_mostrada: bool,
    /// Tope anti-cascada.
    pub auto_supersede: AutoSupersede,
    /// Scope del workspace del cliente.
    pub ambito: Ambito,
    /// Carpeta y programa del cliente.
    pub origen: Origen,
    /// Capas de preferencias que la sesión ha leído en modo repaso y en qué revisión: lo que
    /// `set_preference` exige antes de aceptar un plan. Volátil como el resto de la sesión:
    /// perderlo solo obliga a repasar de nuevo.
    pub repaso: Repaso,
    ultimo_uso: i64,
}

/// Mapa de sesiones y el registro de reserva.
#[derive(Default)]
pub struct Sesiones {
    mapa: Mutex<HashMap<String, Sesion>>,
    /// `sesionFallback` de Node: un registro único para los `hook.event` sin `session_id`. No
    /// cuenta en [`Sesiones::total`] y no caduca. TODOS los hooks sin id comparten estado
    /// (rareza R-8 de la especificación, replicada): en la práctica los adaptadores siempre
    /// mandan `session_id`.
    reserva: Mutex<Sesion>,
}

impl Sesiones {
    /// Mapa vacío.
    pub fn new() -> Self {
        Self::default()
    }

    /// Resuelve la sesión `id` (la crea si falta, refresca su último uso y barre las caducadas) y
    /// ejecuta `f` sobre ella con el cerrojo tomado: sin referencias que escapen del mapa.
    pub fn resolver<R>(&self, id: &str, f: impl FnOnce(&mut Sesion) -> R) -> R {
        self.resolver_en(id, ahora_ms(), f)
    }

    /// Como [`Sesiones::resolver`] con el instante dado (pruebas de caducidad).
    pub fn resolver_en<R>(&self, id: &str, ahora: i64, f: impl FnOnce(&mut Sesion) -> R) -> R {
        let mut mapa = bloquear(&self.mapa);
        mapa.retain(|_, s| ahora - s.ultimo_uso <= TTL_SESION_MS);
        let sesion = mapa.entry(id.to_string()).or_default();
        sesion.ultimo_uso = ahora;
        f(sesion)
    }

    /// Ejecuta `f` sobre el registro de reserva (hooks sin `session_id`).
    pub fn con_reserva<R>(&self, f: impl FnOnce(&mut Sesion) -> R) -> R {
        f(&mut bloquear(&self.reserva))
    }

    /// Sesiones vivas (`admin.status.sessions`); la reserva no cuenta.
    pub fn total(&self) -> usize {
        bloquear(&self.mapa).len()
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn crea_y_reutiliza() {
        let s = Sesiones::new();
        s.resolver("a", |r| r.cabecera_mostrada = true);
        s.resolver("b", |_| {});
        assert_eq!(s.total(), 2);
        assert!(s.resolver("a", |r| r.cabecera_mostrada));
        assert_eq!(s.total(), 2);
    }

    #[test]
    fn caduca_a_las_24_horas_sin_uso_y_al_tocar_el_mapa() {
        let s = Sesiones::new();
        s.resolver_en("vieja", 0, |_| {});
        s.resolver_en("otra", TTL_SESION_MS, |_| {});
        // Justo en el límite no caduca (`>` y no `>=`).
        assert_eq!(s.total(), 2);
        s.resolver_en("otra", TTL_SESION_MS + 1, |_| {});
        assert_eq!(s.total(), 1);
    }

    #[test]
    fn la_reserva_no_cuenta_ni_caduca() {
        let s = Sesiones::new();
        s.con_reserva(|r| r.cabecera_mostrada = true);
        assert_eq!(s.total(), 0);
        assert!(s.con_reserva(|r| r.cabecera_mostrada));
    }

    #[test]
    fn ambito_distingue_sin_informar_de_sin_proyecto() {
        assert_eq!(Ambito::default(), Ambito::SinInformar);
        assert_eq!(Ambito::desde_normalizado(None), Ambito::SinProyecto);
        assert_eq!(
            Ambito::desde_normalizado(Some("x".into())),
            Ambito::Proyecto("x".into())
        );
    }
}
