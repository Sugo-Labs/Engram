//! Pruebas con GPU del producto Q8_0 completo (prueba 6 de §10.2 con tensores): pesos
//! reempaquetados desde matrices Q8_0 en formato GGUF, cuatro formas del reranker y los epílogos
//! E0 y E2 (a f16), bit a bit contra la referencia del orden de la GPU con el epílogo de su dueño
//! del procesador, con tolerancia contra el producto del procesador y, E0, bit a bit contra el
//! `gemm_q8_mma` de `nvcc` del prototipo (solo si se da su PTX por variable). E1 (GELU cuantizada a
//! Q8_0) se compara por bloques en `pruebas_producto_gelu.rs`, con los datos de aquí.
//!
//! Variante `dp4a` (N1b, prueba 6 entre variantes): en una gráfica con tensores se cargan los dos
//! módulos y se exige que den los mismos bits en todas las salidas, con los tres epílogos.
//!
//! Se activan con `ENGRAM_PRUEBAS_GPU=1` (ver `pruebas.rs`). La comparación con `nvcc` pide además
//! `ENGRAM_PRUEBAS_PTX_NVCC=<ruta del .ptx>`: el PTX vive fuera del repositorio y no se copia.

use super::activaciones::ActQ8Gpu;
use super::operaciones::ProductoQ8;
use super::pesos::{reempaquetar, PesosGpu, PesosQ8};
use super::pruebas::{gpu, matriz, modulo_ptx, real, subido};
use super::ptx::{self, Epilogo, Firma, ModuloPtx, TipoParam};
use super::referencia::Operandos;
use super::{Arg, AtributoFuncion, Bufer, Contexto, Modulo, TablasGpu};
use crate::error::ErrorGpu;
use crate::inferencia::cuantizacion::{f16_a_f32, f32_a_f16, ActQ8, VALORES_BLOQUE};
use crate::inferencia::dispositivo::Variante;
use crate::inferencia::hilos::con_cuadrilla;
use crate::inferencia::matriz::{matmul_sesgo, Fusion, MatQ8};
use crate::inferencia::nucleos::{Nucleos, Tope};
use std::sync::Arc;
use std::time::Instant;

/// Las cuatro formas del reranker por capa: `(nombre, N, K, matrices apiladas)`. q, k y v van
/// concatenadas en un solo producto (N = 3 x 1024).
pub(super) const FORMAS: [(&str, usize, usize, usize); 4] = [
    ("qkv", 3072, 1024, 3),
    ("salida", 1024, 1024, 1),
    ("arriba", 4096, 1024, 1),
    ("abajo", 1024, 4096, 1),
];

/// Filas de las pruebas bit a bit: dos teselas, para que la rejilla tenga más de una fila de
/// bloques y la zancada de las escalas (M) importe.
pub(super) const M: usize = 256;
/// Filas que se comparan con la referencia (extremos y fronteras de tesela) y columnas
/// comparadas en TODAS las filas.
pub(super) const FILAS_MUESTRA: [usize; 5] = [0, 1, 127, 128, M - 1];

/// Una forma del producto con sus datos de entrada, listos para cualquier camino.
pub(super) struct Caso {
    mats: Vec<MatQ8>,
    sesgos: Vec<Vec<f32>>,
    pub(super) pesos: PesosQ8,
    x: Vec<f32>,
    act: ActQ8,
    /// Escalas de las activaciones en la disposición del núcleo `[K/32][M]`.
    esc_act: Vec<f32>,
    n: usize,
    k: usize,
}

