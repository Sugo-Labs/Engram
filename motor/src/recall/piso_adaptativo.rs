//! Piso adaptativo del umbral de similitud del recall (porte de `src/adaptive-floor.js`).
//!
//! El `threshold` de `recall()` es un POST-FILTRO sobre candidatos que el KNN ya trajo ordenados:
//! relajar el piso no exige volver a buscar. Se hace en UNA pasada: entran TODOS los candidatos
//! con proximidad mayor o igual que `estricto`; si no llegan a `objetivo_n`, se rellena con los
//! siguientes mejores hasta `objetivo_n` (el piso absoluto sigue siendo el umbral ordinario, que
//! ya filtró aguas arriba).
//!
//! Así una consulta DENSA devuelve solo lo fuerte (ahorro de tokens del agente) y una ESCASA
//! conserva sus `objetivo_n` resultados (la serendipia no muere por inanición). Es palanca de la
//! familia UMBRAL: decide CUÁLES entran, nunca toca el render ni el reordenado final.
//!
//! Opt-in puro: sin la opción el recall es idéntico al previo. Los valores por defecto salen del
//! barrido del banco dorado de Node (12/06/2026): con `objetivo_n = 8` la serendipia se recupera
//! entera y recall@5 queda intacto ahorrando un 47 % de Sparks devueltos; con 5 la serendipia
//! cae de 0,6 a 0,5.
//!
//! Junto al piso vive el CORTE RELATIVO ([`aplicar_corte_relativo`]): con un suelo absoluto bajo
//! (el que exige el ruido de las consultas cortas) entra mucha cola de relevancia media cuando la
//! consulta tiene un acierto claro; el corte la poda midiendo desde el MEJOR resultado, no desde
//! un número fijo, así que no sube el suelo de las consultas difusas. Los dos deciden CUÁLES entran.
//!
//! Puerta pública: [`ConId`], [`ConProximidad`], [`OpcionAdaptativa`], [`normalizar_opcion_adaptativa`],
//! [`aplicar_piso_adaptativo`], [`aplicar_corte_relativo`], [`ESTRICTO_PREDETERMINADO`],
//! [`OBJETIVO_PREDETERMINADO`].

use crate::compat_js::{a_cadena_js, es_entero_js, ordenar_js};
use crate::error::ErrorOpcionRecall;
use crate::json::Valor;
use std::collections::HashSet;

/// Arranque estricto de reserva en escala e5, cuando NO hay umbral orgánico inyectado. Bajo
/// qwen 0,90 supera el percentil 99 de lo relevante (~0,82) y el brazo «estricto» moriría: por
/// eso quien llama inyecta el umbral orgánico (`estricto_adaptativo`, ~0,79) cuando los umbrales
/// orgánicos están activos.
pub const ESTRICTO_PREDETERMINADO: f64 = 0.90;

/// Resultados garantizados al relajar el piso.
pub const OBJETIVO_PREDETERMINADO: usize = 8;

/// Todo lo que el recall reconoce por identificador de memoria (los candidatos supervivientes
/// del piso adaptativo, los resultados que se intercalan entre dos brazos...).
pub trait ConId {
    /// Identificador de la memoria.
    fn id(&self) -> i64;
}

/// Una referencia reconoce lo mismo que lo referido. Es lo que deja encadenar las etapas del recall
/// (umbral, corte relativo, piso adaptativo, reordenado) sobre `Vec<&T>`: cada etapa clona un
/// puntero y no la fila entera con su `Memoria` (hasta 4.096 filas por petición).
impl<T: ConId + ?Sized> ConId for &T {
    fn id(&self) -> i64 {
        (**self).id()
    }
}

/// Lo que el piso adaptativo (y la profundidad automática) necesitan de un candidato del recall.
///
/// Un rasgo y no una estructura fija: el candidato real arrastra decenas de campos del almacén y
/// copiarlo a una estructura propia en cada etapa del recall sería coste puro.
pub trait ConProximidad: ConId {
    /// Similitud coseno del trigger con la consulta.
    fn similitud(&self) -> f64;
    /// Similitud de la lección con la consulta; solo existe en modo dual.
    fn sim_leccion(&self) -> Option<f64>;
}

