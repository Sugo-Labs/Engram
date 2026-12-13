//! Umbrales orgánicos del recall: lógica PURA de la mesa `umbrales-organicos` (porte de
//! `src/organic-thresholds.js`).
//!
//! Los umbrales dejan de ser números escritos a mano en escala e5 y emergen de ANCLAJES medidos
//! sobre el embebedor activo: A1 = ruido (pares aleatorios trigger-trigger), A2 = relevante
//! (lección-trigger), A3 = relacionado (vecino más cercano trigger-trigger, para el lado de
//! escritura). Aquí viven las fórmulas, sin E/S, sin embebedor y sin reloj. Un valor que se
//! autorregula es tan peligroso como uno a mano si la fórmula que lo centra está mal, así que se
//! asegura con pruebas de la fórmula y de sus INVARIANTES, no de un número congelado.
//!
//! Los anclajes A1/A2/A3 se miden con textos LARGOS (trigger frente a trigger, lección entera frente
//! a su trigger) y de ahí cuelgan el hook, el canario, el grafo y la escritura. El `recall` del
//! usuario, en cambio, se hace con consultas CORTAS, y una consulta corta puntúa mucho más bajo
//! contra todo (ruido p95 ≈ 0,43 frente a 0,59; su lección propia ≈ 0,56 frente a 0,66). Por eso
//! hay dos juegos de anclajes (viejos y cortos, [`AnclajesCortos`]) y el `recall` deriva sus cortes
//! de los cortos ([`UmbralesDeRecall`]) sin mover un solo valor de los demás consumidores.
//!
//! Puerta pública: [`percentil`], [`resumir`], [`separacion_de_bandas`], [`derivar_umbrales`],
//! [`bandas_de_similitud`] y sus tipos [`Resumen`], [`Separacion`], [`Umbrales`],
//! [`UmbralesDeRecall`], [`AnclajesCortos`], [`BandaDeSimilitud`], [`MARGEN_SOBRE_EL_RUIDO_CORTO`]
//! y [`CORTE_RELATIVO`].

use crate::compat_js::{a_fijo_js, numero_js, ordenar_js};

/// Redondeo a 4 decimales de Node: `Number(x.toFixed(4))`.
fn redondear4(x: f64) -> f64 {
    numero_js(&a_fijo_js(x, 4))
}

/// Percentil `p` (0..1) de una lista: copia, ordena ascendente (no muta la entrada) y toma el
/// índice `floor(n * p)` acotado a `[0, n-1]`, de modo que `p = 1` no se sale. Lista vacía da
/// `NaN`.
pub fn percentil(valores: &[f64], p: f64) -> f64 {
    percentil_de_ordenados(&ordenar_ascendente(valores), p)
}

/// Copia ordenada de menor a mayor con la ordenación de V8: con un `NaN` el comparador
/// (`a - b`) es incoherente y solo el mismo algoritmo deja la lista como Node.
fn ordenar_ascendente(valores: &[f64]) -> Vec<f64> {
    let mut ordenados = valores.to_vec();
    ordenar_js(&mut ordenados, |a, b| a - b);
    ordenados
}

/// Percentil sobre una lista YA ordenada ([`ordenar_ascendente`]): [`resumir`] pide cinco sobre la
/// misma lista y ordenarla cinco veces era trabajo repetido con el mismo resultado.
fn percentil_de_ordenados(ordenados: &[f64], p: f64) -> f64 {
    if ordenados.is_empty() {
        return f64::NAN;
    }
    let n = ordenados.len() as f64;
    let indice = (n - 1.0).min((n * p).floor().max(0.0));
    ordenados[indice as usize]
}

/// Resumen de una distribución de similitudes: media y percentiles clave, a 4 decimales. Es la
/// forma en que se guardan los anclajes A1 (ruido), A2 (relevante) y A3 (relacionado).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Resumen {
    /// Media aritmética.
    pub media: f64,
    /// Percentil 10.
    pub p10: f64,
    /// Mediana.
    pub p50: f64,
    /// Percentil 90.
    pub p90: f64,
    /// Percentil 95.
    pub p95: f64,
    /// Percentil 99.
    pub p99: f64,
}

