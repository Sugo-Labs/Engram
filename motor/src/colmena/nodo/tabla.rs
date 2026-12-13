//! La tabla de sesiones vivas del nodo, con sus topes.
//!
//! Dueña de QUÉ sesiones existen, de su identificación por (par, sesión) y de los dos topes de
//! 5.2: [`MAX_SESIONES_VIVAS`] en total y [`MAX_SESIONES_POR_PAR`] con un mismo par. No decide qué
//! hacer cuando no hay sitio (rechazar un `apreton` entrante, no abrir una oferta): eso es de quien
//! la usa. Es un `Vec` y no un mapa a propósito: nunca pasa de 64 y así el orden de proceso es
//! siempre el de apertura (determinista, sin depender de un `HashMap`).

use crate::colmena::protocolo::{MAX_SESIONES_POR_PAR, MAX_SESIONES_VIVAS};
use crate::colmena::rele::sesion::SesionRele;
use crate::colmena::rele::trama::{IdDePar, SesionId};

/// Lo que el iniciador sabe de la oferta que originó una sesión: lo necesario para reintentarla.
#[derive(Debug, Clone)]
pub(super) struct OfertaAbierta {
    pub(super) par: IdDePar,
    /// `owner` de `offers` (solo se compara con el del carnet; jamás atribuye la entrega).
    pub(super) owner_anunciado: String,
    /// Ya se reintentó una vez por `suite_desconocida`.
    pub(super) reintento_de_suite: bool,
    /// Ya se reintentó una vez por `carnet_caducado`.
    pub(super) reintento_de_carnet: bool,
}

/// Para quién trabaja una sesión.
#[derive(Debug, Clone)]
pub(super) enum Destino {
    /// Iniciadora: cuelga de una pregunta propia, en su ranura.
    Pregunta {
        ask_id: String,
        ranura: usize,
        oferta: OfertaAbierta,
    },
    /// Respondedora: sirve candidatos preparados para la pregunta de otro.
    Respuesta,
}

/// Una sesión viva y su destino.
pub(super) struct Viva {
    pub(super) sesion: SesionRele,
    pub(super) destino: Destino,
}

/// Por qué no cabe una sesión más.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SinSitio {
    /// Se alcanzó [`MAX_SESIONES_VIVAS`].
    TablaLlena,
    /// Se alcanzó [`MAX_SESIONES_POR_PAR`] con ese par.
    ParLleno,
}

#[derive(Default)]
pub(super) struct TablaDeSesiones {
    vivas: Vec<Viva>,
}

impl TablaDeSesiones {
    /// El puesto de la sesión (`par`, `sesion`), si vive.
    pub(super) fn buscar(&self, par: &str, sesion: SesionId) -> Option<usize> {
        self.vivas
            .iter()
            .position(|v| v.sesion.sesion() == sesion && v.sesion.par().como_texto() == par)
    }

    /// Los puestos de las sesiones con ese identificador de sesión, sea de quien sea el par: un
    /// `relay_error` solo trae la sesión.
    pub(super) fn por_sesion(&self, sesion: SesionId) -> Vec<usize> {
        self.vivas
            .iter()
            .enumerate()
            .filter(|(_, v)| v.sesion.sesion() == sesion)
            .map(|(i, _)| i)
            .collect()
    }

    /// ¿Cabe una sesión más con `par`?
    pub(super) fn hay_sitio(&self, par: &str) -> Result<(), SinSitio> {
        if self.vivas.len() >= MAX_SESIONES_VIVAS {
            return Err(SinSitio::TablaLlena);
        }
        let del_par = self
            .vivas
            .iter()
            .filter(|v| v.sesion.par().como_texto() == par)
            .count();
        if del_par >= MAX_SESIONES_POR_PAR {
            return Err(SinSitio::ParLleno);
        }
        Ok(())
    }

    /// Añade una sesión. El llamante comprobó antes [`TablaDeSesiones::hay_sitio`].
    pub(super) fn insertar(&mut self, viva: Viva) {
        self.vivas.push(viva);
    }

    pub(super) fn viva(&self, puesto: usize) -> Option<&Viva> {
        self.vivas.get(puesto)
    }

    pub(super) fn viva_mut(&mut self, puesto: usize) -> Option<&mut Viva> {
        self.vivas.get_mut(puesto)
    }

    /// Saca la sesión del puesto (conserva el orden de las demás).
    pub(super) fn quitar(&mut self, puesto: usize) -> Option<Viva> {
        (puesto < self.vivas.len()).then(|| self.vivas.remove(puesto))
    }

    /// Vacía la tabla y devuelve lo que vivía (conexión perdida).
    pub(super) fn vaciar(&mut self) -> Vec<Viva> {
        std::mem::take(&mut self.vivas)
    }

    /// Cuántas sesiones vivas hay en cada rol: (iniciadoras, respondedoras).
    pub(super) fn por_rol(&self) -> (usize, usize) {
        let ini = self
            .vivas
            .iter()
            .filter(|v| matches!(v.destino, Destino::Pregunta { .. }))
            .count();
        (ini, self.vivas.len() - ini)
    }

    /// (par, sesión, vencimiento) de cada sesión viva, en orden de apertura. Una copia: quien
    /// recorre la tabla puede abrir y cerrar sesiones mientras tanto.
    pub(super) fn claves(&self) -> Vec<(String, SesionId, Option<u64>)> {
        self.vivas
            .iter()
            .map(|v| {
                (
                    v.sesion.par().como_texto().to_owned(),
                    v.sesion.sesion(),
                    v.sesion.proximo_vencimiento(),
                )
            })
            .collect()
    }

    /// El vencimiento más próximo de todas las sesiones.
    pub(super) fn proximo_vencimiento(&self) -> Option<u64> {
        self.vivas
            .iter()
            .filter_map(|v| v.sesion.proximo_vencimiento())
            .min()
    }
}
