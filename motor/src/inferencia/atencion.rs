//! Atención multi-cabeza con GQA (cabezas de consulta agrupadas sobre menos cabezas de
//! clave/valor), repartida entre los hilos, causal (modelos decoder, p. ej. Qwen3) o sin
//! máscara (modelos encoder, p. ej. BERT: cada token ve a todos).
//!
//! Softmax ONLINE en el orden de llama.cpp (`flash_attn_ext_f16_one_chunk`, la ruta de
//! ggml-cpu con menos de 64 consultas y caché KV F16): máximo corriente `M`, suma `S`
//! y acumulador de V reescalado cada vez que sube `M`. Con `emular` el acumulador se
//! redondea a f16 en cada paso, como su `VKQ16`. Matemáticamente es la softmax de
//! siempre; replicar orden y precisión acerca el vector al de llama.cpp. Además esta
//! forma no materializa nunca la matriz de puntuaciones `n × n`: la memoria extra es
//! lineal en `n` aunque el tiempo siga siendo cuadrático.

use crate::error::ErrorInferencia;
use crate::inferencia::hilos::{Bloques, Cuadrilla};
use crate::inferencia::matematicas::exp_f32;
use crate::inferencia::nucleos::Nucleos;

/// Consultas por unidad de trabajo cuando el texto es largo.
///
/// Por qué se parte cada cabeza en bloques: con 16 cabezas y 20 hilos, repartir solo por
/// cabezas dejaría hilos parados, y en atención causal las consultas tardías cuestan
/// mucho más que las tempranas. Las unidades se ordenan de más a menos caras y los hilos
/// las toman por turno dinámico: las caras arrancan primero y las baratas rellenan el final.
const BLOQUE_CONSULTAS: usize = 32;

/// Hasta este número de consultas no se subdivide una cabeza (un solo bloque).
const UMBRAL_SUBDIVISION: usize = 64;

/// Consultas a partir de las cuales llama.cpp cambia de la ruta `one_chunk` de la
/// atención (acumulador de V en f16) a la ruta por teselas (acumulador en f32).
///
/// Medido con 31 textos de 100 a 4095 tokens contra Node: emular siempre el acumulador
/// f16 da coseno medio 0,99954 y mínimo 0,99743; emularlo solo por debajo de este umbral,
/// 0,99968 y 0,99943. Por eso la emulación es por longitud y no fija.
pub const CONSULTAS_RUTA_TESELADA: usize = 64;

/// Filas de salida que comparten candado al escribir los resultados de las unidades.
const FILAS_POR_CANDADO: usize = 16;

/// Escala de las puntuaciones `q · k` de una cabeza de `d` valores: `1 / sqrt(d)` en f32.
///
/// Puerta con nombre para que la atención de la gráfica (`gpu/ptx/atencion.rs`) ponga en su texto
/// EXACTAMENTE este real (por sus bits) en vez de recalcularlo por su cuenta: la regla tiene un
/// solo dueño.
pub(crate) fn escala_puntuacion(d: usize) -> f32 {
    1.0 / (d as f32).sqrt()
}

/// Qué claves ve cada consulta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mascara {
    /// La consulta `i` solo ve las claves `0..=i` (decoder).
    Causal,
    /// Todas las consultas ven todas las claves (encoder).
    Ninguna,
}

/// Forma de la atención de un modelo.
#[derive(Debug, Clone, Copy)]
pub struct Geometria {
    /// Cabezas de consulta.
    pub n_cab: usize,
    /// Cabezas de clave/valor (divide a `n_cab`).
    pub n_cab_kv: usize,
    /// Ancho de cada cabeza.
    pub d_cab: usize,
}

impl Geometria {
    fn ancho_q(&self) -> usize {
        self.n_cab * self.d_cab
    }

    fn ancho_kv(&self) -> usize {
        self.n_cab_kv * self.d_cab
    }
}

