//! Pruebas con GPU de las piezas numéricas comunes (paso 7; prueba 2 de §10.2): redondeo a f16,
//! GELU por tabla y réplica de `exp_f32`, cada una BIT A BIT contra su dueño del procesador
//! (`cuantizacion::redondear_f16`, `operaciones::gelu`, `matematicas::exp_f32`), ejecutadas por
//! las sondas de `ptx/sondas.rs`.
//!
//! - `gpu_piezas_bordes_y_barrido` (con `ENGRAM_PRUEBAS_GPU=1`): todas las fronteras del redondeo a
//!   f16 (cada valor f16 y cada punto medio entre dos, con sus vecinos), los umbrales de la GELU y
//!   de la exponencial con un entorno ancho, especiales (ceros con signo, subnormales, máximos,
//!   infinitos, NaN) y un barrido de uno de cada 257 patrones de bits de f32.
//! - `gpu_piezas_2_32_entradas` (`#[ignore]`, además): TODAS las 2^32 entradas. En release:
//!   `ENGRAM_PRUEBAS_GPU=1 cargo test --release -p engram-motor --lib piezas -- --ignored --nocapture`.
//!
//! Criterio (§9.1.3): mismos bits en todo resultado no NaN; donde el procesador da NaN, la gráfica
//! también. La forma concreta del NaN no forma parte del contrato, pero se cuenta y se imprime.

use super::pruebas::{gpu, Gpu};
use super::ptx::sondas::{self, Pieza, HILOS};
use super::ptx::tabla_exp;
use super::{Arg, Bufer, Contexto, Funcion, Modulo, TablasGpu};
use crate::inferencia::cuantizacion::{f16_a_f32, redondear_f16};
use crate::inferencia::matematicas::exp_f32;
use crate::inferencia::matematicas::exponencial::{
    CERO_F32_HASTA, INFINITO_F32_DESDE, LIMITE_ACOTADO, TABLA_BITS,
};
use crate::inferencia::operaciones::{gelu, tabla_gelu, GELU_CERO_HASTA, GELU_IDENTIDAD_DESDE};
use std::sync::Arc;
use std::time::Instant;

/// Elementos por lanzamiento (64 MB de entrada y otros tantos de salida).
const TROZO: usize = 1 << 24;

/// El dueño del procesador de cada pieza.
#[expect(
    clippy::unreachable,
    reason = "código de pruebas: la sonda de la vía lenta no se compara; llegar aquí es un fallo de la prueba"
)]
fn procesador(pieza: Pieza, x: f32) -> f32 {
    match pieza {
        Pieza::RedondeoF16 => redondear_f16(x),
        Pieza::Gelu => gelu(x),
        Pieza::Exp => exp_f32(x),
        Pieza::ExpLenta => unreachable!("la sonda de la vía lenta no tiene dueño: no se compara"),
    }
}

/// Lo que se ha comparado y lo que ha salido distinto.
#[derive(Default)]
struct Resumen {
    comparadas: u64,
    /// Resultados NaN en el procesador.
    nan: u64,
    /// De ellos, cuántos NaN de la gráfica tienen otros bits (informativo, fuera del contrato).
    nan_otra_forma: u64,
    distintas: u64,
    /// Primeras diferencias: bits de la entrada, de la gráfica y del procesador.
    ejemplos: Vec<(u32, u32, u32)>,
}

impl Resumen {
    fn sumar(&mut self, o: Resumen) {
        self.comparadas += o.comparadas;
        self.nan += o.nan;
        self.nan_otra_forma += o.nan_otra_forma;
        self.distintas += o.distintas;
        for e in o.ejemplos {
            if self.ejemplos.len() < 8 {
                self.ejemplos.push(e);
            }
        }
    }

    fn informe(&self, pieza: Pieza, segundos: f64) -> String {
        let ejemplos: Vec<String> = self
            .ejemplos
            .iter()
            .map(|(x, g, c)| {
                format!(
                    "x={:e} ({x:#010x}): GPU {:e} ({g:#010x}), procesador {:e} ({c:#010x})",
                    f32::from_bits(*x),
                    f32::from_bits(*g),
                    f32::from_bits(*c)
                )
            })
            .collect();
        format!(
            "{}: {} comparadas, {} distintas, {} NaN ({} con otra forma) en {segundos:.1} s{}{}",
            pieza.nombre(),
            self.comparadas,
            self.distintas,
            self.nan,
            self.nan_otra_forma,
            if ejemplos.is_empty() {
                ""
            } else {
                "; primeras: "
            },
            ejemplos.join("; ")
        )
    }
}

