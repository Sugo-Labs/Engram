//! Medición de los ANCLAJES del embebedor activo (porte de `measureAnchors` de `src/anchors.js`,
//! mesa `umbrales-organicos`, F1).
//!
//! Cada embebedor tiene su escala de coseno, así que los umbrales del recall no se fijan a mano:
//! se MIDEN sobre una muestra del corpus y de ahí se derivan ([`super::umbrales_organicos`]). Tres
//! bandas, cada una con su significado:
//!
//! - A1 · suelo de ruido: coseno de pares ALEATORIOS de triggers (relación falsa). Por debajo,
//!   ruido seguro: ningún umbral del recall baja de aquí.
//! - A2 · banda relevante: coseno de cada lección (como consulta) con su PROPIO trigger (relación
//!   verdadera). Lado de lectura.
//! - A3 · relacionado: coseno trigger-trigger del VECINO MÁS CERCANO de cada Spark. Lado de
//!   escritura (deduplicación, aristas semánticas, reflexión y contradicciones comparan
//!   trigger-trigger, no lección-trigger: derivarlos de A2 era un error de tipo). Se mide como
//!   vecino más cercano y no como «todos los pares»: esos se parecen al ruido de A1 (p99 ~0,66) y
//!   el techo de los relacionados (p99 ~0,89) solo aparece en el vecino más cercano.
//!
//! Y dos bandas CORTAS, de las que cuelgan los cortes del `recall` (una consulta de usuario es corta
//! y puntúa mucho más bajo que un texto largo contra todo, ver [`super::umbrales_organicos`]):
//!
//! - A1c · ruido corto: coseno de la consulta corta de cada memoria con el trigger de OTRA memoria
//!   al azar (relación falsa, con la forma de una consulta real).
//! - A2c · relevante corto: coseno de esa consulta corta con su PROPIO trigger.
//!
//! La consulta corta de una memoria es el prefijo de su lección ([`prefijo_corto`]): lo que alguien
//! escribiría al buscarla sin repetir el trigger ni la lección entera.
//!
//! Esta pieza es la parte IMPURA (embebe y lee el corpus); la forma del fichero y su escritura
//! son de [`super::anclajes`] y las fórmulas de percentiles de [`super::umbrales_organicos`].
//!
//! El azar de los pares de ruido llega por una función (como el reloj en otras piezas): la orden
//! usa [`azar_del_sistema`] y las pruebas una secuencia fija.
//!
//! Puerta pública: [`medir_anclajes`], [`anclajes_de_vectores`], [`azar_del_sistema`],
//! [`ErrorMedicion`], [`prefijo_corto`], [`MUESTRA_POR_DEFECTO`], [`MUESTRA_MINIMA`],
//! [`PALABRAS_DE_LA_CONSULTA_CORTA`].

use super::anclajes::Anclajes;
use super::orquestador::FuenteDeConsulta;
use super::umbrales_organicos::{resumir, separacion_de_bandas, AnclajesCortos};
use crate::almacen::muestreo::muestra_de_textos;
use crate::almacen::Almacen;
use crate::error::{ErrorAlmacen, ErrorEmbeddings};
use crate::herramientas::FuenteDeDocumento;
use std::collections::hash_map::RandomState;
use std::fmt;
use std::hash::{BuildHasher, Hasher};

/// Tamaño de muestra por defecto: grande para que los anclajes sean estables.
pub const MUESTRA_POR_DEFECTO: usize = 400;

/// Muestra mínima para que una medición pueda REEMPLAZAR unos anclajes guardados. Con menos
/// memorias los percentiles (sobre todo p95 y p99) son ruido de muestreo: una medición con
/// `--muestra 3` pisaba un calibrado de 400 en silencio y descalibraba todos los umbrales. 30 es
/// el mínimo habitual para que un p95 no sea el máximo de la muestra. Dueño de la regla; la
/// orden decide el modo de rechazo y el modo forzado. Ver `MIGRACION.md` (D-581).
pub const MUESTRA_MINIMA: usize = 30;

