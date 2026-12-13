//! Pruebas con GPU de la suma del residuo y LayerNorm (paso 9; prueba 4 de §10.2): el núcleo
//! `residuo_norma` BIT A BIT contra su dueño del procesador,
//! `operaciones::residuo_y_layer_norm` (que lleva dentro `layer_norm`).
//!
//! - `gpu_norma_bordes_y_barrido` (con `ENGRAM_PRUEBAS_GPU=1`): filas de borde (ceros con signo,
//!   filas de `-0` con sesgo `-0`, NaN, infinitos, valores cerca de `f32::MAX` cuyos cuadrados
//!   desbordan, subnormales, filas constantes, media grande con poca varianza, un valor atípico,
//!   reales de toda escala y patrones de bits), con y sin residuo (incluido el residuo que anula
//!   la fila exactamente), en anchos de 32, 1024 y 4096, cinco `eps` (el del modelo, 0, uno
//!   subnormal...) y tres juegos de peso y sesgo (con ceros con signo, la identidad, y con NaN e
//!   infinitos); filas que no llenan el último warp y filas de más en `x` que no deben tocarse; y
//!   un barrido de filas al azar.
//! - `gpu_norma_barrido_largo` (`#[ignore]`, además): 32 rondas de 8192 filas de 1024 (268 M de
//!   valores) con generadores variados. El dominio (filas de 1024 reales) no admite una prueba
//!   exhaustiva; esta es la más amplia razonable. En release:
//!   `ENGRAM_PRUEBAS_GPU=1 cargo test --release -p engram-motor --lib norma -- --ignored --nocapture`.
//!
//! Criterio (§9.1.3): mismos bits en todo resultado no NaN; donde el procesador da NaN, la gráfica
//! también (la forma del NaN no forma parte del contrato).

use super::operaciones::ResiduoNorma;
use super::pesos::NormaGpu;
use super::pruebas::{gpu, modulo_ptx, real, siguiente, Gpu};
use super::{Bufer, Contexto, Modulo};
use crate::error::ErrorGpu;
use crate::inferencia::operaciones::residuo_y_layer_norm;
use std::sync::Arc;
use std::time::Instant;

/// Una llamada: `filas` filas de `ancho` en `x` (con filas de más al final, que no se normalizan).
struct Caso {
    ancho: usize,
    filas: usize,
    x: Vec<f32>,
    residuo: Option<Vec<f32>>,
    peso: Vec<f32>,
    sesgo: Vec<f32>,
    eps: f32,
}

struct Banco {
    ctx: Arc<Contexto>,
    norma: ResiduoNorma,
}

impl Banco {
    fn abrir(g: &Gpu) -> Banco {
        let ctx = Contexto::abrir(g.indice).unwrap();
        let modulo = Modulo::cargar(&ctx, &modulo_ptx(g)).unwrap();
        Banco {
            norma: ResiduoNorma::nuevo(&modulo).unwrap(),
            ctx,
        }
    }

    /// Ejecuta el caso en la gráfica y devuelve `x` entera tras la norma. Comprueba de paso que
    /// el residuo sale intacto.
    fn ejecutar(&self, c: &Caso) -> Vec<f32> {
        let mut x = Bufer::desde_datos(&self.ctx, &c.x).unwrap();
        let r = c
            .residuo
            .as_ref()
            .map(|r| Bufer::desde_datos(&self.ctx, r).unwrap());
        let n = NormaGpu::subir(&self.ctx, &c.peso, &c.sesgo, c.eps).unwrap();
        self.norma.lanzar(&mut x, r.as_ref(), &n, c.filas).unwrap();
        self.ctx.sincronizar().unwrap();
        let mut salida = vec![0f32; c.x.len()];
        x.bajar(0, &mut salida).unwrap();
        if let (Some(rb), Some(rv)) = (&r, &c.residuo) {
            let mut leido = vec![0f32; rv.len()];
            rb.bajar(0, &mut leido).unwrap();
            assert!(
                leido
                    .iter()
                    .zip(rv)
                    .all(|(a, b)| a.to_bits() == b.to_bits()),
                "el núcleo escribió en el residuo"
            );
        }
        salida
    }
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

/// El dueño del procesador sobre las filas `[f0, f1)` del caso, comparado con la gráfica.
fn comparar_filas(c: &Caso, gpu: &[f32], f0: usize, f1: usize) -> Resumen {
    let (a, b) = (f0 * c.ancho, f1 * c.ancho);
    let mut cpu = c.x[a..b].to_vec();
    residuo_y_layer_norm(
        &mut cpu,
        c.residuo.as_ref().map(|r| &r[a..b]),
        &c.peso,
        &c.sesgo,
        c.eps,
    );
    let mut r = Resumen::default();
    for (i, (&p, &g)) in cpu.iter().zip(&gpu[a..b]).enumerate() {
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
                    "fila {} columna {}: GPU {g:e} ({:#010x}) procesador {p:e} ({:#010x})",
                    f0 + i / c.ancho,
                    i % c.ancho,
                    g.to_bits(),
                    p.to_bits()
                ));
            }
        }
    }
    r
}

