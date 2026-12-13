//! Piezas del emisor que comparten varios núcleos: la identificación del hilo y las piezas
//! numéricas (N6 de la especificación), que son RÉPLICAS bit a bit de su dueño en el procesador:
//!
//! - [`redondear_f16`], réplica de `cuantizacion::redondear_f16`.
//! - [`gelu`], réplica de `operaciones::gelu` (umbrales y tabla del dueño).
//! - [`exp_f32`], réplica de `matematicas::exp_f32` (constantes y tabla del dueño), con la vía
//!   rápida en f32 de `exp_rapida.rs` delante.
//!
//! Ninguna constante se escribe aquí a mano: se leen de su dueño y el emisor las pone en el
//! texto por sus bits (`hex_f32`, `hex_f64`); las tablas las sube `gpu/tablas.rs` desde el mismo
//! dueño. Lo que sí se escribe dos veces es la SECUENCIA de operaciones (inevitable: una es Rust
//! y la otra PTX), y por eso cada pieza sigue a su dueño paso a paso y la prueba de las 2^32
//! entradas en la gráfica (`gpu/pruebas_piezas.rs`) exige los mismos bits en todo valor no NaN.
//!
//! - [`maximo_propio`], [`maximo_entre`] y [`q8_de_bloque`]: la cuenta de
//!   `cuantizacion::cuantizar_bloque` repartida entre carriles (el máximo, exacto en cualquier
//!   orden, y la escala y los enteros del bloque).
//!
//! El redondeo a f16 lo usan la cuantización, la atención y el epílogo E2 del producto; la
//! exponencial, la atención; GELU y la cuantización por bloques, el epílogo E1 (y esta, el núcleo
//! de cuantizar).

use super::emisor::{d, e, p, r, Clase, Nucleo, Reg};
use super::exp_rapida;
use super::reales::hex_f32;
use crate::inferencia::cuantizacion::Q8_MAXIMO;
use crate::inferencia::matematicas::exponencial::{
    C2, C3, C4, CERO_F32_HASTA, DESPLAZAMIENTO, INFINITO_F32_DESDE, LIMITE_ACOTADO, MASCARA, PASO,
    PASO_ALTO, PASO_BAJO, PUNTOS_POR_UNIDAD, REDONDEO_MAGICO,
};
use crate::inferencia::operaciones::{GELU_CERO_HASTA, GELU_IDENTIDAD_DESDE};

/// Identificación del hilo dentro del bloque.
pub(super) struct Hilo {
    pub(super) tid: Reg,
    /// Carril dentro del warp (0..31).
    pub(super) lane: Reg,
    /// Número de warp dentro del bloque.
    pub(super) warp: Reg,
}

/// Lee `%tid.x` y deriva carril y warp. Los núcleos reparten el trabajo por warp y por carril
/// (los fragmentos de `mma` y las reducciones se definen así), de ahí que sea común.
pub(super) fn hilo(k: &mut Nucleo) -> Hilo {
    let tid = r!(k, "mov.u32 {}, %tid.x");
    let lane = r!(k, "and.b32 {}, {tid}, 31");
    let warp = r!(k, "shr.u32 {}, {tid}, 5");
    Hilo { tid, lane, warp }
}

/// Operando vectorial de cuatro registros (`{a, b, c, d}`) para cargas y escrituras `.v4`.
pub(super) fn v4(r: &[Reg; 4]) -> String {
    format!("{{{}, {}, {}, {}}}", r[0], r[1], r[2], r[3])
}

/// Máximo de `x` entre los carriles que separan los `saltos` de mariposa (`[16, 8, 4, 2, 1]`: los
/// 32 del warp; `[1, 2]`: los cuatro de un cuarteto), en todos ellos.
///
/// Exacto e independiente del orden SOLO si ningún carril trae NaN (el máximo de reales es exacto
/// y conmutativo; con un NaN, `max.f32` lo descarta y el resultado dependería de con quién se
/// cruza): quien llama arranca cada carril con [`maximo_propio`], que ya no puede ser NaN. Exige
/// los 32 carriles activos (máscara completa), así que no se llama dentro de una rama divergente.
pub(super) fn maximo_entre(k: &mut Nucleo, x: Reg, saltos: &[u32]) -> Reg {
    let mut m = x;
    for salto in saltos {
        let otro = k.reg(Clase::F32);
        e!(k, "shfl.sync.bfly.b32 {otro}, {m}, {salto}, 31, 0xffffffff");
        m = k.max_f32(m, otro);
    }
    m
}

/// Paso 1 de `cuantizar_bloque` en un carril: `fold(0, max(m, |v|))` sobre sus `valores` (los NaN
/// no cuentan: `max.f32` devuelve el otro). El máximo del bloque es el de estos máximos entre los
/// carriles que lo reparten ([`maximo_entre`]): exacto en cualquier orden.
pub(super) fn maximo_propio(k: &mut Nucleo, valores: &[Reg]) -> Reg {
    let mut m = k.const_f32(0.0);
    for v in valores {
        let absoluto = k.abs_f32(*v);
        m = k.max_f32(m, absoluto);
    }
    m
}

