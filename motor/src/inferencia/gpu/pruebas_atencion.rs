//! Pruebas con GPU de la atención por parejas (paso 10; prueba 5 de §10.2): el núcleo `atencion`
//! BIT A BIT contra su dueño del procesador, `atencion::atencion_lote` con el camino vectorial
//! (`Tope::Ninguno`; el escalar suma el producto escalar en otro orden y no es la referencia).
//!
//! - `gpu_atencion_longitudes_bordes_y_barrido` (con `ENGRAM_PRUEBAS_GPU=1`): las longitudes 1, 2,
//!   63, 64, 65, 200, 511 y 2047, con y sin emulación del acumulador f16, todas las consultas, solo
//!   la CLS y un tramo intermedio, en un mismo lote; bordes (NaN, infinitos, ceros con signo,
//!   subnormales y extremos de f16 en q, k y v; filas enteras especiales; puntuaciones empatadas;
//!   puntuaciones enormes que desbordan o anulan la exponencial; V que desborda el acumulador
//!   f16; patrones de bits de f16 al azar); y un barrido de lotes como los del reranker (30 parejas
//!   de longitudes al azar).
//! - `gpu_atencion_tiempos_orientativos`: tiempo del núcleo a 30 x 200 (todas las consultas, con
//!   y sin emulación, y solo la CLS) junto al del procesador.
//! - `gpu_atencion_barrido_largo` (`#[ignore]`, además): muchos lotes al azar, longitudes hasta
//!   2047. En release:
//!   `ENGRAM_PRUEBAS_GPU=1 cargo test --release -p engram-motor --lib atencion -- --ignored --nocapture`.
//!
//! Criterio (§9.1.3): mismos bits en todo resultado no NaN; donde el procesador da NaN, la gráfica
//! también (la forma del NaN no forma parte del contrato).

use super::atencion::{AtencionGpu, TablaParejas};
use super::pruebas::{gpu, modulo_ptx, real, siguiente, Gpu};
use super::{Bufer, Contexto, Modulo, TablasGpu};
use crate::error::ErrorGpu;
use crate::inferencia::atencion::{atencion_lote, Geometria, Mascara, Secuencia};
use crate::inferencia::cuantizacion::{f16_a_f32, f32_a_f16};
use crate::inferencia::hilos::con_cuadrilla;
use crate::inferencia::nucleos::{Nucleos, Tope};
use std::sync::Arc;
use std::time::Instant;

/// La geometría del reranker: 16 cabezas de 64.
const GEO: Geometria = Geometria {
    n_cab: 16,
    n_cab_kv: 16,
    d_cab: 64,
};

/// Valores de q (o de k, o de v) por fila.
const ANCHO: usize = 1024;

/// Valores f16 de borde (bits): NaN, infinitos, ceros con signo, subnormales y extremos.
const ESPECIALES: [u16; 10] = [
    0x7e00, 0x7c00, 0xfc00, 0x0000, 0x8000, 0x0001, 0x83ff, 0x7bff, 0xfbff, 0x0400,
];

/// Un lote: `qkv` (bits f16, `[filas][3 · ANCHO]`) y sus parejas.
struct Caso {
    qkv: Vec<u16>,
    secuencias: Vec<Secuencia>,
}

struct Banco {
    ctx: Arc<Contexto>,
    atencion: AtencionGpu,
    tablas: TablasGpu,
}

impl Banco {
    fn abrir(g: &Gpu) -> Banco {
        let ctx = Contexto::abrir(g.indice).unwrap();
        let modulo = Modulo::cargar(&ctx, &modulo_ptx(g)).unwrap();
        Banco {
            atencion: AtencionGpu::nuevo(&modulo).unwrap(),
            tablas: TablasGpu::subir(&ctx).unwrap(),
            ctx,
        }
    }