/// Una secuencia dentro de un lote: las filas de `q`, `k` y `v` que le pertenecen y las
/// consultas que hay que calcular. La atención de cada secuencia es independiente (ningún
/// token ve a los de otra), lo que permite procesar varias a la vez sin rellenos.
#[derive(Debug, Clone, Copy)]
pub struct Secuencia {
    /// Primera fila de `q`, `k` y `v` de la secuencia.
    pub inicio: usize,
    /// Tokens de la secuencia.
    pub n: usize,
    /// Consultas a calcular, `(c0, c1)`, relativas a la secuencia: permite calcular solo
    /// las filas que la capa siguiente va a usar (la del último token en un decoder, la
    /// del primero, el CLS, en la última capa de un reranker). Las consultas son
    /// independientes entre sí, así que es exacto.
    pub consultas: (usize, usize),
    /// Reproduce el acumulador f16 de la ruta `one_chunk` de ggml-cpu (la de menos de
    /// [`CONSULTAS_RUTA_TESELADA`] consultas del lote), con FlashAttention activa: aplica a
    /// cualquier máscara, también a los encoders cuando llama.cpp les convierte K y V a f16.
    pub emular: bool,
}

/// Atención causal de las consultas `c0..n` sobre las `n` filas de `k` y `v`.
///
/// `q`, `k` y `v` son token-mayor (`n × n_cab*d`, `n × n_cab_kv*d`). Devuelve
/// `(n - c0) × (n_cab * d_cab)` con las cabezas en el orden de ggml. `c0` permite que la
/// última capa calcule solo la fila del último token (las consultas son independientes
/// entre sí, así que es exacto).
///
/// # Errors
///
/// [`ErrorInferencia`] si las longitudes de `q`, `k` y `v` no cuadran con la geometría y `n`, o si
/// un ayudante de la cuadrilla cae.
#[expect(
    clippy::too_many_arguments,
    reason = "la geometría y los tres tensores son el contexto fijo de la atención; agruparlos añadiría una estructura de un único uso"
)]
pub fn atencion_causal(
    cuad: &Cuadrilla,
    nucleos: Nucleos,
    geo: Geometria,
    emular: bool,
    q: Vec<f32>,
    k: Vec<f32>,
    v: Vec<f32>,
    n: usize,
    c0: usize,
) -> Result<Vec<f32>, ErrorInferencia> {
    atencion(
        cuad,
        nucleos,
        geo,
        Mascara::Causal,
        emular,
        (q, k, v),
        n,
        (c0, n),
    )
}

/// Atención de las consultas `c0..c1` sobre las `n` filas de `k` y `v` con la máscara
/// indicada (`consultas = (c0, c1)`; devuelve `(c1 - c0) × (n_cab * d_cab)`): el caso de
/// una sola secuencia de [`atencion_lote`], que es el cuerpo común de la atención de
/// decoder y de la de encoder (la única diferencia entre ambas es qué claves recorre cada
/// consulta).
///
/// # Errors
///
/// [`ErrorInferencia`] si las longitudes de `q`, `k` y `v` no cuadran con la geometría, `n` y el
/// rango de `consultas`, o si un ayudante de la cuadrilla cae.
#[expect(
    clippy::too_many_arguments,
    reason = "la geometría y los tres tensores son el contexto fijo de la atención; agruparlos añadiría una estructura de un único uso"
)]
pub fn atencion(
    cuad: &Cuadrilla,
    nucleos: Nucleos,
    geo: Geometria,
    mascara: Mascara,
    emular: bool,
    (q, k, v): (Vec<f32>, Vec<f32>, Vec<f32>),
    n: usize,
    consultas: (usize, usize),
) -> Result<Vec<f32>, ErrorInferencia> {
    let secuencia = Secuencia {
        inicio: 0,
        n,
        consultas,
        emular,
    };
    atencion_lote(cuad, nucleos, geo, mascara, (&q, &k, &v), &[secuencia])
}