/// Pasos 2 a 4 de `cuantizacion::cuantizar_bloque` con el `max` del bloque ya reunido: `id =
/// Q8_MAXIMO / max` (0 si `max == 0`; nunca es NaN), por cada valor `(v * id)` al entero par
/// (`cvt.rni.s32.f32`: satura y da 0 con NaN, como el `as i32`; quien guarde el byte bajo hace el
/// `as i8`), y la escala `redondear_f16(max / Q8_MAXIMO)`. Devuelve los enteros (en `.b32`) y la
/// escala.
pub(super) fn q8_de_bloque(k: &mut Nucleo, valores: &[Reg], max: Reg) -> (Vec<Reg>, Reg) {
    let cero = k.const_f32(0.0);
    let q8 = k.const_f32(Q8_MAXIMO);
    let cociente = k.div_f32(q8, max);
    let max_cero = p!(k, "setp.eq.f32 {}, {max}, {cero}");
    let id = k.elegir_f32(max_cero, cero, cociente);
    let enteros = valores
        .iter()
        .map(|v| {
            let escalado = k.mul_f32(*v, id);
            k.f32_a_s32_par(escalado)
        })
        .collect();
    let cociente = k.div_f32(max, q8);
    (enteros, redondear_f16(k, cociente))
}

/// `redondear_f16`: ida a f16 al más cercano con empates al par y vuelta, que es exacta. La
/// conversión de la gráfica hace lo mismo que la instrucción F16C que emula el procesador, también
/// en subnormales y en la saturación a infinito (comprobado con las 2^32 entradas).
pub(super) fn redondear_f16(k: &mut Nucleo, x: Reg) -> Reg {
    let h = k.f32_a_f16(x);
    k.f16_a_f32(h)
}

/// `gelu` de ggml: `0` si `x <= GELU_CERO_HASTA`, `x` si `x >= GELU_IDENTIDAD_DESDE` y, si no,
/// la entrada de la tabla indexada por los bits del f16 de `x`. `tabla` es la dirección global
/// de las 65 536 entradas f32 (`TablasGpu::gelu`).
///
/// Sin ramas: la consulta se hace siempre (el índice es un u16, nunca se sale de la tabla) y los
/// umbrales eligen después. Un NaN no cumple ningún umbral y cae en una entrada NaN de la tabla,
/// como en el procesador.
pub(super) fn gelu(k: &mut Nucleo, x: Reg, tabla: Reg) -> Reg {
    let h = k.f32_a_f16(x);
    let indice = r!(k, "cvt.u32.u16 {}, {h}");
    let desplazamiento = d!(k, "mul.wide.u32 {}, {indice}, 4");
    let direccion = d!(k, "add.s64 {}, {tabla}, {desplazamiento}");
    let de_tabla = k.reg(Clase::F32);
    e!(k, "ld.global.nc.f32 {de_tabla}, [{direccion}]");
    let cero_hasta = hex_f32(GELU_CERO_HASTA);
    let identidad_desde = hex_f32(GELU_IDENTIDAD_DESDE);
    let es_cero = p!(k, "setp.le.f32 {}, {x}, {cero_hasta}");
    let es_identidad = p!(k, "setp.ge.f32 {}, {x}, {identidad_desde}");
    let y = k.elegir_f32(es_identidad, x, de_tabla);
    let cero = k.const_f32(0.0);
    k.elegir_f32(es_cero, cero, y)
}

/// `exp_f32`: primero la vía rápida en f32 (`exp_rapida`, paso 18), que decide los bits cuando
/// puede demostrar que coinciden con los del dueño, y si no la réplica en f64 de
/// [`exp_f32_doble`]. Los dos caminos dan los mismos bits; la rama solo cambia el coste. `tabla`
/// es la dirección del búfer de la exponencial (`TablasGpu::exp`, disposición en
/// `exp_rapida::tabla`).
pub(super) fn exp_f32(k: &mut Nucleo, x: Reg, tabla: Reg) -> Reg {
    let y = k.reg(Clase::F32);
    let lenta = k.etiqueta_nueva("exp_lenta");
    let fin = k.etiqueta_nueva("exp_fin");
    let rapida = exp_rapida::decidir(k, x, tabla);
    e!(k, "@{} bra {lenta}", rapida.lenta);
    e!(k, "mov.f32 {y}, {}", rapida.valor);
    e!(k, "bra {fin}");
    k.poner(&lenta);
    let doble = exp_f32_doble(k, x, tabla);
    e!(k, "mov.f32 {y}, {doble}");
    k.poner(&fin);
    y
}

