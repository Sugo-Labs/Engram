//! Política G-1, qué hace el reranker cuando calcula en el procesador: solo reordena los
//! primeros documentos cuyo coste estimado cabe en un presupuesto de tiempo
//! ([`PresupuestoProcesador::tramo`]), con el coste medido una vez por proceso
//! ([`CosteProcesador`]). La medida la toma el reranker; la regla vive aquí, pura.

use std::time::Duration;

/// Como mucho se reordenan tantos documentos en el procesador (G-1): cada uno cuesta del orden
/// de 0,2 s con la lesson entera, y más allá el recall tardaría segundos.
pub const DOCUMENTOS_MAXIMOS_PROCESADOR: usize = 5;

/// Con menos no hay orden que decidir: si no caben estos, el recall ordena por similitud.
pub const DOCUMENTOS_MINIMOS_PROCESADOR: usize = 2;

/// Tiempo que el reranker puede gastar en el procesador en un recall.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresupuestoProcesador {
    /// Sin tope: se puntúa todo el tramo de precisión. No sale de ninguna variable: es lo que
    /// pide quien no calcula en el procesador (la vía GPU) y las pruebas de paridad con Node,
    /// que puntúan el tramo entero en el procesador.
    SinLimite,
    /// Milisegundos (`ENGRAM_RERANK_CPU_MS`); 0 = no reordenar nunca en el procesador.
    Ms(u64),
}

/// Coste medido del reranker en este procesador, por token de pareja.
///
/// Se mide UNA vez por proceso y se mantiene: medido en cada recall, el número de documentos
/// reordenados cambiaría de un recall a otro con la carga de la máquina, y la misma consulta
/// daría órdenes distintos.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CosteProcesador {
    ns_por_token: f64,
}

impl CosteProcesador {
    /// Coste de una medida: `tokens` puntuados en `tiempo`. `None` sin tokens: no hay de qué
    /// deducir un coste.
    pub fn medido(tokens: usize, tiempo: Duration) -> Option<CosteProcesador> {
        (tokens > 0).then(|| CosteProcesador {
            ns_por_token: tiempo.as_nanos() as f64 / tokens as f64,
        })
    }

    /// Milisegundos estimados para puntuar `tokens` tokens.
    ///
    /// Lineal en los tokens: las capas lineales (el 90 % del cálculo) lo son, y la atención,
    /// cuadrática, pesa poco con las parejas de unos cientos de tokens del recall.
    pub fn ms(self, tokens: usize) -> f64 {
        self.ns_por_token * tokens as f64 / 1e6
    }
}

/// Decisión de G-1 para un recall.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TramoProcesador {
    /// Se puntúan los `n` primeros documentos del tramo de precisión.
    Primeros(usize),
    /// No caben los [`DOCUMENTOS_MINIMOS_PROCESADOR`]: el recall ordena por similitud y lo dice.
    /// `caben` es cuántos cabían (0 con presupuesto 0).
    NoCaben {
        /// Documentos que cabían en el presupuesto.
        caben: usize,
        /// Presupuesto de tiempo en ms.
        presupuesto_ms: u64,
    },
}

impl PresupuestoProcesador {
    /// La decisión cuando no depende del coste (sin límite: todos; 0: ninguno), o `None` si hay
    /// que medir. Existe para no calibrar ni tokenizar cuando la respuesta ya se sabe: con
    /// presupuesto 0 ni siquiera se carga el modelo.
    pub fn sin_medir(self, documentos: usize) -> Option<TramoProcesador> {
        match self {
            Self::SinLimite => Some(TramoProcesador::Primeros(documentos)),
            Self::Ms(0) => Some(TramoProcesador::NoCaben {
                caben: 0,
                presupuesto_ms: 0,
            }),
            Self::Ms(_) => None,
        }
    }

