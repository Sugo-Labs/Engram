//! N4: atención sin máscara por parejas (`atencion`), réplica bit a bit de `atencion::cabeza` (el
//! dueño de la receta) con el camino vectorial del procesador (`nucleos/x86.rs`), que es el que
//! usa el reranker:
//!
//! - Puntuación `s = punto(q, k) * escala`: producto escalar con 8 sumas parciales (la parcial `l`
//!   acumula con `fma`, arrancando en `+0`, los productos `l, l + 8, l + 16...` en orden) y la
//!   reducción `((p0 + p4) + (p1 + p5)) + ((p2 + p6) + (p3 + p7))` de `x86::punto_f32`. Su `+ resto`
//!   final no se emite: con 64 valores el resto es la suma vacía (`-0`), y sumar `-0` no cambia
//!   ningún real (ni el signo de un `+0`). La escala la da su dueño
//!   (`atencion::escala_puntuacion`).
//! - Softmax en línea, clave a clave y en orden: si `s > m` (comparación ordenada: un NaN no sube),
//!   `ms = exp_f32(m - s)`, `m = s` y `o = red(o * ms)`; si no, `vs = exp_f32(s - m)`. Después
//!   `o = red(fma(v, vs, o))` y `suma = suma * ms + vs` (dos redondeos, sin `fma`). `red` es la ida
//!   y vuelta por f16 de `x86::mad_f16`, solo si la pareja emula el acumulador f16 de ggml.
//! - Al final `o * (1 / suma)`, o `o * 0` si `suma == 0`.
//!
//! Disposición: un hilo por (pareja, cabeza, consulta) con su consulta y sus 64 acumuladores en
//! registros. Un bloque reúne hasta 128 consultas de la misma pareja y cabeza, que recorren las
//! claves al mismo paso leyendo K y V (convertidas a f32) de memoria compartida por teselas de 32
//! claves: todos los hilos leen la misma dirección a la vez (difusión, sin conflictos de banco) y
//! cualquier longitud cabe. La emulación f16 se decide por pareja y es uniforme en el bloque: el
//! recorrido de claves se emite dos veces (con y sin `red`) y una rama elige.
//!
//! Requisitos que valida el anfitrión (`gpu/atencion.rs`): cabezas de `D_CAB` valores, tantas de
//! clave/valor como de consulta, y la tabla de parejas coherente con `qkv` y con la salida.
//! Rejilla: `(teselas de consultas, cabezas, parejas)`; bloque: `HILOS` hilos.

use super::comun::{exp_f32, hilo, redondear_f16, v4};
use super::emisor::{d, e, p, r, Clase, Etiqueta, Limites, Nucleo, Reg};
use crate::inferencia::atencion::escala_puntuacion;

/// Nombre del punto de entrada.
pub const NOMBRE: &str = "atencion";

/// Hilos por bloque, uno por consulta: un bloque calcula hasta 128 consultas de una cabeza.
pub const HILOS: u32 = 128;

/// Valores por cabeza: el núcleo tiene los 64 acumuladores y la consulta en registros, así que el
/// ancho es parte de su forma, no un parámetro.
pub const D_CAB: usize = 64;

/// Palabras `u32` de cada pareja en la tabla.
pub const PALABRAS_PAREJA: usize = 6;

/// Posición de cada campo en las palabras de una pareja: el ÚNICO sitio que fija el orden, que
/// usan el núcleo al leer y [`pareja`] al escribir.
const CAMPO_INICIO: u32 = 0;
const CAMPO_N: u32 = 1;
const CAMPO_C0: u32 = 2;
const CAMPO_C1: u32 = 3;
const CAMPO_EMULAR: u32 = 4;
const CAMPO_FILA_SALIDA: u32 = 5;

/// Claves por tesela de K y de V en memoria compartida.
const CLAVES_TESELA: u32 = 32;

/// Bytes de una fila de K o de V en memoria compartida (64 f32).
const BYTES_FILA: u32 = D_CAB as u32 * 4;

/// Bytes de una tesela (de K o de V): 8 KB, 16 KB las dos.
const BYTES_TESELA: u32 = CLAVES_TESELA * BYTES_FILA;

/// Bytes de una cabeza en f16 dentro de una fila de `qkv`.
const BYTES_CABEZA_F16: u32 = D_CAB as u32 * 2;

