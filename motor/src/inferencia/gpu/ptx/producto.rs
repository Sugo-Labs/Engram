//! N1: producto Q8_0 x Q8_0 con sesgo, con tres epílogos, uno por punto de entrada
//! ([`Epilogo`]): E0 `y = acc + sesgo` en f32; E1 `y = GELU(acc + sesgo)`, la GELU de ggml por
//! tabla (réplica de `operaciones::gelu`, como `Fusion::Gelu` del procesador), CUANTIZADA a Q8_0
//! en el propio epílogo (réplica de `cuantizar_bloque`, la entrada del producto siguiente); E2
//! `y = f16(acc + sesgo)` guardado en f16 (el `escalar(trozo, 1.0, true)` que el reranker aplica
//! a q, k y v: `x * 1` es `x`). Dos variantes del bucle del producto, según la gráfica
//! ([`Variante`], que elige `dispositivo::elegir` por capacidad): N1 con tensores enteros
//! (`mma.sync` m16n8k32 s8, desde Ampere) y N1b con `dp4a` (Pascal a Turing).
//!
//! Replica la cuenta del contrato: para cada elemento, `acc = 0`; por cada bloque `b` de 32 en
//! orden creciente, `e_b` es la suma ENTERA exacta de los 32 productos (un `mma` con K=32 la da de
//! una vez; ocho `dp4a` encadenados, también; |e_b| < 2^24 cabe exacto en f32) y
//! `acc = fma(sx_b * sw_b, e_b, acc)`; al final `y = acc + sesgo`. Como el entero del bloque es
//! exacto en las dos variantes y el resto de la cuenta es la MISMA secuencia de instrucciones, las
//! dos dan los mismos bits. Frente al procesador solo cambia el ORDEN de acumulación en coma
//! flotante (AVX2 reparte cada bloque en 8 carriles). Cada salida la calcula un único hilo en orden
//! fijo, así que el resultado no depende de la gráfica ni del reparto de bloques.
//!
//! Estructura: tesela de 128 x 128 salidas por bloque de 256 hilos (8 warps de 64 x 32), doble
//! búfer en memoria compartida (mientras se calcula el bloque K actual se trae el siguiente) con
//! zancada de 48 B por fila. Es el `gemm_q8_mma` del prototipo, que igualó bit a bit al de
//! `nvcc` y lo superó en velocidad, con dos cambios: todo real lleva `.rn` (ver `emisor.rs`) y el
//! epílogo no lleva rama en ejecución (una entrada por epílogo, todas de la misma función).
//!
//! La variante `dp4a` NO usa la tesela de 64 x 64 del `gemm_q8_dp4a` del prototipo: conserva la de
//! los tensores y el MISMO reparto de salidas por hilo (el de los fragmentos de `mma`), de modo que
//! carga, escalas, acumuladores y epílogo son un único código y la variante cambia solo el cálculo
//! del entero de cada bloque ([`bloque_dp4a`]) y de qué fila de la memoria compartida parte cada
//! hilo. Una tesela propia habría duplicado el cuerpo entero por una ganancia que solo verían las
//! gráficas antiguas.
//!
//! Requisitos que valida el anfitrión antes de lanzar: M y N múltiplos de 128, K múltiplo de 32.
//! Rejilla: `(N/128, M/128)`; bloque: 256 hilos. Iguales en las dos variantes.

use super::comun::{gelu, hilo, maximo_entre, maximo_propio, q8_de_bloque, v4};
use super::emisor::{d, e, p, r, Clase, Limites, Nucleo, Reg};
use crate::inferencia::dispositivo::Variante;

/// Epílogo del producto: qué se hace con `acc + sesgo` y cómo se guarda. Cada uno es un punto de
/// entrada propio (sin rama en ejecución) con su nombre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Epilogo {
    /// E0: `acc + sesgo` en f32 (salida de la atención y «abajo»).
    Sesgo,
    /// E1: `GELU(acc + sesgo)` cuantizada a Q8_0 («arriba»), en la disposición de `ActQ8Gpu`; el
    /// núcleo recibe además la tabla de la GELU y el búfer de las escalas.
    ///
    /// Por qué en el epílogo (paso 18): la salida de «arriba» solo existía para cuantizarla, y en
    /// f32 era el búfer más grande de la pasada (16 KB por fila, escrito y leído entero). Los 32
    /// valores de un bloque Q8_0 son las 32 columnas de una fila de un warp, repartidas en los
    /// cuatro carriles de un cuarteto (8 cada uno): el máximo sale con dos saltos de mariposa.
    Gelu,
    /// E2: `f16(acc + sesgo)` guardado en f16 (q, k y v).
    F16,
}

