//! Una pregunta a la Colmena en vuelo, vista desde el recall: la herramienta la lanza con el
//! vector y la recoge al final, con lo que quede del presupuesto.
//!
//! Aquí solo se traduce: cómo acabó la espera ([`FalloDeRespuesta`] o el resultado del asker) a un
//! [`DesenlaceDeLaPregunta`], y de él a la sección y la telemetría con [`componer`], que es la que
//! decide qué se enseña. La regla de oro («un percance remoto es una línea, jamás un error del
//! recall») se cumple porque `recoger` no devuelve `Result`.

use std::sync::Weak;
use std::time::{Duration, Instant};

use super::anfitrion::DEMONIO_APAGANDOSE;
use crate::almacen::colmena::ya_es_local;
use crate::colmena::consulta::{ConsultaResuelta, EstadoDeLaConsulta};
use crate::colmena::enlace::{FalloDeRespuesta, RespuestaEnCurso};
use crate::colmena::recall::{componer, DesenlaceDeLaPregunta};
use crate::colmena::seccion::ResultadoDelAsker;
use crate::demonio::estado::Estado;
use crate::herramientas::PreguntaEnVuelo;
use crate::json::Objeto;

/// Qué se espera: la respuesta del enlace o, si el demonio no tiene enlace (colmena sin alta, sin
/// URL, identidad ilegible o ya parado), nada que esperar.
pub(super) enum Espera {
    /// La orden entró en la cola del enlace (o ni entró: la respuesta lo sabe).
    Enlace(RespuestaEnCurso<ResultadoDelAsker>),
    /// No hay enlace: la pregunta se resuelve sola como «sin conexión».
    SinEnlace,
}

/// La pregunta de un recall a la Colmena.
pub struct PreguntaDelDemonio {
    espera: Espera,
    /// Instante de lanzamiento: de él salen lo que se esperó y lo que queda de presupuesto. Reloj
    /// monotónico: son duraciones, no fechas.
    inicio: Instant,
    /// Techo duro de la espera, el presupuesto TOTAL (el que viaja al asker lleva el margen
    /// restado, y por eso el asker termina siempre antes que este techo).
    techo: Duration,
    /// Para deduplicar contra el corpus propio (`ya_es_local`).
    estado: Weak<Estado>,
}

impl PreguntaDelDemonio {
    /// Una pregunta recién lanzada.
    pub(super) fn nueva(espera: Espera, techo: Duration, estado: Weak<Estado>) -> Self {
        Self {
            espera,
            inicio: Instant::now(),
            techo,
            estado,
        }
    }
}

/// Milisegundos de una duración, como número de la telemetría.
fn en_ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1_000.0
}

/// Cómo acabó la espera: `esperado` es lo que se tardó y `techo` el presupuesto total.
///
/// `resultados: None` es una pregunta que no llegó a resolverse (sin conexión con el bróker,
/// rechazada o perdida): `sin_conexion`. Una orden que no entró en la cola o un hilo que ya no
/// está son `error`, con su causa en la línea: no son «el bróker no está», son una avería local que
/// quien lee el recall debe poder ver.
pub(super) fn desenlace_de(
    espera: Option<Result<ResultadoDelAsker, FalloDeRespuesta>>,
    esperado: Duration,
    techo: Duration,
) -> DesenlaceDeLaPregunta {
    match espera {
        None => DesenlaceDeLaPregunta::SinConexion {
            ms: en_ms(esperado),
        },
        Some(Ok(mut r)) if r.resultados.is_some() => {
            // La duración que cuenta es la del recall (desde que se lanzó), no la interna del
            // asker, como en Node.
            r.ms = Some(en_ms(esperado));
            DesenlaceDeLaPregunta::Respondida(r)
        }
        Some(Ok(_)) => DesenlaceDeLaPregunta::SinConexion {
            ms: en_ms(esperado),
        },
        Some(Err(FalloDeRespuesta::Vencida)) => DesenlaceDeLaPregunta::Vencida { ms: en_ms(techo) },
        Some(Err(fallo @ (FalloDeRespuesta::ColaLlena | FalloDeRespuesta::SinEnlace))) => {
            DesenlaceDeLaPregunta::Fallida {
                motivo: fallo.motivo().to_owned(),
                ms: en_ms(esperado),
            }
        }
    }
}