/// Resume una distribución (ver [`Resumen`]). Con la lista vacía todo es `NaN`.
pub fn resumir(valores: &[f64]) -> Resumen {
    // Suma secuencial desde 0, como `reduce((s, x) => s + x, 0)`: el orden de las sumas cambia
    // el último bit.
    let suma = valores.iter().fold(0.0, |s, x| s + x);
    let ordenados = ordenar_ascendente(valores);
    let percentil = |p: f64| redondear4(percentil_de_ordenados(&ordenados, p));
    Resumen {
        media: redondear4(suma / valores.len() as f64),
        p10: percentil(0.10),
        p50: percentil(0.50),
        p90: percentil(0.90),
        p95: percentil(0.95),
        p99: percentil(0.99),
    }
}

/// Resultado de [`separacion_de_bandas`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Separacion {
    /// ¿Hay frontera donde poner umbral?
    pub separable: bool,
    /// Mediana de lo relevante menos percentil 95 del ruido, a 4 decimales.
    pub margen: f64,
}

/// ¿Separa la medición las bandas? Invariante que los anclajes deben cumplir para servir: la
/// mediana de lo RELEVANTE por encima del percentil 95 del RUIDO (si no, no hay frontera).
pub fn separacion_de_bandas(relevante_p50: f64, ruido_p95: f64) -> Separacion {
    let margen = redondear4(relevante_p50 - ruido_p95);
    Separacion {
        separable: margen > 0.0,
        margen,
    }
}

/// Margen que se suma al p95 del ruido CORTO para fijar el suelo del `recall`. Con el p95 pelado
/// se cuela justo el 5 % del ruido de cada consulta; unos puntos por encima lo deja fuera sin
/// comerse lo relevante (la lección propia de una consulta corta ronda 0,56, muy por encima).
/// Elegido sobre el banco dorado y un corpus real, ver `MIGRACION.md` (D-580).
pub const MARGEN_SOBRE_EL_RUIDO_CORTO: f64 = 0.02;

/// Distancia máxima, por debajo del MEJOR resultado, a la que sigue valiendo un resultado del
/// `recall`. Un suelo absoluto bajo (el que exige el ruido corto) deja entrar mucha cola de
/// relevancia media cuando la consulta tiene un acierto claro; el corte relativo la poda sin
/// subir el suelo de las consultas difusas, que no tienen un mejor resultado alto. Dueño de la
/// regla: [`super::piso_adaptativo::aplicar_corte_relativo`]. Medido en D-580. Es el valor de
/// FÁBRICA: se puede afinar sin recompilar con `ENGRAM_RECALL_RELATIVE_CUT`, que lee solo
/// `herramientas::recall::entorno` (D-589).
pub const CORTE_RELATIVO: f64 = 0.10;

/// Anclajes medidos con CONSULTAS CORTAS: lo que de verdad hace quien llama a `recall`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnclajesCortos {
    /// A1c: consulta corta frente a memorias NO relacionadas (el ruido real de una consulta).
    pub a1c: Resumen,
    /// A2c: prefijo corto de la lección (~12 palabras) frente a su propio trigger.
    pub a2c: Resumen,
}

/// Cortes del `recall` (herramienta MCP): derivados de los anclajes cortos cuando existen y, si
/// no, de los largos como antes. Es un bloque aparte de [`Umbrales`] porque el hook, el canario y
/// el grafo siguen colgando de los largos y NO deben moverse con el `recall`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UmbralesDeRecall {
    /// Suelo por defecto del `recall` (y `effort: high`).
    pub base: f64,
    /// `effort: low`: confirmar rápido, más estricto que la base.
    pub esfuerzo_bajo: f64,
    /// `effort: medium` = base.
    pub esfuerzo_medio: f64,
    /// `effort: max`: recall amplio, por debajo de la base.
    pub esfuerzo_maximo: f64,
    /// Arranque «fuerte» del piso adaptativo.
    pub estricto_adaptativo: f64,
    /// Corte relativo al mejor resultado; `None` sin anclajes cortos (comportamiento antiguo).
    pub corte_relativo: Option<f64>,
}