impl Epilogo {
    /// Los tres, en el orden del módulo.
    pub const TODOS: [Epilogo; 3] = [Epilogo::Sesgo, Epilogo::Gelu, Epilogo::F16];

    /// Nombre del punto de entrada.
    pub const fn nombre(self) -> &'static str {
        match self {
            Epilogo::Sesgo => "producto_q8_e0",
            Epilogo::Gelu => "producto_q8_e1",
            Epilogo::F16 => "producto_q8_e2",
        }
    }

    /// Bytes de cada valor de la salida.
    fn bytes(self) -> u32 {
        match self {
            Epilogo::Sesgo => 4,
            Epilogo::F16 => 2,
            Epilogo::Gelu => 1,
        }
    }
}

/// El epílogo ya construido dentro del núcleo: E1 lleva la dirección de la tabla de la GELU y la
/// de las escalas de su salida, así que no existe un E1 sin ellas.
enum Salida {
    F32,
    Gelu { tabla: Reg, escalas: Reg },
    F16,
}

/// Dónde escribe un hilo de E1 las escalas: la de su primera fila (`base`) y si es el carril que
/// las escribe (el primero de su cuarteto).
struct EscalasQ8 {
    base: Reg,
    primero: Reg,
}

impl Salida {
    /// Aplica el epílogo a los cuatro pares de columnas contiguas `(v0, v1)` de una fila del hilo
    /// (ya con el sesgo; el par `j` en las columnas `8j + 2t`) y los escribe desde `dir`. `fila` es
    /// la fila dentro de las del hilo (para la escala de E1, que trae `escalas`). Una sola
    /// función para los tres epílogos.
    fn escribir_fila(
        &self,
        k: &mut Nucleo,
        (dir, fila): (Reg, u32),
        pares: &[(Reg, Reg)],
        escalas: Option<&EscalasQ8>,
    ) {
        match *self {
            Salida::F32 => {
                for (j, (v0, v1)) in (0u32..).zip(pares) {
                    let desplazamiento = j * 8 * 4;
                    e!(
                        k,
                        "st.global.v2.f32 [{dir}+{desplazamiento}], {{{v0}, {v1}}}"
                    );
                }
            }
            Salida::Gelu { tabla, .. } => {
                // GELU de los 8 valores, máximo del bloque (los 4 carriles del cuarteto) y la
                // cuenta de `cuantizar_bloque`; cada par de enteros, en una palabra de 16 bits
                // (la columna izquierda en el byte bajo: el `as i8` de cada uno).
                let g: Vec<Reg> = pares
                    .iter()
                    .flat_map(|&(v0, v1)| [v0, v1])
                    .map(|v| gelu(k, v, tabla))
                    .collect();
                let propio = maximo_propio(k, &g);
                let max = maximo_entre(k, propio, &[1, 2]);
                let (enteros, escala) = q8_de_bloque(k, &g, max);
                for (j, [q0, q1]) in (0u32..).zip(enteros.as_chunks::<2>().0) {
                    let bajo = r!(k, "and.b32 {}, {q0}, 255");
                    let alto = r!(k, "shl.b32 {}, {q1}, 8");
                    let palabra = r!(k, "or.b32 {}, {bajo}, {alto}");
                    let desplazamiento = j * 8;
                    e!(k, "st.global.u16 [{dir}+{desplazamiento}], {palabra}");
                }
                if let Some(EscalasQ8 { base, primero }) = escalas {
                    let desplazamiento = fila * 4;
                    e!(
                        k,
                        "@{primero} st.global.f32 [{base}+{desplazamiento}], {escala}"
                    );
                }
            }
            Salida::F16 => {
                for (j, (v0, v1)) in (0u32..).zip(pares) {
                    // Las dos columnas en una palabra: la de la izquierda (dirección menor) en
                    // los 16 bits bajos.
                    let h0 = k.f32_a_f16(*v0);
                    let h1 = k.f32_a_f16(*v1);
                    let palabra = r!(k, "mov.b32 {}, {{{h0}, {h1}}}");
                    let desplazamiento = j * 8 * 2;
                    e!(k, "st.global.u32 [{dir}+{desplazamiento}], {palabra}");
                }
            }
        }
    }
}

