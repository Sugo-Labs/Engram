//! Dueño de la fecha de corte de los borrados masivos por antigüedad.
//!
//! CAUSA RAÍZ (auditoría 09/12, M4-06): `sesiones::podar`, `grafo::podar_corecall` y
//! `pendientes::handoff::barrer_handoffs` calculaban `ahora - ventana` con la ventana recibida sin
//! validar. Una ventana negativa (o `-inf`) pone el corte en el futuro y borra TODAS las sesiones,
//! todos los pares de co-recall o todos los handoffs de una sola vez; si el valor viene de un `.env`
//! o de un argumento, un signo mal puesto destruye datos. Con `NaN` el corte no es una fecha y no
//! borraría nada, en silencio. La regla vive aquí una vez y las tres poda la piden.
//!
//! Puerta pública: [`corte_de_poda`].

use crate::error::ErrorAlmacen;

/// Fecha de corte (ms) de una poda: `ahora - ventana_ms`.
///
/// # Errors
///
/// [`ErrorAlmacen::Regla`] si la ventana es negativa, `NaN` o infinita (una poda no borra por una
/// ventana que no es una duración).
pub(crate) fn corte_de_poda(ahora: i64, ventana_ms: f64) -> Result<f64, ErrorAlmacen> {
    if !ventana_ms.is_finite() || ventana_ms < 0.0 {
        return Err(ErrorAlmacen::Regla {
            mensaje: format!(
                "ventana de poda no válida ({ventana_ms}): debe ser un número finito no negativo"
            ),
        });
    }
    Ok(ahora as f64 - ventana_ms)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn solo_las_ventanas_finitas_y_no_negativas_dan_un_corte() {
        assert_eq!(corte_de_poda(1_000, 400.0).unwrap(), 600.0);
        assert_eq!(corte_de_poda(1_000, 0.0).unwrap(), 1_000.0);
        for mala in [-1.0, f64::NEG_INFINITY, f64::INFINITY, f64::NAN] {
            assert!(matches!(
                corte_de_poda(1_000, mala),
                Err(ErrorAlmacen::Regla { .. })
            ));
        }
    }
}