/// Umbrales derivados de los anclajes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Umbrales {
    /// Los cortes del `recall`. El resto de campos son de los anclajes LARGOS y no dependen de
    /// los cortos: hook, canario y grafo siguen derivando exactamente de ellos.
    pub recall: UmbralesDeRecall,
    /// Suelo del HOOK y de las bandas del canario: techo de ruido (excluye ~95 % del ruido). Antes (e5) 0,55.
    pub base: f64,
    /// Corte bajo del filtro dinámico = mediana relevante. Antes 0,80.
    pub umbral_ruido: f64,
    /// «Fuerte» = cima del relevante (p90). Antes 0,85.
    pub umbral_fuerte: f64,
    /// «Solo lo muy fuerte» = p95 del relevante. Antes 0,90. Lo usan las bandas del canario; el
    /// `recall` tiene el suyo en [`UmbralesDeRecall`].
    pub estricto_adaptativo: f64,
    /// Duplicado: más similar que el tope de pares genuinos trigger-trigger. Antes 0,92.
    pub duplicado: f64,
    /// Clústeres de altísima similitud (evita un clúster gigante). Antes 0,91.
    pub proponer_reflexion: f64,
    /// «Claramente relacionado» (mismo topic) a revisar a mano. Antes 0,85.
    pub contradicciones: f64,
    /// Tejido del grafo: con A3, mediana del vecino relacionado; sin A3, p90 del relevante. Antes 0,82.
    pub aristas_semanticas: f64,
    /// Ancho de la banda adaptativa de render (una DIFERENCIA, no un nivel). Antes 0,02.
    pub delta_banda: f64,
    /// Suelo absoluto del render completo, igual que `umbral_ruido`. Invariante: no supera el p95
    /// del relevante, así el relevante fuerte siempre lo cruza y la banda nunca muere.
    pub suelo_banda: f64,
}

/// Cortes del `recall` sin anclajes cortos: las fórmulas de siempre sobre A1/A2 (esfuerzo bajo =
/// mediana relevante, medio = base = p95 del ruido, máximo = p90 del ruido, estricto = p95 del
/// relevante). Un fichero de anclajes antiguo sin cortos se comporta exactamente como antes.
fn recall_de_los_largos(a1: &Resumen, a2: &Resumen) -> UmbralesDeRecall {
    UmbralesDeRecall {
        base: a1.p95,
        esfuerzo_bajo: a2.p50,
        esfuerzo_medio: a1.p95,
        esfuerzo_maximo: a1.p90,
        estricto_adaptativo: a2.p95,
        corte_relativo: None,
    }
}

/// Cortes del `recall` desde los anclajes CORTOS. El suelo es el p95 del ruido corto más un margen
/// pequeño; `low` es la mediana de la lección corta (solo lo claramente relevante); `max` el p90
/// del ruido corto (admite cola); el arranque estricto del piso adaptativo es el p95 de la
/// lección corta. Se garantiza el orden máximo <= base <= bajo para que un fichero raro no
/// invierta la estrictez de los niveles.
fn recall_de_los_cortos(c: &AnclajesCortos) -> UmbralesDeRecall {
    let base = redondear4(c.a1c.p95 + MARGEN_SOBRE_EL_RUIDO_CORTO);
    UmbralesDeRecall {
        base,
        esfuerzo_bajo: c.a2c.p50.max(base),
        esfuerzo_medio: base,
        esfuerzo_maximo: c.a1c.p90.min(base),
        estricto_adaptativo: c.a2c.p95.max(c.a2c.p50.max(base)),
        corte_relativo: Some(CORTE_RELATIVO),
    }
}