/// Lado de la tesela de salida (filas y columnas por bloque de hilos): el emisor está construido
/// sobre este 128 (8 warps de 64 x 32), así que M y N deben ser múltiplos suyos y la rejilla es
/// `(N / TESELA, M / TESELA)`. Cambiarlo exige reescribir el núcleo, no solo esta constante.
pub const TESELA: usize = 128;

/// Zancada en bytes de cada fila de A o B en memoria compartida (32 datos + 16 de relleno):
/// elegida para que las lecturas de fragmentos de los 32 carriles caigan en bancos distintos.
const STR: u32 = 48;
/// Bytes de un búfer de A o de B (128 filas).
const BUF: u32 = 128 * STR;
/// Bytes de un búfer de escalas: 128 de X seguidas de 128 de W (juntarlas deja la escritura sin
/// rama: cada hilo escribe la suya).
const BUF_S: u32 = 256 * 4;

/// Construye el núcleo.
///
/// Parámetros, en este orden (es la firma que comprueba el anfitrión): `act` (int8 `[M][K]`),
/// `esc_act` (f32 `[K/32][M]`), `pesos` (int8 `[N][K]`), `esc_pesos` (f32 `[K/32][N]`), `sesgo`
/// (f32 `[N]`), `salida` (`[M][N]`, f32; en E2, f16; en E1, los enteros Q8_0), `m`, `n`, `k` y,
/// solo en E1, `tabla_gelu` (las 65 536 entradas de `TablasGpu::gelu`) y `esc_salida` (f32
/// `[N/32][M]`, las escalas Q8_0 de la salida). Nombre y firma no dependen de la variante: el
/// anfitrión no las distingue.
pub(super) fn nucleo(variante: Variante, epilogo: Epilogo) -> Nucleo {
    let mut k = Nucleo::nuevo(epilogo.nombre(), limites(variante));

    // ---- Parámetros ----
    let x = k.param_puntero("act");
    let xs = k.param_puntero("esc_act");
    let w = k.param_puntero("pesos");
    let ws = k.param_puntero("esc_pesos");
    let sesgo = k.param_puntero("sesgo");
    let y = k.param_puntero("salida");
    let m = k.param_u32("m");
    let n = k.param_u32("n");
    let kk = k.param_u32("k");
    let salida = match epilogo {
        Epilogo::Sesgo => Salida::F32,
        Epilogo::Gelu => Salida::Gelu {
            tabla: k.param_puntero("tabla_gelu"),
            escalas: k.param_puntero("esc_salida"),
        },
        Epilogo::F16 => Salida::F16,
    };

    // ---- Memoria compartida: dos búferes de A, de B y de escalas ----
    let sim_a = k.compartida("sA", 2 * BUF, 16);
    let sim_b = k.compartida("sB", 2 * BUF, 16);
    let sim_s = k.compartida("sS", 2 * BUF_S, 16);

    // ---- Índices: warp wm (2 filas de warps de 64) x wn (4 columnas de 32) ----
    let h = hilo(&mut k);
    let (tid, lane, warp) = (h.tid, h.lane, h.warp);
    let bx = r!(k, "mov.u32 {}, %ctaid.x");
    let by = r!(k, "mov.u32 {}, %ctaid.y");
    let n0 = r!(k, "shl.b32 {}, {bx}, 7");
    let m0 = r!(k, "shl.b32 {}, {by}, 7");
    let gq = r!(k, "shr.u32 {}, {lane}, 2"); // groupID de la PTX ISA
    let tq = r!(k, "and.b32 {}, {lane}, 3"); // threadID_in_group
    let wm = r!(k, "shr.u32 {}, {warp}, 2");
    let wn = r!(k, "and.b32 {}, {warp}, 3");
    let nkb = r!(k, "shr.s32 {}, {kk}, 5");

    // ---- Carga global: cada hilo trae 16 B de una fila de A y de B (fila tid/2, mitad tid&1) ----
    let lr = r!(k, "shr.u32 {}, {tid}, 1");
    let lh = r!(k, "and.b32 {}, {tid}, 1");
    let lh16 = r!(k, "shl.b32 {}, {lh}, 4");
    let lh16d = d!(k, "cvt.u64.u32 {}, {lh16}");
    let fa = r!(k, "add.s32 {}, {m0}, {lr}");
    let oa = d!(k, "mul.wide.s32 {}, {fa}, {kk}");
    let oa = d!(k, "add.s64 {}, {oa}, {lh16d}");
    let ga = d!(k, "add.s64 {}, {x}, {oa}");
    let fb = r!(k, "add.s32 {}, {n0}, {lr}");
    let ob = d!(k, "mul.wide.s32 {}, {fb}, {kk}");
    let ob = d!(k, "add.s64 {}, {ob}, {lh16d}");
    let gb = d!(k, "add.s64 {}, {w}, {ob}");
    // Escala: hilos 0..127 la de X (fila m0+tid), 128..255 la de W (fila n0+tid-128). Puntero y
    // zancada por bloque K se eligen una vez (en C++ era un `?:` en cada vuelta).
    let ps = p!(k, "setp.lt.u32 {}, {tid}, 128");
    let ix = r!(k, "add.s32 {}, {m0}, {tid}");
    let ox = d!(k, "mul.wide.s32 {}, {ix}, 4");
    let px = d!(k, "add.s64 {}, {xs}, {ox}");
    let iw = r!(k, "add.s32 {}, {n0}, {tid}");
    let iw = r!(k, "add.s32 {}, {iw}, -128");
    let ow = d!(k, "mul.wide.s32 {}, {iw}, 4");
    let pw = d!(k, "add.s64 {}, {ws}, {ow}");
    let gs = d!(k, "selp.b64 {}, {px}, {pw}, {ps}");
    let zx = d!(k, "mul.wide.s32 {}, {m}, 4");
    let zw = d!(k, "mul.wide.s32 {}, {n}, 4");
    let zs = d!(k, "selp.b64 {}, {zx}, {zw}, {ps}");

    // ---- Direcciones en memoria compartida (32 bits) ----
    let sa = k.direccion(&sim_a);
    let sb = k.direccion(&sim_b);
    let ss = k.direccion(&sim_s);
    let so = r!(k, "mad.lo.s32 {}, {lr}, 48, {lh16}");
    let sos = r!(k, "shl.b32 {}, {tid}, 2");

    // ---- Primer bloque K al búfer 0 ----
    let ra: [Reg; 4] = k.regs(Clase::B32);
    let rb: [Reg; 4] = k.regs(Clase::B32);
    let [rs] = k.regs::<1>(Clase::F32);
    e!(k, "ld.global.nc.v4.u32 {}, [{ga}]", v4(&ra));
    e!(k, "ld.global.nc.v4.u32 {}, [{gb}]", v4(&rb));
    e!(k, "ld.global.nc.f32 {rs}, [{gs}]");
    let qa = r!(k, "add.s32 {}, {sa}, {so}");
    e!(k, "st.shared.v4.u32 [{qa}], {}", v4(&ra));
    let qb = r!(k, "add.s32 {}, {sb}, {so}");
    e!(k, "st.shared.v4.u32 [{qb}], {}", v4(&rb));
    let qs = r!(k, "add.s32 {}, {ss}, {sos}");
    e!(k, "st.shared.f32 [{qs}], {rs}");
    e!(k, "bar.sync 0");

    // ---- Desplazamientos fijos de este hilo (reparto de los fragmentos m16n8k32 de la PTX ISA,
    // el mismo en las dos variantes) ----
    // Solo los fragmentos de `mma` empiezan a mitad de fila (bytes 4t..): `dp4a` lee filas enteras.
    let t4 = (variante == Variante::Tensores).then(|| r!(k, "shl.b32 {}, {tq}, 2"));
    let t2 = r!(k, "shl.b32 {}, {tq}, 1");
    let fwm = r!(k, "shl.b32 {}, {wm}, 6");
    let fwm = r!(k, "add.s32 {}, {fwm}, {gq}"); // wm*64 + g: primera fila de A (y de Y) del hilo
    let ofa = desplazamiento_fila(&mut k, fwm, t4);
    let osx = r!(k, "shl.b32 {}, {fwm}, 2");
    let fwn = r!(k, "shl.b32 {}, {wn}, 5");
    // Fila de B de la que parte el hilo: en tensores la del fragmento (wn*32 + g); en `dp4a` la
    // de su primera columna de Y (wn*32 + 2t), que es la que calcula entera.
    let (fila_b, cw) = match variante {
        Variante::Tensores => {
            let fwg = r!(k, "add.s32 {}, {fwn}, {gq}");
            (fwg, None)
        }
        Variante::Dp4a => {
            let cw = r!(k, "add.s32 {}, {fwn}, {t2}");
            (cw, Some(cw))
        }
    };
    let ofb = desplazamiento_fila(&mut k, fila_b, t4);
    // wn*32 + 2t: columna de Y del acumulador
    let cw = cw.unwrap_or_else(|| r!(k, "add.s32 {}, {fwn}, {t2}"));
    let osw = r!(k, "shl.b32 {}, {cw}, 2");
    let osw = r!(k, "add.s32 {}, {osw}, 512");

    // ---- Acumuladores acc[i][j][e] en f32 (64 por hilo) ----
    let acc: Vec<Reg> = (0..64).map(|_| k.const_f32(0.0)).collect();
    let cero = r!(k, "mov.u32 {}, 0");
    let kb = r!(k, "mov.u32 {}, 0");
    let bucle = k.etiqueta_nueva("bucle");
    let al_epilogo = k.etiqueta_nueva("epilogo");
    let sin_bloques = p!(k, "setp.lt.s32 {}, {nkb}, 1");
    e!(k, "@{sin_bloques} bra {al_epilogo}");

    // ---- Bucle sobre bloques K: precarga del siguiente, cálculo del actual, guarda, barrera ----
    k.poner(&bucle);
    let kb1 = r!(k, "add.s32 {}, {kb}, 1");
    let psig = p!(k, "setp.lt.s32 {}, {kb1}, {nkb}");
    e!(k, "add.s64 {ga}, {ga}, 32");
    e!(k, "add.s64 {gb}, {gb}, 32");
    e!(k, "add.s64 {gs}, {gs}, {zs}");
    e!(k, "@{psig} ld.global.nc.v4.u32 {}, [{ga}]", v4(&ra));
    e!(k, "@{psig} ld.global.nc.v4.u32 {}, [{gb}]", v4(&rb));
    e!(k, "@{psig} ld.global.nc.f32 {rs}, [{gs}]");
    let cur = r!(k, "and.b32 {}, {kb}, 1");
    let bab = r!(k, "mul.lo.s32 {}, {cur}, 6144");
    let bs = r!(k, "shl.b32 {}, {cur}, 10");
    let pa = r!(k, "add.s32 {}, {sa}, {bab}");
    let pa = r!(k, "add.s32 {}, {pa}, {ofa}");
    let pb = r!(k, "add.s32 {}, {sb}, {bab}");
    let pb = r!(k, "add.s32 {}, {pb}, {ofb}");
    let pss = r!(k, "add.s32 {}, {ss}, {bs}");
    let psx = r!(k, "add.s32 {}, {pss}, {osx}");
    let psw = r!(k, "add.s32 {}, {pss}, {osw}");
    // escalas: sx de las filas g y g+8 de cada i; sw de las columnas 2t y 2t+1 de cada j
    let sx: [Reg; 8] = k.regs(Clase::F32);
    let sw: [Reg; 8] = k.regs(Clase::F32);
    for i in 0..4 {
        e!(k, "ld.shared.f32 {}, [{psx}+{}]", sx[2 * i], i * 64);
        e!(
            k,
            "ld.shared.f32 {}, [{psx}+{}]",
            sx[2 * i + 1],
            i * 64 + 32
        );
    }
    for j in 0..4 {
        e!(
            k,
            "ld.shared.v2.f32 {{{}, {}}}, [{psw}+{}]",
            sw[2 * j],
            sw[2 * j + 1],
            j * 32
        );
    }
    let escalas = Escalas {
        sx: &sx,
        sw: &sw,
        acc: &acc,
    };
    match variante {
        Variante::Tensores => bloque_tensores(&mut k, (pa, pb), cero, &escalas),
        Variante::Dp4a => bloque_dp4a(&mut k, (pa, pb), cero, &escalas),
    }
    let nxt = r!(k, "xor.b32 {}, {cur}, 1");
    let nab = r!(k, "mul.lo.s32 {}, {nxt}, 6144");
    let ns = r!(k, "shl.b32 {}, {nxt}, 10");
    let qa = r!(k, "add.s32 {}, {sa}, {nab}");
    let qa = r!(k, "add.s32 {}, {qa}, {so}");
    e!(k, "@{psig} st.shared.v4.u32 [{qa}], {}", v4(&ra));
    let qb = r!(k, "add.s32 {}, {sb}, {nab}");
    let qb = r!(k, "add.s32 {}, {qb}, {so}");
    e!(k, "@{psig} st.shared.v4.u32 [{qb}], {}", v4(&rb));
    let qs = r!(k, "add.s32 {}, {ss}, {ns}");
    let qs = r!(k, "add.s32 {}, {qs}, {sos}");
    e!(k, "@{psig} st.shared.f32 [{qs}], {rs}");
    e!(k, "bar.sync 0");
    e!(k, "mov.u32 {kb}, {kb1}");
    e!(k, "@{psig} bra {bucle}");

    // ---- Epílogo: + sesgo y escritura de dos columnas por fila, con el epílogo del núcleo ----
    k.poner(&al_epilogo);
    let col = r!(k, "add.s32 {}, {n0}, {cw}");
    let fil = r!(k, "add.s32 {}, {m0}, {fwm}");
    let oc = d!(k, "mul.wide.s32 {}, {col}, 4");
    let pse = d!(k, "add.s64 {}, {sesgo}, {oc}");
    let bb: [Reg; 8] = k.regs(Clase::F32);
    for j in 0..4 {
        e!(
            k,
            "ld.global.nc.v2.f32 {{{}, {}}}, [{pse}+{}]",
            bb[2 * j],
            bb[2 * j + 1],
            j * 32
        );
    }
    let oy = d!(k, "mul.wide.s32 {}, {fil}, {n}");
    let cd = d!(k, "cvt.s64.s32 {}, {col}");
    let oy = d!(k, "add.s64 {}, {oy}, {cd}");
    let bytes = epilogo.bytes();
    let oy = d!(k, "mul.lo.s64 {}, {oy}, {bytes}");
    let py = d!(k, "add.s64 {}, {y}, {oy}");
    let zancada_y = d!(k, "mul.wide.s32 {}, {n}, {bytes}");
    // E1: la escala del bloque de la fila `fil` está en `esc_salida[(col / 32) * M + fil]` (el
    // bloque de las 32 columnas del warp; col - 2t es su primera) y la escribe el carril t = 0.
    let escalas = match salida {
        Salida::Gelu { escalas, .. } => {
            let bloque = r!(k, "shr.s32 {}, {col}, 5");
            let posicion = r!(k, "mad.lo.s32 {}, {bloque}, {m}, {fil}");
            let posicion = d!(k, "mul.wide.s32 {}, {posicion}, 4");
            let base = d!(k, "add.s64 {}, {escalas}, {posicion}");
            let primero = p!(k, "setp.eq.u32 {}, {tq}, 0");
            Some(EscalasQ8 { base, primero })
        }
        Salida::F32 | Salida::F16 => None,
    };
    for i in 0..4 {
        for hh in 0..2 {
            let filas = i * 16 + hh * 8;
            let o = d!(k, "mul.lo.s64 {}, {zancada_y}, {filas}");
            let pf = d!(k, "add.s64 {}, {py}, {o}");
            let pares: Vec<(Reg, Reg)> = (0..4)
                .map(|j| {
                    let (a0, a1) = (
                        acc[(i * 4 + j) * 4 + 2 * hh],
                        acc[(i * 4 + j) * 4 + 2 * hh + 1],
                    );
                    (k.suma_f32(bb[2 * j], a0), k.suma_f32(bb[2 * j + 1], a1))
                })
                .collect();
            salida.escribir_fila(&mut k, (pf, filas as u32), &pares, escalas.as_ref());
        }
    }
    e!(k, "ret");
    k
}