fn comparar_tramo(pieza: Pieza, x: &[f32], y: &[f32]) -> Resumen {
    let mut r = Resumen::default();
    for (&a, &g) in x.iter().zip(y) {
        let c = procesador(pieza, a);
        r.comparadas += 1;
        let igual = if c.is_nan() {
            r.nan += 1;
            r.nan_otra_forma += u64::from(g.is_nan() && g.to_bits() != c.to_bits());
            g.is_nan()
        } else {
            g.to_bits() == c.to_bits()
        };
        if !igual {
            r.distintas += 1;
            if r.ejemplos.len() < 8 {
                r.ejemplos.push((a.to_bits(), g.to_bits(), c.to_bits()));
            }
        }
    }
    r
}

/// Compara con todos los hilos del procesador (la referencia es el coste dominante).
fn comparar(pieza: Pieza, x: &[f32], y: &[f32]) -> Resumen {
    let hilos = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    let parte = x.len().div_ceil(hilos).max(1);
    std::thread::scope(|s| {
        let manos: Vec<_> = x
            .chunks(parte)
            .zip(y.chunks(parte))
            .map(|(a, b)| s.spawn(move || comparar_tramo(pieza, a, b)))
            .collect();
        let mut total = Resumen::default();
        for m in manos {
            total.sumar(m.join().unwrap());
        }
        total
    })
}

/// Sondas cargadas, tablas subidas y búferes de un trozo.
struct Banco {
    ctx: Arc<Contexto>,
    funciones: [Funcion; 4],
    tablas: TablasGpu,
    entrada: Bufer<f32>,
    salida: Bufer<f32>,
}

impl Banco {
    fn abrir(g: &Gpu) -> Banco {
        let ctx = Contexto::abrir(g.indice).unwrap();
        let modulo = Modulo::cargar(&ctx, &sondas::modulo(g.variante).unwrap()).unwrap();
        Banco {
            funciones: Pieza::SONDAS.map(|p| modulo.funcion(p.nombre()).unwrap()),
            tablas: TablasGpu::subir(&ctx).unwrap(),
            entrada: Bufer::reservar(&ctx, TROZO).unwrap(),
            salida: Bufer::reservar(&ctx, TROZO).unwrap(),
            ctx,
        }
    }

    /// Aplica la sonda a `x` (como mucho un trozo) y compara con el procesador.
    fn medir(&mut self, pieza: Pieza, x: &[f32], y: &mut [f32]) -> Resumen {
        assert!(x.len() <= TROZO && y.len() >= x.len());
        self.entrada.subir(0, x).unwrap();
        self.lanzar(pieza, x.len());
        let y = &mut y[..x.len()];
        self.salida.bajar(0, y).unwrap();
        comparar(pieza, x, y)
    }

    /// Lanza la sonda sobre los `n` primeros valores ya subidos y espera a la gráfica.
    fn lanzar(&self, pieza: Pieza, n: usize) {
        let n = u32::try_from(n).unwrap();
        let mut args = vec![
            Arg::bufer(&self.entrada),
            Arg::bufer(&self.salida),
            Arg::u32(n),
        ];
        match pieza {
            Pieza::RedondeoF16 => {}
            Pieza::Gelu => args.push(Arg::bufer(self.tablas.gelu())),
            Pieza::Exp | Pieza::ExpLenta => args.push(Arg::bufer(self.tablas.exp())),
        }
        let i = Pieza::SONDAS.iter().position(|p| *p == pieza).unwrap();
        self.funciones[i]
            .lanzar([n.div_ceil(HILOS), 1, 1], HILOS, 0, &args)
            .unwrap();
        self.ctx.sincronizar().unwrap();
    }

    /// Cuántas de las `x` (como mucho un trozo) mandan la exponencial a la vía lenta.
    fn contar_lentas(&mut self, x: &[f32], y: &mut [f32]) -> u64 {
        assert!(x.len() <= TROZO && y.len() >= x.len());
        self.entrada.subir(0, x).unwrap();
        self.lanzar(Pieza::ExpLenta, x.len());
        let y = &mut y[..x.len()];
        self.salida.bajar(0, y).unwrap();
        y.iter().filter(|v| **v != 0.0).count() as u64
    }

    /// Recorre `entradas` por trozos.
    fn recorrer(&mut self, pieza: Pieza, entradas: &[f32]) -> Resumen {
        let mut y = vec![0f32; TROZO];
        let mut total = Resumen::default();
        for x in entradas.chunks(TROZO) {
            total.sumar(self.medir(pieza, x, &mut y));
        }
        total
    }
}

