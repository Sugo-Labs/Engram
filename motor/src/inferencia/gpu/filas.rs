//! Lanzamiento de la reunión de filas (`reunir_filas`, N5) con validación: la lista de filas en
//! vídeo ([`IndicesFilas`]) y el lanzador ([`ReunirFilas`]).
//!
//! Por qué la lista es un tipo y no un búfer suelto: el núcleo lee la fila de origen de la propia
//! lista, y un índice fuera del origen sería una lectura fuera de la reserva dentro de la gráfica
//! (G-7). La lista se arma desde el procesador, que conoce los índices: aquí se guarda el mayor y
//! el lanzador lo comprueba contra el origen antes de lanzar.
//!
//! Puerta pública: [`IndicesFilas`] y [`ReunirFilas`].

use super::controlador::{Arg, Bufer, Contexto, Funcion, Modulo};
use super::ptx::{HILOS_REUNIR, REUNIR_FILAS};
use crate::error::ErrorGpu;
use std::sync::Arc;

/// Máximo de bloques en la dimensión `x` de una rejilla (una fila de destino por bloque).
const MAX_REJILLA_X: usize = i32::MAX as usize;

/// Lista de filas de origen en vídeo, en el orden del destino.
pub struct IndicesFilas {
    bufer: Bufer<u32>,
    cuantas: usize,
    /// El mayor índice de la lista.
    mayor: usize,
}

impl IndicesFilas {
    /// Sube la lista en un búfer a su medida.
    ///
    /// # Errors
    ///
    /// Los de [`IndicesFilas::escribir`], y [`ErrorGpu`] del controlador si la reserva falla.
    pub fn subir(contexto: &Arc<Contexto>, filas: &[u32]) -> Result<IndicesFilas, ErrorGpu> {
        let mut lista = IndicesFilas::reservar(contexto, filas.len())?;
        lista.escribir(filas)?;
        Ok(lista)
    }

    /// Reserva sitio para `capacidad` filas, sin ninguna escrita (lanzar con ella es un error de
    /// uso hasta [`IndicesFilas::escribir`]). Para quien reserva una vez y reescribe la lista en
    /// cada pasada (la vía GPU del reranker).
    ///
    /// # Errors
    ///
    /// [`ErrorGpu`] del controlador si la reserva falla.
    pub fn reservar(contexto: &Arc<Contexto>, capacidad: usize) -> Result<IndicesFilas, ErrorGpu> {
        Ok(IndicesFilas {
            bufer: Bufer::reservar(contexto, capacidad)?,
            cuantas: 0,
            mayor: 0,
        })
    }

    /// Escribe la lista en la reserva. La copia va en la cola de la gráfica, detrás de lo ya
    /// lanzado: no pisa una reunión anterior aún en curso.
    ///
    /// # Errors
    ///
    /// [`ErrorGpu::Uso`] si está vacía, si tiene más filas de las que caben en la rejilla o en la
    /// reserva (la lista queda vacía); y [`ErrorGpu`] del controlador si la copia falla.
    pub fn escribir(&mut self, filas: &[u32]) -> Result<(), ErrorGpu> {
        self.cuantas = 0;
        if filas.is_empty() || filas.len() > MAX_REJILLA_X {
            return Err(ErrorGpu::uso(format!(
                "reunir {} filas (de 1 a {MAX_REJILLA_X})",
                filas.len()
            )));
        }
        self.bufer.subir(0, filas)?;
        self.mayor = filas.iter().copied().max().unwrap_or(0) as usize;
        self.cuantas = filas.len();
        Ok(())
    }

    /// Filas de la lista (las del destino).
    pub fn cuantas(&self) -> usize {
        self.cuantas
    }
}

/// Reunión de filas (`reunir_filas`, N5): copia exacta, bit a bit.
pub struct ReunirFilas {
    funcion: Funcion,
}

impl ReunirFilas {
    /// Resuelve el núcleo en el módulo cargado (por nombre, una sola vez, como `ProductoQ8`).
    ///
    /// # Errors
    ///
    /// [`ErrorGpu`] si el módulo no tiene el núcleo.
    pub fn nuevo(modulo: &Arc<Modulo>) -> Result<ReunirFilas, ErrorGpu> {
        Ok(ReunirFilas {
            funcion: modulo.funcion(REUNIR_FILAS)?,
        })
    }