/// Límites de ocupación del núcleo: 256 hilos en las dos variantes; bloques por multiprocesador
/// según el bucle, porque lo que conviene es lo contrario en cada una (medido en ambas):
///
/// - Tensores, `.minnctapersm 2`: sin él ptxas usaba 134 registros por hilo, un solo bloque por
///   multiprocesador y salía un 29 % más lento (medida del prototipo); con él, 128 registros.
/// - `dp4a`, sin mínimo: ptxas adelanta las lecturas de la memoria compartida de los ocho `dp4a`
///   encadenados de cada salida y pide unos 200 registros por hilo, sea cual sea el orden de
///   lectura (una o dos columnas retenidas, palabras sueltas o `v4`: medido). Forzado a 128
///   derrama 200 B por hilo y tarda de 4,6 a 5,7 veces lo que tensores en una gráfica de
///   capacidad 8.9; con un bloque por multiprocesador y sin derrame, de 2,0 a 2,5 veces. 200
///   registros x 256 hilos caben en los 64 K de un multiprocesador desde Pascal.
fn limites(variante: Variante) -> Limites {
    Limites {
        max_hilos: 256,
        min_bloques_por_sm: match variante {
            Variante::Tensores => Some(2),
            Variante::Dp4a => None,
        },
    }
}

