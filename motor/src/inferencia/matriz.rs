//! Matrices Q8_0 y producto matriz × activaciones repartido entre los hilos.

use crate::error::ErrorInferencia;
use crate::inferencia::cuantizacion::{
    f16_a_f32, ActQ8, BYTES_BLOQUE, TOKENS_POR_GRUPO, VALORES_BLOQUE,
};
use crate::inferencia::hilos::{Bloques, Cuadrilla};
use crate::inferencia::nucleos::{Nucleos, FILAS_GRUPO};
use crate::inferencia::operaciones::{gelu, silu_por};
use std::sync::{Arc, OnceLock};

/// Tokens por unidad de trabajo del producto (la «tesela»).
///
/// Por qué 32: la tesela de activaciones cuantizadas ocupa 32 KB con k = 1024 y 128 KB con
/// k = 4096, y junto a un bloque de pesos de [`FILAS_UNIDAD_MAX`] filas (70-280 KB) cabe en
/// la caché L2. Cada bloque de pesos se lee entonces de memoria una vez por tesela y no
/// una vez por token. Es múltiplo de 4, el grupo de tokens del núcleo.
const TOKENS_UNIDAD: usize = 32;

/// Filas de peso máximas por unidad de trabajo (ver [`TOKENS_UNIDAD`]).
const FILAS_UNIDAD_MAX: usize = 64;

/// Filas de peso mínimas por unidad: por debajo, el coste fijo de una unidad (candados,
/// reclamo) deja de ser despreciable frente a su cálculo. Múltiplo de [`FILAS_GRUPO`].
const FILAS_UNIDAD_MIN: usize = 8;

/// Unidades que se buscan por hilo como mínimo, para que el reparto dinámico pueda
/// compensar hilos de distinta velocidad: con una sola unidad por hilo el más lento
/// marcaría el final, que es justo lo que el reparto estático hacía mal.
const UNIDADES_POR_HILO: usize = 4;

/// Tokens por unidad al cuantizar las activaciones.
const TOKENS_CUANTIZACION: usize = 16;

/// Matriz Q8_0 de `filas` × `cols` (`cols` contigua, convenio ggml `ne0`), vista sobre
/// el búfer compartido del GGUF: no se copia ni se dequantiza.
#[derive(Clone)]
pub struct MatQ8 {
    datos: Arc<Vec<u8>>,
    inicio: usize,
    filas: usize,
    cols: usize,
    /// Escala f32 de cada bloque, calculada la primera vez que se pide (ver
    /// [`MatQ8::escalas`]) y compartida entre copias.
    escalas: Arc<OnceLock<Vec<f32>>>,
}

impl MatQ8 {
    /// Vista de `filas` filas de `cols` valores a partir de `inicio` en `datos`.
    ///
    /// Valida que `cols` sea múltiplo del bloque y que todo el rango exista, de modo
    /// que [`MatQ8::fila`] no pueda salirse del búfer.
    ///
    /// # Errors
    ///
    /// [`ErrorInferencia`] si `cols` no es múltiplo del bloque o el rango no existe en `datos`.
    pub fn nueva(
        datos: Arc<Vec<u8>>,
        inicio: usize,
        filas: usize,
        cols: usize,
    ) -> Result<MatQ8, ErrorInferencia> {
        // Toda la aritmética con `checked_*` y DESPUÉS de comprobar el múltiplo: `cols` y `filas`
        // vienen del GGUF y con valores hostiles el producto desbordaba antes de validarse.
        let cabe = cols.is_multiple_of(VALORES_BLOQUE)
            && (cols / VALORES_BLOQUE)
                .checked_mul(BYTES_BLOQUE)
                .and_then(|por_fila| filas.checked_mul(por_fila))
                .and_then(|t| inicio.checked_add(t))
                .is_some_and(|fin| fin <= datos.len());
        if !cabe {
            return Err(ErrorInferencia::Formato {
                detalle: format!("matriz Q8_0 de {filas}x{cols} fuera de límites"),
            });
        }
        Ok(MatQ8 {
            datos,
            inicio,
            filas,
            cols,
            escalas: Arc::new(OnceLock::new()),
        })
    }

