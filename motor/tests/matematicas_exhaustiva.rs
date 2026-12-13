// Código de prueba: un pánico ES el fallo del test. La referencia ES la biblioteca matemática
// del sistema en `f64`: aquí sí se llama a `exp`, `sin`... de `std` a propósito.
#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]
#![expect(
    clippy::disallowed_methods,
    reason = "se llama a la función de `std` a propósito: es la referencia contra la que se mide la propia (D-43)"
)]

//! Precisión de las funciones matemáticas propias (`inferencia::matematicas`, decisión D-43)
//! frente a una referencia de mayor precisión.
//!
//! Referencia: la función de `f64` del sistema. Su error es de ~1e-16 en relativo, o sea
//! `~2e-9` ulp de `f32`: tres órdenes de magnitud por debajo de lo que se mide, así que la
//! diferencia entre sistemas (UCRT frente a glibc) no puede mover el resultado. Lo que se
//! mide es `|obtenido - referencia|` en ulp de `f32` EN EL PUNTO DE LA REFERENCIA (para
//! un resultado `f32` ya redondeado, 0,5 ulp es lo mejor que existe).
//!
//! - Pruebas rápidas (siempre): un barrido espaciado de las `2^32` entradas `f32` y miles de
//!   casos especiales; corren en la integración continua.
//! - Pruebas EXHAUSTIVAS (`#[ignore]`, unos minutos cada una con todos los hilos): TODAS las
//!   `2^32` entradas de `f32` (también `NaN` e infinitos). Se lanzan a propósito:
//!   `cargo test --release -p engram-motor --test matematicas_exhaustiva -- --ignored --nocapture`
//!   y imprimen el error máximo y la entrada donde ocurre.

mod comun;

use comun::Azar;
use engram_motor::inferencia::matematicas::{
    cos_f32, exp_f32, exp_f64, ln_f64, potencia_f32, seno_coseno_f32, sin_f32, tanh_f32,
};

/// Ulp de `f32` en la magnitud de `referencia` (con el subnormal como suelo).
fn ulp_f32(referencia: f64) -> f64 {
    let a = referencia.abs();
    if a < f64::from(f32::MIN_POSITIVE) {
        return 2f64.powi(-149);
    }
    let e = (((a.to_bits() >> 52) & 0x7ff) as i32 - 1023).min(127);
    2f64.powi(e - 23)
}

/// Umbral a partir del cual un valor real se redondea a infinito en `f32`.
fn umbral_desbordamiento() -> f64 {
    f64::from(f32::MAX) + 2f64.powi(103)
}

/// Error de `obtenido` frente a `referencia` en ulp de `f32`. `0.0` es acierto exacto; los
/// desacuerdos de clase (`NaN` frente a número, infinito frente a finito) dan `INFINITY`.
fn error_ulp(obtenido: f32, referencia: f64) -> f64 {
    if obtenido.is_nan() || referencia.is_nan() {
        return if obtenido.is_nan() && referencia.is_nan() {
            0.0
        } else {
            f64::INFINITY
        };
    }
    if obtenido.is_infinite() {
        let desborda = referencia.abs() >= umbral_desbordamiento();
        let mismo_signo = (obtenido > 0.0) == (referencia > 0.0);
        return if desborda && mismo_signo {
            0.0
        } else {
            f64::INFINITY
        };
    }
    if referencia.is_infinite() {
        return f64::INFINITY;
    }
    (f64::from(obtenido) - referencia).abs() / ulp_f32(referencia)
}

/// Resultado de un barrido: error máximo, la entrada donde ocurre y cuántas entradas se probaron.
#[derive(Clone, Copy)]
struct Barrido {
    maximo: f64,
    entrada: u32,
    probadas: u64,
}