/// Desplazamiento en la memoria compartida del primer byte que lee el hilo en una fila de A o B:
/// `fila * STR`, más `4t` si lee fragmentos de `mma` (que empiezan a mitad de fila).
fn desplazamiento_fila(k: &mut Nucleo, fila: Reg, t4: Option<Reg>) -> Reg {
    match t4 {
        Some(t4) => r!(k, "mad.lo.s32 {}, {fila}, {STR}, {t4}"),
        None => r!(k, "mul.lo.s32 {}, {fila}, {STR}"),
    }
}

/// Lo que el bucle de cada variante necesita para acumular: escalas del bloque K actual y
/// acumuladores. Dueño único del paso `acc = fma(sx * sw, e, acc)`, así las dos variantes no
/// pueden divergir en él.
struct Escalas<'a> {
    /// `sx[2i + h]`: escala de X de la fila `16i + 8h` del hilo.
    sx: &'a [Reg; 8],
    /// `sw[2j + b]`: escala de W de la columna `8j + b` del hilo.
    sw: &'a [Reg; 8],
    /// `acc[(4i + j) * 4 + 2h + b]`: la salida de la fila `16i + 8h` y la columna `8j + b`.
    acc: &'a [Reg],
}

impl Escalas<'_> {
    /// Acumula el entero exacto `entero` del bloque en la salida `(i, j, q)`, con `q = 2h + b` (el
    /// orden de `c0..c3` del fragmento de `mma`). El producto de escalas y la acumulación van en
    /// dos instrucciones con `.rn` (mul y fma): es el contrato, `fma(sx*sw, e, acc)`, y no se deja
    /// a ptxas fundirlas.
    fn acumular(&self, k: &mut Nucleo, (i, j, q): (usize, usize, usize), entero: Reg) {
        let cf = k.s32_a_f32(entero);
        let es = k.mul_f32(self.sx[2 * i + q / 2], self.sw[2 * j + q % 2]);
        k.fma_acumular_f32(self.acc[(i * 4 + j) * 4 + q], es, cf);
    }
}