    /// Número de filas.
    pub fn filas(&self) -> usize {
        self.filas
    }

    /// Número de columnas (valores por fila).
    pub fn cols(&self) -> usize {
        self.cols
    }

    /// Bytes Q8_0 de la fila `r` (vacío si `r` se sale: no ocurre con las filas válidas).
    pub fn fila(&self, r: usize) -> &[u8] {
        let por_fila = self.cols / VALORES_BLOQUE * BYTES_BLOQUE;
        let ini = self.inicio + r * por_fila;
        self.datos.get(ini..ini + por_fila).unwrap_or(&[])
    }

    /// Escala f32 de todos los bloques, fila a fila (`filas * cols / 32` valores).
    ///
    /// Por qué se guardan aparte: el bloque Q8_0 lleva su escala en f16 y convertirla en el
    /// bucle interno del producto costaba ~5 instrucciones por fila y bloque, una cuarta
    /// parte del trabajo de cada pareja fila-token. Precalcularlas cuesta 4 bytes por bloque
    /// (un 12 % más que los pesos) y deja una carga en su lugar. La conversión f16 a f32 es
    /// exacta, así que el resultado no cambia. Se calcula una sola vez; los cargadores de
    /// modelos llaman a [`MatQ8::precalentar`] para no pagarlo en el primer cálculo.
    pub fn escalas(&self) -> &[f32] {
        self.escalas.get_or_init(|| {
            let por_fila = self.cols / VALORES_BLOQUE * BYTES_BLOQUE;
            self.datos
                .get(self.inicio..self.inicio + self.filas * por_fila)
                .unwrap_or(&[])
                .as_chunks::<BYTES_BLOQUE>()
                .0
                .iter()
                .map(|b| f16_a_f32(u16::from_le_bytes([b[0], b[1]])))
                .collect()
        })
    }

    /// Calcula ya las escalas (ver [`MatQ8::escalas`]).
    pub fn precalentar(&self) {
        self.escalas();
    }

    /// Escalas de los bloques de las filas `r0..r1` (vacío si el rango se sale).
    pub fn escalas_filas(&self, r0: usize, r1: usize) -> &[f32] {
        let nb = self.cols / VALORES_BLOQUE;
        self.escalas().get(r0 * nb..r1 * nb).unwrap_or(&[])
    }

    /// Bytes Q8_0 de las filas `r0..r1`, contiguas (vacío si el rango se sale).
    pub fn filas_bytes(&self, r0: usize, r1: usize) -> &[u8] {
        let por_fila = self.cols / VALORES_BLOQUE * BYTES_BLOQUE;
        let ini = self.inicio + r0 * por_fila;
        let fin = self.inicio + r1 * por_fila;
        self.datos.get(ini..fin).unwrap_or(&[])
    }
}

/// Matriz F32 de `filas` × `cols` (`cols` contigua), vista sobre el búfer compartido del
/// GGUF. Sirve para tablas que se consultan por filas (p. ej. las posiciones absolutas
/// de los modelos tipo BERT: 8192 × 1024 valores, 32 MB que no compensa copiar).
#[derive(Clone)]
pub struct MatF32 {
    datos: Arc<Vec<u8>>,
    inicio: usize,
    filas: usize,
    cols: usize,
}

impl MatF32 {
    /// Vista de `filas` filas de `cols` reales a partir de `inicio` en `datos`; valida que
    /// todo el rango exista para que [`MatF32::fila_en`] no pueda salirse del búfer.
    ///
    /// # Errors
    ///
    /// [`ErrorInferencia`] si el rango no existe en `datos`.
    pub fn nueva(
        datos: Arc<Vec<u8>>,
        inicio: usize,
        filas: usize,
        cols: usize,
    ) -> Result<MatF32, ErrorInferencia> {
        let cabe = filas
            .checked_mul(cols)
            .and_then(|n| n.checked_mul(4))
            .and_then(|t| inicio.checked_add(t))
            .is_some_and(|fin| fin <= datos.len());
        if !cabe {
            return Err(ErrorInferencia::Formato {
                detalle: format!("matriz F32 de {filas}x{cols} fuera de límites"),
            });
        }
        Ok(MatF32 {
            datos,
            inicio,
            filas,
            cols,
        })
    }

