//! La medición de los turnos en `engram verificar`: si el demonio en marcha ha dejado turnos sin
//! medir, porque su cola estaba llena o por un fallo.
//!
//! El dato solo lo tiene el demonio (`admin.status`), así que entra por la costura
//! [`LectorDeMedicion`]. La rellena únicamente la orden `engram verificar`: preguntar exige abrir una
//! conexión con el demonio, y ni el instalador ni la herramienta `health` (que ya corre dentro de él)
//! la necesitan para su diagnóstico. Sin demonio, o con uno que no publica el dato, no hay línea.
//!
//! Puerta pública (del módulo padre): `medicion`, [`LectorDeMedicion`], [`SinMedir`], [`del_demonio`].

use super::informe::{Estado, Informe};
use super::mundo::Mundo;
use crate::config::Config;
use crate::demonio::metodos::status::{CAMPO_DESCARTADAS, CAMPO_FALLIDAS, CAMPO_MEDIDAS};
use crate::json::Valor;
use crate::servicio::sistema::Sistema;
use crate::servicio::sistema_real::SistemaReal;
use std::path::Path;
use std::sync::Arc;

/// Turnos sin medir desde que arrancó el demonio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SinMedir {
    /// Porque la cola estaba llena.
    pub descartadas: u64,
    /// Por un fallo, cuya causa queda en el registro del demonio.
    pub fallidas: u64,
}

/// Quien dice cuántos turnos quedaron sin medir; `None` si no hay dato.
pub type LectorDeMedicion = Arc<dyn Fn() -> Option<SinMedir> + Send + Sync>;

/// La línea de la medición. Aviso y no fallo, y sin remedio: se pierde telemetría, no memoria, y no
/// hay orden que recupere lo que no se midió.
pub(super) fn medicion(mundo: &Mundo, informe: &mut Informe) {
    let Some(SinMedir {
        descartadas: d,
        fallidas: f,
    }) = (mundo.medicion)()
    else {
        return;
    };
    let (estado, detalle) = match (d, f) {
        (0, 0) => (Estado::Ok, "al día".to_string()),
        (_, 0) => (
            Estado::Aviso,
            format!("{d} sin medir desde que arrancó el demonio, porque la cola estaba llena"),
        ),
        (0, _) => (
            Estado::Aviso,
            format!(
                "{f} sin medir por un fallo desde que arrancó el demonio; la causa está en su registro"
            ),
        ),
        _ => (
            Estado::Aviso,
            format!(
                "{d} sin medir porque la cola estaba llena y {f} por un fallo, desde que arrancó el demonio; la causa de los fallos está en su registro"
            ),
        ),
    };
    informe.anadir(
        "medicion_turnos",
        "Medición de los turnos",
        estado,
        detalle,
        None,
    );
}

/// Pregunta al demonio de `ruta_bd`, sin arrancarlo si no está.
pub fn del_demonio(raiz: &Path, ruta_bd: &Path, config: &Config) -> Option<SinMedir> {
    SistemaReal::nuevo(raiz.to_path_buf(), ruta_bd.to_path_buf(), config.clone())
        .consultar_demonio()
        .as_ref()
        .and_then(sin_medir)
}

/// El dato dentro de la respuesta de `admin.status`; `None` si el demonio es anterior y no lo manda.
fn sin_medir(estado: &Valor) -> Option<SinMedir> {
    let medidas = estado.campo(CAMPO_MEDIDAS)?;
    let cuenta = |campo| {
        let n = medidas.campo(campo)?.como_numero()?;
        (n >= 0.0).then_some(n as u64)
    };
    Some(SinMedir {
        descartadas: cuenta(CAMPO_DESCARTADAS)?,
        fallidas: cuenta(CAMPO_FALLIDAS).unwrap_or(0),
    })
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::leer;

    fn linea(dato: Option<(u64, u64)>) -> Option<(Estado, String)> {
        let mut mundo = Mundo::de_prueba(&std::env::temp_dir().join("engram-salud-medicion"));
        let dato = dato.map(|(descartadas, fallidas)| SinMedir {
            descartadas,
            fallidas,
        });
        mundo.medicion = Arc::new(move || dato);
        let mut informe = Informe::default();
        medicion(&mundo, &mut informe);
        assert!(informe.ok(), "nunca es un fallo");
        informe.comprobaciones.into_iter().next().map(|c| {
            assert!(c.remedio.is_none(), "no hay nada que ejecutar");
            (c.estado, format!("{}: {}", c.etiqueta, c.detalle))
        })
    }

    fn aviso(detalle: &str) -> Option<(Estado, String)> {
        Some((Estado::Aviso, format!("Medición de los turnos: {detalle}")))
    }

    #[test]
    fn al_dia_y_sin_dato() {
        assert_eq!(
            linea(Some((0, 0))),
            Some((Estado::Ok, "Medición de los turnos: al día".to_string()))
        );
        assert_eq!(linea(None), None);
    }

    #[test]
    fn solo_descartadas() {
        assert_eq!(
            linea(Some((7, 0))),
            aviso("7 sin medir desde que arrancó el demonio, porque la cola estaba llena")
        );
    }

    #[test]
    fn solo_fallidas() {
        assert_eq!(
            linea(Some((0, 2))),
            aviso(
                "2 sin medir por un fallo desde que arrancó el demonio; la causa está en su registro"
            )
        );
    }

    #[test]
    fn descartadas_y_fallidas() {
        assert_eq!(
            linea(Some((7, 2))),
            aviso(
                "7 sin medir porque la cola estaba llena y 2 por un fallo, desde que arrancó el demonio; la causa de los fallos está en su registro"
            )
        );
    }

    #[test]
    fn lee_los_nombres_de_la_respuesta() {
        let lee = |t| sin_medir(&leer(t).unwrap());
        assert_eq!(lee(r#"{"version":"5.1.0"}"#), None);
        assert_eq!(lee(r#"{"turn_log":{}}"#), None);
        assert_eq!(
            lee(r#"{"turn_log":{"dropped":3}}"#),
            Some(SinMedir {
                descartadas: 3,
                fallidas: 0
            })
        );
        assert_eq!(
            lee(r#"{"turn_log":{"dropped":3,"failed":4}}"#),
            Some(SinMedir {
                descartadas: 3,
                fallidas: 4
            })
        );
    }
}
