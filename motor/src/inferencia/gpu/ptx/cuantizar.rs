//! N2: cuantizar activaciones f32 a Q8_0 (`cuantizar_q8`), réplica bit a bit de
//! `cuantizacion::cuantizar_bloque` (la receta de ggml, dueña de la cuenta):
//!
//! 1. `max` = máximo de `|x|` del bloque arrancando en 0 (`fold(0, f32::max)`: los NaN no cuentan).
//! 2. `id = Q8_MAXIMO / max` si `max != 0`, si no 0.
//! 3. `q = (x * id).round_ties_even() as i32 as i8`: `cvt.rni.s32.f32` (al par, saturando y con
//!    NaN a 0, como el `as i32`) y se guarda el byte bajo (como `as i8`).
//! 4. `d = redondear_f16(max / Q8_MAXIMO)`.
//!
//! Un warp por (fila, bloque de 32): cada carril lleva un valor y el máximo sale por mariposa
//! (`comun::maximo_entre` con los 32 carriles; la cuenta, de `comun`, la misma que el epílogo E1
//! del producto). El orden del máximo no importa porque es exacto y conmutativo, SIEMPRE
//! que cada carril arranque en `max(0, |x|)`: con un árbol que empezase en `|x|`, un bloque todo
//! NaN daría escala NaN donde el procesador da 0.
//!
//! Disposición de la salida (la de `ActQ8Gpu`, que lee el producto): enteros `[zancada][K]` y
//! escalas `[K/32][zancada]`, con `zancada` las filas reservadas. Como `K = bloques * 32`, el
//! índice del valor de un carril es `warp_global * 32 + carril`, el mismo en la entrada y en los
//! enteros; solo la escala necesita fila y bloque.
//!
//! Requisitos que valida el anfitrión (`operaciones::forma_cuantizar`): `filas * bloques` cabe en
//! 32 bits y `filas <= zancada`. Rejilla: `(filas * bloques) / 8` redondeado arriba; bloque: 256.

use super::comun::{hilo, maximo_entre, maximo_propio, q8_de_bloque};
use super::emisor::{d, e, p, r, Clase, Limites, Nucleo};

/// Nombre del punto de entrada.
pub const NOMBRE: &str = "cuantizar_q8";

/// Hilos por bloque: 8 warps, cada uno un bloque Q8_0 de una fila.
pub const HILOS: u32 = 256;

/// Bloques Q8_0 que cuantiza cada bloque de hilos (uno por warp).
pub const BLOQUES_Q8_POR_BLOQUE: u32 = HILOS / 32;

/// Construye el núcleo.
///
/// Parámetros, en este orden (es la firma que comprueba el anfitrión): `entrada` (f32
/// `[filas][K]`), `enteros` (int8 `[zancada][K]`), `escalas` (f32 `[K/32][zancada]`), `filas`,
/// `bloques` (`K / 32`) y `zancada`.
pub(super) fn nucleo() -> Nucleo {
    let mut k = Nucleo::nuevo(
        NOMBRE,
        Limites {
            max_hilos: HILOS,
            min_bloques_por_sm: None,
        },
    );
    let entrada = k.param_puntero("entrada");
    let enteros = k.param_puntero("enteros");
    let escalas = k.param_puntero("escalas");
    let filas = k.param_u32("filas");
    let bloques = k.param_u32("bloques");
    let zancada = k.param_u32("zancada");

    // ---- Qué bloque Q8_0 lleva este warp; los warps sobrantes del último bloque salen ----
    let h = hilo(&mut k);
    let (lane, warp) = (h.lane, h.warp);
    let cta = r!(k, "mov.u32 {}, %ctaid.x");
    let w = r!(k, "mad.lo.u32 {}, {cta}, {BLOQUES_Q8_POR_BLOQUE}, {warp}");
    let total = r!(k, "mul.lo.u32 {}, {filas}, {bloques}");
    let fin = k.etiqueta_nueva("fin");
    // La condición es la misma en todo el warp: o sale entero o no sale ninguno (la mariposa
    // exige los 32 carriles).
    let fuera = p!(k, "setp.ge.u32 {}, {w}, {total}");
    e!(k, "@{fuera} bra {fin}");

    // ---- El valor de este carril: índice w * 32 + carril (en 64 bits: filas * K puede pasar de
    // 2^32 bytes) ----
    let base = d!(k, "mul.wide.u32 {}, {w}, 32");
    let carril = d!(k, "cvt.u64.u32 {}, {lane}");
    let i = d!(k, "add.s64 {}, {base}, {carril}");
    let bytes = d!(k, "shl.b64 {}, {i}, 2");
    let de = d!(k, "add.s64 {}, {entrada}, {bytes}");
    let x = k.reg(Clase::F32);
    e!(k, "ld.global.nc.f32 {x}, [{de}]");

    // ---- Paso 1: max = fold(0, max(m, |x|)) en el carril y entre los 32 ----
    let propio = maximo_propio(&mut k, &[x]);
    let max = maximo_entre(&mut k, propio, &[16, 8, 4, 2, 1]);

    // ---- Pasos 2 a 4: id, q = (x * id) al par (se guarda el byte bajo) y la escala, que
    // escribe el carril 0 ----
    let (q, escala) = q8_de_bloque(&mut k, &[x], max);
    let a = d!(k, "add.s64 {}, {enteros}, {i}");
    for q in &q {
        e!(k, "st.global.u8 [{a}], {q}");
    }
    let fila = r!(k, "div.u32 {}, {w}, {bloques}");
    let bloque = r!(k, "rem.u32 {}, {w}, {bloques}");
    let posicion = d!(k, "mul.wide.u32 {}, {bloque}, {zancada}");
    let fila64 = d!(k, "cvt.u64.u32 {}, {fila}");
    let posicion = d!(k, "add.s64 {}, {posicion}, {fila64}");
    let posicion = d!(k, "shl.b64 {}, {posicion}, 2");
    let a = d!(k, "add.s64 {}, {escalas}, {posicion}");
    let primero = p!(k, "setp.eq.u32 {}, {lane}, 0");
    e!(k, "@{primero} st.global.f32 [{a}], {escala}");

    k.poner(&fin);
    e!(k, "ret");
    k
}