    /// Número de filas.
    pub fn filas(&self) -> usize {
        self.filas
    }

    /// Copia la fila `r` en `sal` (de `cols` valores). Error si `r` o `sal` no encajan.
    ///
    /// # Errors
    ///
    /// [`ErrorInferencia`] si `r` está fuera de rango o `sal` no tiene `cols` valores.
    pub fn fila_en(&self, r: usize, sal: &mut [f32]) -> Result<(), ErrorInferencia> {
        // Rango calculado con `checked_*` tras validar `r` y `sal`: nunca desborda ni se sale.
        let rango = (r < self.filas && sal.len() == self.cols)
            .then(|| {
                let largo = self.cols.checked_mul(4)?;
                let ini = r.checked_mul(largo)?.checked_add(self.inicio)?;
                Some(ini..ini.checked_add(largo)?)
            })
            .flatten();
        let bytes = rango.and_then(|r| self.datos.get(r));
        let Some(bytes) = bytes else {
            return Err(ErrorInferencia::Formato {
                detalle: format!("fila {r} de la matriz F32 fuera de límites"),
            });
        };
        for (v, c) in sal.iter_mut().zip(bytes.as_chunks::<4>().0) {
            *v = f32::from_le_bytes(*c);
        }
        Ok(())
    }
}

/// Qué calcula cada fila de salida de un [`matmul`].
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Fusion {
    /// Una salida por matriz: `y_m = x · W_mᵀ`.
    Ninguna,
    /// `ws = [gate, up]` y una sola salida `SiLU(x·gateᵀ) * (x·upᵀ)`, como `ggml_swiglu`.
    /// Fusionarlo dentro del trabajo paralelo saca del hilo principal unos 3 millones de
    /// `exp` por embedding (la SiLU en serie limitaba el escalado con hilos).
    SwiGlu,
    /// Una sola matriz y salida `GELU(x·Wᵀ + sesgo)` (la red de avance de los modelos tipo
    /// BERT). Fusionada por la misma razón que SwiGLU: la GELU en serie sobre
    /// `n × 4096` valores por capa limitaba el escalado con hilos.
    Gelu,
}

/// `y_m = x · W_mᵀ` para varias matrices que comparten entrada (q|k|v, gate|up): se
/// cuantiza `x` una vez y se reparten las filas CONCATENADAS de todas entre los hilos,
/// con un solo punto de sincronización por fase. Devuelve una salida `n × filas` por
/// matriz de salida (token-mayor: cada token es una fila contigua).
///
/// Cómo se reparte el trabajo: la unidad es un bloque de filas del PESO por una tesela de
/// tokens (`TOKENS_UNIDAD`). Cada unidad lee su bloque de pesos (decenas de KB) y su
/// tesela de activaciones, que caben juntos en la caché L2, y los cruza con el núcleo; así
/// los pesos se leen de memoria una vez por tesela (no una vez por token) y las
/// activaciones se reutilizan para todas las filas del bloque. Hay unidades de sobra para
/// que el reparto dinámico equilibre hilos de velocidades distintas.
///
/// El resultado no depende del reparto ni del número de hilos: cada valor de salida lo
/// calcula una sola unidad con la misma secuencia de operaciones.
///
/// # Errors
///
/// [`ErrorInferencia`] si `x` o las matrices no cuadran en forma, o si un ayudante de la cuadrilla
/// cae.
pub fn matmul(
    cuad: &Cuadrilla,
    nucleos: Nucleos,
    ws: &[&MatQ8],
    x: &[f32],
    fusion: Fusion,
) -> Result<Vec<Vec<f32>>, ErrorInferencia> {
    matmul_sesgo(cuad, nucleos, ws, &[], x, fusion)
}