/// `v` y sus `radio` vecinos por cada lado en patrón de bits (cruzar el signo o ir a NaN también
/// vale: toda entrada es una entrada).
fn vecinos(v: f32, radio: u32, sal: &mut Vec<f32>) {
    let b = v.to_bits();
    sal.push(v);
    for d in 1..=radio {
        sal.push(f32::from_bits(b.wrapping_add(d)));
        sal.push(f32::from_bits(b.wrapping_sub(d)));
    }
}

/// Entradas de borde de las tres piezas.
fn bordes() -> Vec<f32> {
    let mut v = Vec::new();
    // Especiales y extremos de f32, con los dos signos: ceros, subnormales (el menor y el
    // mayor), el menor normal, el máximo, infinitos y varias formas de NaN.
    for x in [
        0.0,
        1.0,
        f32::from_bits(1),
        f32::from_bits(0x007f_ffff),
        f32::MIN_POSITIVE,
        f32::MAX,
        f32::INFINITY,
    ] {
        vecinos(x, 2, &mut v);
        vecinos(-x, 2, &mut v);
    }
    for b in [
        0x7fc0_0000u32,
        0x7f80_0001,
        0x7fa0_0000,
        0x7fff_ffff,
        0xffc0_0000,
        0xff80_0001,
    ] {
        v.push(f32::from_bits(b));
    }
    // Todas las fronteras del redondeo a f16 (y del índice de la tabla de GELU): cada valor
    // finito de f16 y el punto medio con el siguiente, que es el empate, con sus vecinos y los
    // dos signos. Cubre los subnormales de f16, el paso a cero por debajo de 2^-25 y la
    // saturación a infinito desde 65520 (el siguiente "virtual" de 65504 es 2^16). El punto
    // medio de dos f16 consecutivos cabe exacto en f32.
    for h in 0u16..0x7c00 {
        let a = f16_a_f32(h);
        let siguiente = if h == 0x7bff {
            65_536.0
        } else {
            f16_a_f32(h + 1)
        };
        let medio = ((f64::from(a) + f64::from(siguiente)) / 2.0) as f32;
        for x in [a, medio] {
            vecinos(x, 2, &mut v);
            vecinos(-x, 2, &mut v);
        }
    }
    // Umbrales de los dueños y bordes del resultado de la exponencial (desbordamiento, paso a
    // subnormal y paso a cero), con un entorno ancho.
    for t in [
        LIMITE_ACOTADO,
        -LIMITE_ACOTADO,
        INFINITO_F32_DESDE,
        CERO_F32_HASTA,
        GELU_CERO_HASTA,
        GELU_IDENTIDAD_DESDE,
        88.722_84,   // ln(f32::MAX)
        -87.336_55,  // ln(f32::MIN_POSITIVE)
        -103.278_93, // ln del menor subnormal
        -103.972_08, // ln de la mitad del menor subnormal
    ] {
        vecinos(t, 4096, &mut v);
    }
    v
}

#[test]
fn gpu_las_tablas_suben_identicas_a_su_dueno() {
    let Some(g) = gpu("tablas en vídeo") else {
        return;
    };
    let ctx = Contexto::abrir(g.indice).unwrap();
    let t = TablasGpu::subir(&ctx).unwrap();
    let mut gelu_v = vec![0f32; t.gelu().longitud()];
    t.gelu().bajar(0, &mut gelu_v).unwrap();
    assert_eq!(gelu_v.len(), 65_536);
    assert!(gelu_v
        .iter()
        .zip(tabla_gelu())
        .all(|(a, b)| a.to_bits() == b.to_bits()));
    let mut exp_v = vec![0u64; t.exp().longitud()];
    t.exp().bajar(0, &mut exp_v).unwrap();
    assert_eq!(exp_v, tabla_exp());
    assert_eq!(&exp_v[..TABLA_BITS.len()], &TABLA_BITS[..]);
}

#[test]
fn gpu_piezas_bordes_y_barrido() {
    let Some(g) = gpu("piezas numéricas: bordes y barrido") else {
        return;
    };
    let mut banco = Banco::abrir(&g);
    let mut entradas = bordes();
    let n_bordes = entradas.len();
    entradas.extend((0..=u32::MAX).step_by(257).map(f32::from_bits));
    println!(
        "{n_bordes} entradas de borde y {} del barrido",
        entradas.len() - n_bordes
    );
    for pieza in Pieza::TODAS {
        let inicio = Instant::now();
        let r = banco.recorrer(pieza, &entradas);
        let informe = r.informe(pieza, inicio.elapsed().as_secs_f64());
        println!("{informe}");
        assert_eq!(r.comparadas, entradas.len() as u64);
        assert_eq!(r.distintas, 0, "{informe}");
    }
}

