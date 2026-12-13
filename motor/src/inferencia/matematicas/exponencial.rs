//! Exponencial y tangente hiperbólica deterministas (`exp`, `expm1` interno y `tanh`).
//!
//! Núcleo común, todo en `f64`: reducción de rango en una malla de 256 puntos por octava,
//! `x = n·ln2/256 + r` con `|r| <= ln2/512 = 0,00135`, de modo que `e^x = 2^(n/256) · e^r` con
//! `2^(n/256)` de una tabla de 256 valores calculada al compilar y `e^r - 1` por Taylor hasta
//! el grado 4. Con `|r| <= 0,00135` el primer término omitido (`r^5/5!`) vale `4e-17` en
//! relativo; el error total (redondeos de la tabla y de la evaluación incluidos) es de unos
//! `3e-16`. Una `f32` tiene ulp `6e-8`, así que redondear ese resultado a `f32` da el valor
//! correctamente redondeado salvo en entradas a menos de `1e-8` ulp de un empate: error máximo
//! medido 0,5 ulp más una cantidad despreciable.
//!
//! Por qué `f64` + tabla en vez de `f32` y un polinomio de grado bajo: con `f32` hay que ajustar
//! los coeficientes (minimax) para repartir el error en 1 ulp, y cada redondeo intermedio es un
//! punto donde una plataforma con FMA y otra sin él darían bits distintos. Con `f64` el error
//! propio del cálculo queda 8 órdenes por debajo del ulp de `f32`, no hay nada que ajustar y el
//! resultado depende solo de sumas, productos y divisiones IEEE, idénticas en todo procesador.
//! Rust no contrae `a * b + c` en FMA por su cuenta, así que lo escrito aquí es lo que se
//! ejecuta.
//!
//! Por qué la tabla y el truco de los bits: la exponencial de la atención se llama una vez por
//! pareja consulta-clave, y con un polinomio de grado 13 sobre `|r| <= ln2/2` (sin tabla) la
//! inferencia de textos largos salía un 16 % más lenta que con la `expf` del sistema. La tabla
//! guarda los bits de `2^(j/256)` MENOS `j` desplazado a la altura del exponente, de modo que
//! sumar `n << 44` a esa entrada arma de una vez `2^k · 2^(j/256)` (el exponente `k` y la
//! mantisa `j` con un único sumando entero), sin multiplicar por una potencia de dos aparte.
//!
//! Réplica en la gráfica: `inferencia/gpu/ptx/comun.rs` emite como PTX la misma cuenta de
//! [`exp_f32`], operación a operación, y toma de AQUÍ sus constantes y la tabla (de ahí los
//! `pub(crate)`): no existe una segunda copia. Cualquier cambio de este algoritmo exige que la
//! prueba bit a bit de la gráfica (`gpu/pruebas_piezas.rs`) siga verde.

/// `1 / ln 2`.
const LOG2_E: f64 = std::f64::consts::LOG2_E;

/// `ln 2` partido en dos trozos (los de fdlibm): `LN2_ALTO` tiene los 21 bits bajos de la
/// mantisa a cero, así que `k * LN2_ALTO` es EXACTO para cualquier `|k| < 2^21`. Sin esa
/// exactitud el error de la resta `x - k·ln2` crecería con `k` y estropearía el último bit.
/// Se escriben como bits para que valgan EXACTAMENTE los de fdlibm, sin pasar por decimales.
pub(super) const LN2_ALTO: f64 = f64::from_bits(0x3fe6_2e42_fee0_0000);
/// Resto de `ln 2` tras `LN2_ALTO` (`ln 2 - LN2_ALTO`, unos 1,9082e-10).
pub(super) const LN2_BAJO: f64 = f64::from_bits(0x3dea_39ef_3579_3c76);