pub(super) fn caso(n: usize, k: usize, apiladas: usize, m: usize, semilla: u32) -> Caso {
    let mut s = semilla;
    let filas = n / apiladas;
    let mats: Vec<MatQ8> = (0..apiladas)
        .map(|i| matriz(filas, k, semilla as usize + i))
        .collect();
    let sesgos: Vec<Vec<f32>> = (0..apiladas)
        // Sesgos de hasta ±12: con productos de orden 1, la salida recorre todo el tramo de la
        // tabla de la GELU y cruza sus dos umbrales (±10).
        .map(|_| (0..filas).map(|_| real(&mut s, 12.0)).collect())
        .collect();
    let refs: Vec<&MatQ8> = mats.iter().collect();
    let sesgos_ref: Vec<&[f32]> = sesgos.iter().map(Vec::as_slice).collect();
    let pesos = reempaquetar(&refs, &sesgos_ref).unwrap();
    let x: Vec<f32> = (0..m * k).map(|_| real(&mut s, 3.0)).collect();
    let act = ActQ8::cuantizar(&x, k);
    let nb = k / VALORES_BLOQUE;
    let mut esc_act = vec![0f32; nb * m];
    for t in 0..m {
        for b in 0..nb {
            esc_act[b * m + t] = act.escala(t, b);
        }
    }
    Caso {
        mats,
        sesgos,
        pesos,
        x,
        act,
        esc_act,
        n,
        k,
    }
}

impl Caso {
    pub(super) fn operandos(&self, m: usize) -> Operandos<'_> {
        Operandos {
            act: &self.act.qs,
            esc_act: &self.esc_act,
            pesos: &self.pesos.enteros,
            esc_pesos: &self.pesos.escalas,
            sesgo: &self.pesos.sesgo,
            m,
            n: self.n,
            k: self.k,
        }
    }

    /// Activaciones en vídeo (`m` filas, ya múltiplo de la tesela).
    pub(super) fn subir_activaciones(&self, ctx: &Arc<Contexto>, m: usize) -> ActQ8Gpu {
        let mut x = ActQ8Gpu::reservar(ctx, m, self.k).unwrap();
        assert_eq!(x.filas(), m);
        x.enteros.subir(0, &self.act.qs).unwrap();
        x.escalas.subir(0, &self.esc_act).unwrap();
        x
    }

    /// Producto del procesador (el de producción, con su orden de 8 carriles) para las filas
    /// `filas` de `x`, en la disposición `[fila][N]` con las matrices apiladas por columnas.
    pub(super) fn procesador(&self, filas: &[usize]) -> Vec<f32> {
        let muestra: Vec<f32> = filas
            .iter()
            .flat_map(|&t| self.x[t * self.k..(t + 1) * self.k].iter().copied())
            .collect();
        let ws: Vec<&MatQ8> = self.mats.iter().collect();
        let sesgos: Vec<&[f32]> = self.sesgos.iter().map(Vec::as_slice).collect();
        let salidas = con_cuadrilla(1, |cuad| {
            matmul_sesgo(
                cuad,
                Nucleos::detectar(Tope::Ninguno),
                &ws,
                &sesgos,
                &muestra,
                Fusion::Ninguna,
            )
        })
        .unwrap();
        let por_mat = self.n / self.mats.len();
        (0..filas.len())
            .flat_map(|t| {
                salidas
                    .iter()
                    .flat_map(move |o| o[t * por_mat..(t + 1) * por_mat].iter().copied())
            })
            .collect()
    }
}

fn bajado(y: &Bufer<f32>, ctx: &Arc<Contexto>) -> Vec<f32> {
    ctx.sincronizar().unwrap();
    let mut v = vec![f32::NAN; y.longitud()];
    y.bajar(0, &mut v).unwrap();
    v
}

/// Primer índice donde dos vectores difieren en bits, con sus valores.
fn primera_diferencia(a: &[f32], b: &[f32]) -> Option<(usize, f32, f32)> {
    a.iter()
        .zip(b)
        .position(|(x, y)| x.to_bits() != y.to_bits())
        .map(|i| (i, a[i], b[i]))
}

