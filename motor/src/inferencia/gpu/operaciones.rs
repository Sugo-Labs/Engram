//! Lanzamientos de la GPU con validación de formas: el producto Q8_0 con sus tres epílogos (E0
//! `acc + sesgo`, E1 con GELU y cuantizado a Q8_0, E2 a f16), la cuantización de activaciones a Q8_0 y la suma del
//! residuo con LayerNorm. La atención y la reunión de filas tienen su propio fichero
//! (`atencion.rs`, `filas.rs`).
//!
//! Por qué se valida aquí y no en el controlador: el controlador solo conoce tipos de argumento,
//! no qué relación guardan entre sí. Un `K` que no cuadra con los pesos o una salida corta es una
//! lectura o escritura fuera de la reserva dentro de la gráfica, y eso deja el proceso inservible
//! (G-7); detectarlo antes de lanzar lo convierte en un error tipado sin tocar la gráfica.
//!
//! Puerta pública: [`ProductoQ8`], [`CuantizarQ8`] y [`ResiduoNorma`]. Las activaciones
//! cuantizadas que leen y escriben viven en `activaciones.rs`.

use super::activaciones::ActQ8Gpu;
use super::controlador::{Arg, Bufer, Elemento, Funcion, Modulo};
use super::pesos::{NormaGpu, PesosGpu};
use super::ptx::{
    Epilogo, BLOQUES_Q8_POR_BLOQUE, COLUMNAS_NORMA, CUANTIZAR_Q8, FILAS_POR_BLOQUE_NORMA,
    HILOS_CUANTIZAR, HILOS_NORMA, RESIDUO_NORMA, TESELA,
};
use super::tablas::TablasGpu;
use crate::error::ErrorGpu;
use crate::inferencia::cuantizacion::VALORES_BLOQUE;
use std::sync::Arc;

/// Producto Q8_0 x Q8_0 con sesgo (`producto_q8_e0`, `_e1` y `_e2`): un lanzador por epílogo
/// sobre el mismo cuerpo, porque cambia el tipo de la salida (f32, Q8_0 o f16) y E1 necesita la
/// tabla.
pub struct ProductoQ8 {
    sesgo: Funcion,
    gelu: Funcion,
    f16: Funcion,
}

impl ProductoQ8 {
    /// Resuelve los tres núcleos en el módulo cargado. Los nombres se buscan aquí, una sola vez,
    /// para que ningún otro núcleo pueda pasar por producto (los argumentos solo se comprueban
    /// por tipo).
    ///
    /// # Errors
    ///
    /// [`ErrorGpu`] si el módulo no tiene alguno de los tres.
    pub fn nuevo(modulo: &Arc<Modulo>) -> Result<ProductoQ8, ErrorGpu> {
        Ok(ProductoQ8 {
            sesgo: modulo.funcion(Epilogo::Sesgo.nombre())?,
            gelu: modulo.funcion(Epilogo::Gelu.nombre())?,
            f16: modulo.funcion(Epilogo::F16.nombre())?,
        })
    }

    /// E0: `y[m][n] = sum_k x[m][k] * w[n][k] + sesgo[n]` para todas las filas de `x`, con la
    /// cuenta del contrato (§2 N1). Es asíncrono: el resultado se ve al sincronizar o al bajar
    /// `y`. `y` debe tener al menos `x.filas() * w.filas()` elementos.
    ///
    /// # Errors
    ///
    /// [`ErrorGpu::Uso`] si las formas no cuadran (ver `forma_producto`), sin lanzar nada; y
    /// [`ErrorGpu`] del controlador si el lanzamiento falla.
    pub fn lanzar(&self, w: &PesosGpu, x: &ActQ8Gpu, y: &mut Bufer<f32>) -> Result<(), ErrorGpu> {
        self.lanzar_con(&self.sesgo, w, x, y, &[])
    }