/// Bloque K con tensores: `pa`/`pb` apuntan al fragmento de este hilo (fila g, bytes 4t..) en el
/// búfer actual; `cero` es el acumulador de entrada del `mma` (el entero se pide aislado).
fn bloque_tensores(k: &mut Nucleo, (pa, pb): (Reg, Reg), cero: Reg, escalas: &Escalas) {
    // fragmentos de B: k = 4t..4t+3 (b0) y 16+4t.. (b1), columna g
    let b0: [Reg; 4] = k.regs(Clase::B32);
    let b1: [Reg; 4] = k.regs(Clase::B32);
    for j in 0..4 {
        e!(k, "ld.shared.u32 {}, [{pb}+{}]", b0[j], j as u32 * 8 * STR);
        e!(
            k,
            "ld.shared.u32 {}, [{pb}+{}]",
            b1[j],
            j as u32 * 8 * STR + 16
        );
    }
    for i in 0..4 {
        // fragmento de A: a0 fila g, a1 fila g+8, a2/a3 igual con k+16
        let af: [Reg; 4] = k.regs(Clase::B32);
        let base = i as u32 * 16 * STR;
        for (q, o) in [0, 8 * STR, 16, 8 * STR + 16].into_iter().enumerate() {
            e!(k, "ld.shared.u32 {}, [{pa}+{}]", af[q], base + o);
        }
        for j in 0..4 {
            let c: [Reg; 4] = k.regs(Clase::B32);
            e!(k, "mma.sync.aligned.m16n8k32.row.col.s32.s8.s8.s32 {}, {}, {{{}, {}}}, {{{cero}, {cero}, {cero}, {cero}}}", v4(&c), v4(&af), b0[j], b1[j]);
            // c0 (g,2t) c1 (g,2t+1) c2 (g+8,2t) c3 (g+8,2t+1): entero exacto del bloque.
            for (q, ce) in c.into_iter().enumerate() {
                escalas.acumular(k, (i, j, q), ce);
            }
        }
    }
}