/// Salida de un producto con el epílogo `e`, como bits (f32 en E0, f16 en E2; en E1, los
/// `M x N` enteros Q8_0 como bytes y detrás las `N / 32 x M` escalas como bits); comprueba de paso
/// que una salida corta (o, en E1, de otra forma) se rechaza ANTES de lanzar, con búferes reales.
pub(super) fn lanzar_y_bajar(
    p: &ProductoQ8,
    e: Epilogo,
    (ctx, tablas): (&Arc<Contexto>, &TablasGpu),
    (w, x): (&PesosGpu, &ActQ8Gpu),
    largo: usize,
) -> Vec<u32> {
    match e {
        Epilogo::Sesgo => {
            let mut corta = Bufer::<f32>::reservar(ctx, largo - 1).unwrap();
            assert!(matches!(
                p.lanzar(w, x, &mut corta),
                Err(ErrorGpu::Uso { .. })
            ));
            let mut y = Bufer::<f32>::reservar(ctx, largo).unwrap();
            p.lanzar(w, x, &mut y).unwrap();
            bajado(&y, ctx).iter().map(|v| v.to_bits()).collect()
        }
        Epilogo::Gelu => {
            let (m, n) = (x.filas(), w.filas());
            let mut otra = ActQ8Gpu::reservar(ctx, m, n - VALORES_BLOQUE).unwrap();
            assert!(matches!(
                p.lanzar_gelu(w, x, tablas, &mut otra),
                Err(ErrorGpu::Uso { .. })
            ));
            let mut y = ActQ8Gpu::reservar(ctx, m, n).unwrap();
            p.lanzar_gelu(w, x, tablas, &mut y).unwrap();
            ctx.sincronizar().unwrap();
            let mut enteros = vec![0i8; m * n];
            y.enteros.bajar(0, &mut enteros).unwrap();
            let mut escalas = vec![f32::NAN; m * n / VALORES_BLOQUE];
            y.escalas.bajar(0, &mut escalas).unwrap();
            enteros
                .iter()
                .map(|&q| u32::from(q as u8))
                .chain(escalas.iter().map(|v| v.to_bits()))
                .collect()
        }
        Epilogo::F16 => {
            let mut corta = Bufer::<u16>::reservar(ctx, largo - 1).unwrap();
            assert!(matches!(
                p.lanzar_f16(w, x, &mut corta),
                Err(ErrorGpu::Uso { .. })
            ));
            let mut y = Bufer::<u16>::reservar(ctx, largo).unwrap();
            p.lanzar_f16(w, x, &mut y).unwrap();
            ctx.sincronizar().unwrap();
            let mut v = vec![0u16; largo];
            y.bajar(0, &mut v).unwrap();
            v.into_iter().map(u32::from).collect()
        }
    }
}

/// Bits que debe dar un epílogo valor a valor sobre `acc + sesgo` (E0 y E2; E1 cuantiza por
/// bloques y se compara aparte): el dueño del procesador de cada uno (la conversión a f16 de
/// `cuantizacion`).
fn esperado(e: Epilogo, v: f32) -> u32 {
    match e {
        Epilogo::F16 => u32::from(f32_a_f16(v)),
        Epilogo::Sesgo | Epilogo::Gelu => v.to_bits(),
    }
}

/// Valor real de unos bits de salida (en E1, los de un entero o una escala, tal cual).
fn valor(e: Epilogo, bits: u32) -> f32 {
    match e {
        Epilogo::F16 => f16_a_f32(u16::try_from(bits).unwrap()),
        _ => f32::from_bits(bits),
    }
}

