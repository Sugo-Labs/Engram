//! Pruebas con GPU de la cuantización a Q8_0 (paso 8; prueba 3 de §10.2): el núcleo
//! `cuantizar_q8` BIT A BIT contra su dueño del procesador, `cuantizacion::cuantizar_bloque`
//! (los 32 enteros y la escala de cada bloque).
//!
//! - `gpu_cuantizar_bordes_y_barrido` (con `ENGRAM_PRUEBAS_GPU=1`): bloques de borde (ceros con
//!   signo, NaN, infinitos, máximos subnormales, el umbral donde `Q8_MAXIMO / max` desborda,
//!   máximos cerca de `f32::MAX`, empates exactos de `x * id`, todas las fronteras del redondeo a
//!   f16 de la escala y su saturación) en tres anchos (`K` de 32, 1024 y 4096) con filas que no
//!   llenan la reserva, más un barrido de bloques al azar (patrones de bits y reales de toda
//!   escala).
//! - `gpu_cuantizar_2_32_entradas` (`#[ignore]`, además): los 2^32 patrones de f32, cada uno como
//!   elemento de un bloque, en dos disposiciones (32 patrones consecutivos por bloque, y 32
//!   patrones separados 2^27, que mezcla todas las magnitudes). En release:
//!   `ENGRAM_PRUEBAS_GPU=1 cargo test --release -p engram-motor --lib cuantizar -- --ignored --nocapture`.
//!
//! La escala nunca es NaN (el máximo arranca en 0 y no admite NaN), así que el criterio es el más
//! estricto: todos los bits iguales, sin excepción para NaN.

use super::activaciones::ActQ8Gpu;
use super::operaciones::CuantizarQ8;
use super::pruebas::{gpu, modulo_ptx, real, siguiente, Gpu};
use super::{Bufer, Contexto, Modulo};
use crate::error::ErrorGpu;
use crate::inferencia::cuantizacion::{cuantizar_bloque, f16_a_f32, Q8_MAXIMO, VALORES_BLOQUE};
use std::sync::Arc;
use std::time::Instant;

const B: usize = VALORES_BLOQUE;
type Bloque = [f32; B];

/// Lo que devuelve la gráfica: enteros `[zancada][K]` y escalas `[K/32][zancada]`.
struct Salida {
    enteros: Vec<i8>,
    escalas: Vec<f32>,
    zancada: usize,
}

struct Banco {
    ctx: Arc<Contexto>,
    cuantizar: CuantizarQ8,
}

impl Banco {
    fn abrir(g: &Gpu) -> Banco {
        let ctx = Contexto::abrir(g.indice).unwrap();
        let modulo = Modulo::cargar(&ctx, &modulo_ptx(g)).unwrap();
        Banco {
            cuantizar: CuantizarQ8::nuevo(&modulo).unwrap(),
            ctx,
        }
    }

    /// Cuantiza `x` (filas de `k`) en una reserva de al menos `reservadas` filas y lo baja todo.
    fn cuantizar(&self, x: &[f32], k: usize, reservadas: usize) -> Salida {
        let entrada = Bufer::desde_datos(&self.ctx, x).unwrap();
        let mut sal = ActQ8Gpu::reservar(&self.ctx, reservadas, k).unwrap();
        self.cuantizar
            .lanzar(&entrada, x.len() / k, &mut sal)
            .unwrap();
        self.ctx.sincronizar().unwrap();
        let mut enteros = vec![0i8; sal.enteros.longitud()];
        sal.enteros.bajar(0, &mut enteros).unwrap();
        let mut escalas = vec![0f32; sal.escalas.longitud()];
        sal.escalas.bajar(0, &mut escalas).unwrap();
        Salida {
            enteros,
            escalas,
            zancada: sal.filas(),
        }
    }
}

#[derive(Default)]
struct Resumen {
    bloques: u64,
    distintos: u64,
    ejemplos: Vec<String>,
}

impl Resumen {
    fn sumar(&mut self, o: Resumen) {
        self.bloques += o.bloques;
        self.distintos += o.distintos;
        for e in o.ejemplos {
            if self.ejemplos.len() < 6 {
                self.ejemplos.push(e);
            }
        }
    }

