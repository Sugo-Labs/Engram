//! Utillaje común de las pruebas de la política: preferencias desde pares de variables y
//! sondeos de gráficas inventadas. Lo comparten las pruebas de `preferencia`, `eleccion` y
//! `estado`; vive aquí para no copiarlo en cada una.

use super::{preferencia, DispositivoCuda, Eleccion, Preferencia, Sondeo};
use crate::config::Config;

pub(super) fn pref(pares: &[(&str, &str)]) -> Preferencia {
    preferencia(&Config::desde_pares(pares.iter().copied()))
}

pub(super) fn cuda(indice: i32, cap: (i32, i32)) -> DispositivoCuda {
    DispositivoCuda {
        indice,
        nombre: format!("GPU de prueba {indice}"),
        capacidad: cap,
        multiprocesadores: 40,
        memoria_total: 8 << 30,
        modo_computo: 0,
        integrada: false,
    }
}

pub(super) fn sondeo(dispositivos: Vec<DispositivoCuda>) -> Sondeo {
    Sondeo {
        version_controlador: Some(12080),
        dispositivos,
        error: None,
    }
}

pub(super) fn cuda_pedida() -> Preferencia {
    pref(&[("ENGRAM_GPU", "cuda")])
}

pub(super) fn motivo(e: Eleccion) -> String {
    match e {
        Eleccion::Procesador { motivo } => motivo,
        otra => panic!("se esperaba procesador, salió {otra:?}"),
    }
}