#[test]
#[ignore = "2^32 entradas por pieza: se lanza a propósito, en release y con ENGRAM_PRUEBAS_GPU=1"]
fn gpu_piezas_2_32_entradas() {
    let Some(g) = gpu("piezas numéricas: 2^32 entradas") else {
        return;
    };
    let mut banco = Banco::abrir(&g);
    let mut x = vec![0f32; TROZO];
    let mut y = vec![0f32; TROZO];
    for pieza in Pieza::TODAS {
        let inicio = Instant::now();
        let mut total = Resumen::default();
        for trozo in 0..(1u64 << 32) / TROZO as u64 {
            let base = u32::try_from(trozo * TROZO as u64).unwrap();
            for (i, v) in (0u32..).zip(x.iter_mut()) {
                *v = f32::from_bits(base + i);
            }
            total.sumar(banco.medir(pieza, &x, &mut y));
        }
        let informe = total.informe(pieza, inicio.elapsed().as_secs_f64());
        println!("{informe}");
        assert_eq!(total.comparadas, 1u64 << 32);
        assert_eq!(total.distintas, 0, "{informe}");
    }
    // Fracción de la vía lenta de la exponencial: sobre las 2^32 y sobre las de |x| < 64 (las
    // demás van siempre por la réplica en f64: saturaciones, NaN y argumentos grandes).
    let (mut lentas, mut lentas_acotadas, mut acotadas) = (0u64, 0u64, 0u64);
    for trozo in 0..(1u64 << 32) / TROZO as u64 {
        let base = u32::try_from(trozo * TROZO as u64).unwrap();
        for (i, v) in (0u32..).zip(x.iter_mut()) {
            *v = f32::from_bits(base + i);
        }
        let n = banco.contar_lentas(&x, &mut y);
        lentas += n;
        let en_rango = x.iter().filter(|v| v.abs() < LIMITE_ACOTADO).count() as u64;
        acotadas += en_rango;
        if en_rango == x.len() as u64 {
            lentas_acotadas += n;
        } else {
            lentas_acotadas += x
                .iter()
                .zip(&y)
                .filter(|(v, l)| v.abs() < LIMITE_ACOTADO && **l != 0.0)
                .count() as u64;
        }
    }
    println!(
        "vía lenta de la exponencial: {lentas} de 2^32 ({:.4e}); con |x| < 64: {lentas_acotadas} de {acotadas} ({:.4e})",
        lentas as f64 / (1u64 << 32) as f64,
        lentas_acotadas as f64 / acotadas as f64
    );
}

/// Coste de cada pieza en la gráfica por elemento (paso 17, condición 3 del §11): solo el núcleo,
/// con un trozo ya subido y el mejor de 10 lanzamientos. Los argumentos son como los de la
/// exponencial de la atención (diferencias de puntuaciones, de -20 a 0). La sonda de redondeo a
/// f16 casi no calcula: su tiempo es el de leer y escribir el trozo, y la diferencia con la de la
/// exponencial es el cálculo de esta. Multiplicado por las exponenciales de un recall (las cuenta
/// `examples/medida_gpu.rs`) estima lo que pesa dentro de la atención.
#[test]
fn gpu_coste_de_cada_pieza_por_elemento() {
    let Some(g) = gpu("coste de las piezas por elemento") else {
        return;
    };
    let mut banco = Banco::abrir(&g);
    let x: Vec<f32> = (0..TROZO)
        .map(|i| -20.0 * i as f32 / TROZO as f32)
        .collect();
    banco.entrada.subir(0, &x).unwrap();
    for pieza in Pieza::SONDAS {
        banco.lanzar(pieza, TROZO);
        let mejor = (0..10)
            .map(|_| {
                let t = Instant::now();
                banco.lanzar(pieza, TROZO);
                t.elapsed().as_secs_f64()
            })
            .fold(f64::INFINITY, f64::min);
        println!(
            "{}: {:.4} ns por elemento ({:.2} ms por {TROZO} elementos)",
            pieza.nombre(),
            mejor * 1e9 / TROZO as f64,
            mejor * 1e3
        );
    }
    let mut y = vec![0f32; TROZO];
    let lentas = banco.contar_lentas(&x, &mut y);
    println!(
        "vía lenta de la exponencial con estos argumentos: {lentas} de {TROZO} ({:.4e})",
        lentas as f64 / TROZO as f64
    );
}