/// Recorre las entradas `f32` de bits `0, paso, 2·paso, ...` repartidas entre todos los hilos y
/// devuelve el peor error de `medir(entrada)`. Con `paso = 1` son las `2^32` entradas.
fn barrer(paso: u32, medir: &(dyn Fn(f32) -> f64 + Sync)) -> Barrido {
    let total = (1u64 << 32).div_ceil(u64::from(paso));
    let hilos = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    let parciales: Vec<Barrido> = std::thread::scope(|s| {
        let manejos: Vec<_> = (0..hilos as u64)
            .map(|t| {
                s.spawn(move || {
                    let mut b = Barrido {
                        maximo: 0.0,
                        entrada: 0,
                        probadas: 0,
                    };
                    let mut n = t;
                    while n < total {
                        let bits = (n * u64::from(paso)) as u32;
                        let e = medir(f32::from_bits(bits));
                        // `e` puede ser NaN solo si `medir` falla de forma inesperada: cuenta como fallo.
                        if e.is_nan() || e > b.maximo {
                            b.maximo = if e.is_nan() { f64::INFINITY } else { e };
                            b.entrada = bits;
                        }
                        b.probadas += 1;
                        n += hilos as u64;
                    }
                    b
                })
            })
            .collect();
        manejos.into_iter().map(|m| m.join().unwrap()).collect()
    });
    parciales.into_iter().fold(
        Barrido {
            maximo: 0.0,
            entrada: 0,
            probadas: 0,
        },
        |a, b| Barrido {
            maximo: a.maximo.max(b.maximo),
            entrada: if b.maximo > a.maximo {
                b.entrada
            } else {
                a.entrada
            },
            probadas: a.probadas + b.probadas,
        },
    )
}

/// Imprime y comprueba el resultado de un barrido contra el techo de 1 ulp.
fn informar(nombre: &str, b: Barrido) {
    println!(
        "{nombre}: {} entradas, error máximo {:.9} ulp en x = {:e} (bits {:#010x})",
        b.probadas,
        b.maximo,
        f32::from_bits(b.entrada),
        b.entrada
    );
    assert!(
        b.maximo <= 1.0,
        "{nombre}: error {} ulp en x = {:e}",
        b.maximo,
        f32::from_bits(b.entrada)
    );
}

fn exp_medida(x: f32) -> f64 {
    error_ulp(exp_f32(x), f64::from(x).exp())
}

fn tanh_medida(x: f32) -> f64 {
    error_ulp(tanh_f32(x), f64::from(x).tanh())
}

fn sin_medida(x: f32) -> f64 {
    let (s, par) = (sin_f32(x), seno_coseno_f32(x).0);
    assert_eq!(
        s.to_bits(),
        par.to_bits(),
        "sin y la pareja difieren en {x:e}"
    );
    error_ulp(s, f64::from(x).sin())
}

fn cos_medida(x: f32) -> f64 {
    let (c, par) = (cos_f32(x), seno_coseno_f32(x).1);
    assert_eq!(
        c.to_bits(),
        par.to_bits(),
        "cos y la pareja difieren en {x:e}"
    );
    error_ulp(c, f64::from(x).cos())
}

/// Exponentes de la potencia que se barren enteros: el de RoPE de Qwen3 con ancho de cabeza
/// 128 (`-2/128`) y otros típicos.
const EXPONENTES: [f32; 7] = [-0.015_625, 0.5, 2.0, -1.0, 3.0, 1.0 / 3.0, -2.5];

fn potencia_medida(x: f32, y: f32) -> f64 {
    error_ulp(potencia_f32(x, y), f64::from(x).powf(f64::from(y)))
}

// ---------------------------------------------------------------------------------------
// Rápidas: barrido espaciado (unas 525 000 entradas por función).
// ---------------------------------------------------------------------------------------

/// Paso de las pruebas rápidas: primo, para no alinearse con la estructura de los bits.
const PASO_RAPIDO: u32 = 8191;

#[test]
fn exp_barrido_rapido() {
    informar("exp_f32 (rápida)", barrer(PASO_RAPIDO, &exp_medida));
}

#[test]
fn tanh_barrido_rapido() {
    informar("tanh_f32 (rápida)", barrer(PASO_RAPIDO, &tanh_medida));
}

#[test]
fn sin_barrido_rapido() {
    informar("sin_f32 (rápida)", barrer(PASO_RAPIDO, &sin_medida));
}

#[test]
fn cos_barrido_rapido() {
    informar("cos_f32 (rápida)", barrer(PASO_RAPIDO, &cos_medida));
}