/// Una unidad de trabajo: unas consultas de una cabeza de una secuencia.
#[derive(Clone, Copy)]
struct Unidad {
    secuencia: usize,
    cabeza: usize,
    /// Consultas `(ini, fin)` relativas a la secuencia.
    consultas: (usize, usize),
    /// Fila de la salida donde escribe la primera.
    fila_salida: usize,
    /// Coste estimado (pares consulta-clave), para ordenar el reparto.
    coste: usize,
}

/// Atención de varias secuencias independientes a la vez. `q`, `k` y `v` son token-mayor
/// con las secuencias una tras otra (`secuencias` dice dónde empieza cada una); devuelve
/// las filas de salida de todas, en el orden de `secuencias`, de `n_cab * d_cab` valores.
///
/// Todas las unidades (secuencia × cabeza × bloque de consultas) van en UN solo reparto
/// dinámico: así un lote de varias secuencias cortas ocupa a todos los hilos con una sola
/// sincronización, y las más largas arrancan primero.
///
/// # Errors
///
/// [`ErrorInferencia::Formato`] si `q`, `k` o `v` no cuadran con las secuencias y la geometría;
/// [`ErrorInferencia::HiloCaido`] si un ayudante de la cuadrilla cae.
pub fn atencion_lote(
    cuad: &Cuadrilla,
    nucleos: Nucleos,
    geo: Geometria,
    mascara: Mascara,
    (q, k, v): (&[f32], &[f32], &[f32]),
    secuencias: &[Secuencia],
) -> Result<Vec<f32>, ErrorInferencia> {
    let (dq, dkv) = (geo.ancho_q(), geo.ancho_kv());
    let filas = q.len().checked_div(dq).unwrap_or(0);
    let coherente = geo.n_cab_kv != 0
        && geo.n_cab.is_multiple_of(geo.n_cab_kv)
        && dq != 0
        && dkv != 0
        && q.len() == filas * dq
        && k.len() == filas * dkv
        && v.len() == k.len()
        && secuencias.iter().all(|s| {
            s.consultas.0 < s.consultas.1
                && s.consultas.1 <= s.n
                && s.inicio.checked_add(s.n).is_some_and(|fin| fin <= filas)
        });
    if !coherente {
        return Err(ErrorInferencia::Formato {
            detalle: "atención con formas incoherentes".into(),
        });
    }
    let (d, n_cab) = (geo.d_cab, geo.n_cab);
    let mut unidades = Vec::new();
    let mut fila_salida = 0;
    for (i, s) in secuencias.iter().enumerate() {
        let (c0, c1) = s.consultas;
        let nq = c1 - c0;
        let bloque = if nq <= UMBRAL_SUBDIVISION {
            nq
        } else {
            BLOQUE_CONSULTAS
        };
        for ini in (c0..c1).step_by(bloque) {
            let fin = (ini + bloque).min(c1);
            // Causal: la consulta `i` ve `i + 1` claves; sin máscara, todas.
            let claves = if mascara == Mascara::Causal { fin } else { s.n };
            for h in 0..n_cab {
                unidades.push(Unidad {
                    secuencia: i,
                    cabeza: h,
                    consultas: (ini, fin),
                    fila_salida: fila_salida + (ini - c0),
                    coste: (fin - ini) * claves,
                });
            }
        }
        fila_salida += nq;
    }
    // Las unidades más caras primero: con reparto dinámico, el final lo rellenan las
    // baratas y ningún hilo se queda con una unidad enorme al terminar.
    unidades.sort_by_key(|u| std::cmp::Reverse(u.coste));
    let mut sal = vec![0f32; fila_salida * dq];
    {
        let destino = Bloques::nuevo(&mut sal, dq, FILAS_POR_CANDADO);
        cuad.ejecutar(unidades.len(), &|u| {
            let Some(un) = unidades.get(u) else { return };
            let Some(s) = secuencias.get(un.secuencia) else {
                return;
            };
            let (qs, ks, vs) = (
                &q[s.inicio * dq..(s.inicio + s.n) * dq],
                &k[s.inicio * dkv..(s.inicio + s.n) * dkv],
                &v[s.inicio * dkv..(s.inicio + s.n) * dkv],
            );
            let (ini, fin) = un.consultas;
            let mut local = vec![0f32; (fin - ini) * d];
            cabeza(
                nucleos,
                geo,
                mascara,
                s.emular,
                (qs, ks, vs),
                un.cabeza,
                (ini, fin),
                &mut local,
            );
            destino.escribir(un.fila_salida, un.cabeza * d, d, &local);
        })?;
    }
    Ok(sal)
}