/// Como [`matmul`] pero sumando un sesgo por fila de salida: `y_m = x · W_mᵀ + b_m`
/// (`sesgos` lleva un vector por matriz, de tantos valores como filas tiene; vacío = sin
/// sesgo). Con [`Fusion::Gelu`] el sesgo se suma ANTES de la activación, como el grafo de
/// llama.cpp (`mul_mat`, `add`, `gelu`). El sesgo va dentro del trabajo paralelo y no en
/// un paso posterior en serie porque `n × filas` sumas por capa pesan en el hilo principal.
///
/// # Errors
///
/// Los de [`matmul`]; además, si `sesgos` no tiene un vector por matriz o alguno no tiene tantos
/// valores como filas.
pub fn matmul_sesgo(
    cuad: &Cuadrilla,
    nucleos: Nucleos,
    ws: &[&MatQ8],
    sesgos: &[&[f32]],
    x: &[f32],
    fusion: Fusion,
) -> Result<Vec<Vec<f32>>, ErrorInferencia> {
    let Some(k) = ws.first().map(|w| w.cols) else {
        return Ok(Vec::new());
    };
    let forma_valida = ws.iter().all(|w| w.cols == k)
        && k != 0
        && x.len().is_multiple_of(k)
        && (fusion != Fusion::SwiGlu || (ws.len() == 2 && ws[0].filas == ws[1].filas))
        && (fusion != Fusion::Gelu || ws.len() == 1)
        && (sesgos.is_empty()
            || (fusion != Fusion::SwiGlu
                && sesgos.len() == ws.len()
                && ws.iter().zip(sesgos).all(|(w, b)| b.len() == w.filas)));
    if !forma_valida {
        return Err(ErrorInferencia::Formato {
            detalle: "matmul con matrices o activaciones de formas incoherentes".into(),
        });
    }
    let act = cuantizar_en_cuadrilla(cuad, nucleos, x, k)?;
    let n = act.n;
    // Filas de cada matriz de SALIDA (SwiGLU y GELU producen una sola).
    let salidas: Vec<usize> = match fusion {
        Fusion::Ninguna => ws.iter().map(|w| w.filas).collect(),
        Fusion::SwiGlu | Fusion::Gelu => vec![ws[0].filas],
    };
    let teselas = n.div_ceil(TOKENS_UNIDAD);
    let por_unidad = filas_por_unidad(salidas.iter().sum(), teselas, cuad.partes());
    // Bloques de filas de peso: (matriz de salida, primera fila, última fila + 1). Un bloque
    // nunca cruza de una matriz a otra.
    let mut bloques = Vec::new();
    for (m, &filas) in salidas.iter().enumerate() {
        for r0 in (0..filas).step_by(por_unidad) {
            bloques.push((m, r0, (r0 + por_unidad).min(filas)));
        }
    }
    let mut ys: Vec<Vec<f32>> = salidas.iter().map(|f| vec![0f32; n * f]).collect();
    {
        let destinos: Vec<Bloques<f32>> = ys
            .iter_mut()
            .zip(&salidas)
            .map(|(y, &f)| Bloques::nuevo(y, f, TOKENS_UNIDAD))
            .collect();
        let contexto = Contexto {
            nucleos,
            ws,
            sesgos,
            fusion,
            act: &act,
            destinos: &destinos,
        };
        // Tesela-mayor: las unidades consecutivas comparten la tesela de activaciones.
        cuad.ejecutar(bloques.len() * teselas, &|u| {
            let (tesela, bloque) = (u / bloques.len(), bloques.get(u % bloques.len()));
            if let Some(&(m, r0, r1)) = bloque {
                let t0 = tesela * TOKENS_UNIDAD;
                contexto.unidad((t0, (t0 + TOKENS_UNIDAD).min(n)), (m, r0, r1));
            }
        })?;
    }
    Ok(ys)
}

/// Filas de peso por unidad: las máximas que caben en la caché junto a una tesela, salvo
/// que así no salgan unidades suficientes para todos los hilos (textos cortos: pocas
/// teselas), en cuyo caso se parten más finas.
fn filas_por_unidad(total_filas: usize, teselas: usize, hilos: usize) -> usize {
    let bloques_deseados = (UNIDADES_POR_HILO * hilos).div_ceil(teselas.max(1)).max(1);
    total_filas
        .div_ceil(bloques_deseados)
        .next_multiple_of(FILAS_GRUPO)
        .clamp(FILAS_UNIDAD_MIN, FILAS_UNIDAD_MAX)
}

