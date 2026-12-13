//! N3: suma del residuo y LayerNorm (`residuo_norma`), réplica bit a bit de
//! `operaciones::residuo_y_layer_norm` (dueño de la receta, con `layer_norm` dentro), con todas
//! sus operaciones en el mismo orden:
//!
//! 1. Con residuo, `v = x + r` en f32, que queda escrito en `x` (como el `*a += b` del dueño).
//! 2. `suma` = suma de la fila en f64, EN ORDEN de columnas, arrancando en `SUMA_INICIAL`;
//!    `media = (suma as f32) / ancho as f32`.
//! 3. `cuadrados` = suma en f64, en orden, de `((v - media) * (v - media)) as f64` (resta y
//!    producto en f32); `varianza = (cuadrados / ancho as f64) as f32`.
//! 4. `escala = 1 / sqrt(varianza + eps)` con `sqrt.rn` y `div.rn`.
//! 5. Salida `((v - media) * escala) * peso + sesgo`, tres redondeos, sin `fma`.
//!
//! Las sumas en f64 en orden obligan a que un solo hilo recorra cada fila: un carril por fila,
//! 32 filas por warp. Para que la memoria se lea seguida, las pasadas 1 y 2 traen la fila por
//! teselas de 32 x 32 a memoria compartida (en la vuelta `f` el carril `l` lee la columna `l` de
//! la fila `f`, lectura coalescente) y cada carril recorre después SU fila de la tesela; la
//! pasada 3 no necesita la tesela: es valor a valor, así que cada carril escribe una columna de la
//! fila `f`, con la media y la escala de esa fila pedidas a su carril por `shfl`.
//!
//! Requisitos que valida el anfitrión (`operaciones::forma_norma`): `ancho` múltiplo de 32 y no
//! nulo, `filas >= 1`. Rejilla: `filas / 128` redondeado arriba; bloque: 128 hilos (4 warps).
//!
//! Coste: lo marca la cadena de 2 x `ancho` sumas en f64 (y sus conversiones) de cada hilo, no el
//! reparto; con bloques de 1 o 2 warps se midió lo mismo.

use super::comun::hilo;
use super::emisor::{d, e, p, r, Clase, Limites, Nucleo, Reg};
use crate::inferencia::operaciones::SUMA_INICIAL;

/// Nombre del punto de entrada.
pub const NOMBRE: &str = "residuo_norma";

/// Hilos por bloque: 4 warps, cada uno con 32 filas.
pub const HILOS: u32 = 128;

/// Filas que normaliza cada bloque de hilos (una por hilo).
pub const FILAS_POR_BLOQUE: u32 = HILOS;

/// Warps por bloque.
const WARPS: u32 = HILOS / 32;

/// Columnas de una tesela (una por carril): el ancho de la fila debe ser múltiplo suyo.
pub const COLUMNAS: u32 = 32;

/// Bytes que avanzan los punteros por tesela.
const BYTES_COLUMNAS: u32 = COLUMNAS * 4;

/// Zancada en f32 de cada fila de la tesela en memoria compartida: 33 y no 32 para que tanto la
/// escritura (una fila, 32 columnas) como la lectura (una columna de cada carril, 32 filas) caigan
/// en 32 bancos distintos.
const ZANCADA_TESELA: u32 = COLUMNAS + 1;

/// Bytes de la tesela de un warp.
const BYTES_TESELA: u32 = 32 * ZANCADA_TESELA * 4;

/// Registros de un warp que comparten las tres pasadas.
struct Warp {
    /// Filas válidas de este warp (de 1 a 32): las demás no se leen ni se escriben.
    validas: Reg,
    /// Bytes de una fila de la matriz (`ancho * 4`), en 64 bits.
    zancada: Reg,
    /// Dirección compartida de la columna de este carril en la fila 0 de la tesela.
    escribir: Reg,
    /// Dirección compartida de la columna 0 de la fila de este carril en la tesela.
    leer: Reg,
}