#[test]
fn potencia_barrido_rapido() {
    for y in EXPONENTES {
        informar(
            &format!("potencia_f32 y={y} (rápida)"),
            barrer(PASO_RAPIDO, &move |x| potencia_medida(x, y)),
        );
    }
}

/// Zonas donde un barrido espaciado se salta lo delicado: la meseta de la saturación de
/// `exp` y `tanh`, el borde subnormal y los alrededores de múltiplos de `π/2`.
#[test]
fn zonas_delicadas() {
    // Borde de desbordamiento y subdesbordamiento de exp.
    let mut peor = 0f64;
    for bits in 0x42af_0000u32..=0x42b3_0000 {
        peor = peor.max(exp_medida(f32::from_bits(bits)));
    }
    for bits in 0xc2cf_0000u32..=0xc2d2_0000 {
        peor = peor.max(exp_medida(f32::from_bits(bits)));
    }
    assert!(peor <= 1.0, "exp en los bordes: {peor} ulp");
    // tanh: de la zona lineal a la saturación en f32 (|x| ~ 9).
    let mut peor = 0f64;
    for bits in 0u32..=0x41200000 {
        if bits % 3 == 0 {
            peor = peor.max(tanh_medida(f32::from_bits(bits)));
            peor = peor.max(tanh_medida(-f32::from_bits(bits)));
        }
    }
    assert!(peor <= 1.0, "tanh: {peor} ulp");
    // sin y cos alrededor de múltiplos de π/2 (donde el resultado es diminuto y todo el error
    // de la reducción de rango se ve): los 40 `f32` de cada lado de cada múltiplo.
    let mut peor_s = 0f64;
    let mut peor_c = 0f64;
    for k in 1..4000u32 {
        let centro = (f64::from(k) * std::f64::consts::FRAC_PI_2) as f32;
        let b0 = centro.to_bits();
        for d in 0..80u32 {
            let x = f32::from_bits(b0 - 40 + d);
            peor_s = peor_s.max(sin_medida(x));
            peor_c = peor_c.max(cos_medida(x));
        }
    }
    assert!(peor_s <= 1.0 && peor_c <= 1.0, "sin {peor_s} cos {peor_c}");
}

/// Casos especiales de la norma, todos juntos.
#[test]
fn casos_especiales() {
    let inf = f32::INFINITY;
    assert!(exp_f32(f32::NAN).is_nan());
    assert_eq!(exp_f32(inf), inf);
    assert_eq!(exp_f32(-inf), 0.0);
    assert_eq!(exp_f32(0.0), 1.0);
    assert_eq!(exp_f32(-0.0), 1.0);
    assert_eq!(tanh_f32(-0.0).to_bits(), (-0.0f32).to_bits());
    assert_eq!(tanh_f32(inf), 1.0);
    assert_eq!(tanh_f32(-inf), -1.0);
    assert!(tanh_f32(f32::NAN).is_nan());
    assert_eq!(sin_f32(-0.0).to_bits(), (-0.0f32).to_bits());
    assert_eq!(cos_f32(-0.0), 1.0);
    assert!(sin_f32(inf).is_nan() && cos_f32(-inf).is_nan() && sin_f32(f32::NAN).is_nan());
    // Contra `std` en las combinaciones de la tabla de pow (donde `std` sigue C99).
    let especiales = [
        0.0,
        -0.0,
        1.0,
        -1.0,
        2.0,
        -2.0,
        0.5,
        -0.5,
        3.0,
        inf,
        -inf,
        f32::NAN,
        f32::MAX,
        f32::MIN_POSITIVE,
        f32::from_bits(1),
        16_777_216.0,
        16_777_217.0,
        1.0e-10,
        -1.0e10,
    ];
    for &x in &especiales {
        for &y in &especiales {
            let (a, b) = (potencia_f32(x, y), x.powf(y));
            let iguales = (a.is_nan() && b.is_nan()) || a.to_bits() == b.to_bits();
            let cerca = a.is_finite()
                && b.is_finite()
                && error_ulp(a, f64::from(x).powf(f64::from(y))) <= 1.0;
            assert!(
                iguales || cerca,
                "potencia({x:e}, {y:e}): {a:e} frente a {b:e}"
            );
        }
    }
}