    /// E1: como [`ProductoQ8::lanzar`] con la GELU de ggml aplicada después del sesgo (la tabla
    /// es la de `tablas`), como `Fusion::Gelu` del procesador, y el resultado cuantizado a Q8_0
    /// en `y` como lo haría [`CuantizarQ8`] con todas sus filas: `y` debe tener ya la forma
    /// `(x.filas(), w.filas())` (sus filas son la zancada de las escalas que escribe el núcleo).
    ///
    /// # Errors
    ///
    /// Los de [`ProductoQ8::lanzar`], y [`ErrorGpu::Uso`] si la forma activa de `y` no es esa.
    pub fn lanzar_gelu(
        &self,
        w: &PesosGpu,
        x: &ActQ8Gpu,
        tablas: &TablasGpu,
        y: &mut ActQ8Gpu,
    ) -> Result<(), ErrorGpu> {
        if y.filas() != x.filas() || y.k() != w.filas() {
            return Err(ErrorGpu::uso(format!(
                "producto con GELU a Q8_0: la salida tiene forma {} x {} y el producto da {} x {}",
                y.filas(),
                y.k(),
                x.filas(),
                w.filas()
            )));
        }
        let extras = [Arg::bufer(tablas.gelu()), Arg::bufer(&y.escalas)];
        self.lanzar_con(&self.gelu, w, x, &y.enteros, &extras)
    }

    /// E2: como [`ProductoQ8::lanzar`] con el resultado redondeado a f16 y guardado así (los
    /// bits de cada f16 en `y`).
    ///
    /// # Errors
    ///
    /// Los de [`ProductoQ8::lanzar`].
    pub fn lanzar_f16(
        &self,
        w: &PesosGpu,
        x: &ActQ8Gpu,
        y: &mut Bufer<u16>,
    ) -> Result<(), ErrorGpu> {
        self.lanzar_con(&self.f16, w, x, y, &[])
    }

    /// Cuerpo común de los tres: valida y lanza con los argumentos del núcleo, más los propios
    /// del epílogo al final (en E1, la tabla y las escalas de la salida).
    fn lanzar_con<T: Elemento>(
        &self,
        funcion: &Funcion,
        w: &PesosGpu,
        x: &ActQ8Gpu,
        y: &Bufer<T>,
        extras: &[Arg<'_>],
    ) -> Result<(), ErrorGpu> {
        let [m, n, k] = forma_producto(w.filas(), w.cols(), x.filas(), x.k(), y.longitud())?;
        let mut args = vec![
            Arg::bufer(&x.enteros),
            Arg::bufer(&x.escalas),
            Arg::bufer(&w.enteros),
            Arg::bufer(&w.escalas),
            Arg::bufer(&w.sesgo),
            Arg::bufer(y),
            Arg::u32(m),
            Arg::u32(n),
            Arg::u32(k),
        ];
        args.extend_from_slice(extras);
        funcion.lanzar([n / TESELA as u32, m / TESELA as u32, 1], 256, 0, &args)
    }
}
/// Valida las formas de un producto y devuelve `[M, N, K]` para el núcleo.
///
/// Reglas, todas por lo que hace el núcleo: M y N múltiplos de la tesela (cada bloque de hilos
/// escribe una tesela completa), K múltiplo de 32 y el mismo en pesos y activaciones, la salida
/// con sitio para `M x N`, y las tres dimensiones dentro de `i32` (el núcleo las multiplica con
/// signo para formar direcciones).
pub(super) fn forma_producto(
    n: usize,
    k_pesos: usize,
    m: usize,
    k_activaciones: usize,
    longitud_y: usize,
) -> Result<[u32; 3], ErrorGpu> {
    let fallo = |motivo: &str| {
        Err(ErrorGpu::uso(format!(
            "producto M={m}, N={n}, K={k_pesos} (activaciones K={k_activaciones}, salida de {longitud_y}): {motivo}"
        )))
    };
    if k_pesos != k_activaciones {
        return fallo("K de pesos y activaciones no coincide");
    }
    if k_pesos == 0 || !k_pesos.is_multiple_of(VALORES_BLOQUE) {
        return fallo("K debe ser múltiplo de 32 y no nulo");
    }
    if m == 0 || n == 0 || !m.is_multiple_of(TESELA) || !n.is_multiple_of(TESELA) {
        return fallo("M y N deben ser múltiplos de la tesela y no nulos");
    }
    if m.checked_mul(n).is_none_or(|salida| salida > longitud_y) {
        return fallo("la salida no cabe en el búfer de resultados");
    }
    match (i32::try_from(m), i32::try_from(n), i32::try_from(k_pesos)) {
        (Ok(m), Ok(n), Ok(k)) => Ok([m as u32, n as u32, k as u32]),
        _ => fallo("una dimensión no cabe en un entero con signo de 32 bits"),
    }
}

/// Cuantización de activaciones f32 a Q8_0 (`cuantizar_q8`, N2): la receta de
/// `cuantizacion::cuantizar_bloque`, bit a bit.
pub struct CuantizarQ8 {
    funcion: Funcion,
}

impl CuantizarQ8 {
    /// Resuelve el núcleo en el módulo cargado (por nombre, una sola vez, como [`ProductoQ8`]).
    ///
    /// # Errors
    ///
    /// [`ErrorGpu`] si el módulo no tiene el núcleo.
    pub fn nuevo(modulo: &Arc<Modulo>) -> Result<CuantizarQ8, ErrorGpu> {
        Ok(CuantizarQ8 {
            funcion: modulo.funcion(CUANTIZAR_Q8)?,
        })
    }