    fn informe(&self, nombre: &str, segundos: f64) -> String {
        format!(
            "{nombre}: {} bloques ({} valores) comparados, {} distintos en {segundos:.1} s{}{}",
            self.bloques,
            self.bloques * B as u64,
            self.distintos,
            if self.ejemplos.is_empty() {
                ""
            } else {
                "; primeros: "
            },
            self.ejemplos.join("; ")
        )
    }
}

/// Compara las filas `filas` (rango de filas de `x`) con el dueño.
fn comparar_filas(x: &[f32], k: usize, sal: &Salida, filas: std::ops::Range<usize>) -> Resumen {
    let mut r = Resumen::default();
    for t in filas {
        for b in 0..k / B {
            let inicio = t * k + b * B;
            let bx: &Bloque = x[inicio..inicio + B].try_into().unwrap();
            let mut bq = [0i8; B];
            let escala = cuantizar_bloque(bx, &mut bq);
            let gq = &sal.enteros[inicio..inicio + B];
            let ge = sal.escalas[b * sal.zancada + t];
            r.bloques += 1;
            if gq != bq || ge.to_bits() != escala.to_bits() {
                r.distintos += 1;
                if r.ejemplos.len() < 6 {
                    let j = (0..B).find(|&j| gq[j] != bq[j]);
                    r.ejemplos.push(format!(
                        "fila {t} bloque {b}: escala GPU {ge:e} ({:#010x}) procesador {escala:e} ({:#010x}); primer entero distinto {j:?}{}",
                        ge.to_bits(),
                        escala.to_bits(),
                        j.map_or(String::new(), |j| format!(
                            " (x={:e} {:#010x}: GPU {} procesador {})",
                            bx[j],
                            bx[j].to_bits(),
                            gq[j],
                            bq[j]
                        ))
                    ));
                }
            }
        }
    }
    r
}

/// Compara todas las filas de `x` con todos los hilos del procesador y exige que las filas de
/// relleno de la reserva sigan a cero (el núcleo no debe escribir fuera de las filas pedidas).
fn comparar(x: &[f32], k: usize, sal: &Salida) -> Resumen {
    let filas = x.len() / k;
    for t in filas..sal.zancada {
        assert!(
            sal.enteros[t * k..(t + 1) * k].iter().all(|&q| q == 0),
            "fila de relleno {t} escrita"
        );
        for b in 0..k / B {
            assert_eq!(
                sal.escalas[b * sal.zancada + t].to_bits(),
                0,
                "escala de relleno"
            );
        }
    }
    let hilos = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    let parte = filas.div_ceil(hilos).max(1);
    std::thread::scope(|s| {
        let manos: Vec<_> = (0..filas)
            .step_by(parte)
            .map(|ini| s.spawn(move || comparar_filas(x, k, sal, ini..(ini + parte).min(filas))))
            .collect();
        let mut total = Resumen::default();
        for m in manos {
            total.sumar(m.join().unwrap());
        }
        total
    })
}

/// `v` y sus `radio` vecinos por cada lado en patrón de bits.
fn vecinos(v: f32, radio: u32) -> impl Iterator<Item = f32> {
    let b = v.to_bits();
    (0..=radio).flat_map(move |d| {
        [
            f32::from_bits(b.wrapping_add(d)),
            f32::from_bits(b.wrapping_sub(d)),
        ]
    })
}

/// Bloque con `max` (con su signo) en una posición al azar y el resto fracciones al azar de él,
/// con los dos signos: el máximo del bloque es exactamente `|max|`.
fn alrededor(max: f32, s: &mut u32) -> Bloque {
    let pos = siguiente(s) as usize % B;
    std::array::from_fn(|j| if j == pos { max } else { real(s, 1.0) * max })
}

/// Bloque de patrones de bits al azar.
fn bits_al_azar(s: &mut u32) -> Bloque {
    std::array::from_fn(|_| f32::from_bits(siguiente(s)))
}