/// Deriva los umbrales (lado de lectura y de escritura) como POSICIÓN RELATIVA sobre los
/// anclajes del embebedor activo, en vez de números a mano en escala e5. Cada dial es un
/// percentil NOMBRADO elegido por su significado, y se conserva el orden de estrictez de e5
/// (lectura: estricto, fuerte, ruido, base, máximo; escritura: duplicado, reflexión,
/// contradicciones).
///
/// El lado de escritura compara trigger con trigger, así que se deriva de `a3` (vecino más
/// cercano relacionado) y NO de `a2` (lección con trigger): era un error de tipo, de distinta
/// escala. A3 corre más alto que A2 en la cima y deja de avisar duplicados falsos. Sin `a3`
/// (ficheros de anclajes antiguos) el lado de escritura se deriva de A2 exactamente como antes.
///
/// `cortos` (anclajes medidos con consultas cortas) SOLO gobierna el bloque `recall`: los demás
/// campos salen de `a1`/`a2`/`a3` igual con o sin ellos. Así el hook y las bandas del canario no
/// se mueven al recalibrar el `recall`. Sin `cortos` el bloque `recall` sale de A1/A2 como antes.
pub fn derivar_umbrales(
    a1: &Resumen,
    a2: &Resumen,
    a3: Option<&Resumen>,
    cortos: Option<&AnclajesCortos>,
) -> Umbrales {
    let escritura = a3.unwrap_or(a2);
    Umbrales {
        recall: cortos.map_or_else(|| recall_de_los_largos(a1, a2), recall_de_los_cortos),
        base: a1.p95,
        umbral_ruido: a2.p50,
        umbral_fuerte: a2.p90,
        estricto_adaptativo: a2.p95,
        duplicado: escritura.p99,
        proponer_reflexion: escritura.p95,
        contradicciones: escritura.p50,
        aristas_semanticas: a3.map_or(a2.p90, |r| r.p50),
        delta_banda: redondear4(a2.p90 - a2.p50),
        suelo_banda: a2.p50,
    }
}

/// Un intervalo de similitud `[lo, hi)` con su etiqueta.
#[derive(Debug, Clone, PartialEq)]
pub struct BandaDeSimilitud {
    /// Etiqueta `[0.55,0.80)`; el límite superior pasado de 1 se escribe `1.00`.
    pub etiqueta: String,
    /// Límite inferior (incluido).
    pub lo: f64,
    /// Límite superior (excluido).
    pub hi: f64,
}