/// `log2` de los puntos de la malla por octava.
const LOG2_N: u32 = 8;
/// Puntos de la malla por octava.
const N_TABLA: usize = 1 << LOG2_N;
/// Máscara que separa `j` de `n = N_TABLA·k + j`.
pub(crate) const MASCARA: i64 = N_TABLA as i64 - 1;
/// Desplazamiento que lleva `n` a la altura del campo exponente de un `f64` (52 bits de
/// mantisa): `n << 44` suma `k` al exponente y `j` a los bits altos de la mantisa.
pub(crate) const DESPLAZAMIENTO: u32 = 52 - LOG2_N;
/// `ln 2 / 256` en dos trozos: dividir entre una potencia de dos es exacto, así que `n · ALTO`
/// sigue siendo exacta para `|n| < 2^21`.
pub(crate) const PASO_ALTO: f64 = LN2_ALTO / N_TABLA as f64;
pub(crate) const PASO_BAJO: f64 = LN2_BAJO / N_TABLA as f64;
/// `ln 2 / 256` en un solo `f64` (para la reducción de un paso de [`nucleo_acotado`]).
pub(crate) const PASO: f64 = (LN2_ALTO + LN2_BAJO) / N_TABLA as f64;
/// `256 / ln 2`.
pub(crate) const PUNTOS_POR_UNIDAD: f64 = N_TABLA as f64 * LOG2_E;

/// `1.5 · 2^52`: sumar y restar esta constante redondea al entero más cercano (empates al
/// par) sin llamar a ninguna función de redondeo, para `|x| < 2^51`.
pub(crate) const REDONDEO_MAGICO: f64 = 6_755_399_441_055_744.0;

/// Mayor argumento cuya exponencial cabe en `f64` (`ln(f64::MAX)`).
const MAX_EXP_F64: f64 = 709.782_712_893_384;
/// Por debajo de este argumento la exponencial de `f64` es 0 (`ln` de la mitad del menor
/// subnormal).
const MIN_EXP_F64: f64 = -745.133_219_101_941_1;
/// Mayor `|k|` para el que el truco de los bits arma un exponente válido de `f64` normal.
const K_MAXIMO_POR_BITS: i64 = 1000;

/// Por debajo de este `|x|` [`exp_f32`] usa la reducción de un solo paso ([`nucleo_acotado`]):
/// ahí `k` cabe en `[-93, 93]` y el truco de los bits no puede salirse de rango.
pub(crate) const LIMITE_ACOTADO: f32 = 64.0;
/// Desde aquí [`exp_f32`] da `+inf` sin calcular. Umbral holgado: `e^89` ya desborda `f32`, y por
/// debajo el redondeo de `f64` a `f32` decide el borde exacto.
pub(crate) const INFINITO_F32_DESDE: f32 = 89.0;
/// Hasta aquí (incluido) [`exp_f32`] da `+0` sin calcular: `e^-104` es menor que la mitad del
/// menor subnormal de `f32`.
pub(crate) const CERO_F32_HASTA: f32 = -104.0;

/// `1/2!, 1/3!, 1/4!`: los coeficientes de Taylor de `e^r - 1 - r` en `r^2, r^3, r^4`. Las
/// divisiones constantes están correctamente redondeadas.
pub(crate) const C2: f64 = 1.0 / 2.0;
pub(crate) const C3: f64 = 1.0 / 6.0;
pub(crate) const C4: f64 = 1.0 / 24.0;

/// `TABLA[j] = 2^(j/256)`, calculada al compilar con la serie de `e^(j·ln2/256)` (30 términos,
/// de sobra: el 30.º vale `1e-40`). El cálculo constante es aritmética IEEE exacta como la de
/// ejecución, así que la tabla es idéntica en todo sistema. Error de cada entrada: unos
/// `2e-16` en relativo (la suma hacia delante de 30 términos y `ln 2 / 256` redondeado).
const TABLA: [f64; N_TABLA] = tabla_de_potencias_de_dos();

const fn tabla_de_potencias_de_dos() -> [f64; N_TABLA] {
    let ln2 = LN2_ALTO + LN2_BAJO;
    let mut tabla = [1.0; N_TABLA];
    let mut j = 1;
    while j < N_TABLA {
        let x = (j as f64) * (ln2 / N_TABLA as f64);
        let mut suma = 1.0;
        let mut termino = 1.0;
        let mut i = 1;
        while i <= 30 {
            termino = termino * x / (i as f64);
            suma += termino;
            i += 1;
        }
        tabla[j] = suma;
        j += 1;
    }
    tabla
}

/// Bits de `TABLA[j]` menos `j << DESPLAZAMIENTO`: con `n = 256k + j`, el entero
/// `TABLA_BITS[j] + (n << DESPLAZAMIENTO)` son los bits de `2^k · TABLA[j]` (la suma de
/// `j << 44` repone lo restado y `k << 52` sube el exponente).
pub(crate) const TABLA_BITS: [u64; N_TABLA] = bits_de_la_tabla();

