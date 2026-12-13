//! Juez continuo: regla de decisión de un experimento A/B o A/A sobre el uso real (porte de la
//! mitad estadística de `src/interleave.js`; el intercalado vive en [`super::intercalado`]).
//!
//! Sustituye la ceremonia de firma humana como mecanismo de decisión de configuraciones: una
//! regla beta-binomial decide sola al acumular muestra (la firma queda para `supersede` e
//! identidad, que son invariantes del proyecto).
//!
//! Aviso de fidelidad numérica: la probabilidad posterior usa `ln`, `exp`, `sin` y `ln_1p`. El
//! logaritmo es `ln_como_js` (fdlibm adoptado: los mismos bits que `Math.log` de V8); `exp`, `sin`
//! y `ln_1p` siguen siendo los de la biblioteca del sistema, cuyo último bit depende de la
//! plataforma (V8 lleva la suya), pendientes de decisión del dueño. La prueba diferencial fija la diferencia admitida (1e-10 relativa; la medida ronda 1e-12); las
//! DECISIONES (que comparan con `p_min`) coinciden salvo que la probabilidad caiga a menos de
//! unos 1e-15 del umbral, cosa que con muestras enteras no ocurre en la práctica.
//!
//! Puerta pública: [`probabilidad_posterior_de_b`], [`contar_victorias`], [`decidir_experimento`]
//! y sus tipos.

use super::intercalado::{atribuir_victoria_de_consulta, Equipo};
use crate::compat_js::{a_cadena_js, a_numero_js, ms_desde_iso};
use crate::hooks::canario::{
    CAMPO_FUENTE, CAMPO_PID, CAMPO_TS, FUENTE_MARCA_UTIL, FUENTE_RECALL_MANUAL,
};
use crate::inferencia::matematicas::ln_como_js;
use crate::json::Valor;
use std::collections::BTreeMap;

/// ln Γ(x), aproximación de Lanczos (determinista, error menor que 1e-10 para x > 0).
///
/// Los coeficientes se copian CON LOS MISMOS dígitos que `interleave.js`: acortarlos como sugiere
/// clippy podría cambiar el último bit del doble y con él el de la probabilidad final.
#[expect(
    clippy::excessive_precision,
    reason = "los coeficientes conservan los dígitos del original para la paridad bit a bit"
)]
fn ln_gamma(mut x: f64) -> f64 {
    const G: [f64; 8] = [
        676.5203681218851,
        -1259.1392167224028,
        771.32342877765313,
        -176.61502916214059,
        12.507343278686905,
        -0.13857109526572012,
        9.9843695780195716e-6,
        1.5056327351493116e-7,
    ];
    if x < 0.5 {
        // Reflexión: Γ(x)·Γ(1-x) = π / sin(πx).
        return ln_como_js(std::f64::consts::PI / (std::f64::consts::PI * x).sin())
            - ln_gamma(1.0 - x);
    }
    x -= 1.0;
    let mut acc = 0.99999999999980993;
    for (i, g) in G.iter().enumerate() {
        acc += g / (x + i as f64 + 1.0);
    }
    let t = x + G.len() as f64 - 0.5;
    0.5 * ln_como_js(2.0 * std::f64::consts::PI) + (x + 0.5) * ln_como_js(t) - t + ln_como_js(acc)
}

/// ln C(n, k) vía ln Γ, con `ln Γ(n + 1)` ya calculado: en la suma de la posterior `n` no cambia
/// entre sumandos y recalcularlo costaba un `ln_gamma` de tres por vuelta. Mismas restas en el
/// mismo orden que antes, así que el resultado es el mismo bit a bit.
fn ln_combinaciones(ln_gamma_n_mas_1: f64, n: f64, k: f64) -> f64 {
    ln_gamma_n_mas_1 - ln_gamma(k + 1.0) - ln_gamma(n - k + 1.0)
}

/// Probabilidad posterior de que B sea mejor que A.
///
/// Modelo: cada consulta con señal es un Bernoulli(p) a favor de B; con prior uniforme el
/// posterior es Beta(victorias_b + 1, victorias_a + 1). Devuelve P(p > 0,5), exacta para
/// parámetros enteros mediante la identidad binomial de la beta incompleta, sumada en espacio
/// logarítmico (sin desbordamiento por abajo hasta decenas de miles de muestras).
pub fn probabilidad_posterior_de_b(victorias_a: u64, victorias_b: u64) -> f64 {
    let m = (victorias_a + victorias_b + 1) as f64;
    let ln_mitad_m = m * ln_como_js(0.5);
    let ln_gamma_m_mas_1 = ln_gamma(m + 1.0);
    let mut acc = f64::NEG_INFINITY;
    for j in 0..=victorias_b {
        let t = ln_combinaciones(ln_gamma_m_mas_1, m, j as f64) + ln_mitad_m;
        acc = if acc == f64::NEG_INFINITY {
            t
        } else {
            acc.max(t) + (-(acc - t).abs()).exp().ln_1p()
        };
    }
    acc.exp()
}