/// Compara todas las filas normalizadas con el dueño (con todos los hilos del procesador) y exige
/// que las filas de más de `x` salgan intactas.
fn comparar(c: &Caso, gpu: &[f32]) -> Resumen {
    let resto = c.filas * c.ancho;
    assert!(
        gpu[resto..]
            .iter()
            .zip(&c.x[resto..])
            .all(|(a, b)| a.to_bits() == b.to_bits()),
        "el núcleo tocó filas fuera de las pedidas"
    );
    let hilos = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    let parte = c.filas.div_ceil(hilos).max(1);
    std::thread::scope(|s| {
        let manos: Vec<_> = (0..c.filas)
            .step_by(parte)
            .map(|f0| s.spawn(move || comparar_filas(c, gpu, f0, (f0 + parte).min(c.filas))))
            .collect();
        let mut total = Resumen::default();
        for m in manos {
            total.sumar(m.join().unwrap());
        }
        total
    })
}

/// Fila de `d` reales al azar de escala `escala`.
fn fila_al_azar(d: usize, escala: f32, s: &mut u32) -> Vec<f32> {
    (0..d).map(|_| real(s, escala)).collect()
}

/// Filas de borde de ancho `d` (ver la cabecera).
fn filas_de_borde(d: usize, s: &mut u32) -> Vec<Vec<f32>> {
    let mut v: Vec<Vec<f32>> = Vec::new();
    let alterna = |a: f32, b: f32| (0..d).map(|j| if j % 2 == 0 { a } else { b }).collect();
    // Ceros con signo: la media de una fila de `-0` es `-0` (la suma arranca en `-0`).
    v.push(vec![0.0; d]);
    v.push(vec![-0.0; d]);
    v.push(alterna(0.0, -0.0));
    // NaN e infinitos.
    for especial in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut f = fila_al_azar(d, 2.0, s);
        f[siguiente(s) as usize % d] = especial;
        v.push(f);
    }
    v.push(vec![f32::NAN; d]);
    v.push(alterna(f32::INFINITY, f32::NEG_INFINITY));
    // Cerca de `f32::MAX`: la suma en f64 no desborda pero su paso a f32 sí, y los cuadrados en
    // f32 también.
    v.push(fila_al_azar(d, f32::MAX, s));
    v.push(vec![f32::MAX; d]);
    v.push(alterna(f32::MAX, -f32::MAX));
    // Subnormales: varianza subnormal o nula, donde manda `eps`.
    v.push(
        (0..d)
            .map(|_| f32::from_bits(siguiente(s) & 0x807f_ffff))
            .collect(),
    );
    v.push(vec![f32::from_bits(1); d]);
    v.push(alterna(f32::from_bits(0x7f_ffff), -0.0));
    // Filas constantes (varianza 0).
    for c in [1.0f32, 3.7, -1e20, 1e-30, f32::from_bits(5)] {
        v.push(vec![c; d]);
    }
    // Media grande con poca varianza (cancelación al centrar).
    for (media, ruido) in [(1e6f32, 1.0f32), (1e10, 1.0), (-3e7, 1e-2)] {
        v.push((0..d).map(|_| media + real(s, ruido)).collect());
    }
    // Un valor atípico: con 1e20 su cuadrado desborda en f32.
    for atipico in [1e19f32, 1e20, -1e30] {
        let mut f = fila_al_azar(d, 1.0, s);
        f[siguiente(s) as usize % d] = atipico;
        v.push(f);
    }
    // Reales de toda escala y patrones de bits.
    for e in (-40..=38).step_by(3) {
        v.push(fila_al_azar(d, 10f32.powi(e), s));
    }
    for _ in 0..8 {
        v.push((0..d).map(|_| f32::from_bits(siguiente(s))).collect());
    }
    v
}