/// Cuantiza `x` repartiendo las filas entre los hilos: antes se hacía en el hilo llamante
/// mientras los demás esperaban, y llegó a ser el 22 % de una puntuación del reranker.
fn cuantizar_en_cuadrilla(
    cuad: &Cuadrilla,
    nucleos: Nucleos,
    x: &[f32],
    k: usize,
) -> Result<ActQ8, ErrorInferencia> {
    let (n, nb) = (x.len() / k, k / VALORES_BLOQUE);
    let mut act = ActQ8::vacia(n, nb);
    {
        // Cada unidad posee una tesela de filas completas; su tamaño es múltiplo del grupo
        // de escalas, así que los trozos de `d` quedan alineados a un grupo.
        let (bq, bd, bc) = (
            Bloques::nuevo(&mut act.qs, k, TOKENS_CUANTIZACION),
            Bloques::nuevo(
                &mut act.d,
                nb * TOKENS_POR_GRUPO,
                TOKENS_CUANTIZACION / TOKENS_POR_GRUPO,
            ),
            Bloques::nuevo(&mut act.corr, nb * 8, TOKENS_CUANTIZACION),
        );
        cuad.ejecutar(n.div_ceil(TOKENS_CUANTIZACION), &|t| {
            let t0 = t * TOKENS_CUANTIZACION;
            let t1 = (t0 + TOKENS_CUANTIZACION).min(n);
            if let (Some(mut q), Some(mut e), Some(mut c)) = (bq.tomar(t), bd.tomar(t), bc.tomar(t))
            {
                nucleos.cuantizar_en(&x[t0 * k..t1 * k], k, &mut q, &mut e, &mut c);
            }
        })?;
    }
    Ok(act)
}

/// Lo que comparten todas las unidades de un producto.
struct Contexto<'a, 'b> {
    nucleos: Nucleos,
    ws: &'a [&'a MatQ8],
    sesgos: &'a [&'a [f32]],
    fusion: Fusion,
    act: &'a ActQ8,
    destinos: &'a [Bloques<'b, f32>],
}