/// Construye el núcleo.
///
/// Parámetros, en este orden (es la firma que comprueba el anfitrión): `x` (f32 `[filas][ancho]`,
/// entrada y salida), `residuo` (f32 `[filas][ancho]`; no se lee si `con_residuo` es 0), `peso` y
/// `sesgo` (f32 `[ancho]`), `filas`, `ancho`, `eps_bits` (los bits de `eps`: el real llega sin
/// pasar por ningún redondeo) y `con_residuo`.
pub(super) fn nucleo() -> Nucleo {
    let mut k = Nucleo::nuevo(
        NOMBRE,
        Limites {
            max_hilos: HILOS,
            min_bloques_por_sm: None,
        },
    );
    let x = k.param_puntero("x");
    let residuo = k.param_puntero("residuo");
    let peso = k.param_puntero("peso");
    let sesgo = k.param_puntero("sesgo");
    let filas = k.param_u32("filas");
    let ancho = k.param_u32("ancho");
    let eps_bits = k.param_u32("eps_bits");
    let con_residuo = k.param_u32("con_residuo");
    let tesela = k.compartida("tesela", WARPS * BYTES_TESELA, 16);

    // ---- Filas de este warp; los warps que no tienen ninguna salen (decisión del warp entero:
    // los `shfl` y las barreras de warp exigen los 32 carriles) ----
    let h = hilo(&mut k);
    let (lane, warp) = (h.lane, h.warp);
    let cta = r!(k, "mov.u32 {}, %ctaid.x");
    let w = r!(k, "mad.lo.u32 {}, {cta}, {WARPS}, {warp}");
    let base = r!(k, "shl.b32 {}, {w}, 5");
    let fin = k.etiqueta_nueva("fin");
    let fuera = p!(k, "setp.ge.u32 {}, {base}, {filas}");
    e!(k, "@{fuera} bra {fin}");
    let quedan = r!(k, "sub.u32 {}, {filas}, {base}");
    let validas = r!(k, "min.u32 {}, {quedan}, 32");
    let hay_residuo = p!(k, "setp.ne.u32 {}, {con_residuo}, 0");
    let eps = k.bits_a_f32(eps_bits);
    let teselas = r!(k, "shr.u32 {}, {ancho}, 5");

    // ---- Direcciones: valor (fila base, columna del carril) de x y del residuo; columna del
    // carril de peso y sesgo; tesela de este warp ----
    let zancada = d!(k, "mul.wide.u32 {}, {ancho}, 4");
    let o = d!(k, "mul.wide.u32 {}, {base}, {ancho}");
    let carril = d!(k, "cvt.u64.u32 {}, {lane}");
    let o = d!(k, "add.s64 {}, {o}, {carril}");
    let o = d!(k, "shl.b64 {}, {o}, 2");
    let px0 = d!(k, "add.s64 {}, {x}, {o}");
    let pr0 = d!(k, "add.s64 {}, {residuo}, {o}");
    let columna = d!(k, "mul.wide.u32 {}, {lane}, 4");
    let pw0 = d!(k, "add.s64 {}, {peso}, {columna}");
    let ps0 = d!(k, "add.s64 {}, {sesgo}, {columna}");
    let st = k.direccion(&tesela);
    let st = r!(k, "mad.lo.u32 {}, {warp}, {BYTES_TESELA}, {st}");
    let escribir = r!(k, "mad.lo.u32 {}, {lane}, 4, {st}");
    let bytes_fila_tesela = ZANCADA_TESELA * 4;
    let leer = r!(k, "mad.lo.u32 {}, {lane}, {bytes_fila_tesela}, {st}");
    let wp = Warp {
        validas,
        zancada,
        escribir,
        leer,
    };

    // ---- Pasada 1: v = x + r (escrito en x) y suma de la fila en f64, en orden ----
    let suma = k.const_f64(SUMA_INICIAL);
    por_teselas(&mut k, teselas, [px0, pr0], |k, [px, pr]| {
        cargar_tesela(k, &wp, px, Some((pr, hay_residuo)));
        sumar_tesela(k, &wp, suma, None);
    });
    let suma32 = k.f64_a_f32(suma);
    let ancho32 = k.u32_a_f32(ancho);
    let media = k.div_f32(suma32, ancho32);

    // ---- Pasada 2: suma en f64, en orden, de (v - media)^2 calculado en f32 ----
    let cuadrados = k.const_f64(SUMA_INICIAL);
    por_teselas(&mut k, teselas, [px0], |k, [px]| {
        cargar_tesela(k, &wp, px, None);
        sumar_tesela(k, &wp, cuadrados, Some(media));
    });
    let ancho64 = k.u32_a_f64(ancho);
    let varianza = k.div_f64(cuadrados, ancho64);
    let varianza = k.f64_a_f32(varianza);
    let con_eps = k.suma_f32(varianza, eps);
    let raiz = k.raiz_f32(con_eps);
    let uno = k.const_f32(1.0);
    let escala = k.div_f32(uno, raiz);

    // ---- Pasada 3: fila a fila del warp, cada carril una columna: ((v - media) * escala) *
    // peso + sesgo, con la media y la escala de la fila pedidas a su carril ----
    let fila = r!(k, "mov.u32 {}, 0");
    let pfila = d!(k, "mov.b64 {}, {px0}");
    let bucle = k.etiqueta_nueva("filas");
    k.poner(&bucle);
    let media_f = k.reg(Clase::F32);
    e!(
        k,
        "shfl.sync.idx.b32 {media_f}, {media}, {fila}, 31, 0xffffffff"
    );
    let escala_f = k.reg(Clase::F32);
    e!(
        k,
        "shfl.sync.idx.b32 {escala_f}, {escala}, {fila}, 31, 0xffffffff"
    );
    por_teselas(&mut k, teselas, [pfila, pw0, ps0], |k, [pa, pw, ps]| {
        let v = k.reg(Clase::F32);
        e!(k, "ld.global.f32 {v}, [{pa}]");
        let pv = k.reg(Clase::F32);
        e!(k, "ld.global.nc.f32 {pv}, [{pw}]");
        let sv = k.reg(Clase::F32);
        e!(k, "ld.global.nc.f32 {sv}, [{ps}]");
        let centrado = k.resta_f32(v, media_f);
        let escalado = k.mul_f32(centrado, escala_f);
        let pesado = k.mul_f32(escalado, pv);
        let salida = k.suma_f32(pesado, sv);
        e!(k, "st.global.f32 [{pa}], {salida}");
    });
    e!(k, "add.s64 {pfila}, {pfila}, {zancada}");
    e!(k, "add.u32 {fila}, {fila}, 1");
    let sigue = p!(k, "setp.lt.u32 {}, {fila}, {validas}");
    e!(k, "@{sigue} bra {bucle}");

    k.poner(&fin);
    e!(k, "ret");
    k
}