#[test]
fn gpu_producto_cuatro_formas_y_epilogos_e0_y_e2_bit_a_bit_con_la_referencia_y_con_tolerancia_frente_al_procesador(
) {
    let Some(g) = gpu("producto, cuatro formas y epílogos E0 y E2") else {
        return;
    };
    let ctx = Contexto::abrir(g.indice).unwrap();
    let modulo = Modulo::cargar(&ctx, &modulo_ptx(&g)).unwrap();
    let producto = ProductoQ8::nuevo(&modulo).unwrap();
    let tablas = TablasGpu::subir(&ctx).unwrap();
    for e in [Epilogo::Sesgo, Epilogo::F16] {
        let mut error_maximo = 0f32;
        for (i, &(nombre, n, k, apiladas)) in FORMAS.iter().enumerate() {
            let c = caso(n, k, apiladas, M, 0x2545_f491 + i as u32);
            let w = PesosGpu::subir(&ctx, &c.pesos).unwrap();
            let x = c.subir_activaciones(&ctx, M);
            let salida = lanzar_y_bajar(&producto, e, (&ctx, &tablas), (&w, &x), M * n);

            // Bit a bit con la referencia del orden de la GPU y el epílogo de su dueño: todas las
            // columnas de las filas de muestra y todas las filas de unas columnas (la referencia
            // entera costaría minutos).
            let o = c.operandos(M);
            let columnas = [0, 1, 127, 128, n / 2, n - 1];
            let comparar = |f: usize, col: usize| {
                let (gpu, referencia) = (salida[f * n + col], esperado(e, o.elemento(f, col)));
                assert_eq!(
                    gpu,
                    referencia,
                    "{} {nombre} ({f}, {col}): GPU {:e}, referencia {:e}",
                    e.nombre(),
                    valor(e, gpu),
                    valor(e, referencia)
                );
            };
            for &f in &FILAS_MUESTRA {
                (0..n).for_each(|col| comparar(f, col));
            }
            for f in 0..M {
                columnas.iter().for_each(|&col| comparar(f, col));
            }

            // Frente al procesador: la misma cuantización y los mismos enteros, solo cambia el
            // orden de suma en f32. Tolerancia del proyecto entre caminos (`nucleos/mod.rs`) en E0;
            // en E2 el resultado pasa por la rejilla f16, donde una diferencia mínima puede cruzar
            // a la casilla vecina: un paso de f16 (2^-10 relativo) más el margen de E0.
            let tolerancia = if e == Epilogo::Sesgo { 1e-4 } else { 2e-3 };
            let cpu = c.procesador(&FILAS_MUESTRA);
            let mut error_forma = 0f32;
            for (t, &f) in FILAS_MUESTRA.iter().enumerate() {
                for col in 0..n {
                    let a = valor(e, salida[f * n + col]);
                    let b = valor(e, esperado(e, cpu[t * n + col]));
                    let relativo = (a - b).abs() / b.abs().max(1.0);
                    assert!(
                        relativo <= tolerancia,
                        "{} {nombre} ({f}, {col}): GPU {a} CPU {b}",
                        e.nombre()
                    );
                    error_forma = error_forma.max(relativo);
                }
            }
            println!(
                "{} {nombre}: bit a bit con la referencia; error relativo máximo frente al procesador {error_forma:e}",
                e.nombre()
            );
            error_maximo = error_maximo.max(error_forma);
        }
        println!(
            "{}: error relativo máximo frente al procesador en las cuatro formas: {error_maximo:e}",
            e.nombre()
        );
    }
}

/// Activaciones de borde para comparar variantes: enteros de todo el rango de i8 con `-128` en
/// tres de cada siete (el entero de bloque de mayor magnitud) y escalas reales con, cada 997, una
/// especial (ceros con signo, subnormal, infinitos, NaN, el mayor finito y una diminuta). Las
/// especiales son pocas a propósito: una sola anula su fila entera y se perdería el caso finito.
fn activaciones_de_borde(ctx: &Arc<Contexto>, m: usize, k: usize) -> ActQ8Gpu {
    const ESPECIALES: [f32; 8] = [
        0.0,
        -0.0,
        f32::from_bits(1),
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
        f32::MAX,
        1e-30,
    ];
    let mut x = ActQ8Gpu::reservar(ctx, m, k).unwrap();
    let enteros: Vec<i8> = (0..m * k)
        .map(|j| {
            if j % 7 < 3 {
                -128
            } else {
                (j * 31 % 251) as i8
            }
        })
        .collect();
    let mut s = 0x1234_5678;
    let escalas: Vec<f32> = (0..m * k / VALORES_BLOQUE)
        .map(|j| {
            if j % 997 == 0 {
                ESPECIALES[(j / 997) % ESPECIALES.len()]
            } else {
                real(&mut s, 0.05)
            }
        })
        .collect();
    x.enteros.subir(0, &enteros).unwrap();
    x.escalas.subir(0, &escalas).unwrap();
    x
}

