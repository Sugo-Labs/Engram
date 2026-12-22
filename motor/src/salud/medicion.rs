//! La medición de los turnos en `engram verificar`: si el demonio en marcha ha dejado turnos sin
//! medir porque su cola estaba llena.
//!
//! El dato solo lo tiene el demonio (`admin.status`), así que entra por la costura
//! [`LectorDeMedicion`]. La rellena únicamente la orden `engram verificar`: preguntar exige abrir una
//! conexión con el demonio, y ni el instalador ni la herramienta `health` (que ya corre dentro de él)
//! la necesitan para su diagnóstico. Sin demonio, o con uno que no publica el dato, no hay línea.
//!
//! Puerta pública (del módulo padre): `medicion`, [`LectorDeMedicion`], [`del_demonio`].

use super::informe::{Estado, Informe};
use super::mundo::Mundo;
use crate::config::Config;
use crate::demonio::metodos::status::{CAMPO_DESCARTADAS, CAMPO_MEDIDAS};
use crate::json::Valor;
use crate::servicio::sistema::Sistema;
use crate::servicio::sistema_real::SistemaReal;
use std::path::Path;
use std::sync::Arc;

/// Quien dice cuántos turnos quedaron sin medir desde que arrancó el demonio; `None` si no hay dato.
pub type LectorDeMedicion = Arc<dyn Fn() -> Option<u64> + Send + Sync>;

/// La línea de la medición. Aviso y no fallo, y sin remedio: se pierde telemetría, no memoria, y no
/// hay orden que recupere lo que no se midió.
pub(super) fn medicion(mundo: &Mundo, informe: &mut Informe) {
    let (estado, detalle) = match (mundo.medicion)() {
        None => return,
        Some(0) => (Estado::Ok, "al día".to_string()),
        Some(n) => (
            Estado::Aviso,
            format!("{n} sin medir desde que arrancó el demonio, porque la cola estaba llena"),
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
pub fn del_demonio(raiz: &Path, ruta_bd: &Path, config: &Config) -> Option<u64> {
    SistemaReal::nuevo(raiz.to_path_buf(), ruta_bd.to_path_buf(), config.clone())
        .consultar_demonio()
        .as_ref()
        .and_then(sin_medir)
}

/// El dato dentro de la respuesta de `admin.status`; `None` si el demonio es anterior y no lo manda.
fn sin_medir(estado: &Valor) -> Option<u64> {
    let n = estado
        .campo(CAMPO_MEDIDAS)?
        .campo(CAMPO_DESCARTADAS)?
        .como_numero()?;
    (n >= 0.0).then_some(n as u64)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::leer;

    fn linea(dato: Option<u64>) -> Option<(Estado, String)> {
        let mut mundo = Mundo::de_prueba(&std::env::temp_dir().join("engram-salud-medicion"));
        mundo.medicion = Arc::new(move || dato);
        let mut informe = Informe::default();
        medicion(&mundo, &mut informe);
        assert!(informe.ok(), "nunca es un fallo");
        informe.comprobaciones.into_iter().next().map(|c| {
            assert!(c.remedio.is_none(), "no hay nada que ejecutar");
            (c.estado, format!("{}: {}", c.etiqueta, c.detalle))
        })
    }

    #[test]
    fn al_dia_con_descartes_y_sin_dato() {
        assert_eq!(
            linea(Some(0)),
            Some((Estado::Ok, "Medición de los turnos: al día".to_string()))
        );
        assert_eq!(
            linea(Some(7)),
            Some((
                Estado::Aviso,
                "Medición de los turnos: 7 sin medir desde que arrancó el demonio, porque la cola estaba llena"
                    .to_string()
            ))
        );
        assert_eq!(linea(None), None);
    }

    #[test]
    fn un_demonio_anterior_no_da_el_dato() {
        assert_eq!(sin_medir(&leer(r#"{"version":"5.1.0"}"#).unwrap()), None);
        assert_eq!(sin_medir(&leer(r#"{"turn_log":{}}"#).unwrap()), None);
        assert_eq!(
            sin_medir(&leer(r#"{"turn_log":{"dropped":3}}"#).unwrap()),
            Some(3)
        );
    }
}