impl<T: ConProximidad + ?Sized> ConProximidad for &T {
    fn similitud(&self) -> f64 {
        (**self).similitud()
    }
    fn sim_leccion(&self) -> Option<f64> {
        (**self).sim_leccion()
    }
}

/// Proximidad que gobierna el umbral y el piso adaptativo: la MISMA del filtro ordinario del
/// recall (en modo dual un candidato vale por su MEJOR espacio).
pub fn proximidad_de<T: ConProximidad>(candidato: &T) -> f64 {
    match candidato.sim_leccion() {
        Some(l) => candidato.similitud().max(l),
        None => candidato.similitud(),
    }
}

/// Opción `adaptive` ya validada.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OpcionAdaptativa {
    /// Proximidad a partir de la cual un candidato entra siempre.
    pub estricto: f64,
    /// Resultados garantizados si los fuertes no llegan.
    pub objetivo_n: usize,
}

/// Normaliza y valida la opción `adaptive` de `recall()`: `true` (valores por defecto) u objeto
/// `{strict?, target_n?}`. `None`, `null` y `false` la apagan (devuelve `Ok(None)`).
///
/// `estricto_por_defecto` es el arranque que se usa cuando el llamador no fija `strict`: el
/// motor inyecta aquí el umbral orgánico del embebedor activo (el módulo recibe el valor, no
/// importa la configuración orgánica).
///
/// Nunca degrada en silencio: un valor inválido es un error legible.
///
/// # Errors
///
/// [`ErrorOpcionRecall`] si el valor no es `true`, `false`, `null` ni un objeto, o si `strict` o
/// `target_n` no son válidos.
pub fn normalizar_opcion_adaptativa(
    adaptativo: Option<&Valor>,
    estricto_por_defecto: Option<f64>,
) -> Result<Option<OpcionAdaptativa>, ErrorOpcionRecall> {
    let objeto = match adaptativo {
        None | Some(Valor::Nulo) | Some(Valor::Booleano(false)) => return Ok(None),
        Some(Valor::Booleano(true)) => None,
        Some(Valor::Objeto(o)) => Some(o),
        // Números, cadenas y listas: `typeof raw !== 'object' || Array.isArray(raw)`.
        Some(_) => {
            return Err(ErrorOpcionRecall::Tipo(
                "adaptive: debe ser true o un objeto {strict?, target_n?}.".to_string(),
            ))
        }
    };
    // `a ?? b`: ausente o `null` caen al valor siguiente.
    let campo = |nombre: &str| {
        objeto
            .and_then(|o| o.obtener(nombre))
            .filter(|v| !v.es_nulo())
    };
    let estricto_valor = campo("strict");
    let estricto = match estricto_valor {
        Some(v) => v.como_numero(),
        None => Some(estricto_por_defecto.unwrap_or(ESTRICTO_PREDETERMINADO)),
    };
    // `!(strict > 0 && strict <= 1)` también rechaza NaN y cualquier tipo que no sea número.
    let Some(estricto) = estricto.filter(|e| *e > 0.0 && *e <= 1.0) else {
        let recibido = estricto_valor.map_or_else(
            || {
                a_cadena_js(&Valor::Numero(
                    estricto_por_defecto.unwrap_or(ESTRICTO_PREDETERMINADO),
                ))
            },
            a_cadena_js,
        );
        return Err(ErrorOpcionRecall::Rango(format!(
            "adaptive.strict: debe ser un número en (0, 1]; recibido «{recibido}»."
        )));
    };
    let objetivo = campo("target_n");
    let valido = match objetivo {
        None => Some(OBJETIVO_PREDETERMINADO as f64),
        // `Number.isInteger(x) && x >= 0`.
        Some(Valor::Numero(n)) if es_entero_js(*n) && *n >= 0.0 => Some(*n),
        Some(_) => None,
    };
    let Some(objetivo_n) = valido else {
        let recibido = objetivo.map_or_else(String::new, a_cadena_js);
        return Err(ErrorOpcionRecall::Rango(format!(
            "adaptive.target_n: debe ser un entero >= 0; recibido «{recibido}»."
        )));
    };
    Ok(Some(OpcionAdaptativa {
        estricto,
        // `as usize` satura: un objetivo astronómico equivale a «todos», como `slice` en JS.
        objetivo_n: objetivo_n as usize,
    }))
}