/// Emite `for t in 0..teselas { cuerpo(punteros); punteros += 128 B }`, con cada puntero
/// arrancando en su `inicio` (se copian: los de inicio sirven a la pasada siguiente). Exige
/// `teselas >= 1`, que garantiza el anfitrión.
fn por_teselas<const N: usize>(
    k: &mut Nucleo,
    teselas: Reg,
    inicios: [Reg; N],
    cuerpo: impl FnOnce(&mut Nucleo, [Reg; N]),
) {
    let punteros = inicios.map(|i| d!(k, "mov.b64 {}, {i}"));
    let t = r!(k, "mov.u32 {}, 0");
    let bucle = k.etiqueta_nueva("teselas");
    k.poner(&bucle);
    cuerpo(k, punteros);
    for p in punteros {
        e!(k, "add.s64 {p}, {p}, {BYTES_COLUMNAS}");
    }
    e!(k, "add.u32 {t}, {t}, 1");
    let sigue = p!(k, "setp.lt.u32 {}, {t}, {teselas}");
    e!(k, "@{sigue} bra {bucle}");
}

/// Trae a la tesela del warp las 32 filas x 32 columnas que empiezan en `px` (dirección del valor
/// fila 0, columna del carril): en la vuelta `f`, el carril lee la columna de la fila `f`, y las
/// filas no válidas quedan a 0 sin leer. Con `residuo` (dirección equivalente del residuo y el
/// predicado «hay residuo»), suma antes `x + r` y la deja escrita en `x`; sin residuo `x` no se
/// toca (sumar un 0 cambiaría el signo de un `-0`). Termina con la barrera del warp.
fn cargar_tesela(k: &mut Nucleo, w: &Warp, px: Reg, residuo: Option<(Reg, Reg)>) {
    let (validas, zancada, escribir) = (w.validas, w.zancada, w.escribir);
    for f in 0..32u32 {
        let valida = p!(k, "setp.gt.u32 {}, {validas}, {f}");
        let o = d!(k, "mul.lo.s64 {}, {zancada}, {f}");
        let a = d!(k, "add.s64 {}, {px}, {o}");
        let v = k.const_f32(0.0);
        e!(k, "@{valida} ld.global.f32 {v}, [{a}]");
        let v = match residuo {
            None => v,
            Some((pr, hay)) => {
                let ar = d!(k, "add.s64 {}, {pr}, {o}");
                let con = p!(k, "and.pred {}, {valida}, {hay}");
                let rv = k.const_f32(0.0);
                e!(k, "@{con} ld.global.nc.f32 {rv}, [{ar}]");
                let suma = k.suma_f32(v, rv);
                let v = k.elegir_f32(hay, suma, v);
                e!(k, "@{con} st.global.f32 [{a}], {v}");
                v
            }
        };
        let desplazamiento = f * ZANCADA_TESELA * 4;
        e!(k, "st.shared.f32 [{escribir}+{desplazamiento}], {v}");
    }
    e!(k, "bar.warp.sync 0xffffffff");
}

/// Recorre en orden las 32 columnas de la fila de este carril en la tesela y las acumula en `acc`
/// (f64): el valor tal cual, o con `media` su cuadrado centrado (`(v - media) * (v - media)` en
/// f32). Termina con la barrera del warp, para que la tesela pueda reescribirse.
fn sumar_tesela(k: &mut Nucleo, w: &Warp, acc: Reg, media: Option<Reg>) {
    let leer = w.leer;
    for j in 0..COLUMNAS {
        let v = k.reg(Clase::F32);
        let desplazamiento = j * 4;
        e!(k, "ld.shared.f32 {v}, [{leer}+{desplazamiento}]");
        let termino = match media {
            None => v,
            Some(m) => {
                let centrado = k.resta_f32(v, m);
                k.mul_f32(centrado, centrado)
            }
        };
        let termino64 = k.f32_a_f64(termino);
        k.acumular_f64(acc, termino64);
    }
    e!(k, "bar.warp.sync 0xffffffff");
}