/// Palabras de una pareja en el orden que lee el núcleo: primera fila de `qkv`, tokens `n`,
/// consultas `(c0, c1)`, emulación del acumulador f16 y fila de la salida donde va la consulta
/// `c0`.
pub fn pareja(
    inicio: u32,
    n: u32,
    (c0, c1): (u32, u32),
    emular: bool,
    fila_salida: u32,
) -> [u32; PALABRAS_PAREJA] {
    let mut w = [0u32; PALABRAS_PAREJA];
    for (campo, valor) in [
        (CAMPO_INICIO, inicio),
        (CAMPO_N, n),
        (CAMPO_C0, c0),
        (CAMPO_C1, c1),
        (CAMPO_EMULAR, u32::from(emular)),
        (CAMPO_FILA_SALIDA, fila_salida),
    ] {
        if let Some(p) = w.get_mut(campo as usize) {
            *p = valor;
        }
    }
    w
}

/// Registros que viven durante todo el recorrido de claves de un hilo.
struct Estado {
    /// La consulta, en f32 (exacta: viene de f16).
    q: Vec<Reg>,
    /// Los 64 acumuladores de V.
    o: Vec<Reg>,
    /// Máximo corriente de las puntuaciones.
    m: Reg,
    /// Suma corriente de los pesos.
    suma: Reg,
    /// `escala_puntuacion(D_CAB)`.
    escala: Reg,
    /// Dirección global de la tabla de la exponencial.
    tabla_exp: Reg,
}