/// Cubos de similitud para la curva tasa-útil frente a similitud del analizador del canario,
/// derivados de los MISMOS diales del recall (DRY) en vez de una lista fija en escala e5. Cortes
/// crecientes: base, ruido, fuerte, estricto y 1,0001; un corte que no supera al anterior se
/// descarta para no generar cubos vacíos. El cubo superior es el candidato a empuje automático.
///
/// Por qué existe: un analizador en escala vieja deja CIEGA la telemetría bajo qwen (las
/// similitudes caen todas por debajo del 0,78 e5 y la curva no discrimina).
pub fn bandas_de_similitud(t: &Umbrales) -> Vec<BandaDeSimilitud> {
    let crudos = [
        t.base,
        t.umbral_ruido,
        t.umbral_fuerte,
        t.estricto_adaptativo,
        1.0001,
    ];
    // `raw.filter((v, i) => i === 0 || v > raw[i - 1])`: se compara con el crudo anterior, no
    // con el último conservado.
    let cortes: Vec<f64> = crudos
        .iter()
        .enumerate()
        .filter(|(i, v)| *i == 0 || **v > crudos[*i - 1])
        .map(|(_, v)| *v)
        .collect();
    let f2 = |x: f64| {
        if x > 1.0 {
            "1.00".to_string()
        } else {
            a_fijo_js(x, 2)
        }
    };
    cortes
        .windows(2)
        .map(|w| BandaDeSimilitud {
            etiqueta: format!("[{},{})", f2(w[0]), f2(w[1])),
            lo: w[0],
            hi: w[1],
        })
        .collect()
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn percentiles_acotados() {
        let v = [0.9, 0.1, 0.5];
        assert_eq!(percentil(&v, 0.0), 0.1);
        assert_eq!(percentil(&v, 1.0), 0.9);
        assert_eq!(percentil(&v, 0.5), 0.5);
        assert!(percentil(&[], 0.5).is_nan());
    }

    #[test]
    fn la_derivacion_conserva_el_orden_de_estrictez() {
        let a1 = resumir(&[0.1, 0.2, 0.3, 0.4, 0.5]);
        let a2 = resumir(&[0.5, 0.6, 0.7, 0.8, 0.9]);
        let u = derivar_umbrales(&a1, &a2, None, None);
        assert!(u.estricto_adaptativo >= u.umbral_fuerte);
        assert!(u.umbral_fuerte >= u.umbral_ruido);
        assert!(u.suelo_banda <= a2.p95);
        assert!(separacion_de_bandas(a2.p50, a1.p95).separable);
    }

    fn r(p50: f64, p90: f64, p95: f64) -> Resumen {
        Resumen {
            media: p50,
            p10: p50 - 0.1,
            p50,
            p90,
            p95,
            p99: p95 + 0.03,
        }
    }

    #[test]
    fn los_cortos_solo_mueven_el_bloque_del_recall() {
        let (a1, a2, a3) = (
            r(0.38, 0.52, 0.57),
            r(0.64, 0.76, 0.78),
            r(0.68, 0.80, 0.82),
        );
        let cortos = AnclajesCortos {
            a1c: r(0.30, 0.40, 0.43),
            a2c: r(0.56, 0.70, 0.74),
        };
        let con = derivar_umbrales(&a1, &a2, Some(&a3), Some(&cortos));
        let sin = derivar_umbrales(&a1, &a2, Some(&a3), None);
        // Hook, canario, grafo y escritura: idénticos con o sin cortos.
        assert_eq!(
            Umbrales {
                recall: sin.recall,
                ..con
            },
            sin
        );
        // El recall sin cortos son las fórmulas de siempre y sin corte relativo.
        assert_eq!(sin.recall.base, 0.57);
        assert_eq!(sin.recall.esfuerzo_bajo, 0.64);
        assert_eq!(sin.recall.esfuerzo_maximo, 0.52);
        assert_eq!(sin.recall.corte_relativo, None);
        // Con cortos: suelo = p95 del ruido corto + margen, corte relativo encendido.
        assert_eq!(con.recall.base, 0.45);
        assert_eq!(con.recall.esfuerzo_medio, 0.45);
        assert_eq!(con.recall.esfuerzo_bajo, 0.56);
        assert_eq!(con.recall.esfuerzo_maximo, 0.40);
        assert_eq!(con.recall.estricto_adaptativo, 0.74);
        assert_eq!(con.recall.corte_relativo, Some(CORTE_RELATIVO));
        assert!(con.recall.esfuerzo_maximo <= con.recall.base);
        assert!(con.recall.base <= con.recall.esfuerzo_bajo);
    }

    #[test]
    fn unos_cortos_raros_no_invierten_la_estrictez() {
        let a = r(0.5, 0.6, 0.7);
        // Ruido corto por encima de la lección corta: el orden max <= base <= bajo <= estricto se mantiene.
        let cortos = AnclajesCortos {
            a1c: r(0.6, 0.7, 0.8),
            a2c: r(0.3, 0.35, 0.4),
        };
        let u = derivar_umbrales(&a, &a, None, Some(&cortos)).recall;
        assert!(u.esfuerzo_maximo <= u.base && u.base <= u.esfuerzo_bajo);
        assert!(u.esfuerzo_bajo <= u.estricto_adaptativo);
    }
}