/// Tres juegos de `(peso, sesgo)` de ancho `d`: con ceros con signo sembrados, la identidad (con
/// sesgo `-0`, que conserva el signo de un `-0`), y con NaN e infinitos.
fn pesos(d: usize, s: &mut u32) -> [(Vec<f32>, Vec<f32>); 3] {
    let sembrado_p = (0..d)
        .map(|j| match j % 19 {
            0 => 0.0,
            7 => -0.0,
            11 => 1.0,
            _ => real(s, 2.0),
        })
        .collect();
    let sembrado_s = (0..d)
        .map(|j| match j % 13 {
            0 => -0.0,
            5 => 0.0,
            _ => real(s, 0.5),
        })
        .collect();
    let mut raro_p = fila_al_azar(d, 1.0, s);
    let mut raro_s = fila_al_azar(d, 1.0, s);
    raro_p[d / 2] = f32::NAN;
    raro_s[d / 3] = f32::INFINITY;
    [
        (sembrado_p, sembrado_s),
        (vec![1.0; d], vec![-0.0; d]),
        (raro_p, raro_s),
    ]
}

/// Residuos de las filas de borde: cada fila con otra del juego (rotada), y casos señalados: la
/// fila anulada exactamente (`r = -x`) y `-0 + -0`.
fn residuos(filas: &[Vec<f32>]) -> Vec<Vec<f32>> {
    let n = filas.len();
    let mut r: Vec<Vec<f32>> = (0..n).map(|i| filas[(i * 7 + 3) % n].clone()).collect();
    r[1] = vec![-0.0; filas[1].len()];
    for i in (5..n).step_by(4) {
        r[i] = filas[i].iter().map(|v| -v).collect();
    }
    r
}

/// Monta un caso con `filas` y, si `residuo`, sus residuos; añade 37 filas de basura al final de
/// `x` que el núcleo no debe tocar.
fn caso(
    filas: &[Vec<f32>],
    residuo: Option<&[Vec<f32>]>,
    (peso, sesgo): &(Vec<f32>, Vec<f32>),
    eps: f32,
    s: &mut u32,
) -> Caso {
    let d = peso.len();
    let mut x: Vec<f32> = filas.iter().flatten().copied().collect();
    x.extend((0..37 * d).map(|_| f32::from_bits(siguiente(s))));
    let residuo = residuo.map(|r| {
        let mut v: Vec<f32> = r.iter().flatten().copied().collect();
        v.extend(std::iter::repeat_n(7.0, 37 * d));
        v
    });
    Caso {
        ancho: d,
        filas: filas.len(),
        x,
        residuo,
        peso: peso.clone(),
        sesgo: sesgo.clone(),
        eps,
    }
}

/// Ejecuta y compara un caso; devuelve el resumen ya comprobado.
fn probar(banco: &Banco, nombre: &str, c: &Caso) -> Resumen {
    let inicio = Instant::now();
    let r = comparar(c, &banco.ejecutar(c));
    let informe = r.informe(nombre, inicio.elapsed().as_secs_f64());
    assert_eq!(r.valores, (c.filas * c.ancho) as u64);
    assert_eq!(r.distintos, 0, "{informe}");
    r
}