/// Construye el núcleo.
///
/// Parámetros, en este orden (es la firma que comprueba el anfitrión): `qkv` (f16 `[filas][3 ·
/// cabezas · 64]`: q, k y v de cada fila, una tras otra), `parejas` (u32 `[parejas][6]`, ver
/// [`pareja`]), `salida` (f32 `[filas de salida][cabezas · 64]`), `tabla_exp` (las 256 entradas de
/// `TablasGpu::exp`) y `cabezas`.
pub(super) fn nucleo() -> Nucleo {
    let mut k = Nucleo::nuevo(
        NOMBRE,
        Limites {
            max_hilos: HILOS,
            min_bloques_por_sm: None,
        },
    );
    let qkv = k.param_puntero("qkv");
    let parejas = k.param_puntero("parejas");
    let salida = k.param_puntero("salida");
    let tabla_exp = k.param_puntero("tabla_exp");
    let cabezas = k.param_u32("cabezas");
    let sim_k = k.compartida("teselaK", BYTES_TESELA, 16);
    let sim_v = k.compartida("teselaV", BYTES_TESELA, 16);

    // ---- Pareja, cabeza y consultas de este bloque; el bloque sin consultas sale entero (antes de
    // cualquier barrera) ----
    let tid = hilo(&mut k).tid;
    let tesela = r!(k, "mov.u32 {}, %ctaid.x");
    let cabeza = r!(k, "mov.u32 {}, %ctaid.y");
    let indice = r!(k, "mov.u32 {}, %ctaid.z");
    let bytes_pareja = PALABRAS_PAREJA as u32 * 4;
    let o = d!(k, "mul.wide.u32 {}, {indice}, {bytes_pareja}");
    let pp = d!(k, "add.s64 {}, {parejas}, {o}");
    let campo = |k: &mut Nucleo, c: u32| {
        let desplazamiento = c * 4;
        r!(k, "ld.global.nc.u32 {}, [{pp}+{desplazamiento}]")
    };
    let inicio = campo(&mut k, CAMPO_INICIO);
    let n = campo(&mut k, CAMPO_N);
    let c0 = campo(&mut k, CAMPO_C0);
    let c1 = campo(&mut k, CAMPO_C1);
    let emular = campo(&mut k, CAMPO_EMULAR);
    let fila_salida = campo(&mut k, CAMPO_FILA_SALIDA);
    let primera = r!(k, "mad.lo.u32 {}, {tesela}, {HILOS}, {c0}");
    let fin = k.etiqueta_nueva("fin");
    let vacio = p!(k, "setp.ge.u32 {}, {primera}, {c1}");
    e!(k, "@{vacio} bra {fin}");
    let i = r!(k, "add.u32 {}, {primera}, {tid}");
    let activo = p!(k, "setp.lt.u32 {}, {i}, {c1}");
    let emula = p!(k, "setp.ne.u32 {}, {emular}, 0");

    // ---- Geometría de qkv: zancada de fila y desplazamiento de la cabeza (bytes) ----
    let zancada = r!(k, "mul.lo.u32 {}, {cabezas}, 384");
    let bytes_parte = r!(k, "mul.lo.u32 {}, {cabezas}, {BYTES_CABEZA_F16}");
    let o_cabeza = r!(k, "mul.lo.u32 {}, {cabeza}, {BYTES_CABEZA_F16}");

    // ---- La consulta de este hilo (los inactivos la dejan a 0 sin leer) ----
    let fila_q = r!(k, "add.u32 {}, {inicio}, {i}");
    let o = d!(k, "mul.wide.u32 {}, {fila_q}, {zancada}");
    let oc = d!(k, "cvt.u64.u32 {}, {o_cabeza}");
    let o = d!(k, "add.s64 {}, {o}, {oc}");
    let pq = d!(k, "add.s64 {}, {qkv}, {o}");
    let palabras: Vec<Reg> = (0..D_CAB / 2).map(|_| r!(k, "mov.b32 {}, 0")).collect();
    for (c, grupo) in palabras.as_chunks::<4>().0.iter().enumerate() {
        let desplazamiento = c * 16;
        e!(
            k,
            "@{activo} ld.global.nc.v4.b32 {}, [{pq}+{desplazamiento}]",
            v4(grupo)
        );
    }
    let q = de_f16(&mut k, &palabras);

    // ---- Estado inicial: o = 0, m = -inf, suma = 0 ----
    let estado = Estado {
        q,
        o: (0..D_CAB).map(|_| k.const_f32(0.0)).collect(),
        m: k.const_f32(f32::NEG_INFINITY),
        suma: k.const_f32(0.0),
        escala: k.const_f32(escala_puntuacion(D_CAB)),
        tabla_exp,
    };

    // ---- Reparto de la carga de una tesela: cada hilo trae 16 B (8 f16) de K y de V de dos
    // claves: la `tid / 8` y la `tid / 8 + 16`, parte `tid % 8` ----
    let base_k = k.direccion(&sim_k);
    let base_v = k.direccion(&sim_v);
    let clave0 = r!(k, "shr.u32 {}, {tid}, 3");
    let parte = r!(k, "and.b32 {}, {tid}, 7");
    let o_parte = r!(k, "shl.b32 {}, {parte}, 4");
    let o_k = r!(k, "add.u32 {}, {bytes_parte}, {o_cabeza}");
    let o_k = r!(k, "add.u32 {}, {o_k}, {o_parte}");
    let o_k = d!(k, "cvt.u64.u32 {}, {o_k}");
    let o_v = d!(k, "cvt.u64.u32 {}, {bytes_parte}");
    let o_escritura = r!(k, "shl.b32 {}, {parte}, 5");
    let carga: [(Reg, Reg, Reg); 2] = std::array::from_fn(|t| {
        let desplazamiento = t as u32 * 16;
        let clave = r!(k, "add.u32 {}, {clave0}, {desplazamiento}");
        let escritura = r!(k, "mad.lo.u32 {}, {clave}, {BYTES_FILA}, {o_escritura}");
        let escribir_k = r!(k, "add.u32 {}, {base_k}, {escritura}");
        let escribir_v = r!(k, "add.u32 {}, {base_v}, {escritura}");
        (clave, escribir_k, escribir_v)
    });

    // ---- Bucle de teselas de claves ----
    let j0 = r!(k, "mov.u32 {}, 0");
    let teselas = k.etiqueta_nueva("teselas");
    k.poner(&teselas);
    let quedan = r!(k, "sub.u32 {}, {n}, {j0}");
    let cuenta = r!(k, "min.u32 {}, {quedan}, {CLAVES_TESELA}");
    let fila0 = r!(k, "add.u32 {}, {inicio}, {j0}");
    for (clave, escribir_k, escribir_v) in carga {
        let valida = p!(k, "setp.lt.u32 {}, {clave}, {cuenta}");
        let fila = r!(k, "add.u32 {}, {fila0}, {clave}");
        let o = d!(k, "mul.wide.u32 {}, {fila}, {zancada}");
        let o = d!(k, "add.s64 {}, {o}, {o_k}");
        let pk = d!(k, "add.s64 {}, {qkv}, {o}");
        let pv = d!(k, "add.s64 {}, {pk}, {o_v}");
        for (origen, destino) in [(pk, escribir_k), (pv, escribir_v)] {
            let crudo: [Reg; 4] = k.regs(Clase::B32);
            e!(
                k,
                "@{valida} ld.global.nc.v4.b32 {}, [{origen}]",
                v4(&crudo)
            );
            let reales = de_f16(&mut k, &crudo);
            for (mitad, grupo) in reales.as_chunks::<4>().0.iter().enumerate() {
                let desplazamiento = mitad * 16;
                e!(
                    k,
                    "@{valida} st.shared.v4.f32 [{destino}+{desplazamiento}], {}",
                    v4(grupo)
                );
            }
        }
    }
    e!(k, "bar.sync 0");
    let tras = k.etiqueta_nueva("tras_claves");
    e!(k, "@!{activo} bra {tras}");
    let con_f16 = k.etiqueta_nueva("claves_f16");
    e!(k, "@{emula} bra {con_f16}");
    recorrer_claves(&mut k, &estado, false, (base_k, base_v), cuenta, &tras);
    k.poner(&con_f16);
    recorrer_claves(&mut k, &estado, true, (base_k, base_v), cuenta, &tras);
    k.poner(&tras);
    e!(k, "bar.sync 0");
    e!(k, "add.u32 {j0}, {j0}, {CLAVES_TESELA}");
    let sigue = p!(k, "setp.lt.u32 {}, {j0}, {n}");
    e!(k, "@{sigue} bra {teselas}");

    // ---- o * (1 / suma), o * 0 si suma == 0, a la fila de salida de la consulta ----
    let suma = estado.suma;
    let es_cero = p!(k, "setp.eq.f32 {}, {suma}, 0f00000000");
    let uno = k.const_f32(1.0);
    let inversa = k.div_f32(uno, suma);
    let cero = k.const_f32(0.0);
    let inversa = k.elegir_f32(es_cero, cero, inversa);
    let relativa = r!(k, "sub.u32 {}, {i}, {c0}");
    let fila = r!(k, "add.u32 {}, {fila_salida}, {relativa}");
    let ancho = r!(k, "shl.b32 {}, {cabezas}, 6");
    let o = d!(k, "mul.wide.u32 {}, {fila}, {ancho}");
    let columna = r!(k, "shl.b32 {}, {cabeza}, 6");
    let columna = d!(k, "cvt.u64.u32 {}, {columna}");
    let o = d!(k, "add.s64 {}, {o}, {columna}");
    let o = d!(k, "shl.b64 {}, {o}, 2");
    let ps = d!(k, "add.s64 {}, {salida}, {o}");
    let resultado: Vec<Reg> = estado.o.iter().map(|a| k.mul_f32(*a, inversa)).collect();
    for (c, grupo) in resultado.as_chunks::<4>().0.iter().enumerate() {
        let desplazamiento = c * 16;
        e!(
            k,
            "@{activo} st.global.v4.f32 [{ps}+{desplazamiento}], {}",
            v4(grupo)
        );
    }

    k.poner(&fin);
    e!(k, "ret");
    k
}