/// Palabras del prefijo de la lección que hace de consulta corta: la longitud de una consulta
/// real de recall (una frase), no de un texto entero.
pub const PALABRAS_DE_LA_CONSULTA_CORTA: usize = 12;

/// Pares aleatorios para estimar el suelo de ruido (estable con la muestra por defecto).
const PARES_DE_RUIDO: usize = 3000;

/// Fallo de la medición.
#[derive(Debug)]
pub enum ErrorMedicion {
    /// Falló la lectura de la muestra.
    Almacen(ErrorAlmacen),
    /// Falló el embebedor (modelo ausente, texto que no cabe...).
    Embebedor(ErrorEmbeddings),
}

impl fmt::Display for ErrorMedicion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorMedicion::Almacen(e) => write!(f, "{e}"),
            ErrorMedicion::Embebedor(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ErrorMedicion {}

impl From<ErrorAlmacen> for ErrorMedicion {
    fn from(e: ErrorAlmacen) -> Self {
        ErrorMedicion::Almacen(e)
    }
}

impl From<ErrorEmbeddings> for ErrorMedicion {
    fn from(e: ErrorEmbeddings) -> Self {
        ErrorMedicion::Embebedor(e)
    }
}

/// Producto escalar acumulado en `f64` (como el de Node, que multiplica los `f32` ya promovidos):
/// acumular en `f32` movería las colas de los percentiles.
fn producto(a: &[f32], b: &[f32]) -> f64 {
    a.iter()
        .zip(b)
        .fold(0.0, |s, (x, y)| s + f64::from(*x) * f64::from(*y))
}

/// La consulta corta de una memoria: las primeras [`PALABRAS_DE_LA_CONSULTA_CORTA`] palabras de su
/// lección (o de lo que se embebe como consulta), separadas por un espacio. Es el único dueño de
/// esta regla: quien mida con consultas cortas pide el prefijo aquí.
pub fn prefijo_corto(consulta: &str) -> String {
    consulta
        .split_whitespace()
        .take(PALABRAS_DE_LA_CONSULTA_CORTA)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Anclajes de una muestra ya embebida: `triggers` son los vectores de documento de cada trigger y
/// `lecciones` los de cada lección como consulta y `cortas` los de su prefijo corto
/// ([`prefijo_corto`]) como consulta, en el MISMO orden.
///
/// `azar(n)` devuelve un índice en `0..n` (n >= 1) para los pares de ruido. Con una muestra de una
/// sola memoria no hay pares ni vecino: A1 y A3 salen con `NaN` (y `null` en el fichero), como en
/// Node; el lector los descarta después por incompletos.
pub fn anclajes_de_vectores(
    backend: &str,
    triggers: &[Vec<f32>],
    lecciones: &[Vec<f32>],
    cortas: &[Vec<f32>],
    azar: &mut dyn FnMut(usize) -> usize,
) -> Anclajes {
    let n = triggers.len();
    let mut ruido = Vec::with_capacity(PARES_DE_RUIDO);
    for _ in 0..PARES_DE_RUIDO {
        let (i, j) = (azar(n), azar(n));
        // `azar` es una función inyectada: un índice fuera de rango descarta el par en vez de
        // entrar en pánico.
        if let (true, Some(x), Some(y)) = (i != j, triggers.get(i), triggers.get(j)) {
            ruido.push(producto(x, y));
        }
    }
    // Ruido corto DESPUÉS del largo: el orden de las llamadas al azar de A1 no cambia.
    let mut ruido_corto = Vec::with_capacity(PARES_DE_RUIDO);
    for _ in 0..PARES_DE_RUIDO {
        let (i, j) = (azar(n), azar(n));
        if i != j {
            if let (Some(q), Some(t)) = (cortas.get(i), triggers.get(j)) {
                ruido_corto.push(producto(q, t));
            }
        }
    }
    let relevante_corto: Vec<f64> = cortas
        .iter()
        .zip(triggers)
        .map(|(q, t)| producto(q, t))
        .collect();
    let relevante: Vec<f64> = lecciones
        .iter()
        .zip(triggers)
        .map(|(q, t)| producto(q, t))
        .collect();
    // Vecino más cercano de cada trigger entre los demás: O(n²) sobre la muestra (con n=400 son
    // ~160 000 productos, despreciable frente a embeber). Un vecino que no es finito no cuenta.
    let relacionado: Vec<f64> = (0..n)
        .filter_map(|i| {
            let mejor = (0..n)
                .filter(|j| *j != i)
                .map(|j| producto(&triggers[i], &triggers[j]))
                .fold(f64::NEG_INFINITY, f64::max);
            mejor.is_finite().then_some(mejor)
        })
        .collect();
    let (a1, a2, a3) = (resumir(&ruido), resumir(&relevante), resumir(&relacionado));
    let cortos = AnclajesCortos {
        a1c: resumir(&ruido_corto),
        a2c: resumir(&relevante_corto),
    };
    Anclajes {
        separabilidad_corta: separacion_de_bandas(cortos.a2c.p50, cortos.a1c.p95),
        cortos,
        backend: backend.to_owned(),
        n,
        separabilidad: separacion_de_bandas(a2.p50, a1.p95),
        separabilidad_escritura: separacion_de_bandas(a3.p50, a1.p95),
        a1,
        a2,
        a3,
    }
}

/// Mide los anclajes del embebedor ACTIVO sobre una muestra aleatoria de hasta `muestra`
/// memorias activas. Embebe la muestra FRESCA (no reutiliza los vectores guardados: deben ser del
/// backend activo): primero todos los triggers como documento, luego todas las lecciones como
/// consulta y por último sus prefijos cortos como consulta. `None` si el corpus no tiene memorias activas.
///
/// # Errors
/// [`ErrorMedicion`]: la lectura del corpus o el embebedor.
pub fn medir_anclajes(
    almacen: &mut Almacen,
    documentos: &dyn FuenteDeDocumento,
    consultas: &dyn FuenteDeConsulta,
    backend: &str,
    muestra: usize,
    azar: &mut dyn FnMut(usize) -> usize,
) -> Result<Option<Anclajes>, ErrorMedicion> {
    let textos = almacen.leer(|l| muestra_de_textos(l, muestra))?;
    if textos.is_empty() {
        return Ok(None);
    }
    let triggers = textos
        .iter()
        .map(|t| documentos.vector_de_documento(&t.trigger))
        .collect::<Result<Vec<_>, _>>()?;
    let lecciones = textos
        .iter()
        .map(|t| consultas.vector_de_consulta(&t.consulta))
        .collect::<Result<Vec<_>, _>>()?;
    let cortas = textos
        .iter()
        .map(|t| consultas.vector_de_consulta(&prefijo_corto(&t.consulta)))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Some(anclajes_de_vectores(
        backend, &triggers, &lecciones, &cortas, azar,
    )))
}

/// Fuente de azar de la orden: xorshift64* sembrado con las claves aleatorias que el sistema da a
/// cada `RandomState` (sin dependencias de terceros). Basta para elegir pares de ruido: no es
/// criptográfico y el sesgo del módulo es despreciable con muestras de cientos de memorias.
pub fn azar_del_sistema() -> impl FnMut(usize) -> usize {
    // Un estado cero se quedaría en cero para siempre: se fuerza un bit.
    let mut estado = RandomState::new().build_hasher().finish() | 1;
    move |limite| {
        estado ^= estado >> 12;
        estado ^= estado << 25;
        estado ^= estado >> 27;
        let salida = estado.wrapping_mul(0x2545_F491_4F6C_DD1D);
        let tope = u64::try_from(limite.max(1)).unwrap_or(u64::MAX);
        usize::try_from(salida % tope).unwrap_or(0)
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// Azar de una cuenta: 0, 1, 2... módulo n (determinista).
    fn cuenta() -> impl FnMut(usize) -> usize {
        let mut k = 0usize;
        move |n| {
            k += 1;
            k % n
        }
    }

    fn v(x: &[f32]) -> Vec<f32> {
        x.to_vec()
    }

    #[test]
    fn a2_a3_y_la_separabilidad_salen_de_los_productos() {
        let t = [v(&[1.0, 0.0]), v(&[0.6, 0.8]), v(&[0.0, 1.0])];
        let q = [v(&[1.0, 0.0]), v(&[0.0, 1.0]), v(&[0.0, 1.0])];
        let a = anclajes_de_vectores("b", &t, &q, &q, &mut cuenta());
        assert_eq!(a.n, 3);
        // A2: coseno de cada lección con su trigger: 1,0.8,1 -> mediana 1.
        assert_eq!(a.a2.p50, 1.0);
        assert_eq!(a.a2.p10, 0.8);
        // A3: vecino más cercano de cada trigger: 0.6, 0.8 (el 1 con el 2: 0.8), 0.8.
        assert_eq!(a.a3.p50, 0.8);
        assert!(a.separabilidad.separable);
        assert!((a.separabilidad.margen - (1.0 - a.a1.p95)).abs() < 1e-3);
    }

    #[test]
    fn una_sola_memoria_no_tiene_pares_ni_vecino() {
        let a = anclajes_de_vectores("b", &[v(&[1.0])], &[v(&[1.0])], &[v(&[1.0])], &mut cuenta());
        assert!(a.a1.media.is_nan() && a.a3.p50.is_nan());
        assert_eq!(a.a2.p50, 1.0);
        assert!(!a.separabilidad.separable && !a.separabilidad_escritura.separable);
    }

    #[test]
    fn los_cortos_miden_la_consulta_corta_contra_su_trigger_y_contra_otros() {
        let t = [v(&[1.0, 0.0]), v(&[0.0, 1.0]), v(&[0.6, 0.8])];
        // Consulta corta: igual a su trigger la 0, a medias la 1, ortogonal la 2.
        let c = [v(&[1.0, 0.0]), v(&[0.8, 0.6]), v(&[0.8, -0.6])];
        let a = anclajes_de_vectores("b", &t, &t, &c, &mut cuenta());
        // A2c: 1.0, 0.6 y 0.0 -> mediana 0.6.
        assert_eq!(a.cortos.a2c.p50, 0.6);
        assert_eq!(a.cortos.a2c.p10, 0.0);
        // A1c sale de pares con otra memoria: nunca la propia (producto 1.0 con su trigger).
        assert!(a.cortos.a1c.p99 < 1.0);
        assert_eq!(
            a.separabilidad_corta.separable,
            a.cortos.a2c.p50 > a.cortos.a1c.p95
        );
    }

    #[test]
    fn el_prefijo_corto_son_las_primeras_palabras() {
        assert_eq!(prefijo_corto("  uno   dos\ntres  "), "uno dos tres");
        let largo: Vec<String> = (0..40).map(|i| format!("p{i}")).collect();
        let p = prefijo_corto(&largo.join(" "));
        assert_eq!(p.split(' ').count(), PALABRAS_DE_LA_CONSULTA_CORTA);
        assert!(p.starts_with("p0 p1 ") && p.ends_with("p11"));
        assert_eq!(prefijo_corto(""), "");
    }

    #[test]
    fn el_azar_del_sistema_respeta_el_limite_y_varia() {
        let mut azar = azar_del_sistema();
        let muestras: Vec<usize> = (0..200).map(|_| azar(7)).collect();
        assert!(muestras.iter().all(|m| *m < 7));
        assert!(muestras.iter().any(|m| *m != muestras[0]));
        assert_eq!(azar(1), 0);
    }
}