/// Bloques de borde (ver la cabecera).
fn bordes() -> Vec<Bloque> {
    let mut s = 0x5bd1_e995u32;
    let mut v: Vec<Bloque> = Vec::new();
    let nan = [
        0x7fc0_0000u32,
        0x7f80_0001,
        0x7fff_ffff,
        0xffc0_0000,
        0xff80_0001,
    ];

    // Ceros con signo, solos y mezclados.
    v.push([0.0; B]);
    v.push([-0.0; B]);
    v.push(std::array::from_fn(|j| if j % 2 == 0 { 0.0 } else { -0.0 }));
    // NaN: uno entre reales, todo NaN, con infinitos y con ceros.
    for n in nan.map(f32::from_bits) {
        let mut a = alrededor(3.0, &mut s);
        a[siguiente(&mut s) as usize % B] = n;
        v.push(a);
        v.push([n; B]);
        v.push(std::array::from_fn(|j| {
            if j % 2 == 0 {
                n
            } else {
                f32::INFINITY
            }
        }));
        v.push(std::array::from_fn(|j| if j % 3 == 0 { n } else { -0.0 }));
    }
    // Infinitos: el máximo es infinito, `id` es 0 y `inf * 0` es NaN (entero 0).
    for inf in [f32::INFINITY, f32::NEG_INFINITY] {
        let mut a = alrededor(5.0, &mut s);
        a[7] = inf;
        v.push(a);
        v.push([inf; B]);
    }
    v.push(std::array::from_fn(|j| {
        if j % 2 == 0 {
            f32::INFINITY
        } else {
            f32::NEG_INFINITY
        }
    }));
    // Máximos subnormales (y normales pequeños) donde `Q8_MAXIMO / max` desborda a infinito: el
    // procesador satura con el `as i32` y la gráfica con `cvt.rni`; `0 * inf` es NaN (entero 0).
    for bits in [1u32, 2, 3, 0x40_0000, 0x7f_ffff, 0x80_0000, 0x1f_0000] {
        let m = f32::from_bits(bits);
        for signo in [1.0f32, -1.0] {
            v.push(alrededor(m * signo, &mut s));
            let mut a = [0.0f32; B];
            a[0] = m * signo;
            a[1] = -0.0;
            a[2] = f32::from_bits(1);
            v.push(a);
        }
    }
    for _ in 0..64 {
        v.push(std::array::from_fn(|_| {
            f32::from_bits(siguiente(&mut s) & 0x807f_ffff)
        }));
    }
    // El umbral del desbordamiento de `Q8_MAXIMO / max` con un entorno ancho.
    for m in vecinos(Q8_MAXIMO / f32::MAX, 256) {
        v.push(alrededor(m, &mut s));
    }
    // Máximos enormes, hasta `f32::MAX`.
    for m in vecinos(f32::MAX, 64) {
        if m.is_finite() {
            v.push(alrededor(m, &mut s));
            v.push(alrededor(-m, &mut s));
        }
    }
    // Empates exactos de `x * id` (redondeo al par): con max 127·2^e, `id` es 2^-e exacto y los
    // valores (i + 1/2)·2^e caen justo en medio de dos enteros.
    for e in [-20i32, -1, 0, 1, 7, 20] {
        let p = 2f32.powi(e);
        let medios: Vec<f32> = (-127..127).map(|i| (i as f32 + 0.5) * p).collect();
        for trozo in medios.chunks(B - 1) {
            let mut a = [0.0f32; B];
            a[0] = Q8_MAXIMO * p;
            a[1..=trozo.len()].copy_from_slice(trozo);
            v.push(a);
        }
    }
    // Fronteras del redondeo a f16 de la escala `max / Q8_MAXIMO`: cada f16 finito y el punto
    // medio con el siguiente (el empate), por 127, con vecinos. Cubre los subnormales de f16, el
    // paso a cero y la saturación a infinito (escala >= 65520).
    for h in 0u16..0x7c00 {
        let a = f16_a_f32(h);
        let siguiente_f16 = if h == 0x7bff {
            65_536.0
        } else {
            f16_a_f32(h + 1)
        };
        let medio = ((f64::from(a) + f64::from(siguiente_f16)) / 2.0) as f32;
        for objetivo in [a, medio] {
            for m in vecinos(objetivo * Q8_MAXIMO, 2) {
                v.push(alrededor(m, &mut s));
            }
        }
    }
    // Reales de toda escala.
    for e in -45..=38 {
        for _ in 0..16 {
            let m = real(&mut s, 10f32.powi(e));
            v.push(alrededor(m, &mut s));
        }
    }
    v
}