/// Corte relativo al mejor: conserva los candidatos cuya proximidad no queda más de `distancia`
/// por debajo de la MEJOR del conjunto, en su orden. Sin `distancia` (`None`) o sin candidatos
/// devuelve la entrada tal cual. La entrada ya pasó el umbral ordinario, así que «el mejor» es el
/// mejor de lo que de verdad se iba a devolver. Dueño único de la regla (su constante, con el
/// porqué de su valor, es `CORTE_RELATIVO` de `umbrales_organicos`).
pub fn aplicar_corte_relativo<T: ConProximidad + Clone>(
    candidatos: &[T],
    distancia: Option<f64>,
) -> Vec<T> {
    let Some(d) = distancia else {
        return candidatos.to_vec();
    };
    let mejor = candidatos
        .iter()
        .map(proximidad_de)
        .fold(f64::NEG_INFINITY, f64::max);
    // Un conjunto vacío da `-inf` y no deja pasar a nadie, que es lo correcto: no hay nada.
    candidatos
        .iter()
        .filter(|c| proximidad_de(*c) >= mejor - d)
        .cloned()
        .collect()
}

/// Aplica el piso adaptativo sobre candidatos YA filtrados por el umbral ordinario. No muta la
/// entrada y conserva el orden relativo de los supervivientes (el reordenado final del recall
/// opera después sobre lo que sobreviva).
///
/// - Todo candidato con proximidad mayor o igual que `estricto` entra SIEMPRE (sin techo: lo pone
///   `top_k` aguas abajo).
/// - Si los fuertes no llegan a `objetivo_n`, se rellena con los mejores del resto por
///   proximidad descendente.
/// - `objetivo_n = 0` es corte estricto puro.
/// - Sin opción (`None`) o sin candidatos, devuelve la entrada tal cual.
///
/// Los supervivientes se reconocen por `id`, como en Node: dos candidatos con el mismo `id`
/// entran o salen juntos.
pub fn aplicar_piso_adaptativo<T: ConProximidad + Clone>(
    candidatos: &[T],
    adaptativo: Option<&OpcionAdaptativa>,
) -> Vec<T> {
    let Some(a) = adaptativo.filter(|_| !candidatos.is_empty()) else {
        return candidatos.to_vec();
    };
    let fuertes: Vec<&T> = candidatos
        .iter()
        .filter(|c| proximidad_de(*c) >= a.estricto)
        .collect();
    if fuertes.len() == candidatos.len() {
        return candidatos.to_vec();
    }
    // Densa: solo lo fuerte.
    if fuertes.len() >= a.objetivo_n {
        return fuertes.into_iter().cloned().collect();
    }
    // Escasa: relajar el piso = completar con los mejores del resto hasta `objetivo_n`. El orden
    // es el de V8 (`sort((a, b) => prox(b) - prox(a))`): estable, de mayor a menor proximidad.
    let mut resto: Vec<&T> = candidatos
        .iter()
        .filter(|c| proximidad_de(*c) < a.estricto)
        .collect();
    ordenar_js(&mut resto, |x, y| proximidad_de(*y) - proximidad_de(*x));
    let faltan = a.objetivo_n - fuertes.len();
    let conservados: HashSet<i64> = fuertes
        .iter()
        .map(|c| c.id())
        .chain(resto.iter().take(faltan).map(|c| c.id()))
        .collect();
    candidatos
        .iter()
        .filter(|c| conservados.contains(&c.id()))
        .cloned()
        .collect()
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[derive(Clone, Debug, PartialEq)]
    struct C(i64, f64, Option<f64>);
    impl ConId for C {
        fn id(&self) -> i64 {
            self.0
        }
    }
    impl ConProximidad for C {
        fn similitud(&self) -> f64 {
            self.1
        }
        fn sim_leccion(&self) -> Option<f64> {
            self.2
        }
    }

    #[test]
    fn densa_devuelve_solo_lo_fuerte() {
        let filas: Vec<C> = (0..10)
            .map(|i| C(i, 0.95 - i as f64 * 0.01, None))
            .collect();
        let a = OpcionAdaptativa {
            estricto: 0.9,
            objetivo_n: 3,
        };
        // 0,95 - 5 * 0,01 cae un ulp por debajo de 0,9: entran 5, no 6.
        assert_eq!(aplicar_piso_adaptativo(&filas, Some(&a)).len(), 5);
    }

    #[test]
    fn escasa_se_rellena_hasta_el_objetivo() {
        let filas = vec![
            C(1, 0.5, None),
            C(2, 0.7, None),
            C(3, 0.3, Some(0.8)),
            C(4, 0.2, None),
        ];
        let a = OpcionAdaptativa {
            estricto: 0.9,
            objetivo_n: 2,
        };
        let r = aplicar_piso_adaptativo(&filas, Some(&a));
        assert_eq!(r.iter().map(|c| c.0).collect::<Vec<_>>(), vec![2, 3]);
    }

    #[test]
    fn el_corte_relativo_mide_desde_el_mejor() {
        let filas = vec![
            C(1, 0.80, None),
            C(2, 0.72, None),
            C(3, 0.69, None),
            C(4, 0.30, Some(0.75)),
        ];
        let ids = |v: Vec<C>| v.into_iter().map(|c| c.0).collect::<Vec<_>>();
        // Mejor 0,80: entran >= 0,70 (la 4 vale por su lección: 0,75).
        assert_eq!(
            ids(aplicar_corte_relativo(&filas, Some(0.10))),
            vec![1, 2, 4]
        );
        // Sin corte o sin candidatos, tal cual.
        assert_eq!(aplicar_corte_relativo(&filas, None), filas);
        assert!(aplicar_corte_relativo::<C>(&[], Some(0.1)).is_empty());
        // Con un solo resultado, él es el mejor y entra.
        assert_eq!(ids(aplicar_corte_relativo(&filas[3..], Some(0.0))), vec![4]);
    }

    /// Paridad de la cadena umbral, corte relativo y piso adaptativo (M9-03): sobre referencias al
    /// pool da los mismos ids, en el mismo orden y con las mismas puntuaciones que sobre copias.
    #[test]
    fn la_cadena_sobre_referencias_da_lo_mismo_que_sobre_copias() {
        let pool: Vec<C> = (0..40)
            .map(|i| {
                let sim = 0.95 - f64::from(i) * 0.02;
                C(
                    i64::from(i),
                    sim,
                    (i % 7 == 0).then_some(0.9 - f64::from(i) * 0.01),
                )
            })
            .collect();
        let adaptativo = OpcionAdaptativa {
            estricto: 0.8,
            objetivo_n: 12,
        };
        for corte in [None, Some(0.1)] {
            for opcion in [None, Some(&adaptativo)] {
                let copias = aplicar_piso_adaptativo(
                    &aplicar_corte_relativo(&crate::recall::filtrar_por_umbral(&pool, 0.3), corte),
                    opcion,
                );
                let refs: Vec<&C> = pool.iter().collect();
                let por_ref = aplicar_piso_adaptativo(
                    &aplicar_corte_relativo(&crate::recall::filtrar_por_umbral(&refs, 0.3), corte),
                    opcion,
                );
                assert!(!copias.is_empty());
                assert_eq!(copias.iter().collect::<Vec<_>>(), por_ref);
            }
        }
    }

    #[test]
    fn validacion_con_mensajes_de_node() {
        let e = normalizar_opcion_adaptativa(Some(&Valor::Numero(3.0)), None).unwrap_err();
        assert_eq!(
            e.to_string(),
            "adaptive: debe ser true o un objeto {strict?, target_n?}."
        );
        assert_eq!(normalizar_opcion_adaptativa(None, None), Ok(None));
        let d = normalizar_opcion_adaptativa(Some(&Valor::Booleano(true)), Some(0.79))
            .unwrap()
            .unwrap();
        assert_eq!((d.estricto, d.objetivo_n), (0.79, 8));
    }
}
