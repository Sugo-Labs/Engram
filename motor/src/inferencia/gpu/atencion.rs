//! Lanzamiento de la atención sin máscara por parejas (`atencion`, N4) con validación de formas:
//! la tabla de parejas en vídeo ([`TablaParejas`]) y el lanzador ([`AtencionGpu`]). Fichero
//! propio y no en `operaciones.rs` para que ninguno de los dos pase de tamaño: la atención es la
//! única operación con una tabla que armar.
//!
//! Las parejas se describen con la MISMA [`Secuencia`] del dueño del procesador
//! (`inferencia/atencion.rs`): quien llama decide igual que allí qué consultas se calculan y si se
//! emula el acumulador f16, y la gráfica no reinterpreta nada. La salida sigue el orden de
//! `atencion_lote`: las filas de cada pareja, una pareja tras otra.
//!
//! Puerta pública: [`TablaParejas`] y [`AtencionGpu`].

use super::controlador::{Arg, Bufer, Contexto, Funcion, Modulo};
use super::ptx::{pareja_atencion, ATENCION, D_CAB_ATENCION, HILOS_ATENCION, PALABRAS_PAREJA};
use super::tablas::TablasGpu;
use crate::error::ErrorGpu;
use crate::inferencia::atencion::{Geometria, Secuencia};
use std::sync::Arc;

/// Máximo de bloques en las dimensiones `y` y `z` de una rejilla (cabezas y parejas).
const MAX_REJILLA_YZ: usize = 65_535;

/// Lo que la tabla dice de las formas: lo valida el lanzador contra `qkv` y la salida.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FormaParejas {
    parejas: u32,
    /// Teselas de consultas de la pareja con más consultas (dimensión `x` de la rejilla).
    teselas: u32,
    /// Filas de `qkv` que hacen falta (la mayor `inicio + n`).
    filas_entrada: usize,
    /// Filas de la salida (todas las consultas de todas las parejas).
    filas_salida: usize,
}

/// Tabla de parejas de una atención, en vídeo (6 palabras por pareja, en el orden que fija
/// `ptx::pareja_atencion`).
pub struct TablaParejas {
    palabras: Bufer<u32>,
    forma: FormaParejas,
}

impl TablaParejas {
    /// Arma y sube la tabla en un búfer a su medida. Cada pareja escribe sus `c1 - c0` consultas
    /// a continuación de las de la anterior, como `atencion_lote`.
    ///
    /// # Errors
    ///
    /// Los de [`TablaParejas::escribir`], y [`ErrorGpu`] del controlador si la reserva falla.
    pub fn subir(
        contexto: &Arc<Contexto>,
        secuencias: &[Secuencia],
    ) -> Result<TablaParejas, ErrorGpu> {
        let mut tabla = TablaParejas::reservar(contexto, secuencias.len())?;
        tabla.escribir(secuencias)?;
        Ok(tabla)
    }

    /// Reserva sitio para `parejas` parejas, sin ninguna escrita (lanzar con ella es un error de
    /// uso hasta [`TablaParejas::escribir`]). Para quien reserva una vez y reescribe la tabla en
    /// cada pasada (la vía GPU del reranker).
    ///
    /// # Errors
    ///
    /// [`ErrorGpu::Uso`] si el tamaño desborda, y [`ErrorGpu`] del controlador si la reserva
    /// falla.
    pub fn reservar(contexto: &Arc<Contexto>, parejas: usize) -> Result<TablaParejas, ErrorGpu> {
        let Some(palabras) = parejas.checked_mul(PALABRAS_PAREJA) else {
            return Err(ErrorGpu::uso(format!(
                "atención: {parejas} parejas desbordan el tamaño"
            )));
        };
        Ok(TablaParejas {
            palabras: Bufer::reservar(contexto, palabras)?,
            forma: FormaParejas::VACIA,
        })
    }

    /// Escribe las parejas en la reserva (ver [`TablaParejas::subir`]). La copia va en la cola de
    /// la gráfica, detrás de lo ya lanzado: no pisa una atención anterior aún en curso.
    ///
    /// # Errors
    ///
    /// [`ErrorGpu::Uso`] si no hay parejas, si alguna es incoherente (`c0 < c1 <= n`), si hay más
    /// de las que caben en la rejilla o en la reserva o si las filas no caben en 31 bits (la
    /// tabla queda sin parejas escritas); y [`ErrorGpu`] del controlador si la copia falla.
    pub fn escribir(&mut self, secuencias: &[Secuencia]) -> Result<(), ErrorGpu> {
        self.forma = FormaParejas::VACIA;
        let (palabras, forma) = palabras_parejas(secuencias)?;
        self.palabras.subir(0, &palabras)?;
        self.forma = forma;
        Ok(())
    }

    /// Filas que escribe la atención (todas las consultas de todas las parejas).
    pub fn filas_salida(&self) -> usize {
        self.forma.filas_salida
    }
}