impl Contexto<'_, '_> {
    /// Calcula las filas `r0..r1` de la salida `m` para los tokens `t0..t1` y las escribe en
    /// su sitio. Trabaja en un búfer local `[token][fila]` (cabe en L1) y lo vuelca de una
    /// vez, de modo que el candado de destino se toma una sola vez por unidad.
    ///
    /// El orden de las operaciones por elemento es el de siempre (SiLU, sesgo, GELU), para
    /// que el resultado no cambie con el reparto.
    fn unidad(&self, (t0, t1): (usize, usize), (m, r0, r1): (usize, usize, usize)) {
        let nr = r1 - r0;
        let mut local = [0f32; FILAS_UNIDAD_MAX * TOKENS_UNIDAD];
        let mut local_up = [0f32; FILAS_UNIDAD_MAX * TOKENS_UNIDAD];
        let largo = (t1 - t0) * nr;
        let sal = &mut local[..largo];
        self.nucleos.filas_por_act(
            self.ws[m].filas_bytes(r0, r1),
            self.ws[m].escalas_filas(r0, r1),
            nr,
            self.act,
            (t0, t1),
            sal,
            nr,
        );
        if self.fusion == Fusion::SwiGlu {
            let up = &mut local_up[..largo];
            self.nucleos.filas_por_act(
                self.ws[1].filas_bytes(r0, r1),
                self.ws[1].escalas_filas(r0, r1),
                nr,
                self.act,
                (t0, t1),
                up,
                nr,
            );
            for (g, u) in sal.iter_mut().zip(up.iter()) {
                *g = silu_por(*g, *u);
            }
        }
        if let Some(b) = self.sesgos.get(m).and_then(|s| s.get(r0..r1)) {
            for fila in sal.chunks_exact_mut(nr) {
                for (v, s) in fila.iter_mut().zip(b) {
                    *v += s;
                }
            }
        }
        if self.fusion == Fusion::Gelu {
            for v in sal.iter_mut() {
                *v = gelu(*v);
            }
        }
        if let Some(destino) = self.destinos.get(m) {
            destino.escribir(t0, r0, nr, sal);
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::inferencia::cuantizacion::f32_a_f16;
    use crate::inferencia::hilos::con_cuadrilla;
    use crate::inferencia::nucleos::Tope;

    /// Pesos Q8_0 sintéticos pero deterministas de `filas` × `k`.
    fn pesos(filas: usize, k: usize, semilla: usize) -> MatQ8 {
        let mut w = vec![0u8; filas * k / VALORES_BLOQUE * BYTES_BLOQUE];
        for (i, b) in w.as_chunks_mut::<BYTES_BLOQUE>().0.iter_mut().enumerate() {
            b[..2].copy_from_slice(
                &f32_a_f16(0.004 + ((i + semilla) % 5) as f32 * 0.002).to_le_bytes(),
            );
            for (j, q) in b[2..].iter_mut().enumerate() {
                *q = (((i * 29 + j * 13 + semilla) % 255) as i32 - 127) as i8 as u8;
            }
        }
        MatQ8::nueva(Arc::new(w), 0, filas, k).unwrap()
    }

    fn activaciones(n: usize, k: usize) -> Vec<f32> {
        (0..n * k)
            .map(|i| ((i * 37 % 101) as f32 - 50.0) * 0.013)
            .collect()
    }

    /// Referencia directa: cada salida con el núcleo escalar, sin reparto ni teselas.
    fn referencia(ws: &[&MatQ8], x: &[f32], fusion: Fusion) -> Vec<Vec<f32>> {
        let k = ws[0].cols();
        let a = ActQ8::cuantizar(x, k);
        let esc = Nucleos::detectar(Tope::Escalar);
        let n = a.n;
        let calcular = |w: &MatQ8| -> Vec<f32> {
            let mut y = vec![0f32; n * w.filas()];
            let mut tmp = vec![0f32; n];
            for r in 0..w.filas() {
                esc.fila_por_act(w.fila(r), &a, 0, n, &mut tmp);
                for t in 0..n {
                    y[t * w.filas() + r] = tmp[t];
                }
            }
            y
        };
        match fusion {
            Fusion::Ninguna => ws.iter().map(|w| calcular(w)).collect(),
            Fusion::SwiGlu => {
                let (g, u) = (calcular(ws[0]), calcular(ws[1]));
                vec![g.iter().zip(&u).map(|(g, u)| silu_por(*g, *u)).collect()]
            }
            Fusion::Gelu => vec![calcular(ws[0]).iter().map(|v| gelu(*v)).collect()],
        }
    }

    #[test]
    fn matmul_reparto_y_teselas_igual_que_la_referencia() {
        // 150 tokens = 3 teselas (64 + 64 + 22); 7 hilos fuerzan tramos que cruzan matrices.
        let (k, n) = (96, 150);
        let (wq, wk, wv) = (pesos(70, k, 1), pesos(33, k, 2), pesos(33, k, 3));
        let x = activaciones(n, k);
        let ws = [&wq, &wk, &wv];
        let esperado = referencia(&ws, &x, Fusion::Ninguna);
        let nucleos = Nucleos::detectar(Tope::Escalar);
        for hilos in [1usize, 3, 7] {
            let obtenido = con_cuadrilla(hilos, |cuad| {
                matmul(cuad, nucleos, &ws, &x, Fusion::Ninguna).unwrap()
            });
            assert_eq!(obtenido, esperado, "hilos={hilos}");
        }
    }

    #[test]
    fn matmul_swiglu_igual_que_la_referencia() {
        let (k, n) = (64, 70);
        let (g, u) = (pesos(41, k, 4), pesos(41, k, 5));
        let x = activaciones(n, k);
        let esperado = referencia(&[&g, &u], &x, Fusion::SwiGlu);
        let nucleos = Nucleos::detectar(Tope::Escalar);
        let obtenido = con_cuadrilla(5, |cuad| {
            matmul(cuad, nucleos, &[&g, &u], &x, Fusion::SwiGlu).unwrap()
        });
        assert_eq!(obtenido, esperado);
    }

    #[test]
    fn matmul_con_sesgo_y_gelu_igual_que_la_referencia() {
        let (k, n) = (64, 70);
        let (a, b) = (pesos(41, k, 6), pesos(29, k, 7));
        let x = activaciones(n, k);
        let sa: Vec<f32> = (0..41).map(|i| i as f32 * 0.01 - 0.2).collect();
        let sb: Vec<f32> = (0..29).map(|i| 0.3 - i as f32 * 0.02).collect();
        let base = referencia(&[&a, &b], &x, Fusion::Ninguna);
        let con_sesgo = |y: &[f32], filas: usize, s: &[f32]| -> Vec<f32> {
            y.iter()
                .enumerate()
                .map(|(i, v)| v + s[i % filas])
                .collect()
        };
        let esperado = vec![con_sesgo(&base[0], 41, &sa), con_sesgo(&base[1], 29, &sb)];
        let esperado_gelu: Vec<f32> = esperado[0].iter().map(|v| gelu(*v)).collect();
        let nucleos = Nucleos::detectar(Tope::Escalar);
        for hilos in [1usize, 5] {
            con_cuadrilla(hilos, |cuad| {
                let r = matmul_sesgo(cuad, nucleos, &[&a, &b], &[&sa, &sb], &x, Fusion::Ninguna)
                    .unwrap();
                assert_eq!(r, esperado, "hilos={hilos}");
                let g = matmul_sesgo(cuad, nucleos, &[&a], &[&sa], &x, Fusion::Gelu).unwrap();
                assert_eq!(g, vec![esperado_gelu.clone()], "gelu hilos={hilos}");
                // Gelu sin sesgo también es válido (sesgos vacío).
                let g0 = matmul_sesgo(cuad, nucleos, &[&a], &[], &x, Fusion::Gelu).unwrap();
                let sin: Vec<f32> = base[0].iter().map(|v| gelu(*v)).collect();
                assert_eq!(g0, vec![sin]);
                // Longitud de sesgo incoherente, o Gelu con dos matrices: error de forma.
                assert!(matmul_sesgo(cuad, nucleos, &[&a], &[&sb], &x, Fusion::Ninguna).is_err());
                assert!(matmul_sesgo(cuad, nucleos, &[&a, &b], &[], &x, Fusion::Gelu).is_err());
            });
        }
    }

    #[test]
    fn matriz_f32_lee_filas_y_rechaza_limites() {
        let mut bytes = Vec::new();
        for v in [1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0] {
            bytes.extend(v.to_le_bytes());
        }
        let m = MatF32::nueva(Arc::new(bytes.clone()), 0, 2, 3).unwrap();
        let mut f = [0f32; 3];
        m.fila_en(1, &mut f).unwrap();
        assert_eq!(f, [4.0, 5.0, 6.0]);
        assert!(m.fila_en(2, &mut f).is_err());
        assert!(m.fila_en(0, &mut [0f32; 2]).is_err());
        assert!(MatF32::nueva(Arc::new(bytes.clone()), 0, 3, 3).is_err());
        assert!(MatF32::nueva(Arc::new(bytes), usize::MAX, 1, 1).is_err());
    }

    #[test]
    fn matmul_rechaza_formas_incoherentes() {
        let (a, b) = (pesos(4, 64, 1), pesos(4, 32, 2));
        let nucleos = Nucleos::detectar(Tope::Escalar);
        con_cuadrilla(1, |cuad| {
            assert!(matmul(cuad, nucleos, &[&a, &b], &[0.0; 64], Fusion::Ninguna).is_err());
            assert!(matmul(cuad, nucleos, &[&a], &[0.0; 63], Fusion::Ninguna).is_err());
            assert!(matmul(cuad, nucleos, &[&a], &[0.0; 64], Fusion::SwiGlu).is_err());
        });
    }

    #[test]
    fn matriz_fuera_de_limites_es_error() {
        let datos = Arc::new(vec![0u8; 100]);
        assert!(MatQ8::nueva(Arc::clone(&datos), 0, 2, 32).is_ok());
        assert!(MatQ8::nueva(Arc::clone(&datos), 0, 3, 32).is_err());
        assert!(MatQ8::nueva(Arc::clone(&datos), 0, 1, 33).is_err());
        assert!(MatQ8::nueva(datos, usize::MAX, 1, 32).is_err());
    }
}