/// Desempaqueta palabras de dos f16 (el de la dirección baja en los 16 bits bajos) a f32, en orden
/// de memoria. La conversión es exacta.
fn de_f16(k: &mut Nucleo, palabras: &[Reg]) -> Vec<Reg> {
    let mut reales = Vec::with_capacity(palabras.len() * 2);
    for w in palabras {
        let [bajo, alto] = k.regs::<2>(Clase::B16);
        e!(k, "mov.b32 {{{bajo}, {alto}}}, {w}");
        reales.push(k.f16_a_f32(bajo));
        reales.push(k.f16_a_f32(alto));
    }
    reales
}

/// Emite el recorrido de las `cuenta` claves de la tesela (`cuenta >= 1`), con o sin la ida y vuelta
/// por f16 del acumulador, y salta a `salida` al terminar.
fn recorrer_claves(
    k: &mut Nucleo,
    estado: &Estado,
    emular: bool,
    (base_k, base_v): (Reg, Reg),
    cuenta: Reg,
    salida: &Etiqueta,
) {
    let pk = r!(k, "mov.u32 {}, {base_k}");
    let pv = r!(k, "mov.u32 {}, {base_v}");
    let j = r!(k, "mov.u32 {}, 0");
    let bucle = k.etiqueta_nueva("claves");
    k.poner(&bucle);
    clave(k, estado, emular, pk, pv);
    e!(k, "add.u32 {pk}, {pk}, {BYTES_FILA}");
    e!(k, "add.u32 {pv}, {pv}, {BYTES_FILA}");
    e!(k, "add.u32 {j}, {j}, 1");
    let sigue = p!(k, "setp.lt.u32 {}, {j}, {cuenta}");
    e!(k, "@{sigue} bra {bucle}");
    e!(k, "bra {salida}");
}