/// `exp_f64` y `ln_f64` frente a `std` en 2 millones de valores al azar de todo el rango.
/// Cota medida y fijada: error relativo menor que 1e-15.
#[test]
fn exp_ln_f64_cerca_de_la_libm() {
    let mut azar = Azar::new(0xE0E0_1234);
    let mut peor_exp = 0f64;
    let mut peor_ln = 0f64;
    for _ in 0..2_000_000 {
        // Exponencial: argumentos uniformes en [-745, 709,7] (todo el rango no trivial).
        let u = (azar.siguiente() >> 11) as f64 / (1u64 << 53) as f64;
        let x = -745.0 + u * 1454.7;
        let (a, b) = (exp_f64(x), x.exp());
        if b > 0.0 && b.is_normal() {
            peor_exp = peor_exp.max(((a - b) / b).abs());
        }
        // Logaritmo: bits al azar de un positivo normal finito.
        let bits = (azar.siguiente() & 0x7fef_ffff_ffff_ffff) | (1u64 << 52);
        let v = f64::from_bits(bits);
        let (a, b) = (ln_f64(v), v.ln());
        let tol_base = b.abs().max(1.0e-300);
        peor_ln = peor_ln.max(((a - b) / tol_base).abs());
    }
    println!("exp_f64: error relativo máximo {peor_exp:e}; ln_f64: {peor_ln:e}");
    assert!(peor_exp < 1.0e-15, "exp_f64 {peor_exp:e}");
    assert!(peor_ln < 1.0e-15, "ln_f64 {peor_ln:e}");
}

/// Pares `(x, y)` al azar de `potencia_f32` (bases positivas y negativas con exponente entero).
#[test]
fn potencia_pares_al_azar() {
    let mut azar = Azar::new(0xB0B0_4321);
    let mut peor = 0f64;
    for _ in 0..3_000_000 {
        let x = f32::from_bits(azar.siguiente() as u32);
        let y = f32::from_bits(azar.siguiente() as u32);
        // Se acotan a un rango donde el resultado es finito y no trivial a menudo.
        let (x, y) = (x.abs().clamp(1.0e-6, 1.0e6), y.clamp(-30.0, 30.0));
        peor = peor.max(potencia_medida(x, y));
    }
    println!("potencia_f32 al azar: {peor:.6} ulp");
    assert!(peor <= 1.0, "potencia: {peor} ulp");
}

// ---------------------------------------------------------------------------------------
// Exhaustivas: las 2^32 entradas.
// ---------------------------------------------------------------------------------------

#[test]
#[ignore = "exhaustiva: las 2^32 entradas de f32, unos minutos con todos los hilos"]
fn exp_exhaustiva() {
    informar("exp_f32", barrer(1, &exp_medida));
}

#[test]
#[ignore = "exhaustiva: las 2^32 entradas de f32, unos minutos con todos los hilos"]
fn tanh_exhaustiva() {
    informar("tanh_f32", barrer(1, &tanh_medida));
}

#[test]
#[ignore = "exhaustiva: las 2^32 entradas de f32, unos minutos con todos los hilos"]
fn sin_exhaustiva() {
    informar("sin_f32", barrer(1, &sin_medida));
}

#[test]
#[ignore = "exhaustiva: las 2^32 entradas de f32, unos minutos con todos los hilos"]
fn cos_exhaustiva() {
    informar("cos_f32", barrer(1, &cos_medida));
}

/// La base de rotación RoPE elevada a `-2/d` es la ÚNICA potencia que usa la red: se barren
/// todas las bases `f32` con el exponente de ancho de cabeza 128 y otros seis exponentes.
#[test]
#[ignore = "exhaustiva: las 2^32 bases de f32 por exponente, varios minutos"]
fn potencia_exhaustiva() {
    for y in EXPONENTES {
        informar(
            &format!("potencia_f32 y={y}"),
            barrer(1, &move |x| potencia_medida(x, y)),
        );
    }
}