/// Prueba 6 entre variantes: la `dp4a` da los MISMOS bits que la de tensores en todas las salidas
/// de las cuatro formas, con los tres epílogos, con datos reales y con bordes. Solo en una gráfica
/// con tensores (la única donde corren las dos); de paso, registros y derrame de la `dp4a`.
#[test]
fn gpu_producto_dp4a_bit_a_bit_con_tensores_en_cuatro_formas_y_tres_epilogos() {
    let Some(g) = gpu("producto dp4a contra tensores") else {
        return;
    };
    if g.variante != Variante::Tensores {
        eprintln!(
            "AVISO: dp4a contra tensores OMITIDA: esta gráfica no tiene tensores (capacidad < 8.0)"
        );
        return;
    }
    let ctx = Contexto::abrir(g.indice).unwrap();
    let tablas = TablasGpu::subir(&ctx).unwrap();
    let modulos = [Variante::Tensores, Variante::Dp4a]
        .map(|v| Modulo::cargar(&ctx, &ptx::modulo(v).unwrap()).unwrap());
    for e in Epilogo::TODOS {
        let f = modulos[1].funcion(e.nombre()).unwrap();
        let registros = f.atributo(AtributoFuncion::Registros).unwrap();
        let derrame = f.atributo(AtributoFuncion::MemoriaLocal).unwrap();
        println!(
            "dp4a {}: {registros} registros por hilo, {derrame} B de memoria local",
            e.nombre()
        );
        // Sin `.minnctapersm` (ver `ptx::producto::limites`): un bloque por multiprocesador, con
        // tope en el máximo por hilo de la arquitectura; lo que no se admite es derramar.
        assert!((1..=255).contains(&registros), "{registros} registros");
        assert_eq!(derrame, 0, "dp4a {} derrama registros", e.nombre());
    }
    let [tensores, dp4a] = modulos.each_ref().map(|m| ProductoQ8::nuevo(m).unwrap());
    let mut comparadas = 0usize;
    for (i, &(nombre, n, k, apiladas)) in FORMAS.iter().enumerate() {
        let c = caso(n, k, apiladas, M, 0x5851_f42d + i as u32);
        let w = PesosGpu::subir(&ctx, &c.pesos).unwrap();
        for (entradas, x) in [
            ("caso", c.subir_activaciones(&ctx, M)),
            ("bordes", activaciones_de_borde(&ctx, M, k)),
        ] {
            for e in Epilogo::TODOS {
                let [a, b] = [&tensores, &dp4a]
                    .map(|p| lanzar_y_bajar(p, e, (&ctx, &tablas), (&w, &x), M * n));
                let distintas = a.iter().zip(&b).filter(|(x, y)| x != y).count();
                let nan = a.iter().filter(|&&v| valor(e, v).is_nan()).count();
                println!(
                    "{} {nombre} {entradas}: {} salidas ({nan} NaN), {distintas} distintas",
                    e.nombre(),
                    a.len()
                );
                if let Some(j) = a.iter().zip(&b).position(|(x, y)| x != y) {
                    panic!(
                        "{} {nombre} {entradas}: {distintas} salidas difieren; la primera ({}, {}): tensores {:e}, dp4a {:e}",
                        e.nombre(),
                        j / n,
                        j % n,
                        valor(e, a[j]),
                        valor(e, b[j])
                    );
                }
                comparadas += a.len();
            }
        }
    }
    println!("{comparadas} salidas idénticas bit a bit entre tensores y dp4a");
}