    /// Cuantiza las `filas` primeras filas de `x` (`sal.k()` valores cada una) en `sal`, en su
    /// disposición (enteros `[M][K]`, escalas `[K/32][M]` con `M = sal.filas()`). Las filas de
    /// `sal` a partir de `filas` no se tocan. Es asíncrono, como todo lanzamiento.
    ///
    /// # Errors
    ///
    /// [`ErrorGpu::Uso`] si las formas no cuadran (ver `forma_cuantizar`), sin lanzar nada; y
    /// [`ErrorGpu`] del controlador si el lanzamiento falla.
    pub fn lanzar(&self, x: &Bufer<f32>, filas: usize, sal: &mut ActQ8Gpu) -> Result<(), ErrorGpu> {
        let [filas, bloques, zancada, rejilla] =
            forma_cuantizar(filas, sal.k(), sal.filas(), x.longitud())?;
        self.funcion.lanzar(
            [rejilla, 1, 1],
            HILOS_CUANTIZAR,
            0,
            &[
                Arg::bufer(x),
                Arg::bufer(&sal.enteros),
                Arg::bufer(&sal.escalas),
                Arg::u32(filas),
                Arg::u32(bloques),
                Arg::u32(zancada),
            ],
        )
    }
}

/// Valida una cuantización y devuelve `[filas, bloques, zancada, rejilla]` para el núcleo.
///
/// Reglas, por lo que hace el núcleo: al menos una fila (una rejilla vacía es un error del
/// controlador), `K` múltiplo de 32 y no nulo, las filas caben en las reservadas (`zancada`, que
/// es la zancada de las escalas), la entrada tiene `filas x K` valores, y `filas x K / 32` (un
/// warp por bloque Q8_0, numerados en 32 bits) cabe en un `u32`.
pub(super) fn forma_cuantizar(
    filas: usize,
    k: usize,
    zancada: usize,
    longitud_x: usize,
) -> Result<[u32; 4], ErrorGpu> {
    let fallo = |motivo: &str| {
        Err(ErrorGpu::uso(format!(
            "cuantizar {filas} filas de {k} valores en {zancada} reservadas (entrada de {longitud_x}): {motivo}"
        )))
    };
    if filas == 0 {
        return fallo("no hay filas que cuantizar");
    }
    if k == 0 || !k.is_multiple_of(VALORES_BLOQUE) {
        return fallo("K debe ser múltiplo de 32 y no nulo");
    }
    if filas > zancada {
        return fallo("más filas que las reservadas en la salida");
    }
    if filas
        .checked_mul(k)
        .is_none_or(|valores| valores > longitud_x)
    {
        return fallo("la entrada no tiene tantos valores");
    }
    let bloques = k / VALORES_BLOQUE;
    let total = filas.checked_mul(bloques).map(u32::try_from);
    match (
        total,
        u32::try_from(filas),
        u32::try_from(bloques),
        u32::try_from(zancada),
    ) {
        (Some(Ok(total)), Ok(filas), Ok(bloques), Ok(zancada)) => Ok([
            filas,
            bloques,
            zancada,
            total.div_ceil(BLOQUES_Q8_POR_BLOQUE),
        ]),
        _ => fallo("las filas o los bloques Q8_0 no caben en un entero de 32 bits"),
    }
}

/// Suma del residuo y LayerNorm (`residuo_norma`, N3): la receta de
/// `operaciones::residuo_y_layer_norm`, bit a bit, sobre las filas de `x` y en su sitio.
pub struct ResiduoNorma {
    funcion: Funcion,
}

impl ResiduoNorma {
    /// Resuelve el núcleo en el módulo cargado (por nombre, una sola vez, como [`ProductoQ8`]).
    ///
    /// # Errors
    ///
    /// [`ErrorGpu`] si el módulo no tiene el núcleo.
    pub fn nuevo(modulo: &Arc<Modulo>) -> Result<ResiduoNorma, ErrorGpu> {
        Ok(ResiduoNorma {
            funcion: modulo.funcion(RESIDUO_NORMA)?,
        })
    }