    /// Ejecuta el lote en la gráfica y devuelve la salida.
    fn ejecutar(&self, c: &Caso) -> Vec<f32> {
        let qkv = Bufer::desde_datos(&self.ctx, &c.qkv).unwrap();
        let tabla = TablaParejas::subir(&self.ctx, &c.secuencias).unwrap();
        let mut sal = Bufer::reservar(&self.ctx, tabla.filas_salida() * ANCHO).unwrap();
        self.atencion
            .lanzar(&qkv, GEO, &tabla, &self.tablas, &mut sal)
            .unwrap();
        self.ctx.sincronizar().unwrap();
        let mut salida = vec![0f32; tabla.filas_salida() * ANCHO];
        sal.bajar(0, &mut salida).unwrap();
        salida
    }
}

/// El dueño del procesador sobre el lote, con todos los hilos y el camino vectorial.
fn procesador(c: &Caso) -> Vec<f32> {
    let nucleos = Nucleos::detectar(Tope::Ninguno);
    assert_ne!(
        nucleos.nombre(),
        "escalar",
        "la referencia es el camino vectorial: este procesador no lo tiene"
    );
    let filas = c.qkv.len() / (3 * ANCHO);
    let mut q = Vec::with_capacity(filas * ANCHO);
    let mut k = Vec::with_capacity(filas * ANCHO);
    let mut v = Vec::with_capacity(filas * ANCHO);
    for fila in c.qkv.as_chunks::<{ 3 * ANCHO }>().0 {
        let (fq, resto) = fila.split_at(ANCHO);
        let (fk, fv) = resto.split_at(ANCHO);
        q.extend(fq.iter().map(|h| f16_a_f32(*h)));
        k.extend(fk.iter().map(|h| f16_a_f32(*h)));
        v.extend(fv.iter().map(|h| f16_a_f32(*h)));
    }
    let hilos = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    con_cuadrilla(hilos, |cu| {
        atencion_lote(
            cu,
            nucleos,
            GEO,
            Mascara::Ninguna,
            (&q, &k, &v),
            &c.secuencias,
        )
        .unwrap()
    })
}

#[derive(Default)]
struct Resumen {
    valores: u64,
    nan: u64,
    distintos: u64,
    ejemplos: Vec<String>,
}

impl Resumen {
    fn sumar(&mut self, o: Resumen) {
        self.valores += o.valores;
        self.nan += o.nan;
        self.distintos += o.distintos;
        for e in o.ejemplos {
            if self.ejemplos.len() < 6 {
                self.ejemplos.push(e);
            }
        }
    }

