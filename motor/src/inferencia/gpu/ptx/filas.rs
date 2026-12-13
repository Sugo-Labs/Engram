//! N5: reunir filas (`reunir_filas`): copia las filas indicadas de una matriz f32 a otra compacta,
//! en el orden de la lista. Es lo que hace el reranker en la última capa con la fila CLS de cada
//! pareja; existe para no pedir al controlador una copia por pareja.
//!
//! Copia BITS (`b32`), no reales: no hay cuenta, así que el resultado es exacto por construcción
//! (un NaN sale con su misma forma).
//!
//! Un bloque por fila de destino; cada hilo copia las columnas `tid, tid + HILOS...`. Requisitos
//! que valida el anfitrión (`gpu/filas.rs`): índices dentro del origen, destino con sitio para
//! todas las filas, `ancho >= 1`. Rejilla: `(filas, 1, 1)`; bloque: `HILOS` hilos.

use super::comun::hilo;
use super::emisor::{d, e, p, r, Clase, Limites, Nucleo};

/// Nombre del punto de entrada.
pub const NOMBRE: &str = "reunir_filas";

/// Hilos por bloque (cada bloque copia una fila).
pub const HILOS: u32 = 256;

/// Construye el núcleo.
///
/// Parámetros, en este orden (es la firma que comprueba el anfitrión): `origen` (f32
/// `[*][ancho]`), `filas` (u32, la fila de origen de cada fila de destino), `destino` (f32
/// `[filas][ancho]`) y `ancho`.
pub(super) fn nucleo() -> Nucleo {
    let mut k = Nucleo::nuevo(
        NOMBRE,
        Limites {
            max_hilos: HILOS,
            min_bloques_por_sm: None,
        },
    );
    let origen = k.param_puntero("origen");
    let filas = k.param_puntero("filas");
    let destino = k.param_puntero("destino");
    let ancho = k.param_u32("ancho");

    let tid = hilo(&mut k).tid;
    let fila_destino = r!(k, "mov.u32 {}, %ctaid.x");
    let o = d!(k, "mul.wide.u32 {}, {fila_destino}, 4");
    let pf = d!(k, "add.s64 {}, {filas}, {o}");
    let fila_origen = r!(k, "ld.global.nc.u32 {}, [{pf}]");
    let columna = d!(k, "mul.wide.u32 {}, {tid}, 4");
    let o = d!(k, "mul.wide.u32 {}, {fila_origen}, {ancho}");
    let o = d!(k, "shl.b64 {}, {o}, 2");
    let po = d!(k, "add.s64 {}, {origen}, {o}");
    let po = d!(k, "add.s64 {}, {po}, {columna}");
    let o = d!(k, "mul.wide.u32 {}, {fila_destino}, {ancho}");
    let o = d!(k, "shl.b64 {}, {o}, 2");
    let pd = d!(k, "add.s64 {}, {destino}, {o}");
    let pd = d!(k, "add.s64 {}, {pd}, {columna}");
    let salto = HILOS * 4;

    let fin = k.etiqueta_nueva("fin");
    let bucle = k.etiqueta_nueva("columnas");
    let c = r!(k, "mov.u32 {}, {tid}");
    let fuera = p!(k, "setp.ge.u32 {}, {c}, {ancho}");
    e!(k, "@{fuera} bra {fin}");
    k.poner(&bucle);
    let v = k.reg(Clase::B32);
    e!(k, "ld.global.nc.b32 {v}, [{po}]");
    e!(k, "st.global.b32 [{pd}], {v}");
    e!(k, "add.s64 {po}, {po}, {salto}");
    e!(k, "add.s64 {pd}, {pd}, {salto}");
    e!(k, "add.u32 {c}, {c}, {HILOS}");
    let sigue = p!(k, "setp.lt.u32 {}, {c}, {ancho}");
    e!(k, "@{sigue} bra {bucle}");
    k.poner(&fin);
    e!(k, "ret");
    k
}