impl FormaParejas {
    /// Tabla sin parejas escritas: el lanzador la rechaza.
    const VACIA: FormaParejas = FormaParejas {
        parejas: 0,
        teselas: 0,
        filas_entrada: 0,
        filas_salida: 0,
    };
}

/// Palabras de la tabla y su forma.
///
/// Las filas (de entrada y de salida) se limitan a 31 bits: el núcleo las cuenta en 32 sin signo y
/// avanza las claves de 32 en 32, así que el margen evita cualquier vuelta.
fn palabras_parejas(secuencias: &[Secuencia]) -> Result<(Vec<u32>, FormaParejas), ErrorGpu> {
    let fallo = |motivo: String| Err(ErrorGpu::uso(format!("atención: {motivo}")));
    if secuencias.is_empty() || secuencias.len() > MAX_REJILLA_YZ {
        return fallo(format!(
            "{} parejas (de 1 a {MAX_REJILLA_YZ})",
            secuencias.len()
        ));
    }
    let limite = i32::MAX as usize;
    let mut palabras = Vec::with_capacity(secuencias.len() * PALABRAS_PAREJA);
    // Todo lo que se convierte cabe en 31 bits (comprobado antes de usarlo): no pierde nada.
    let a_u32 = |v: usize| u32::try_from(v).unwrap_or(u32::MAX);
    let (mut filas_salida, mut filas_entrada, mut teselas) = (0usize, 0usize, 0usize);
    for (i, s) in secuencias.iter().enumerate() {
        let (c0, c1) = s.consultas;
        let fin = s.inicio.checked_add(s.n).filter(|f| *f <= limite);
        let salida = filas_salida
            .checked_add(c1.saturating_sub(c0))
            .filter(|f| *f <= limite);
        let (Some(fin), Some(salida)) = (fin, salida) else {
            return fallo(format!("la pareja {i} se sale de 31 bits"));
        };
        if !(c0 < c1 && c1 <= s.n) {
            return fallo(format!(
                "la pareja {i} pide las consultas {c0}..{c1} de {} tokens",
                s.n
            ));
        }
        palabras.extend(pareja_atencion(
            a_u32(s.inicio),
            a_u32(s.n),
            (a_u32(c0), a_u32(c1)),
            s.emular,
            a_u32(filas_salida),
        ));
        filas_salida = salida;
        filas_entrada = filas_entrada.max(fin);
        teselas = teselas.max((c1 - c0).div_ceil(HILOS_ATENCION as usize));
    }
    Ok((
        palabras,
        FormaParejas {
            parejas: a_u32(secuencias.len()),
            teselas: a_u32(teselas),
            filas_entrada,
            filas_salida,
        },
    ))
}

/// Atención sin máscara por parejas (`atencion`, N4): la receta de `atencion::cabeza` con el
/// camino vectorial del procesador, bit a bit.
pub struct AtencionGpu {
    funcion: Funcion,
}

impl AtencionGpu {
    /// Resuelve el núcleo en el módulo cargado (por nombre, una sola vez, como `ProductoQ8`).
    ///
    /// # Errors
    ///
    /// [`ErrorGpu`] si el módulo no tiene el núcleo.
    pub fn nuevo(modulo: &Arc<Modulo>) -> Result<AtencionGpu, ErrorGpu> {
        Ok(AtencionGpu {
            funcion: modulo.funcion(ATENCION)?,
        })
    }

    /// Atención de las parejas de `tabla` sobre `qkv` (bits f16 `[filas][3 · ancho]`: q, k y v de
    /// cada fila, `ancho = n_cab · 64`) a `salida` (f32 `[tabla.filas_salida()][ancho]`), con la
    /// exponencial de `tablas`. Es asíncrono, como todo lanzamiento.
    ///
    /// # Errors
    ///
    /// [`ErrorGpu::Uso`] si las formas no cuadran (ver `forma_atencion`), sin lanzar nada; y
    /// [`ErrorGpu`] del controlador si el lanzamiento falla.
    pub fn lanzar(
        &self,
        qkv: &Bufer<u16>,
        geo: Geometria,
        tabla: &TablaParejas,
        tablas: &TablasGpu,
        salida: &mut Bufer<f32>,
    ) -> Result<(), ErrorGpu> {
        let rejilla = forma_atencion(geo, qkv.longitud(), &tabla.forma, salida.longitud())?;
        self.funcion.lanzar(
            rejilla,
            HILOS_ATENCION,
            0,
            &[
                Arg::bufer(qkv),
                Arg::bufer(&tabla.palabras),
                Arg::bufer(salida),
                Arg::bufer(tablas.exp()),
                Arg::u32(rejilla[1]),
            ],
        )
    }
}