/// Consultas que comparten cada lectura de una fila de K y de V.
///
/// Por qué se procesan en bloque: con miles de tokens K y V de una cabeza ocupan varios
/// megabytes y recorrerlos enteros para CADA consulta es tráfico de caché L3 puro (el
/// cuello de botella medido: 170 ns por par clave-consulta frente a ~20 ns de cálculo).
/// Leyendo cada fila una vez para ocho consultas el tráfico baja ocho veces. La
/// aritmética de cada consulta sigue siendo la misma secuencia (clave a clave, mismo
/// orden), así que el resultado es idéntico bit a bit al de procesarlas por separado.
const CONSULTAS_POR_LECTURA: usize = 8;

/// Una cabeza de atención para las consultas `i_ini..i_fin`; escribe `(i_fin - i_ini) × d`
/// en `sal` (que debe llegar a cero: se acumula sobre él).
// Los ocho parámetros son el contexto fijo de una cabeza; agruparlos en una estructura
// solo para este bucle interno añadiría una indirección sin ganar claridad.
#[expect(
    clippy::too_many_arguments,
    reason = "contexto fijo de una cabeza; agruparlo en una estructura añadiría una indirección en el bucle interno"
)]
fn cabeza(
    nucleos: Nucleos,
    geo: Geometria,
    mascara: Mascara,
    emular: bool,
    (q, k, v): (&[f32], &[f32], &[f32]),
    h: usize,
    (i_ini, i_fin): (usize, usize),
    sal: &mut [f32],
) {
    let (d, dq, dkv) = (geo.d_cab, geo.ancho_q(), geo.ancho_kv());
    let hk = h / (geo.n_cab / geo.n_cab_kv);
    let escala = escala_puntuacion(d);
    let n = k.len() / dkv;
    let mut i0 = i_ini;
    while i0 < i_fin {
        let i1 = (i0 + CONSULTAS_POR_LECTURA).min(i_fin);
        let mut m = [f32::NEG_INFINITY; CONSULTAS_POR_LECTURA];
        let mut s_total = [0f32; CONSULTAS_POR_LECTURA];
        let bloque = &mut sal[(i0 - i_ini) * d..(i1 - i_ini) * d];
        // Causal: el bloque solo necesita las claves hasta su última consulta; sin
        // máscara, todas.
        let claves = if mascara == Mascara::Causal { i1 } else { n };
        for j in 0..claves {
            let kj = &k[j * dkv + hk * d..j * dkv + (hk + 1) * d];
            let vj = &v[j * dkv + hk * d..j * dkv + (hk + 1) * d];
            // Las consultas crecen con `c`: solo ven la clave `j` las de `i >= j`.
            let primera = if mascara == Mascara::Causal {
                j.saturating_sub(i0)
            } else {
                0
            };
            for c in primera..(i1 - i0) {
                let qi = &q[(i0 + c) * dq + h * d..(i0 + c) * dq + (h + 1) * d];
                let o = &mut bloque[c * d..(c + 1) * d];
                let s = nucleos.punto_f32(qi, kj) * escala;
                // `exp_f32` propia y no `f32::exp`: la de `std` sale de la `libm` del sistema y daba
                // bits distintos en Windows y Linux (decisión D-43); esta es la misma en todos.
                // El primer paso (`m[c] = -inf`) da `exp(-inf) = 0`, como la norma.
                let (mut ms, mut vs) = (1f32, 1f32);
                if s > m[c] {
                    ms = exp_f32(m[c] - s);
                    m[c] = s;
                    nucleos.escalar(o, ms, emular);
                } else {
                    vs = exp_f32(s - m[c]);
                }
                nucleos.mad(o, vj, vs, emular);
                s_total[c] = s_total[c] * ms + vs;
            }
        }
        for (c, o) in bloque.chunks_exact_mut(d).enumerate() {
            let inv = if s_total[c] == 0.0 {
                0.0
            } else {
                1.0 / s_total[c]
            };
            for a in o.iter_mut() {
                *a *= inv;
            }
        }
        i0 = i1;
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::inferencia::hilos::con_cuadrilla;
    use crate::inferencia::nucleos::Tope;

    fn datos(n: usize, ancho: usize, semilla: usize) -> Vec<f32> {
        (0..n * ancho)
            .map(|i| (((i * 31 + semilla * 17) % 97) as f32 - 48.0) * 0.02)
            .collect()
    }

    /// Softmax directa (materializando las puntuaciones) como referencia independiente.
    fn directa(geo: Geometria, q: &[f32], k: &[f32], v: &[f32], n: usize) -> Vec<f32> {
        let (d, dq, dkv) = (geo.d_cab, geo.ancho_q(), geo.ancho_kv());
        let mut sal = vec![0f32; n * dq];
        for h in 0..geo.n_cab {
            let hk = h / (geo.n_cab / geo.n_cab_kv);
            for i in 0..n {
                let pun: Vec<f64> = (0..=i)
                    .map(|j| {
                        let s: f32 = (0..d)
                            .map(|c| q[i * dq + h * d + c] * k[j * dkv + hk * d + c])
                            .sum();
                        (s / (d as f32).sqrt()) as f64
                    })
                    .collect();
                let max = pun.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
                let pesos: Vec<f64> = pun.iter().map(|s| (s - max).exp()).collect();
                let suma: f64 = pesos.iter().sum();
                for c in 0..d {
                    let acc: f64 = pesos
                        .iter()
                        .enumerate()
                        .map(|(j, w)| w * v[j * dkv + hk * d + c] as f64)
                        .sum();
                    sal[i * dq + h * d + c] = (acc / suma) as f32;
                }
            }
        }
        sal
    }

    #[test]
    fn atencion_online_igual_que_softmax_directa() {
        let geo = Geometria {
            n_cab: 4,
            n_cab_kv: 2,
            d_cab: 16,
        };
        // 90 tokens (> umbral de subdivisión) y 7 hilos: bloques de 32 repartidos en turno.
        let n = 90;
        let (q, k, v) = (
            datos(n, geo.ancho_q(), 1),
            datos(n, geo.ancho_kv(), 2),
            datos(n, geo.ancho_kv(), 3),
        );
        let esperado = directa(geo, &q, &k, &v, n);
        for tope in [Tope::Escalar, Tope::Ninguno] {
            let nucleos = Nucleos::detectar(tope);
            for hilos in [1usize, 7] {
                let sal = con_cuadrilla(hilos, |c| {
                    atencion_causal(
                        c,
                        nucleos,
                        geo,
                        false,
                        q.clone(),
                        k.clone(),
                        v.clone(),
                        n,
                        0,
                    )
                    .unwrap()
                });
                for (a, b) in sal.iter().zip(&esperado) {
                    assert!((a - b).abs() < 2e-5, "{a} vs {b}");
                }
            }
        }
    }

    #[test]
    fn atencion_sin_mascara_igual_que_softmax_directa_sobre_todas_las_claves() {
        let geo = Geometria {
            n_cab: 4,
            n_cab_kv: 4,
            d_cab: 16,
        };
        // 70 tokens (> umbral de subdivisión) para ejercitar bloques; 5 hilos.
        let n = 70;
        let (q, k, v) = (
            datos(n, geo.ancho_q(), 7),
            datos(n, geo.ancho_kv(), 8),
            datos(n, geo.ancho_kv(), 9),
        );
        let (d, dq) = (geo.d_cab, geo.ancho_q());
        let mut esperado = vec![0f32; n * dq];
        for h in 0..geo.n_cab {
            for i in 0..n {
                let pun: Vec<f64> = (0..n)
                    .map(|j| {
                        let s: f32 = (0..d)
                            .map(|c| q[i * dq + h * d + c] * k[j * dq + h * d + c])
                            .sum();
                        (s / (d as f32).sqrt()) as f64
                    })
                    .collect();
                let max = pun.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
                let pesos: Vec<f64> = pun.iter().map(|s| (s - max).exp()).collect();
                let suma: f64 = pesos.iter().sum();
                for c in 0..d {
                    let acc: f64 = pesos
                        .iter()
                        .enumerate()
                        .map(|(j, w)| w * v[j * dq + h * d + c] as f64)
                        .sum();
                    esperado[i * dq + h * d + c] = (acc / suma) as f32;
                }
            }
        }
        for tope in [Tope::Escalar, Tope::Ninguno] {
            let nucleos = Nucleos::detectar(tope);
            let sal = con_cuadrilla(5, |c| {
                let todo = atencion(
                    c,
                    nucleos,
                    geo,
                    Mascara::Ninguna,
                    false,
                    (q.clone(), k.clone(), v.clone()),
                    n,
                    (0, n),
                )
                .unwrap();
                // Solo la fila 0 (como hace el reranker en la última capa) coincide con la completa.
                let primera = atencion(
                    c,
                    nucleos,
                    geo,
                    Mascara::Ninguna,
                    false,
                    (q.clone(), k.clone(), v.clone()),
                    n,
                    (0, 1),
                )
                .unwrap();
                assert_eq!(&todo[..dq], &primera[..]);
                todo
            });
            for (a, b) in sal.iter().zip(&esperado) {
                assert!((a - b).abs() < 2e-5, "{a} vs {b}");
            }
        }
    }

    #[test]
    fn solo_la_ultima_consulta_coincide_con_la_fila_completa() {
        let geo = Geometria {
            n_cab: 4,
            n_cab_kv: 2,
            d_cab: 16,
        };
        let n = 20;
        let (q, k, v) = (
            datos(n, geo.ancho_q(), 4),
            datos(n, geo.ancho_kv(), 5),
            datos(n, geo.ancho_kv(), 6),
        );
        let nucleos = Nucleos::detectar(Tope::Ninguno);
        con_cuadrilla(3, |c| {
            let todo =
                atencion_causal(c, nucleos, geo, true, q.clone(), k.clone(), v.clone(), n, 0)
                    .unwrap();
            let ultima = atencion_causal(
                c,
                nucleos,
                geo,
                true,
                q.clone(),
                k.clone(),
                v.clone(),
                n,
                n - 1,
            )
            .unwrap();
            assert_eq!(&todo[(n - 1) * geo.ancho_q()..], &ultima[..]);
        });
    }

    #[test]
    fn formas_incoherentes_son_error() {
        let geo = Geometria {
            n_cab: 4,
            n_cab_kv: 3,
            d_cab: 8,
        };
        let nucleos = Nucleos::detectar(Tope::Escalar);
        con_cuadrilla(1, |c| {
            let r = atencion_causal(c, nucleos, geo, false, vec![], vec![], vec![], 1, 0);
            assert!(r.is_err());
        });
    }
}