/// Un experimento del que se cuentan victorias.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Experimento {
    /// Identificador del experimento.
    pub id: f64,
    /// Instante de creación en milisegundos desde la época: solo cuentan eventos posteriores.
    pub creado_en: f64,
}

/// Resultado de [`contar_victorias`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Victorias {
    /// Victorias del brazo A.
    pub a: u64,
    /// Victorias del brazo B.
    pub b: u64,
    /// Consultas del experimento vistas.
    pub consultas: u64,
}

/// Equipos de un evento: `ev.exp.teams ?? {}` con las letras `A` y `B` reconocidas.
fn equipos_de(evento: &Valor) -> BTreeMap<String, Equipo> {
    let mut equipos = BTreeMap::new();
    if let Some(Valor::Objeto(o)) = evento.campo("exp").and_then(|e| e.campo("teams")) {
        for (clave, v) in o.iter() {
            match v.como_texto() {
                Some("A") => equipos.insert(clave.to_string(), Equipo::A),
                Some("B") => equipos.insert(clave.to_string(), Equipo::B),
                _ => None,
            };
        }
    }
    equipos
}

/// Acredita victorias re-jugando los eventos del registro del canario (señal FUERTE v1).
///
/// Cada `mark_useful` vota por los equipos del `manual_recall` más reciente del MISMO `pid` (el
/// mismo emparejamiento que la telemetría); como mucho UNA victoria por recall (el primer lote de
/// marcas con ganador lo consume). Idempotente: el registro es de solo añadir y esto recalcula
/// siempre desde la creación del experimento.
///
/// Divergencias aceptadas: `ts` se lee con `ms_desde_iso` (solo ISO-8601; ver su documentación) y
/// el `pid` se compara como valor JSON primitivo (el `Map` de Node distinguiría objetos por
/// referencia, que un registro de líneas JSON jamás comparte).
pub fn contar_victorias(eventos: &[Valor], experimento: &Experimento) -> Victorias {
    let mut v = Victorias {
        a: 0,
        b: 0,
        consultas: 0,
    };
    // pid -> (equipos del último recall, ¿ya consumido?). `None` es el pid ausente (`undefined`).
    let mut ultimo: Vec<(Option<&Valor>, BTreeMap<String, Equipo>, bool)> = Vec::new();
    for ev in eventos {
        let pid = ev.campo(CAMPO_PID);
        if let Some(ts) = ev
            .campo(CAMPO_TS)
            .and_then(Valor::como_texto)
            .and_then(ms_desde_iso)
        {
            if (ts as f64) < experimento.creado_en {
                continue;
            }
        }
        let fuente = ev.campo(CAMPO_FUENTE).and_then(Valor::como_texto);
        if fuente == Some(FUENTE_RECALL_MANUAL)
            && ev
                .campo("exp")
                .and_then(|e| e.campo("exp_id"))
                .and_then(Valor::como_numero)
                == Some(experimento.id)
        {
            let equipos = equipos_de(ev);
            match ultimo.iter_mut().find(|(p, _, _)| *p == pid) {
                Some(entrada) => *entrada = (pid, equipos, false),
                None => ultimo.push((pid, equipos, false)),
            }
            v.consultas += 1;
        } else if fuente == Some(FUENTE_MARCA_UTIL) {
            let Some(marcas) = ev.campo("marks").and_then(Valor::como_lista) else {
                continue;
            };
            let Some(entrada) = ultimo.iter_mut().find(|(p, _, _)| *p == pid) else {
                continue;
            };
            if entrada.2 {
                continue;
            }
            let usados: Vec<String> = marcas
                .iter()
                .filter(|m| {
                    m.campo("value")
                        .filter(|x| !x.es_nulo())
                        .map_or(0.0, a_numero_js)
                        > 0.0
                })
                .map(|m| {
                    m.campo("id")
                        .map_or_else(|| "undefined".to_string(), a_cadena_js)
                })
                .collect();
            match atribuir_victoria_de_consulta(&entrada.1, &usados) {
                Some(Equipo::A) => {
                    v.a += 1;
                    entrada.2 = true;
                }
                Some(Equipo::B) => {
                    v.b += 1;
                    entrada.2 = true;
                }
                None => {}
            }
        }
    }
    v
}

/// Tipo de experimento (columna `experiments.kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TipoDeExperimento {
    /// Experimento real: el éxito es SEPARAR.
    #[default]
    Ab,
    /// Validación del juez con brazos idénticos: el éxito es NO separar.
    Aa,
}

/// Parámetros de [`decidir_experimento`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParametrosDelJuez {
    /// Confianza mínima para promover.
    pub p_min: f64,
    /// Consultas con señal mínimas antes de decidir.
    pub n_min: f64,
    /// Tope de un A/B: si al llegar no separa, se poda (gana A).
    pub n_max: f64,
    /// Tipo de experimento.
    pub tipo: TipoDeExperimento,
}

impl Default for ParametrosDelJuez {
    fn default() -> Self {
        ParametrosDelJuez {
            p_min: 0.95,
            n_min: 100.0,
            n_max: 1000.0,
            tipo: TipoDeExperimento::Ab,
        }
    }
}