#[test]
fn gpu_norma_bordes_y_barrido() {
    let Some(g) = gpu("norma: bordes y barrido") else {
        return;
    };
    let banco = Banco::abrir(&g);
    let mut s = 0x9e37_79b9u32;
    let eps_todos = [1e-5f32, 0.0, 1e-12, 1.0, f32::from_bits(1)];
    for d in [32, 1024, 4096] {
        let inicio = Instant::now();
        let filas = filas_de_borde(d, &mut s);
        let r = residuos(&filas);
        let mut total = Resumen::default();
        for (ip, pw) in pesos(d, &mut s).iter().enumerate() {
            for eps in eps_todos {
                for con in [false, true] {
                    let c = caso(&filas, con.then_some(&r[..]), pw, eps, &mut s);
                    let nombre = format!("bordes d={d} pesos {ip} eps {eps:e} residuo {con}");
                    total.sumar(probar(&banco, &nombre, &c));
                }
            }
        }
        println!(
            "{}",
            total.informe(
                &format!(
                    "bordes, ancho {d}, {} filas por caso, 30 casos",
                    filas.len()
                ),
                inicio.elapsed().as_secs_f64()
            )
        );
    }

    // Barrido: filas al azar de escala variable por fila, con residuo, como en una capa.
    for (d, n) in [(1024, 6016), (4096, 600), (32, 20_000)] {
        let inicio = Instant::now();
        let filas: Vec<Vec<f32>> = (0..n)
            .map(|i| fila_al_azar(d, 10f32.powi(i % 61 - 30), &mut s))
            .collect();
        let resid: Vec<Vec<f32>> = (0..n).map(|_| fila_al_azar(d, 3.0, &mut s)).collect();
        let pw = &pesos(d, &mut s)[0];
        let mut total = Resumen::default();
        for con in [false, true] {
            let c = caso(&filas, con.then_some(&resid[..]), pw, 1e-5, &mut s);
            total.sumar(probar(&banco, &format!("barrido d={d}"), &c));
        }
        let bits: Vec<Vec<f32>> = (0..n / 4)
            .map(|_| (0..d).map(|_| f32::from_bits(siguiente(&mut s))).collect())
            .collect();
        let c = caso(&bits, None, pw, 1e-5, &mut s);
        total.sumar(probar(&banco, &format!("bits d={d}"), &c));
        println!(
            "{}",
            total.informe(
                &format!("barrido, ancho {d}, {n} filas"),
                inicio.elapsed().as_secs_f64()
            )
        );
    }

    // Con búferes reales, una forma mala se rechaza antes de lanzar.
    let mut x = Bufer::desde_datos(&banco.ctx, &[1.0f32; 64]).unwrap();
    let corto = Bufer::desde_datos(&banco.ctx, &[1.0f32; 31]).unwrap();
    let n32 = NormaGpu::subir(&banco.ctx, &[1.0; 32], &[0.0; 32], 1e-5).unwrap();
    let n48 = NormaGpu::subir(&banco.ctx, &[1.0; 48], &[0.0; 48], 1e-5).unwrap();
    for r in [
        banco.norma.lanzar(&mut x, None, &n32, 0),
        banco.norma.lanzar(&mut x, None, &n32, 3),
        banco.norma.lanzar(&mut x, Some(&corto), &n32, 1),
        banco.norma.lanzar(&mut x, None, &n48, 1),
    ] {
        assert!(matches!(r, Err(ErrorGpu::Uso { .. })), "{:?}", r.err());
    }
    assert!(matches!(
        NormaGpu::subir(&banco.ctx, &[1.0; 32], &[0.0; 31], 1e-5),
        Err(ErrorGpu::Uso { .. })
    ));
}