const fn bits_de_la_tabla() -> [u64; N_TABLA] {
    let mut bits = [0u64; N_TABLA];
    let mut j = 0;
    while j < N_TABLA {
        bits[j] = TABLA[j]
            .to_bits()
            .wrapping_sub((j as u64) << DESPLAZAMIENTO);
        j += 1;
    }
    bits
}

/// `2^(n/256)` armada por bits, EXACTA respecto de la tabla (un solo sumando entero). Solo vale
/// con `|n >> 8| <= K_MAXIMO_POR_BITS`: más allá el exponente se sale del rango normal.
#[inline(always)]
fn escala_por_bits(n: i64) -> f64 {
    let base = TABLA_BITS[(n & MASCARA) as usize];
    f64::from_bits(base.wrapping_add((n as u64) << DESPLAZAMIENTO))
}

/// `2^k` exacta para `k` en `[-1022, 1023]`.
#[inline]
fn potencia_de_dos(k: i64) -> f64 {
    f64::from_bits(((k + 1023) as u64) << 52)
}

/// `y · 2^k` sin desbordar ni perder bits antes del único redondeo final.
///
/// Se parte la potencia en dos factores representables: el primer producto es exacto (queda
/// en el rango normal) y solo el segundo redondea, así que un resultado subnormal no sufre
/// doble redondeo.
fn escalar_por_potencia_de_dos(y: f64, k: i64) -> f64 {
    let a = k / 2;
    (y * potencia_de_dos(a)) * potencia_de_dos(k - a)
}

/// Polinomio de Taylor de `e^r - 1` hasta `r^4`, para `|r| <= ln2/512`.
#[inline(always)]
fn expm1_reducida(r: f64) -> f64 {
    r + r * r * (C2 + r * (C3 + r * C4))
}

/// Reducción y polinomio: devuelve `(n, q)` con `e^x = 2^(n/256) · (1 + q)` y `q = e^r - 1`,
/// `|r| <= ln2/512`.
///
/// Se devuelve `q` y no `1 + q` para que `expm1` y `tanh` partan de un valor SIN la
/// cancelación de restar 1 a algo cercano a 1: cuando `x` es pequeño, `n = 0` y `q` conserva
/// todos sus dígitos relativos.
#[inline(always)]
fn nucleo(x: f64) -> (i64, f64) {
    let nf = (x * PUNTOS_POR_UNIDAD + REDONDEO_MAGICO) - REDONDEO_MAGICO;
    let r = (x - nf * PASO_ALTO) - nf * PASO_BAJO;
    (nf as i64, expm1_reducida(r))
}

/// Como [`nucleo`] pero con la reducción en UN solo paso, para `|x| < 64`: `r = x - n·PASO`
/// con `PASO = ln2/256` redondeado. El error de `r` es el del producto y la resta
/// (`2e-16 · |x| < 1,4e-14` en absoluto), o sea error relativo del resultado menor que
/// `1,4e-14`: `2e-7` ulp de `f32`, nada frente a los `0,5` ulp del redondeo final. Ahorra
/// dos operaciones en el camino caliente de la atención; `exp_f64` y `tanh` conservan los
/// dos trozos, que aguantan hasta `|x| = 745` con error de `f64`.
#[inline(always)]
fn nucleo_acotado(x: f64) -> (i64, f64) {
    let nf = (x * PUNTOS_POR_UNIDAD + REDONDEO_MAGICO) - REDONDEO_MAGICO;
    let r = x - nf * PASO;
    (nf as i64, expm1_reducida(r))
}