    fn informe(&self, nombre: &str, segundos: f64) -> String {
        format!(
            "{nombre}: {} valores comparados ({} NaN en el procesador), {} distintos en {segundos:.1} s{}{}",
            self.valores,
            self.nan,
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

/// Compara la gráfica con el procesador valor a valor.
fn comparar(cpu: &[f32], gpu: &[f32]) -> Resumen {
    assert_eq!(cpu.len(), gpu.len());
    let mut r = Resumen::default();
    for (i, (&p, &g)) in cpu.iter().zip(gpu).enumerate() {
        r.valores += 1;
        let igual = if p.is_nan() {
            r.nan += 1;
            g.is_nan()
        } else {
            g.to_bits() == p.to_bits()
        };
        if !igual {
            r.distintos += 1;
            if r.ejemplos.len() < 6 {
                r.ejemplos.push(format!(
                    "fila {} cabeza {} columna {}: GPU {g:e} ({:#010x}) procesador {p:e} ({:#010x})",
                    i / ANCHO,
                    i % ANCHO / 64,
                    i % 64,
                    g.to_bits(),
                    p.to_bits()
                ));
            }
        }
    }
    r
}

/// Ejecuta y compara un lote; exige cero distintos y devuelve el resumen.
fn probar(banco: &Banco, nombre: &str, c: &Caso) -> Resumen {
    let inicio = Instant::now();
    let gpu = banco.ejecutar(c);
    let r = comparar(&procesador(c), &gpu);
    let informe = r.informe(nombre, inicio.elapsed().as_secs_f64());
    println!("{informe}");
    assert_eq!(r.distintos, 0, "{informe}");
    r
}

/// Generador de filas de `qkv` de una pareja: escalas de q y k (fijan el rango de las
/// puntuaciones) y de v.
#[derive(Clone, Copy)]
struct Escalas {
    qk: f32,
    v: f32,
}

/// `n` filas al azar de `qkv` (q y k con escala `e.qk`, v con `e.v`), en bits f16.
fn filas_al_azar(n: usize, e: Escalas, s: &mut u32) -> Vec<u16> {
    (0..n * 3 * ANCHO)
        .map(|i| {
            let escala = if i % (3 * ANCHO) < 2 * ANCHO {
                e.qk
            } else {
                e.v
            };
            f32_a_f16(real(s, escala))
        })
        .collect()
}

/// Lote con una pareja por `(n, consultas, emular)`, todas con filas al azar de escalas que rotan.
fn lote(parejas: &[(usize, (usize, usize), bool)], escalas: &[Escalas], s: &mut u32) -> Caso {
    let mut qkv = Vec::new();
    let mut secuencias = Vec::new();
    for (i, &(n, consultas, emular)) in parejas.iter().enumerate() {
        secuencias.push(Secuencia {
            inicio: qkv.len() / (3 * ANCHO),
            n,
            consultas,
            emular,
        });
        qkv.extend(filas_al_azar(n, escalas[i % escalas.len()], s));
    }
    Caso { qkv, secuencias }
}

/// Las escalas del juego general: puntuaciones de toda magnitud (de casi uniformes a una sola
/// clave dominante) y V pequeña, normal y que desborda el acumulador f16.
const ESCALAS: [Escalas; 5] = [
    Escalas { qk: 1.0, v: 1.0 },
    Escalas { qk: 3.0, v: 2.0 },
    Escalas { qk: 0.1, v: 0.5 },
    Escalas { qk: 8.0, v: 4.0 },
    Escalas {
        qk: 2.0,
        v: 60_000.0,
    },
];

/// Siembra valores especiales en el lote: en posiciones al azar de q, k y v y, en algunas
/// parejas, filas enteras.
fn sembrar_especiales(c: &mut Caso, s: &mut u32) {
    let total = c.qkv.len();
    for _ in 0..total / 50_000 + 1 {
        let i = siguiente(s) as usize % total;
        c.qkv[i] = ESPECIALES[siguiente(s) as usize % ESPECIALES.len()];
    }
    for sec in c.secuencias.iter().step_by(3) {
        let fila = sec.inicio + siguiente(s) as usize % sec.n;
        let parte = siguiente(s) as usize % 3;
        let valor = ESPECIALES[siguiente(s) as usize % ESPECIALES.len()];
        let a = fila * 3 * ANCHO + parte * ANCHO;
        c.qkv[a..a + ANCHO].fill(valor);
    }
}

#[test]
fn gpu_atencion_longitudes_bordes_y_barrido() {
    let Some(g) = gpu("atención: longitudes, bordes y barrido") else {
        return;
    };
    let banco = Banco::abrir(&g);
    let mut s = 0x6a09_e667u32;
    const LONGITUDES: [usize; 8] = [1, 2, 63, 64, 65, 200, 511, 2047];

    // Prueba 5: cada longitud con y sin emulación; todas las consultas, solo la CLS, y un tramo.
    for (nombre, consultas) in [
        ("todas las consultas", None),
        ("solo la CLS", Some((0usize, 1usize))),
    ] {
        let parejas: Vec<(usize, (usize, usize), bool)> = LONGITUDES
            .iter()
            .flat_map(|&n| {
                let c = consultas.unwrap_or((0, n));
                [(n, c, false), (n, c, true)]
            })
            .collect();
        let c = lote(&parejas, &ESCALAS, &mut s);
        probar(&banco, &format!("longitudes, {nombre}"), &c);
    }
    let tramos = [
        (70, (3, 70), true),
        (300, (130, 290), false),
        (2047, (1900, 2047), false),
    ];
    probar(
        &banco,
        "tramos de consultas",
        &lote(&tramos, &ESCALAS, &mut s),
    );

    // Bordes: especiales sembrados en lotes de todas las longitudes.
    let mut total = Resumen::default();
    let inicio = Instant::now();
    for ronda in 0..6 {
        let parejas: Vec<(usize, (usize, usize), bool)> = LONGITUDES
            .iter()
            .take(if ronda % 2 == 0 { 8 } else { 6 })
            .map(|&n| (n, (0, n), (ronda + n) % 2 == 0))
            .collect();
        let mut c = lote(&parejas, &ESCALAS, &mut s);
        sembrar_especiales(&mut c, &mut s);
        total.sumar(probar(&banco, &format!("bordes, ronda {ronda}"), &c));
    }
    // Puntuaciones empatadas (q = 0, o todas las claves iguales), enormes (la exponencial se anula
    // o desborda) y patrones de bits de f16 al azar (todos los exponentes, NaN incluidos).
    let mut c = lote(
        &[
            (65, (0, 65), false),
            (40, (0, 40), true),
            (200, (0, 200), false),
            (63, (0, 63), true),
            (300, (0, 300), false),
            (50, (0, 50), true),
        ],
        &ESCALAS,
        &mut s,
    );
    let filas = |c: &Caso, i: usize| {
        let sec = c.secuencias[i];
        (sec.inicio, sec.inicio + sec.n)
    };
    let (a, b) = filas(&c, 0);
    for f in a..b {
        c.qkv[f * 3 * ANCHO..f * 3 * ANCHO + ANCHO].fill(0);
    }
    let (a, b) = filas(&c, 1);
    let clave: Vec<u16> = c.qkv[a * 3 * ANCHO + ANCHO..a * 3 * ANCHO + 2 * ANCHO].to_vec();
    for f in a..b {
        c.qkv[f * 3 * ANCHO + ANCHO..f * 3 * ANCHO + 2 * ANCHO].copy_from_slice(&clave);
    }
    for i in [2, 3] {
        let (a, b) = filas(&c, i);
        for f in a..b {
            for x in &mut c.qkv[f * 3 * ANCHO..f * 3 * ANCHO + 2 * ANCHO] {
                *x = f32_a_f16(real(&mut s, 200.0));
            }
        }
    }
    for i in [4, 5] {
        let (a, b) = filas(&c, i);
        for x in &mut c.qkv[a * 3 * ANCHO..b * 3 * ANCHO] {
            *x = siguiente(&mut s) as u16;
        }
    }
    total.sumar(probar(&banco, "empates, extremos y bits", &c));
    println!(
        "{}",
        total.informe("bordes en total", inicio.elapsed().as_secs_f64())
    );

    // Barrido: lotes como los del reranker (30 parejas de 20 a 400 tokens), todas las consultas
    // y solo la CLS, con la emulación que decide el reranker (n < 64).
    let inicio = Instant::now();
    let mut total = Resumen::default();
    for ronda in 0..4 {
        let parejas: Vec<(usize, (usize, usize), bool)> = (0..30)
            .map(|_| {
                let n = 20 + siguiente(&mut s) as usize % 381;
                let c = if ronda % 2 == 0 { (0, n) } else { (0, 1) };
                (n, c, n < 64)
            })
            .collect();
        let c = lote(&parejas, &ESCALAS, &mut s);
        total.sumar(probar(&banco, &format!("barrido, ronda {ronda}"), &c));
    }
    println!(
        "{}",
        total.informe("barrido en total", inicio.elapsed().as_secs_f64())
    );

    // Con búferes reales, una forma mala se rechaza antes de lanzar.
    let c = lote(&[(10, (0, 10), true)], &ESCALAS, &mut s);
    let qkv = Bufer::desde_datos(&banco.ctx, &c.qkv).unwrap();
    let corto = Bufer::desde_datos(&banco.ctx, &c.qkv[..c.qkv.len() - 1]).unwrap();
    let tabla = TablaParejas::subir(&banco.ctx, &c.secuencias).unwrap();
    let mut sal = Bufer::reservar(&banco.ctx, 10 * ANCHO).unwrap();
    let mut sal_corta = Bufer::reservar(&banco.ctx, 10 * ANCHO - 1).unwrap();
    let gqa = Geometria { n_cab_kv: 8, ..GEO };
    for r in [
        banco
            .atencion
            .lanzar(&corto, GEO, &tabla, &banco.tablas, &mut sal),
        banco
            .atencion
            .lanzar(&qkv, GEO, &tabla, &banco.tablas, &mut sal_corta),
        banco
            .atencion
            .lanzar(&qkv, gqa, &tabla, &banco.tablas, &mut sal),
    ] {
        assert!(matches!(r, Err(ErrorGpu::Uso { .. })), "{:?}", r.err());
    }
}

/// Medida ORIENTATIVA (gráfica compartida con otros procesos): la atención de una capa con 30
/// parejas de 200 tokens, todas las consultas (con y sin emulación) y solo la CLS (última capa),
/// junto al procesador con todos sus hilos. No afirma nada.
#[test]
fn gpu_atencion_tiempos_orientativos() {
    let Some(g) = gpu("atención, tiempos orientativos") else {
        return;
    };
    const REPETICIONES: u32 = 20;
    let banco = Banco::abrir(&g);
    let mut s = 0xbb67_ae85u32;
    for (nombre, consultas, emular) in [
        ("todas las consultas, sin emulación", None, false),
        ("todas las consultas, con emulación", None, true),
        ("solo la CLS", Some((0, 1)), false),
    ] {
        let parejas: Vec<(usize, (usize, usize), bool)> =
            vec![(200, consultas.unwrap_or((0, 200)), emular); 30];
        let c = lote(&parejas, &ESCALAS[..1], &mut s);
        let qkv = Bufer::desde_datos(&banco.ctx, &c.qkv).unwrap();
        let tabla = TablaParejas::subir(&banco.ctx, &c.secuencias).unwrap();
        let mut sal = Bufer::reservar(&banco.ctx, tabla.filas_salida() * ANCHO).unwrap();
        let mut lanzar = || {
            banco
                .atencion
                .lanzar(&qkv, GEO, &tabla, &banco.tablas, &mut sal)
                .unwrap();
        };
        lanzar();
        banco.ctx.sincronizar().unwrap();
        let inicio = Instant::now();
        for _ in 0..REPETICIONES {
            lanzar();
        }
        banco.ctx.sincronizar().unwrap();
        let ms = inicio.elapsed().as_secs_f64() * 1e3 / f64::from(REPETICIONES);
        let inicio = Instant::now();
        procesador(&c);
        let ms_cpu = inicio.elapsed().as_secs_f64() * 1e3;
        println!(
            "atención 30 x 200, {nombre}: GPU {ms:.3} ms, procesador {ms_cpu:.1} ms (orientativo)"
        );
    }
}

#[test]
#[ignore = "lotes al azar hasta 2047 tokens: se lanza a propósito, en release y con ENGRAM_PRUEBAS_GPU=1"]
fn gpu_atencion_barrido_largo() {
    let Some(g) = gpu("atención: barrido largo") else {
        return;
    };
    let banco = Banco::abrir(&g);
    let mut s = 0x3c6e_f372u32;
    let inicio = Instant::now();
    let mut total = Resumen::default();
    for ronda in 0..24u32 {
        // Longitudes de toda la escala (una de cada cuatro hasta 2047) con emulación al azar.
        let parejas: Vec<(usize, (usize, usize), bool)> = (0..24)
            .map(|i| {
                let tope = if i % 4 == 0 { 2047 } else { 300 };
                let n = 1 + siguiente(&mut s) as usize % tope;
                let c = match (ronda + i) % 5 {
                    0 => (0, 1),
                    1 => {
                        let c0 = siguiente(&mut s) as usize % n;
                        (c0, c0 + 1 + siguiente(&mut s) as usize % (n - c0))
                    }
                    _ => (0, n),
                };
                (n, c, siguiente(&mut s).is_multiple_of(2))
            })
            .collect();
        let mut c = lote(&parejas, &ESCALAS, &mut s);
        if ronda % 3 == 0 {
            sembrar_especiales(&mut c, &mut s);
        }
        let gpu = banco.ejecutar(&c);
        total.sumar(comparar(&procesador(&c), &gpu));
    }
    let informe = total.informe("barrido largo", inicio.elapsed().as_secs_f64());
    println!("{informe}");
    assert_eq!(total.distintos, 0, "{informe}");
}