/// Aplana bloques en filas de `k` valores, rellenando la última fila con ceros.
fn en_filas(bloques: &[Bloque], k: usize) -> Vec<f32> {
    let mut x: Vec<f32> = bloques.iter().flatten().copied().collect();
    x.resize(x.len().next_multiple_of(k), 0.0);
    x
}

#[test]
fn gpu_cuantizar_bordes_y_barrido() {
    let Some(g) = gpu("cuantizar: bordes y barrido") else {
        return;
    };
    let banco = Banco::abrir(&g);
    let bordes = bordes();
    let mut s = 0x2545_f491u32;
    let mut barrido: Vec<Bloque> = (0..1 << 19).map(|_| bits_al_azar(&mut s)).collect();
    barrido.extend((0..1 << 19).map(|i| {
        let escala = 10f32.powi(i % 77 - 40);
        alrededor(real(&mut s, escala), &mut s)
    }));

    for (nombre, bloques) in [("bordes", &bordes), ("barrido", &barrido)] {
        for k in [32, 1024, 4096] {
            let inicio = Instant::now();
            let x = en_filas(bloques, k);
            let filas = x.len() / k;
            // 300 filas de más: la reserva no la llena la entrada y el relleno debe quedar a cero.
            let sal = banco.cuantizar(&x, k, filas + 300);
            let r = comparar(&x, k, &sal);
            let informe = r.informe(
                &format!("{nombre}, K={k}, {filas} filas en {}", sal.zancada),
                inicio.elapsed().as_secs_f64(),
            );
            println!("{informe}");
            assert_eq!(r.bloques, (x.len() / B) as u64);
            assert_eq!(r.distintos, 0, "{informe}");
        }
    }

    // Con búferes reales, una forma mala se rechaza antes de lanzar.
    let x = Bufer::desde_datos(&banco.ctx, &[1.0f32; 1024 * 2]).unwrap();
    let mut sal = ActQ8Gpu::reservar(&banco.ctx, 1, 1024).unwrap();
    for filas in [0, 3, 129] {
        assert!(matches!(
            banco.cuantizar.lanzar(&x, filas, &mut sal),
            Err(ErrorGpu::Uso { .. })
        ));
    }
}

#[test]
#[ignore = "2^32 patrones en dos disposiciones: se lanza a propósito, en release y con ENGRAM_PRUEBAS_GPU=1"]
fn gpu_cuantizar_2_32_entradas() {
    let Some(g) = gpu("cuantizar: 2^32 entradas") else {
        return;
    };
    const K: usize = 1024;
    const TROZO: usize = 1 << 24;
    let banco = Banco::abrir(&g);
    let bloques_totales = 1u64 << 27;
    // Patrón del elemento `j` del bloque `g` en cada disposición.
    type Patron = fn(u64, u64) -> u64;
    let disposiciones: [(&str, Patron); 2] = [
        ("consecutivos", |g, j| g * 32 + j),
        ("entrelazados", |g, j| g + j * (1 << 27)),
    ];
    let mut x = vec![0f32; TROZO];
    for (nombre, patron) in disposiciones {
        let inicio = Instant::now();
        let mut total = Resumen::default();
        for trozo in 0..(1u64 << 32) / TROZO as u64 {
            let g0 = trozo * (TROZO / B) as u64;
            for (i, v) in x.iter_mut().enumerate() {
                let (g, j) = (g0 + (i / B) as u64, (i % B) as u64);
                *v = f32::from_bits(patron(g, j) as u32);
            }
            let sal = banco.cuantizar(&x, K, TROZO / K);
            total.sumar(comparar(&x, K, &sal));
        }
        let informe = total.informe(nombre, inicio.elapsed().as_secs_f64());
        println!("{informe}");
        assert_eq!(total.bloques, bloques_totales);
        assert_eq!(total.distintos, 0, "{informe}");
    }
}