/// Valida una atención y devuelve la rejilla `[teselas, cabezas, parejas]` (las cabezas son
/// también el parámetro `cabezas` del núcleo).
///
/// Reglas, por lo que hace el núcleo: una tabla con parejas escritas, cabezas de 64 valores y tantas de clave/valor como de
/// consulta (sin GQA, que el reranker no usa), entre 1 y el máximo de la rejilla; `qkv` con las
/// filas que pide la tabla y la salida con sitio para todas sus consultas.
fn forma_atencion(
    geo: Geometria,
    longitud_qkv: usize,
    forma: &FormaParejas,
    longitud_salida: usize,
) -> Result<[u32; 3], ErrorGpu> {
    let fallo = |motivo: &str| {
        Err(ErrorGpu::uso(format!(
            "atención de {} x {} cabezas de {} ({} parejas, qkv de {longitud_qkv}, salida de {longitud_salida}): {motivo}",
            geo.n_cab, geo.n_cab_kv, geo.d_cab, forma.parejas
        )))
    };
    if forma.parejas == 0 {
        return fallo("la tabla no tiene parejas escritas");
    }
    if geo.d_cab != D_CAB_ATENCION || geo.n_cab != geo.n_cab_kv {
        return fallo("el núcleo es de cabezas de 64 sin agrupar");
    }
    if geo.n_cab == 0 || geo.n_cab > MAX_REJILLA_YZ {
        return fallo("número de cabezas fuera de la rejilla");
    }
    let ancho = geo.n_cab * D_CAB_ATENCION;
    let entrada = forma.filas_entrada.checked_mul(3 * ancho);
    let salida = forma.filas_salida.checked_mul(ancho);
    if entrada.is_none_or(|e| e > longitud_qkv) {
        return fallo("qkv no tiene las filas que pide la tabla");
    }
    if salida.is_none_or(|s| s > longitud_salida) {
        return fallo("la salida no tiene sitio para todas las consultas");
    }
    let cabezas = u32::try_from(geo.n_cab).unwrap_or(u32::MAX);
    Ok([forma.teselas, cabezas, forma.parejas])
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn sec(inicio: usize, n: usize, consultas: (usize, usize)) -> Secuencia {
        Secuencia {
            inicio,
            n,
            consultas,
            emular: n < 64,
        }
    }

    const GEO: Geometria = Geometria {
        n_cab: 16,
        n_cab_kv: 16,
        d_cab: 64,
    };

    #[test]
    fn la_tabla_sigue_el_orden_de_atencion_lote() {
        let (p, f) = palabras_parejas(&[
            sec(0, 200, (0, 200)),
            sec(200, 30, (0, 1)),
            sec(230, 300, (5, 300)),
        ])
        .unwrap();
        assert_eq!(
            p,
            [
                0, 200, 0, 200, 0, 0, //
                200, 30, 0, 1, 1, 200, //
                230, 300, 5, 300, 0, 201
            ]
        );
        assert_eq!(
            f,
            FormaParejas {
                parejas: 3,
                teselas: 3,
                filas_entrada: 530,
                filas_salida: 496
            }
        );
        let ancho = 1024;
        assert_eq!(
            forma_atencion(GEO, 530 * 3 * ancho, &f, 496 * ancho).unwrap(),
            [3, 16, 3]
        );
    }

    #[test]
    fn tablas_y_formas_incoherentes_dan_error_tipado_sin_lanzar() {
        let malas = [
            palabras_parejas(&[]),
            palabras_parejas(&[sec(0, 10, (3, 3))]),
            palabras_parejas(&[sec(0, 10, (0, 11))]),
            palabras_parejas(&[sec(0, 0, (0, 0))]),
            palabras_parejas(&[sec(usize::MAX, 2, (0, 1))]),
            palabras_parejas(&[sec(i32::MAX as usize, 1, (0, 1))]),
            palabras_parejas(&vec![sec(0, 1, (0, 1)); MAX_REJILLA_YZ + 1]),
        ];
        for r in malas {
            assert!(matches!(r, Err(ErrorGpu::Uso { .. })), "{r:?}");
        }
        let (_, f) = palabras_parejas(&[sec(0, 100, (0, 100))]).unwrap();
        let (qkv, sal) = (100 * 3 * 1024, 100 * 1024);
        let otras = |n_cab, n_cab_kv, d_cab| Geometria {
            n_cab,
            n_cab_kv,
            d_cab,
        };
        for r in [
            forma_atencion(otras(16, 8, 64), qkv, &f, sal),  // GQA
            forma_atencion(otras(16, 16, 32), qkv, &f, sal), // otra cabeza
            forma_atencion(otras(0, 0, 64), qkv, &f, sal),   // sin cabezas
            forma_atencion(otras(70_000, 70_000, 64), usize::MAX, &f, usize::MAX),
            forma_atencion(GEO, qkv - 1, &f, sal), // qkv corto
            forma_atencion(GEO, qkv, &f, sal - 1), // salida corta
        ] {
            assert!(matches!(r, Err(ErrorGpu::Uso { .. })), "{r:?}");
        }
        assert!(forma_atencion(GEO, qkv, &f, sal).is_ok());
        // Una tabla reservada y sin escribir no se lanza.
        assert!(matches!(
            forma_atencion(GEO, qkv, &FormaParejas::VACIA, sal),
            Err(ErrorGpu::Uso { .. })
        ));
    }
}