/// Veredicto del juez.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Veredicto {
    /// Sigue acumulando muestra.
    EnCurso,
    /// Gana A.
    PromueveA,
    /// Gana B.
    PromueveB,
    /// A/B sin diferencia al agotar su presupuesto (gana A, el statu quo).
    NoSepara,
    /// A/A validado: el juez no inventó diferencias.
    AaCorrecto,
    /// A/A roto: el juez promovió un brazo entre brazos idénticos. Veredicto FINAL.
    AaFallido,
}

impl Veredicto {
    /// Identificador estable del veredicto (el que se guarda en `experiments`, aparece en el
    /// pulso y entiende `sellar_resultado`): su único dueño.
    pub const fn nombre(self) -> &'static str {
        match self {
            Veredicto::EnCurso => "running",
            Veredicto::PromueveA => "promote_a",
            Veredicto::PromueveB => "promote_b",
            Veredicto::NoSepara => "no_separa",
            Veredicto::AaCorrecto => "aa_ok",
            Veredicto::AaFallido => "aa_fail",
        }
    }
}

/// Decisión del juez con su probabilidad y su muestra.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Decision {
    /// Veredicto.
    pub veredicto: Veredicto,
    /// Probabilidad posterior de que B sea mejor.
    pub p_b: f64,
    /// Consultas con señal (victorias de A más de B).
    pub n: u64,
}

/// Regla de decisión automática del experimento. DOS reglas según el tipo, porque un A/A tiene la
/// semántica INVERTIDA respecto a un A/B:
///
/// - A/B (experimento real): el éxito es SEPARAR. Con `n >= n_min` y confianza `>= p_min`
///   promueve al ganador; si al llegar a `n_max` no ha separado se poda como inconcluyente
///   (`NoSepara`, gana A). `n_max` es el PRESUPUESTO de un A/B: hasta cuándo merece la pena
///   gastar tráfico en una diferencia que no aparece.
/// - A/A (validación del juez, brazos idénticos): el éxito es NO separar. Si promueve un brazo ha
///   inventado una diferencia inexistente (`AaFallido`, juez roto, veredicto FINAL). Si aguanta
///   hasta `2 * n_min` sin promover queda validado (`AaCorrecto`).
///
/// Por qué `2 * n_min` para sellar el A/A (causa raíz del bloqueo de septiembre de 2026): al A/A se
/// le aplicaba la regla del A/B y solo podía sellar por `n >= n_max`, un tope pensado para
/// rendirse ante un efecto ausente y no para AFIRMAR ausencia de sesgo. Con el tráfico real de un
/// motor personal (1-2 muestras acreditadas al día) eso eran años y toda la cola de experimentos
/// gateada por el `aa_ok` quedaba bloqueada sine die. `n_min` es la muestra mínima que el propio
/// juez exige para emitir cualquier veredicto; doblarla es el margen razonable para afirmar «no
/// separa». Antipatrón que evita: reutilizar el criterio de parada de un test de superioridad en
/// un test de equivalencia.
pub fn decidir_experimento(victorias_a: u64, victorias_b: u64, p: &ParametrosDelJuez) -> Decision {
    let n = victorias_a + victorias_b;
    let p_b = probabilidad_posterior_de_b(victorias_a, victorias_b);
    // «Separa» = muestra suficiente Y una de las dos colas supera la confianza mínima. Fuente única
    // de la condición: el A/B la usa para promover y el A/A para declararse roto.
    let separa = n as f64 >= p.n_min && (p_b >= p.p_min || 1.0 - p_b >= p.p_min);
    let veredicto = match p.tipo {
        TipoDeExperimento::Aa => {
            if separa {
                Veredicto::AaFallido
            } else if n as f64 >= 2.0 * p.n_min {
                Veredicto::AaCorrecto
            } else {
                Veredicto::EnCurso
            }
        }
        TipoDeExperimento::Ab => {
            if separa {
                if p_b >= p.p_min {
                    Veredicto::PromueveB
                } else {
                    Veredicto::PromueveA
                }
            } else if n as f64 >= p.n_max {
                Veredicto::NoSepara
            } else {
                Veredicto::EnCurso
            }
        }
    };
    Decision { veredicto, p_b, n }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn el_posterior_es_simetrico_y_monotono() {
        let p = probabilidad_posterior_de_b(10, 10);
        assert!((p - 0.5).abs() < 1e-9);
        assert!(probabilidad_posterior_de_b(5, 15) > 0.95);
        assert!(probabilidad_posterior_de_b(15, 5) < 0.05);
    }

    #[test]
    fn aa_sella_a_dos_veces_la_muestra_minima() {
        let p = ParametrosDelJuez {
            tipo: TipoDeExperimento::Aa,
            ..ParametrosDelJuez::default()
        };
        assert_eq!(
            decidir_experimento(100, 100, &p).veredicto,
            Veredicto::AaCorrecto
        );
        assert_eq!(
            decidir_experimento(50, 49, &p).veredicto,
            Veredicto::EnCurso
        );
        assert_eq!(
            decidir_experimento(10, 120, &p).veredicto,
            Veredicto::AaFallido
        );
    }
}
