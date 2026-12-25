//! Lo que el nodo lleva contado del tráfico y aún no está en el almacén: qué suceso suma a qué.
//!
//! Acumulado por cuenta y compañero, sin fecha ni reloj: el día lo pone quien lo vuelca. Acotado a
//! [`MAX_CLAVES`]; lo que no quepa se descarta y se cuenta ([`Cuenta::TraficoDescartado`]).

use std::collections::BTreeMap;

use super::contadores::{Contadores, Cuenta};
use crate::almacen::trafico::{Apunte, CuentaDeTrafico, HuellaDePar};

/// Claves (cuenta, compañero) distintas que caben entre dos volcados.
pub(super) const MAX_CLAVES: usize = 512;

/// Los apuntes pendientes de volcar.
pub(super) struct TraficoPendiente {
    sumas: BTreeMap<(CuentaDeTrafico, Option<HuellaDePar>), u64>,
}

impl TraficoPendiente {
    /// Nace con un «enviadas 0»: el primer volcado crea la fila del día, así que el primer día de la
    /// tabla es el primero que se contó aunque no hubiera tráfico.
    pub(super) fn nuevo() -> TraficoPendiente {
        TraficoPendiente {
            sumas: BTreeMap::from([((CuentaDeTrafico::Enviadas, None), 0)]),
        }
    }

    fn sumar(
        &mut self,
        cuenta: CuentaDeTrafico,
        par: Option<HuellaDePar>,
        n: u64,
        contadores: &mut Contadores,
    ) {
        let clave = (cuenta, par);
        if let Some(suma) = self.sumas.get_mut(&clave) {
            *suma = suma.saturating_add(n);
        } else if self.sumas.len() < MAX_CLAVES {
            self.sumas.insert(clave, n);
        } else {
            contadores.sumar(Cuenta::TraficoDescartado);
        }
    }

    fn uno(&mut self, cuenta: CuentaDeTrafico, contadores: &mut Contadores) {
        self.sumar(cuenta, None, 1, contadores);
    }

    /// La pregunta propia salió hacia el bróker.
    pub(super) fn enviada(&mut self, c: &mut Contadores) {
        self.uno(CuentaDeTrafico::Enviadas, c);
    }

    /// Se quiso preguntar sin conexión.
    pub(super) fn sin_conexion(&mut self, c: &mut Contadores) {
        self.uno(CuentaDeTrafico::SinConexion, c);
    }

    /// Una pregunta propia terminó con alguna memoria.
    pub(super) fn con_respuesta(&mut self, c: &mut Contadores) {
        self.uno(CuentaDeTrafico::ConRespuesta, c);
    }

    /// El compañero `dueno` entregó `n` memorias.
    pub(super) fn memorias_recibidas(&mut self, dueno: &str, n: u32, c: &mut Contadores) {
        // Un 0 no es una memoria, y apuntarlo contaría al compañero.
        if n > 0 {
            let par = Some(HuellaDePar::de_dueno(dueno));
            self.sumar(CuentaDeTrafico::MemoriasRecibidas, par, u64::from(n), c);
        }
    }

    /// Llegó una pregunta ajena válida y nueva.
    pub(super) fn recibida(&mut self, c: &mut Contadores) {
        self.uno(CuentaDeTrafico::Recibidas, c);
    }

    /// Había memorias para una pregunta ajena.
    pub(super) fn contestable(&mut self, c: &mut Contadores) {
        self.uno(CuentaDeTrafico::Contestables, c);
    }

    /// Una pregunta ajena no se pudo atender.
    pub(super) fn sin_atender(&mut self, c: &mut Contadores) {
        self.uno(CuentaDeTrafico::SinAtender, c);
    }

    /// `n` entregas empezadas que no acabaron.
    pub(super) fn cortadas(&mut self, n: u64, c: &mut Contadores) {
        if n > 0 {
            self.sumar(CuentaDeTrafico::Cortadas, None, n, c);
        }
    }

    /// Se lleva todo lo pendiente.
    pub(super) fn tomar(&mut self) -> Vec<Apunte> {
        std::mem::take(&mut self.sumas)
            .into_iter()
            .map(|((cuenta, par), n)| Apunte { cuenta, par, n })
            .collect()
    }

    /// Devuelve lo que no se pudo volcar.
    pub(super) fn devolver(&mut self, apuntes: Vec<Apunte>, contadores: &mut Contadores) {
        for a in apuntes {
            self.sumar(a.cuenta, a.par, a.n, contadores);
        }
    }
}