/// Medida ORIENTATIVA (gráfica compartida con otros procesos): tiempo medio de la norma con residuo
/// y de la cuantización con los tamaños reales del reranker, 30 parejas de unos 200 tokens (6016
/// filas). Sirve para ver el coste de la doble precisión (§11.3); no afirma nada.
#[test]
fn gpu_norma_y_cuantizar_tiempos_orientativos() {
    use super::activaciones::ActQ8Gpu;
    use super::operaciones::CuantizarQ8;
    let Some(g) = gpu("norma y cuantizar, tiempos orientativos") else {
        return;
    };
    const FILAS: usize = 6016;
    const REPETICIONES: u32 = 20;
    let banco = Banco::abrir(&g);
    let modulo = Modulo::cargar(&banco.ctx, &modulo_ptx(&g)).unwrap();
    let cuantizar = CuantizarQ8::nuevo(&modulo).unwrap();
    let mut s = 0x27d4_eb2fu32;
    let medir = |lanzar: &mut dyn FnMut()| {
        lanzar();
        banco.ctx.sincronizar().unwrap();
        let inicio = Instant::now();
        for _ in 0..REPETICIONES {
            lanzar();
        }
        banco.ctx.sincronizar().unwrap();
        inicio.elapsed().as_secs_f64() * 1e3 / f64::from(REPETICIONES)
    };
    for d in [1024, 4096] {
        let datos = fila_al_azar(FILAS * d, 3.0, &mut s);
        let mut x = Bufer::desde_datos(&banco.ctx, &datos).unwrap();
        let mut act = ActQ8Gpu::reservar(&banco.ctx, FILAS, d).unwrap();
        let ms = medir(&mut || cuantizar.lanzar(&x, FILAS, &mut act).unwrap());
        println!("cuantizar (M={FILAS}, K={d}): {ms:.3} ms (orientativo)");
        if d == 1024 {
            let r = Bufer::desde_datos(&banco.ctx, &datos).unwrap();
            let (peso, sesgo) = &pesos(d, &mut s)[0];
            let n = NormaGpu::subir(&banco.ctx, peso, sesgo, 1e-5).unwrap();
            // Con residuo la entrada crece de pasada en pasada: los valores dan igual para medir.
            let ms = medir(&mut || banco.norma.lanzar(&mut x, Some(&r), &n, FILAS).unwrap());
            println!("residuo y norma ({FILAS} x {d}): {ms:.3} ms (orientativo)");
        }
    }
}

#[test]
#[ignore = "268 M de valores: se lanza a propósito, en release y con ENGRAM_PRUEBAS_GPU=1"]
fn gpu_norma_barrido_largo() {
    let Some(g) = gpu("norma: barrido largo") else {
        return;
    };
    const D: usize = 1024;
    const FILAS: usize = 8192;
    let banco = Banco::abrir(&g);
    let mut s = 0x85eb_ca6bu32;
    let inicio = Instant::now();
    let mut total = Resumen::default();
    for ronda in 0..32u32 {
        let filas: Vec<Vec<f32>> = (0..FILAS)
            .map(|i| match (ronda + i as u32) % 4 {
                // Escala variable por fila.
                0 => fila_al_azar(D, 10f32.powi((i % 77) as i32 - 38), &mut s),
                // Patrones de bits (exponentes de todo el rango, NaN e infinitos).
                1 => (0..D).map(|_| f32::from_bits(siguiente(&mut s))).collect(),
                // Enteros pequeños: sumas y medias exactas, empates al centrar.
                2 => (0..D)
                    .map(|_| (siguiente(&mut s) % 9) as f32 - 4.0)
                    .collect(),
                // Media grande con poca varianza.
                _ => (0..D).map(|_| 1e5 + real(&mut s, 0.5)).collect(),
            })
            .collect();
        let resid: Vec<Vec<f32>> = (0..FILAS).map(|_| fila_al_azar(D, 2.0, &mut s)).collect();
        let pw = &pesos(D, &mut s)[(ronda % 3) as usize];
        let eps = [1e-5f32, 0.0, 1e-12][(ronda % 3) as usize];
        let c = caso(
            &filas,
            (ronda % 2 == 0).then_some(&resid[..]),
            pw,
            eps,
            &mut s,
        );
        total.sumar(comparar(&c, &banco.ejecutar(&c)));
    }
    let informe = total.informe("barrido largo", inicio.elapsed().as_secs_f64());
    println!("{informe}");
    assert_eq!(total.valores, (32 * FILAS * D) as u64);
    assert_eq!(total.distintos, 0, "{informe}");
}