    /// `x[f] = LN(x[f] + residuo[f]) * peso + sesgo` en las `filas` primeras filas de `x` (de
    /// `norma.ancho()` valores), o sin sumar nada si `residuo` es `None` (la norma de la entrada).
    /// Con residuo, la suma queda en `x` antes de normalizar, como en el procesador; el residuo no
    /// se toca. Es asíncrono, como todo lanzamiento.
    ///
    /// # Errors
    ///
    /// [`ErrorGpu::Uso`] si las formas no cuadran (ver `forma_norma`), sin lanzar nada; y
    /// [`ErrorGpu`] del controlador si el lanzamiento falla.
    pub fn lanzar(
        &self,
        x: &mut Bufer<f32>,
        residuo: Option<&Bufer<f32>>,
        norma: &NormaGpu,
        filas: usize,
    ) -> Result<(), ErrorGpu> {
        let [filas, ancho, rejilla] = forma_norma(
            filas,
            norma.ancho(),
            x.longitud(),
            residuo.map(Bufer::longitud),
        )?;
        let x: &Bufer<f32> = x;
        // Sin residuo, el parámetro recibe `x` (un búfer válido del mismo contexto) y el
        // indicador a 0 hace que el núcleo no lo lea.
        self.funcion.lanzar(
            [rejilla, 1, 1],
            HILOS_NORMA,
            0,
            &[
                Arg::bufer(x),
                Arg::bufer(residuo.unwrap_or(x)),
                Arg::bufer(&norma.peso),
                Arg::bufer(&norma.sesgo),
                Arg::u32(filas),
                Arg::u32(ancho),
                Arg::u32(norma.eps().to_bits()),
                Arg::u32(u32::from(residuo.is_some())),
            ],
        )
    }
}

/// Valida una norma y devuelve `[filas, ancho, rejilla]` para el núcleo.
///
/// Reglas, por lo que hace el núcleo: al menos una fila, `ancho` múltiplo de 32 y no nulo (se
/// recorre por teselas de 32 columnas), `x` y el residuo con `filas x ancho` valores, y `filas`
/// redondeadas al bloque de hilos dentro de un `u32` (la primera fila de cada warp se numera en
/// 32 bits).
pub(super) fn forma_norma(
    filas: usize,
    ancho: usize,
    longitud_x: usize,
    longitud_residuo: Option<usize>,
) -> Result<[u32; 3], ErrorGpu> {
    let fallo = |motivo: &str| {
        Err(ErrorGpu::uso(format!(
            "norma de {filas} filas de {ancho} valores (x de {longitud_x}, residuo de {longitud_residuo:?}): {motivo}"
        )))
    };
    if filas == 0 {
        return fallo("no hay filas que normalizar");
    }
    if ancho == 0 || !ancho.is_multiple_of(COLUMNAS_NORMA as usize) {
        return fallo("el ancho debe ser múltiplo de 32 y no nulo");
    }
    let Some(valores) = filas.checked_mul(ancho) else {
        return fallo("filas por ancho desborda el tamaño");
    };
    if valores > longitud_x || longitud_residuo.is_some_and(|r| valores > r) {
        return fallo("x o el residuo no tienen tantos valores");
    }
    let redondeadas = filas.checked_next_multiple_of(FILAS_POR_BLOQUE_NORMA as usize);
    match (
        redondeadas.map(u32::try_from),
        u32::try_from(filas),
        u32::try_from(ancho),
    ) {
        (Some(Ok(_)), Ok(filas), Ok(ancho)) => {
            Ok([filas, ancho, filas.div_ceil(FILAS_POR_BLOQUE_NORMA)])
        }
        _ => fallo("las filas o el ancho no caben en un entero de 32 bits"),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn la_validacion_acepta_las_cuatro_formas_del_reranker() {
        for (n, k) in [(3072, 1024), (1024, 1024), (4096, 1024), (1024, 4096)] {
            assert_eq!(
                forma_producto(n, k, 6016, k, 6016 * n).unwrap(),
                [6016, n as u32, k as u32]
            );
        }
    }

    #[test]
    fn formas_incoherentes_dan_error_tipado_sin_lanzar() {
        let malas = [
            forma_producto(256, 1024, 128, 2048, 1 << 20), // K distinto
            forma_producto(256, 1000, 128, 1000, 1 << 20), // K no múltiplo de 32
            forma_producto(256, 0, 128, 0, 1 << 20),       // K nulo
            forma_producto(200, 1024, 128, 1024, 1 << 20), // N sin tesela
            forma_producto(256, 1024, 100, 1024, 1 << 20), // M sin tesela
            forma_producto(0, 1024, 128, 1024, 1 << 20),   // N nulo
            forma_producto(256, 1024, 0, 1024, 1 << 20),   // M nulo
            forma_producto(256, 1024, 128, 1024, 128 * 256 - 1), // salida corta
            forma_producto(256, 1024, usize::MAX / 128 * 128, 1024, usize::MAX), // desborda
            forma_producto(1 << 31, 1024, 128, 1024, usize::MAX), // no cabe en i32
        ];
        for r in malas {
            assert!(matches!(r, Err(ErrorGpu::Uso { .. })), "{r:?}");
        }
        assert!(forma_producto(256, 1024, 128, 1024, 128 * 256).is_ok());
    }

    #[test]
    fn la_cuantizacion_acepta_las_formas_del_reranker_y_reparte_un_warp_por_bloque() {
        // 6000 filas reales en 6016 reservadas: 6000 * 32 bloques, 8 por bloque de hilos.
        assert_eq!(
            forma_cuantizar(6000, 1024, 6016, 6000 * 1024).unwrap(),
            [6000, 32, 6016, 6000 * 32 / 8]
        );
        // K = 4096 (entrada de «abajo») y una sola fila: la rejilla redondea hacia arriba.
        assert_eq!(
            forma_cuantizar(1, 4096, 128, 4096).unwrap(),
            [1, 128, 128, 16]
        );
        assert_eq!(forma_cuantizar(1, 32, 128, 32).unwrap(), [1, 1, 128, 1]);
    }

    #[test]
    fn cuantizaciones_incoherentes_dan_error_tipado_sin_lanzar() {
        let malas = [
            forma_cuantizar(0, 1024, 128, 1 << 20),        // sin filas
            forma_cuantizar(10, 1000, 128, 1 << 20),       // K no múltiplo de 32
            forma_cuantizar(10, 0, 128, 1 << 20),          // K nulo
            forma_cuantizar(129, 1024, 128, 1 << 20),      // más filas que las reservadas
            forma_cuantizar(10, 1024, 128, 10 * 1024 - 1), // entrada corta
            forma_cuantizar(usize::MAX, 64, usize::MAX, usize::MAX), // desborda
            forma_cuantizar(1 << 28, 1024, 1 << 28, usize::MAX), // 2^33 bloques
        ];
        for r in malas {
            assert!(matches!(r, Err(ErrorGpu::Uso { .. })), "{r:?}");
        }
    }

    #[test]
    fn la_norma_acepta_las_formas_del_reranker() {
        // 6000 filas de 1024 con residuo; 30 filas CLS de la última capa; sin residuo.
        assert_eq!(
            forma_norma(6000, 1024, 6016 * 1024, Some(6000 * 1024)).unwrap(),
            [6000, 1024, 47]
        );
        assert_eq!(
            forma_norma(30, 1024, 30 * 1024, Some(30 * 1024)).unwrap(),
            [30, 1024, 1]
        );
        assert_eq!(forma_norma(1, 32, 32, None).unwrap(), [1, 32, 1]);
    }

    #[test]
    fn normas_incoherentes_dan_error_tipado_sin_lanzar() {
        let malas = [
            forma_norma(0, 1024, 1 << 20, None),                  // sin filas
            forma_norma(4, 1000, 1 << 20, None),                  // ancho no múltiplo de 32
            forma_norma(4, 0, 1 << 20, None),                     // ancho nulo
            forma_norma(4, 1024, 4 * 1024 - 1, None),             // x corta
            forma_norma(4, 1024, 1 << 20, Some(4 * 1024 - 1)),    // residuo corto
            forma_norma(usize::MAX, 64, usize::MAX, None),        // desborda
            forma_norma(1 << 32, 32, usize::MAX, None),           // filas fuera de 32 bits
            forma_norma(u32::MAX as usize, 32, usize::MAX, None), // redondeo fuera de 32 bits
        ];
        for r in malas {
            assert!(matches!(r, Err(ErrorGpu::Uso { .. })), "{r:?}");
        }
    }
}