/// `exp_f32`, operación a operación en f64 y en el mismo orden (decisión G-2: la gráfica usa
/// doble precisión donde la usa el procesador). `tabla_bits` es la dirección global del búfer de
/// la exponencial, cuyas 256 primeras entradas `u64` son `TABLA_BITS` (`TablasGpu::exp`).
///
/// Dos caminos como el dueño: con `|x| < LIMITE_ACOTADO` la reducción de un paso
/// (`nucleo_acotado`); si no, la de dos trozos de `exp_f64` (`nucleo`), que en el rango de f32
/// siempre arma la escala por bits (`|k| <= 151`, lejos de `K_MAXIMO_POR_BITS`), así que la otra
/// rama de `exp_f64` es inalcanzable desde `exp_f32` y no se replica. Las saturaciones del camino
/// grande (NaN, `+inf`, `+0`) se aplican al final con selecciones: dentro del camino acotado
/// ninguna se cumple, y fuera los cálculos con argumentos enormes no fallan en la gráfica
/// (conversión a entero saturada, índice de tabla siempre dentro), solo dan un valor que se
/// descarta.
fn exp_f32_doble(k: &mut Nucleo, x: Reg, tabla_bits: Reg) -> Reg {
    let xd = k.f32_a_f64(x);

    // nf = (x * PUNTOS_POR_UNIDAD + REDONDEO_MAGICO) - REDONDEO_MAGICO: el entero más cercano
    // a x·256/ln2, con empates al par, sin función de redondeo.
    let puntos = k.const_f64(PUNTOS_POR_UNIDAD);
    let magico = k.const_f64(REDONDEO_MAGICO);
    let t = k.mul_f64(xd, puntos);
    let t = k.suma_f64(t, magico);
    let nf = k.resta_f64(t, magico);

    // r = x - nf·PASO (acotado) o (x - nf·PASO_ALTO) - nf·PASO_BAJO (grande). `abs` y la
    // comparación son exactas; un NaN no es menor que nada y va al camino grande, como en el
    // procesador.
    let absoluto = k.abs_f32(x);
    let limite = hex_f32(LIMITE_ACOTADO);
    let acotado = p!(k, "setp.lt.f32 {}, {absoluto}, {limite}");
    let r = k.reg(Clase::F64);
    let grande = k.etiqueta_nueva("exp_grande");
    let reducido = k.etiqueta_nueva("exp_reducido");
    e!(k, "@!{acotado} bra {grande}");
    let paso = k.const_f64(PASO);
    let u = k.mul_f64(nf, paso);
    let r_acotado = k.resta_f64(xd, u);
    e!(k, "mov.f64 {r}, {r_acotado}");
    e!(k, "bra {reducido}");
    k.poner(&grande);
    let paso_alto = k.const_f64(PASO_ALTO);
    let paso_bajo = k.const_f64(PASO_BAJO);
    let u = k.mul_f64(nf, paso_alto);
    let parcial = k.resta_f64(xd, u);
    let u = k.mul_f64(nf, paso_bajo);
    let r_grande = k.resta_f64(parcial, u);
    e!(k, "mov.f64 {r}, {r_grande}");
    k.poner(&reducido);

    // q = expm1_reducida(r) = r + (r·r)·(C2 + r·(C3 + r·C4)), con el agrupamiento de Rust.
    let c4 = k.const_f64(C4);
    let c3 = k.const_f64(C3);
    let c2 = k.const_f64(C2);
    let a = k.mul_f64(r, c4);
    let a = k.suma_f64(c3, a);
    let a = k.mul_f64(r, a);
    let a = k.suma_f64(c2, a);
    let cuadrado = k.mul_f64(r, r);
    let a = k.mul_f64(cuadrado, a);
    let q = k.suma_f64(r, a);

    // s = escala_por_bits(n): TABLA_BITS[n & MASCARA] + (n << DESPLAZAMIENTO), suma entera
    // con vuelta (el `wrapping_add` del procesador) y reinterpretada como f64.
    let n = k.f64_entero_a_s64(nf);
    let j = d!(k, "and.b64 {}, {n}, {MASCARA}");
    let desplazamiento = d!(k, "shl.b64 {}, {j}, 3");
    let direccion = d!(k, "add.s64 {}, {tabla_bits}, {desplazamiento}");
    let base = k.reg(Clase::B64);
    e!(k, "ld.global.nc.u64 {base}, [{direccion}]");
    let exponente = d!(k, "shl.b64 {}, {n}, {DESPLAZAMIENTO}");
    let bits = d!(k, "add.s64 {}, {base}, {exponente}");
    let s = k.bits_a_f64(bits);

    // (s + s·q) redondeado UNA vez a f32.
    let sq = k.mul_f64(s, q);
    let y = k.suma_f64(s, sq);
    let y = k.f64_a_f32(y);

    // Saturaciones de `exp_f32_grande`, en su orden de prioridad (NaN, +inf, +0); son
    // excluyentes entre sí, así que el orden de las selecciones no cambia nada.
    let infinito_desde = hex_f32(INFINITO_F32_DESDE);
    let cero_hasta = hex_f32(CERO_F32_HASTA);
    let es_infinito = p!(k, "setp.ge.f32 {}, {x}, {infinito_desde}");
    let es_cero = p!(k, "setp.le.f32 {}, {x}, {cero_hasta}");
    let es_nan = p!(k, "setp.nan.f32 {}, {x}, {x}");
    let infinito = k.const_f32(f32::INFINITY);
    let cero = k.const_f32(0.0);
    let y = k.elegir_f32(es_infinito, infinito, y);
    let y = k.elegir_f32(es_cero, cero, y);
    k.elegir_f32(es_nan, x, y)
}