/// Medida ORIENTATIVA (gráfica compartida con otros procesos): tiempo medio del producto con los
/// tamaños reales del reranker, 30 parejas de unos 200 tokens (6016 filas). No afirma nada.
#[test]
fn gpu_producto_tiempos_orientativos() {
    let Some(g) = gpu("producto, tiempos orientativos") else {
        return;
    };
    const FILAS: usize = 6016;
    const REPETICIONES: u32 = 20;
    let ctx = Contexto::abrir(g.indice).unwrap();
    let modulo = Modulo::cargar(&ctx, &modulo_ptx(&g)).unwrap();
    let producto = ProductoQ8::nuevo(&modulo).unwrap();
    // En una gráfica con tensores se mide también la `dp4a` (la que usarían las anteriores a
    // Ampere): cuánto cuesta no tener tensores, con las mismas entradas.
    let dp4a = (g.variante == Variante::Tensores)
        .then(|| Modulo::cargar(&ctx, &ptx::modulo(Variante::Dp4a).unwrap()).unwrap());
    let producto_dp4a = dp4a.as_ref().map(|m| ProductoQ8::nuevo(m).unwrap());
    let tablas = TablasGpu::subir(&ctx).unwrap();
    for (i, &(nombre, n, k, apiladas)) in FORMAS.iter().enumerate() {
        let filas = n / apiladas;
        let mats: Vec<MatQ8> = (0..apiladas).map(|j| matriz(filas, k, i + j)).collect();
        let refs: Vec<&MatQ8> = mats.iter().collect();
        let sesgo = vec![0.25f32; filas];
        let sesgos: Vec<&[f32]> = vec![sesgo.as_slice(); apiladas];
        let w = PesosGpu::subir(&ctx, &reempaquetar(&refs, &sesgos).unwrap()).unwrap();
        let mut x = ActQ8Gpu::reservar(&ctx, FILAS, k).unwrap();
        let enteros: Vec<i8> = (0..FILAS * k).map(|j| (j * 31 % 251) as i8).collect();
        x.enteros.subir(0, &enteros).unwrap();
        x.escalas
            .subir(0, &vec![0.01f32; FILAS * k / VALORES_BLOQUE])
            .unwrap();
        let mut y = Bufer::<f32>::reservar(&ctx, FILAS * n).unwrap();
        let mut y16 = Bufer::<u16>::reservar(&ctx, FILAS * n).unwrap();
        let mut yq8 = ActQ8Gpu::reservar(&ctx, FILAS, n).unwrap();
        let medir = |lanzar: &mut dyn FnMut()| {
            lanzar();
            ctx.sincronizar().unwrap();
            let inicio = Instant::now();
            for _ in 0..REPETICIONES {
                lanzar();
            }
            ctx.sincronizar().unwrap();
            inicio.elapsed().as_secs_f64() * 1e3 / f64::from(REPETICIONES)
        };
        let ms = medir(&mut || producto.lanzar(&w, &x, &mut y).unwrap());
        println!("{nombre} (M={FILAS}, N={n}, K={k}), E0: {ms:.3} ms por producto (orientativo)");
        if let Some(p) = &producto_dp4a {
            let ms_dp4a = medir(&mut || p.lanzar(&w, &x, &mut y).unwrap());
            println!(
                "{nombre} (M={FILAS}, N={n}, K={k}), E0 con dp4a: {ms_dp4a:.3} ms por producto, {:.2} veces tensores (orientativo)",
                ms_dp4a / ms
            );
        }
        // El epílogo que usa cada forma en la red, si no es E0.
        let propio = match nombre {
            "qkv" => Some((
                "E2",
                medir(&mut || producto.lanzar_f16(&w, &x, &mut y16).unwrap()),
            )),
            "arriba" => Some((
                "E1",
                medir(&mut || producto.lanzar_gelu(&w, &x, &tablas, &mut yq8).unwrap()),
            )),
            _ => None,
        };
        if let Some((e, ms)) = propio {
            println!(
                "{nombre} (M={FILAS}, N={n}, K={k}), {e}: {ms:.3} ms por producto (orientativo)"
            );
        }
    }
}