/// `e^x` en `f64`, determinista. Error relativo menor que `1e-15` (unos 2-3 ulp de `f64`; no
/// está correctamente redondeada, y no hace falta: el uso es redondear después a `f32` o
/// alimentar una división).
///
/// Casos especiales como la norma: `NaN` da `NaN`, `+inf` da `+inf`, `-inf` da `0`, el
/// desbordamiento da `+inf` y el subdesbordamiento llega a subnormales y luego a `0`.
pub fn exp_f64(x: f64) -> f64 {
    if x.is_nan() {
        return x;
    }
    if x > MAX_EXP_F64 {
        return f64::INFINITY;
    }
    if x < MIN_EXP_F64 {
        return 0.0;
    }
    let (n, q) = nucleo(x);
    if (n >> LOG2_N).abs() <= K_MAXIMO_POR_BITS {
        let s = escala_por_bits(n);
        s + s * q
    } else {
        // Los extremos (`|k|` hasta 1074): resultado casi desbordado o subnormal, con el escalado
        // en dos factores para redondear una sola vez.
        let t = TABLA[(n & MASCARA) as usize];
        escalar_por_potencia_de_dos(t + t * q, n >> LOG2_N)
    }
}

/// `e^x - 1` en `f64` para `|x| <= 40` (rango de la tangente hiperbólica). Sin cancelación
/// cerca de 0: `n = 0` devuelve `q` tal cual.
fn expm1_acotada(x: f64) -> f64 {
    let (n, q) = nucleo(x);
    if n == 0 {
        q
    } else {
        // `s` es `2^(n/256)` con el error de la tabla (`2e-16`); el resultado final tiene
        // magnitud mayor que `0,0027` (`2^(1/256) - 1`), así que restar 1 pierde a lo sumo
        // un par de dígitos de los 16, muy por debajo de lo que mira `f32`.
        let s = escala_por_bits(n);
        (s - 1.0) + s * q
    }
}

/// `e^x` en `f32`, determinista, con error menor que 1 ulp (en la práctica 0,5 ulp más unos
/// `3e-7` ulp de error de reducción).
///
/// Casos especiales como la norma: `NaN` da `NaN`; `+inf` y todo argumento cuyo resultado
/// supera `f32::MAX` dan `+inf`; `-inf` y todo argumento por debajo de la mitad del menor
/// subnormal dan `+0`; los resultados subnormales se redondean una sola vez.
///
/// Camino caliente (una llamada por pareja consulta-clave en la atención): una sola
/// comparación (`|x| < 64`, que también deja fuera a `NaN`) separa el cálculo directo, sin más
/// comprobaciones, de los argumentos grandes. Dentro de `|x| < 64` el exponente `k` cabe
/// siempre en `[-93, 93]`, así que el truco de los bits no puede salirse de rango.
#[inline(always)]
pub fn exp_f32(x: f32) -> f32 {
    if x.abs() < LIMITE_ACOTADO {
        let (n, q) = nucleo_acotado(x as f64);
        let s = escala_por_bits(n);
        return (s + s * q) as f32;
    }
    exp_f32_grande(x)
}

/// `|x| >= 64` o `NaN`: saturación a `inf` y a `0`, o el cálculo con la reducción de dos
/// trozos. Fuera de línea: en la atención casi nunca se llega aquí.
#[inline(never)]
fn exp_f32_grande(x: f32) -> f32 {
    // Umbrales holgados: fuera de ellos el resultado ya es `inf` o `0` en `f32`, y dentro
    // el redondeo de `f64` a `f32` decide el borde exacto.
    if x.is_nan() {
        x
    } else if x >= INFINITO_F32_DESDE {
        f32::INFINITY
    } else if x <= CERO_F32_HASTA {
        0.0
    } else {
        exp_f64(x as f64) as f32
    }
}