/// Un paso de la softmax en línea con la clave de `pk` y el valor de `pv` (direcciones
/// compartidas): la secuencia exacta de `atencion::cabeza` con `punto_f32` y `mad_f16` del camino
/// vectorial.
fn clave(k: &mut Nucleo, estado: &Estado, emular: bool, pk: Reg, pv: Reg) {
    let Estado {
        q,
        o,
        m,
        suma,
        escala,
        tabla_exp,
    } = estado;
    let (m, suma) = (*m, *suma);

    // s = punto_f32(q, k) * escala: la parcial `l` acumula los productos l, l+8, l+16... en orden.
    let parciales: Vec<Reg> = (0..8).map(|_| k.const_f32(0.0)).collect();
    for c in 0..D_CAB / 4 {
        let kv: [Reg; 4] = k.regs(Clase::F32);
        let desplazamiento = c * 16;
        e!(k, "ld.shared.v4.f32 {}, [{pk}+{desplazamiento}]", v4(&kv));
        for (t, kt) in kv.iter().enumerate() {
            let indice = c * 4 + t;
            k.fma_acumular_f32(parciales[indice % 8], q[indice], *kt);
        }
    }
    let p = &parciales;
    let a = k.suma_f32(p[0], p[4]);
    let b = k.suma_f32(p[1], p[5]);
    let ab = k.suma_f32(a, b);
    let c = k.suma_f32(p[2], p[6]);
    let d = k.suma_f32(p[3], p[7]);
    let cd = k.suma_f32(c, d);
    let punto = k.suma_f32(ab, cd);
    let s = k.mul_f32(punto, *escala);

    // Si sube el máximo, ms = exp(m - s) y vs = 1; si no, ms = 1 y vs = exp(s - m). Una sola
    // exponencial por clave, como el dueño.
    let sube = p!(k, "setp.gt.f32 {}, {s}, {m}");
    let baja = k.resta_f32(m, s);
    let resto = k.resta_f32(s, m);
    let argumento = k.elegir_f32(sube, baja, resto);
    let ex = exp_f32(k, argumento, *tabla_exp);
    let uno = k.const_f32(1.0);
    let ms = k.elegir_f32(sube, ex, uno);
    let vs = k.elegir_f32(sube, uno, ex);
    let sin_reescala = k.etiqueta_nueva("sin_reescala");
    e!(k, "@!{sube} bra {sin_reescala}");
    e!(k, "mov.f32 {m}, {s}");
    for a in o {
        let t = k.mul_f32(*a, ms);
        let t = if emular { redondear_f16(k, t) } else { t };
        e!(k, "mov.f32 {a}, {t}");
    }
    k.poner(&sin_reescala);

    // o = red(fma(v, vs, o)).
    for c in 0..D_CAB / 4 {
        let vv: [Reg; 4] = k.regs(Clase::F32);
        let desplazamiento = c * 16;
        e!(k, "ld.shared.v4.f32 {}, [{pv}+{desplazamiento}]", v4(&vv));
        for (t, vt) in vv.iter().enumerate() {
            let a = o[c * 4 + t];
            k.fma_acumular_f32(a, *vt, vs);
            if emular {
                let t = redondear_f16(k, a);
                e!(k, "mov.f32 {a}, {t}");
            }
        }
    }

    // suma = suma * ms + vs, dos redondeos.
    let t = k.mul_f32(suma, ms);
    let t = k.suma_f32(t, vs);
    e!(k, "mov.f32 {suma}, {t}");
}