    /// Cuántos de los primeros documentos se reordenan. `tokens` son los de cada pareja
    /// (consulta y documento con sus símbolos), en el orden del recall.
    ///
    /// Se suman en orden mientras el coste estimado ACUMULADO no pase del presupuesto, hasta
    /// [`DOCUMENTOS_MAXIMOS_PROCESADOR`], y se corta en el primero que no cabe sin saltar a
    /// otro más corto: el tramo es un prefijo del orden por similitud, así que lo reordenado
    /// son los mejores candidatos y la cola queda intacta. Se acumula porque las parejas se
    /// puntúan en un solo lote: lo que cuenta es el tiempo del lote, no el de cada una.
    pub fn tramo(self, coste: CosteProcesador, tokens: &[usize]) -> TramoProcesador {
        if let Some(t) = self.sin_medir(tokens.len()) {
            return t;
        }
        let Self::Ms(presupuesto_ms) = self else {
            // `sin_medir` ya ha resuelto `SinLimite`: aquí solo llega un presupuesto positivo.
            return TramoProcesador::Primeros(tokens.len());
        };
        let tope = presupuesto_ms as f64;
        let mut acumulado = 0.0;
        let caben = tokens
            .iter()
            .take(DOCUMENTOS_MAXIMOS_PROCESADOR)
            .take_while(|&&t| {
                acumulado += coste.ms(t);
                acumulado <= tope
            })
            .count();
        if caben >= DOCUMENTOS_MINIMOS_PROCESADOR {
            TramoProcesador::Primeros(caben)
        } else {
            TramoProcesador::NoCaben {
                caben,
                presupuesto_ms,
            }
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// Un milisegundo por token: las cuentas de las pruebas se leen en milisegundos.
    fn un_ms_por_token() -> CosteProcesador {
        CosteProcesador::medido(1000, Duration::from_secs(1)).unwrap()
    }

    #[test]
    fn coste_medido_y_estimado() {
        assert_eq!(CosteProcesador::medido(0, Duration::from_secs(1)), None);
        let c = CosteProcesador::medido(128, Duration::from_millis(64)).unwrap();
        assert!((c.ms(256) - 128.0).abs() < 1e-9);
        assert_eq!(un_ms_por_token().ms(350), 350.0);
    }

    #[test]
    fn presupuesto_sin_medir() {
        assert_eq!(
            PresupuestoProcesador::SinLimite.sin_medir(30),
            Some(TramoProcesador::Primeros(30))
        );
        let nunca = TramoProcesador::NoCaben {
            caben: 0,
            presupuesto_ms: 0,
        };
        assert_eq!(PresupuestoProcesador::Ms(0).sin_medir(30), Some(nunca));
        assert_eq!(PresupuestoProcesador::Ms(600).sin_medir(30), None);
        // Con presupuesto 0 no se reordena aunque el coste fuese nulo.
        let gratis = CosteProcesador::medido(1, Duration::ZERO).unwrap();
        assert_eq!(PresupuestoProcesador::Ms(0).tramo(gratis, &[1, 1]), nunca);
        assert_eq!(
            PresupuestoProcesador::SinLimite.tramo(un_ms_por_token(), &[9999; 7]),
            TramoProcesador::Primeros(7)
        );
    }

    #[test]
    fn tramo_por_presupuesto() {
        let c = un_ms_por_token();
        let tramo = |ms, tokens: &[usize]| PresupuestoProcesador::Ms(ms).tramo(c, tokens);
        // El caso de la especificación: unos 200 ms por documento y 600 ms, tres documentos.
        assert_eq!(tramo(600, &[200; 30]), TramoProcesador::Primeros(3));
        // El límite es inclusivo y se mira el acumulado.
        assert_eq!(tramo(599, &[200; 30]), TramoProcesador::Primeros(2));
        assert_eq!(
            tramo(399, &[200; 30]),
            TramoProcesador::NoCaben {
                caben: 1,
                presupuesto_ms: 399
            }
        );
        // Nunca más del máximo, aunque quepan.
        assert_eq!(tramo(600, &[1; 30]), TramoProcesador::Primeros(5));
        // Menos documentos que el máximo: todos, si caben.
        assert_eq!(tramo(600, &[100, 100]), TramoProcesador::Primeros(2));
        // Se corta en el primero que no cabe: no se salta a uno más corto.
        assert_eq!(
            tramo(600, &[100, 500, 10, 10]),
            TramoProcesador::Primeros(2)
        );
        assert_eq!(
            tramo(600, &[700, 1, 1]),
            TramoProcesador::NoCaben {
                caben: 0,
                presupuesto_ms: 600
            }
        );
    }
}