/// `tanh(x)` en `f32`, determinista, con error menor que 1 ulp.
///
/// Se calcula como `expm1(2x) / (expm1(2x) + 2)`: con `expm1` y no con `e^{2x}` para no
/// perder los dígitos de los `x` pequeños, donde la tangente vale `x`. Casos especiales como
/// la norma: `±0` conserva su signo, `NaN` da `NaN`, `±inf` y `|x| >= 20` dan `±1`.
pub fn tanh_f32(x: f32) -> f32 {
    if x.is_nan() || x == 0.0 {
        return x;
    }
    if x >= 20.0 {
        return 1.0;
    }
    if x <= -20.0 {
        return -1.0;
    }
    let em1 = expm1_acotada(2.0 * x as f64);
    (em1 / (em1 + 2.0)) as f32
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn la_tabla_es_2_a_j_entre_256() {
        assert_eq!(TABLA[0], 1.0);
        for (j, t) in TABLA.iter().enumerate() {
            let exacta = (j as f64 / 256.0 * std::f64::consts::LN_2).exp();
            assert!(((t - exacta) / exacta).abs() < 1.0e-15, "T[{j}]");
        }
        assert!((TABLA[128] - std::f64::consts::SQRT_2).abs() < 4.0e-16);
    }

    #[test]
    fn el_truco_de_los_bits_arma_2_a_la_n_entre_256() {
        for n in -150 * 256..130 * 256 {
            let (k, j) = (n >> LOG2_N, (n & MASCARA) as usize);
            let esperada = TABLA[j] * potencia_de_dos(k);
            assert_eq!(escala_por_bits(n), esperada, "n = {n}");
        }
    }

    #[test]
    fn los_coeficientes_son_los_de_taylor() {
        assert_eq!(C2, 0.5);
        assert_eq!(C3, 1.0 / 6.0);
        assert_eq!(C4, 1.0 / 24.0);
    }

    #[test]
    fn exp_f32_casos_especiales() {
        assert_eq!(exp_f32(0.0), 1.0);
        assert_eq!(exp_f32(-0.0), 1.0);
        assert!(exp_f32(f32::NAN).is_nan());
        assert_eq!(exp_f32(f32::INFINITY), f32::INFINITY);
        assert_eq!(exp_f32(f32::NEG_INFINITY), 0.0);
        assert_eq!(exp_f32(89.0), f32::INFINITY);
        assert_eq!(exp_f32(1000.0), f32::INFINITY);
        assert_eq!(exp_f32(-1000.0), 0.0);
        // Borde del subdesbordamiento: el menor subnormal es 1,4e-45 (e^-103,28).
        assert!(exp_f32(-103.0) > 0.0);
        assert_eq!(exp_f32(-104.0), 0.0);
        assert_eq!(exp_f32(1.0), std::f32::consts::E);
        // El mayor argumento finito: e^88,72283 = 3,4028235e38.
        assert!(exp_f32(88.722_83).is_finite());
        assert_eq!(exp_f32(88.73), f32::INFINITY);
    }

    #[test]
    fn exp_f64_casos_especiales_y_rango() {
        assert_eq!(exp_f64(0.0), 1.0);
        assert!(exp_f64(f64::NAN).is_nan());
        assert_eq!(exp_f64(f64::INFINITY), f64::INFINITY);
        assert_eq!(exp_f64(f64::NEG_INFINITY), 0.0);
        assert_eq!(exp_f64(710.0), f64::INFINITY);
        assert_eq!(exp_f64(-746.0), 0.0);
        // Cerca de los dos bordes sigue siendo finita y positiva.
        assert!(exp_f64(709.7).is_finite());
        assert!(exp_f64(-745.0) > 0.0);
        // `k = 1024` y subnormales: el doble escalado no pierde el resultado.
        let (a, b) = (exp_f64(709.78), 709.78_f64.exp());
        assert!(((a - b) / b).abs() < 1.0e-15, "{a} frente a {b}");
        let (a, b) = (exp_f64(-740.0), (-740.0_f64).exp());
        assert!(((a - b) / b).abs() < 1.0e-12, "{a} frente a {b}");
    }

    #[test]
    fn exp_f64_cerca_de_la_de_std() {
        for i in -6800..6800 {
            let x = i as f64 * 0.1037;
            let (a, b) = (exp_f64(x), x.exp());
            assert!(((a - b) / b).abs() < 1.0e-15, "exp({x}): {a} frente a {b}");
        }
    }

    #[test]
    fn tanh_casos_especiales() {
        assert_eq!(tanh_f32(0.0).to_bits(), 0.0f32.to_bits());
        assert_eq!(tanh_f32(-0.0).to_bits(), (-0.0f32).to_bits());
        assert!(tanh_f32(f32::NAN).is_nan());
        assert_eq!(tanh_f32(f32::INFINITY), 1.0);
        assert_eq!(tanh_f32(f32::NEG_INFINITY), -1.0);
        assert_eq!(tanh_f32(30.0), 1.0);
        assert_eq!(tanh_f32(-9.5), -1.0);
        // Subnormal: tanh(x) = x.
        let t = f32::from_bits(3);
        assert_eq!(tanh_f32(t), t);
        assert_eq!(tanh_f32(-t), -t);
    }
}