/// Firma del `gemm_q8_mma` del prototipo: `X, xs, W, ws, bias, Y, M, N, K, gelu`.
fn firma_nvcc() -> Firma {
    let mut parametros: Vec<(String, TipoParam)> = ["x", "xs", "w", "ws", "sesgo", "y"]
        .iter()
        .map(|n| (n.to_string(), TipoParam::U64))
        .collect();
    parametros.extend(
        ["m", "n", "k", "gelu"]
            .iter()
            .map(|n| (n.to_string(), TipoParam::U32)),
    );
    Firma {
        nombre: "gemm_q8_mma".to_string(),
        parametros,
    }
}

/// Bit a bit contra el `gemm_q8_mma` compilado con `nvcc` (§10.3): mismas entradas, mismo
/// reparto de rejilla, salida contra salida. El PTX se lee de la ruta de la variable y no entra
/// en el repositorio.
#[test]
fn gpu_producto_bit_a_bit_con_el_gemm_de_nvcc() {
    let Some(g) = gpu("producto contra nvcc") else {
        return;
    };
    let Some(ruta) = std::env::var_os("ENGRAM_PRUEBAS_PTX_NVCC") else {
        eprintln!(
            "AVISO: comparación con nvcc OMITIDA: se activa con ENGRAM_PRUEBAS_PTX_NVCC=<ruta del .ptx del prototipo>"
        );
        return;
    };
    let texto = std::fs::read_to_string(&ruta)
        .unwrap_or_else(|e| panic!("no se lee el PTX de nvcc en {ruta:?}: {e}"));
    let ctx = Contexto::abrir(g.indice).unwrap();
    let propio = Modulo::cargar(&ctx, &modulo_ptx(&g)).unwrap();
    let producto = ProductoQ8::nuevo(&propio).unwrap();
    let nvcc = Modulo::cargar(
        &ctx,
        &ModuloPtx {
            texto,
            firmas: vec![firma_nvcc()],
        },
    )
    .unwrap();
    let gemm = nvcc.funcion("gemm_q8_mma").unwrap();
    for (i, &(nombre, n, k, apiladas)) in FORMAS.iter().enumerate() {
        let c = caso(n, k, apiladas, M, 0x9e37_79b9 + i as u32);
        let w = PesosGpu::subir(&ctx, &c.pesos).unwrap();
        let x = c.subir_activaciones(&ctx, M);
        let mut propia = Bufer::<f32>::reservar(&ctx, M * n).unwrap();
        producto.lanzar(&w, &x, &mut propia).unwrap();
        let ajena = subido(&ctx, &vec![f32::NAN; M * n]);
        gemm.lanzar(
            [(n / 128) as u32, (M / 128) as u32, 1],
            256,
            0,
            &[
                Arg::bufer(&x.enteros),
                Arg::bufer(&x.escalas),
                Arg::bufer(&w.enteros),
                Arg::bufer(&w.escalas),
                Arg::bufer(&w.sesgo),
                Arg::bufer(&ajena),
                Arg::u32(M as u32),
                Arg::u32(n as u32),
                Arg::u32(k as u32),
                Arg::u32(0),
            ],
        )
        .unwrap();
        let (a, b) = (bajado(&propia, &ctx), bajado(&ajena, &ctx));
        match primera_diferencia(&a, &b) {
            None => println!("{nombre}: {} salidas idénticas bit a bit con nvcc", a.len()),
            Some((j, propio, ajeno)) => {
                let distintos = a
                    .iter()
                    .zip(&b)
                    .filter(|(x, y)| x.to_bits() != y.to_bits())
                    .count();
                panic!(
                    "{nombre}: {distintos} de {} salidas difieren de nvcc; la primera ({}, {}): propio {propio:e}, nvcc {ajeno:e}",
                    a.len(),
                    j / n,
                    j % n
                );
            }
        }
    }
}