/// Bloque K con `dp4a` (N1b): las MISMAS 64 salidas por hilo que en tensores (filas g + 16i + 8h,
/// columnas 2t + 8j + b), cada una con su entero exacto de ocho `dp4a` encadenados (4 bytes cada
/// uno, en el orden de k). `pa` apunta a la fila g de A y `pb` a la fila 2t de B, en el búfer
/// actual.
///
/// Orden: se retienen las dos columnas de un `j` (16 palabras, dos `v4` cada una) y se recorren
/// las ocho filas de A, también en dos `v4`: 80 lecturas de memoria compartida por bloque K, la
/// mitad que reteniendo una sola columna (que no gastaba menos registros: ver [`limites`]). Sin
/// conflictos de banco: los ocho `g` de un warp leen filas de A a 12 palabras de distancia y los
/// cuatro `t`, filas de B a 24; los carriles que comparten fila leen la misma dirección (difusión).
fn bloque_dp4a(k: &mut Nucleo, (pa, pb): (Reg, Reg), cero: Reg, escalas: &Escalas) {
    for j in 0..4 {
        let cols: [[[Reg; 4]; 2]; 2] = [
            [k.regs(Clase::B32), k.regs(Clase::B32)],
            [k.regs(Clase::B32), k.regs(Clase::B32)],
        ];
        for (b, col) in cols.iter().enumerate() {
            // Columna 8j + b (relativa a 2t): sus 32 bytes en dos `v4`.
            let base = (j as u32 * 8 + b as u32) * STR;
            e!(k, "ld.shared.v4.u32 {}, [{pb}+{}]", v4(&col[0]), base);
            e!(k, "ld.shared.v4.u32 {}, [{pb}+{}]", v4(&col[1]), base + 16);
        }
        for i in 0..4 {
            for h in 0..2 {
                let fila: [[Reg; 4]; 2] = [k.regs(Clase::B32), k.regs(Clase::B32)];
                let base = (i as u32 * 16 + h as u32 * 8) * STR;
                e!(k, "ld.shared.v4.u32 {}, [{pa}+{}]", v4(&fila[0]), base);
                e!(k, "ld.shared.v4.u32 {}, [{pa}+{}]", v4(&fila[1]), base + 16);
                for (b, col) in cols.iter().enumerate() {
                    let entero = r!(k, "mov.u32 {}, {cero}");
                    for (pa4, pb4) in fila.iter().flatten().zip(col.iter().flatten()) {
                        e!(k, "dp4a.s32.s32 {entero}, {pa4}, {pb4}, {entero}");
                    }
                    escalas.acumular(k, (i, j, 2 * h + b), entero);
                }
            }
        }
    }
}