    /// `destino[i] = origen[filas[i]]` para cada fila de la lista, filas de `ancho` valores. Es
    /// asíncrono, como todo lanzamiento.
    ///
    /// # Errors
    ///
    /// [`ErrorGpu::Uso`] si las formas no cuadran (ver `forma_reunir`), sin lanzar nada; y
    /// [`ErrorGpu`] del controlador si el lanzamiento falla.
    pub fn lanzar(
        &self,
        origen: &Bufer<f32>,
        ancho: usize,
        filas: &IndicesFilas,
        destino: &mut Bufer<f32>,
    ) -> Result<(), ErrorGpu> {
        let [cuantas, ancho] = forma_reunir(
            ancho,
            (filas.cuantas, filas.mayor),
            origen.longitud(),
            destino.longitud(),
        )?;
        self.funcion.lanzar(
            [cuantas, 1, 1],
            HILOS_REUNIR,
            0,
            &[
                Arg::bufer(origen),
                Arg::bufer(&filas.bufer),
                Arg::bufer(destino),
                Arg::u32(ancho),
            ],
        )
    }
}

/// Valida una reunión y devuelve `[filas, ancho]` para el núcleo.
///
/// Reglas, por lo que hace el núcleo: una lista con filas escritas, `ancho >= 1` y dentro de un
/// `u32`; el origen contiene la
/// fila del mayor índice; el destino tiene sitio para todas las filas de la lista.
fn forma_reunir(
    ancho: usize,
    (cuantas, mayor): (usize, usize),
    longitud_origen: usize,
    longitud_destino: usize,
) -> Result<[u32; 2], ErrorGpu> {
    let fallo = |motivo: &str| {
        Err(ErrorGpu::uso(format!(
            "reunir {cuantas} filas de {ancho} (mayor índice {mayor}, origen de {longitud_origen}, destino de {longitud_destino}): {motivo}"
        )))
    };
    if ancho == 0 {
        return fallo("filas vacías");
    }
    if cuantas == 0 {
        return fallo("la lista no tiene filas escritas");
    }
    let origen = mayor.checked_add(1).and_then(|f| f.checked_mul(ancho));
    if origen.is_none_or(|o| o > longitud_origen) {
        return fallo("un índice se sale del origen");
    }
    if cuantas
        .checked_mul(ancho)
        .is_none_or(|d| d > longitud_destino)
    {
        return fallo("el destino no tiene sitio para todas las filas");
    }
    match (u32::try_from(cuantas), u32::try_from(ancho)) {
        (Ok(cuantas), Ok(ancho)) => Ok([cuantas, ancho]),
        _ => fallo("las filas o el ancho no caben en un entero de 32 bits"),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn la_reunion_acepta_las_filas_cls_del_reranker() {
        // 30 parejas: sus CLS en un origen de 6016 filas de 1024.
        assert_eq!(
            forma_reunir(1024, (30, 5800), 6016 * 1024, 30 * 1024).unwrap(),
            [30, 1024]
        );
        assert_eq!(forma_reunir(1, (1, 0), 1, 1).unwrap(), [1, 1]);
    }

    #[test]
    fn reuniones_incoherentes_dan_error_tipado_sin_lanzar() {
        let malas = [
            forma_reunir(0, (1, 0), 1 << 20, 1 << 20),    // ancho nulo
            forma_reunir(1024, (1, 10), 10 * 1024, 1024), // índice fuera del origen
            forma_reunir(1024, (3, 0), 1024, 3 * 1024 - 1), // destino corto
            forma_reunir(usize::MAX, (2, 0), usize::MAX, usize::MAX), // desborda
            forma_reunir(1, (1, usize::MAX), usize::MAX, 1), // índice + 1 desborda
            forma_reunir(1 << 32, (1, 0), usize::MAX, usize::MAX), // ancho fuera de 32 bits
            forma_reunir(1024, (0, 0), 1 << 20, 1 << 20), // lista reservada sin escribir
        ];
        for r in malas {
            assert!(matches!(r, Err(ErrorGpu::Uso { .. })), "{r:?}");
        }
    }
}