/// De cómo acabó una pregunta explícita a lo que se le cuenta a la consola: la misma traducción de
/// estados que el recall (`desenlace_de`), con la deduplicación contra el corpus propio y SIN la
/// vista corta de la sección (aquí se enseña todo lo nuevo, agrupado por nodo). Si el corpus no se
/// puede leer el fallo queda dicho en el estado (D-427): una respuesta ajena no se da por buena sin
/// saber si ya era mía.
pub(super) fn resolver_consulta(
    desenlace: DesenlaceDeLaPregunta,
    estado: &Estado,
) -> ConsultaResuelta {
    match desenlace {
        DesenlaceDeLaPregunta::Respondida(r) => {
            let compuesta = estado
                .base
                .con(|a| a.leer(|l| ConsultaResuelta::componer(&r, |t, le| ya_es_local(l, t, le))));
            compuesta.unwrap_or_else(|e| {
                ConsultaResuelta::sin_entregas(EstadoDeLaConsulta::Error(e.mensaje_cliente()), r.ms)
            })
        }
        DesenlaceDeLaPregunta::SinConexion { ms } => {
            ConsultaResuelta::sin_entregas(EstadoDeLaConsulta::SinConexion, Some(ms))
        }
        DesenlaceDeLaPregunta::Vencida { ms } => {
            ConsultaResuelta::sin_entregas(EstadoDeLaConsulta::Timeout, Some(ms))
        }
        DesenlaceDeLaPregunta::Fallida { motivo, ms } => {
            ConsultaResuelta::sin_entregas(EstadoDeLaConsulta::Error(motivo), Some(ms))
        }
    }
}

impl PreguntaEnVuelo for PreguntaDelDemonio {
    fn recoger(self: Box<Self>) -> (String, Objeto) {
        let restante = self.techo.saturating_sub(self.inicio.elapsed());
        let recogida = match &self.espera {
            Espera::Enlace(r) => Some(r.recoger(restante)),
            Espera::SinEnlace => None,
        };
        let desenlace = desenlace_de(recogida, self.inicio.elapsed(), self.techo);
        // Una sola lectura del corpus para todos los Sparks remotos. Si el almacén ya no está (el
        // demonio se apaga) o falla, el fallo queda DICHO en la línea del recall.
        let en_el_corpus = self.estado.upgrade().map(|e| {
            e.base
                .con(|a| a.leer(|l| Ok(componer(&desenlace, |t, le| ya_es_local(l, t, le)))))
        });
        match en_el_corpus {
            Some(Ok(compuesto)) => compuesto,
            Some(Err(e)) => {
                let motivo = e.mensaje_cliente();
                componer(&desenlace, |_, _| Err::<bool, _>(motivo.clone()))
            }
            None => componer(&desenlace, |_, _| Err::<bool, _>(DEMONIO_APAGANDOSE)),
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    const TECHO: Duration = Duration::from_millis(3_000);

    fn con_resultados() -> ResultadoDelAsker {
        ResultadoDelAsker {
            resultados: Some(vec![]),
            ms: Some(1.0),
        }
    }

    #[test]
    fn sin_enlace_o_sin_resolver_es_sin_conexion() {
        let esperado = Duration::from_millis(7);
        assert_eq!(
            desenlace_de(None, esperado, TECHO),
            DesenlaceDeLaPregunta::SinConexion { ms: 7.0 }
        );
        let sin_resolver = ResultadoDelAsker {
            resultados: None,
            ms: None,
        };
        assert_eq!(
            desenlace_de(Some(Ok(sin_resolver)), esperado, TECHO),
            DesenlaceDeLaPregunta::SinConexion { ms: 7.0 }
        );
    }

    /// La duración de un resultado es la del recall, no la interna del asker.
    #[test]
    fn un_resultado_lleva_lo_esperado_por_el_recall() {
        let d = desenlace_de(Some(Ok(con_resultados())), Duration::from_millis(42), TECHO);
        assert_eq!(
            d,
            DesenlaceDeLaPregunta::Respondida(ResultadoDelAsker {
                resultados: Some(vec![]),
                ms: Some(42.0),
            })
        );
    }

    #[test]
    fn vencida_cuenta_el_presupuesto_entero_y_las_averias_locales_son_error() {
        let esperado = Duration::from_millis(5);
        assert_eq!(
            desenlace_de(Some(Err(FalloDeRespuesta::Vencida)), esperado, TECHO),
            DesenlaceDeLaPregunta::Vencida { ms: 3_000.0 }
        );
        let colas = desenlace_de(Some(Err(FalloDeRespuesta::ColaLlena)), esperado, TECHO);
        let hilo = desenlace_de(Some(Err(FalloDeRespuesta::SinEnlace)), esperado, TECHO);
        for (d, parte) in [(colas, "cola"), (hilo, "hilo")] {
            match d {
                DesenlaceDeLaPregunta::Fallida { motivo, ms } => {
                    assert!(motivo.contains(parte), "{motivo}");
                    assert_eq!(ms, 5.0);
                }
                otro @ (DesenlaceDeLaPregunta::Respondida(_)
                | DesenlaceDeLaPregunta::SinConexion { .. }
                | DesenlaceDeLaPregunta::Vencida { .. }) => panic!("debía ser Fallida: {otro:?}"),
            }
        }
    }
}
