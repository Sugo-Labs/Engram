//! Colores que manda JS, validados y empaquetados en el uniforme `Paleta` de los sombreadores.
//!
//! El pintor NO decide colores (dueño: `vista/estilo.js` con `mapa.css`, spec apartado 17): recibe
//! uno por clase de línea, el fondo, el neutro (anillos del punto señalado) y la lista de colores de
//! nodo a la que apunta el índice de color de cada nodo. Qué color lleva cada nodo (el de su
//! proyecto encendido o el neutro) también lo decide JS: aquí solo se guarda y se valida.
//!
//! Formato de entrada: componentes RGB en 0..1, sin gamma (los mismos números del color CSS
//! divididos entre 255), en arreglos planos `[r, g, b, r, g, b, ...]`.

use bytemuck::{Pod, Zeroable};

use crate::error::{ErrorPintor, Resultado};

/// Máximo de colores de nodo. La paleta de proyectos de `estilo.js` tiene 5 y el neutro 1: sobra
/// margen sin hacer crecer el uniforme.
pub const MAX_COLORES: usize = 16;

/// Uniforme `Paleta` tal cual lo ve el sombreador (`comun.wgsl`). 352 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct UniformePaleta {
    /// Color por clase de línea: parecido, hermanas, juntas, entidad (`escena::Clase`).
    pub clases: [[f32; 4]; 4],
    /// Color del fondo.
    pub fondo: [f32; 4],
    /// Color neutro: anillos del punto señalado y de sus vecinos.
    pub neutro: [f32; 4],
    /// Colores de nodo; el índice de color de cada nodo apunta aquí.
    pub colores: [[f32; 4]; MAX_COLORES],
}

/// Paleta validada: el uniforme y cuántos colores de nodo trae (los índices de nodo deben quedar
/// por debajo).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paleta {
    uniforme: UniformePaleta,
    num_colores: usize,
}

impl Paleta {
    /// Valida y empaqueta los colores recibidos.
    ///
    /// # Errors
    /// [`ErrorPintor::DatoInvalido`] si alguna longitud no es la esperada (`clases` 12, `fondo` 3,
    /// `neutro` 3, `colores` múltiplo de 3 con 1 a [`MAX_COLORES`] colores) o algún componente no
    /// es un número finito entre 0 y 1.
    pub fn nueva(
        clases: &[f32],
        fondo: &[f32],
        neutro: &[f32],
        colores: &[f32],
    ) -> Resultado<Self> {
        let mut u = UniformePaleta::zeroed();
        let clases_rgb = trios("clases", clases)?;
        if clases_rgb.len() != u.clases.len() {
            return Err(ErrorPintor::dato(
                "clases",
                format!(
                    "hacen falta 4 colores (12 números), llegan {}",
                    clases.len()
                ),
            ));
        }
        for (destino, rgb) in u.clases.iter_mut().zip(&clases_rgb) {
            *destino = *rgb;
        }
        u.fondo = uno("fondo", fondo)?;
        u.neutro = uno("neutro", neutro)?;
        let nodo_rgb = trios("colores", colores)?;
        if nodo_rgb.is_empty() || nodo_rgb.len() > MAX_COLORES {
            return Err(ErrorPintor::dato(
                "colores",
                format!(
                    "hacen falta de 1 a {MAX_COLORES} colores, llegan {}",
                    nodo_rgb.len()
                ),
            ));
        }
        for (destino, rgb) in u.colores.iter_mut().zip(&nodo_rgb) {
            *destino = *rgb;
        }
        Ok(Self {
            uniforme: u,
            num_colores: nodo_rgb.len(),
        })
    }

    /// Uniforme listo para subir a la GPU.
    pub fn uniforme(&self) -> &UniformePaleta {
        &self.uniforme
    }

    /// Número de colores de nodo: todo índice de color de nodo tiene que ser menor.
    pub fn num_colores(&self) -> usize {
        self.num_colores
    }
}

/// Parte un arreglo plano en colores `[r, g, b, 1]` validados.
fn trios(campo: &'static str, plano: &[f32]) -> Resultado<Vec<[f32; 4]>> {
    if !plano.len().is_multiple_of(3) {
        return Err(ErrorPintor::dato(
            campo,
            format!("{} números no son tríos RGB", plano.len()),
        ));
    }
    if let Some((i, v)) = plano
        .iter()
        .enumerate()
        .find(|(_, v)| !(v.is_finite() && (0.0..=1.0).contains(*v)))
    {
        return Err(ErrorPintor::dato(
            campo,
            format!("componente {i} = {v} fuera de 0..1"),
        ));
    }
    Ok(plano
        .as_chunks::<3>()
        .0
        .iter()
        .map(|&[r, g, b]| [r, g, b, 1.0])
        .collect())
}

/// Un solo color.
fn uno(campo: &'static str, plano: &[f32]) -> Resultado<[f32; 4]> {
    match trios(campo, plano)?.as_slice() {
        [c] => Ok(*c),
        _ => Err(ErrorPintor::dato(
            campo,
            format!("hace falta 1 color (3 números), llegan {}", plano.len()),
        )),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    const CLASES: [f32; 12] = [
        0.18, 0.83, 1.0, 0.3, 0.49, 1.0, 0.69, 0.42, 1.0, 0.35, 0.42, 0.54,
    ];

    #[test]
    fn empaqueta_en_orden() {
        let p = Paleta::nueva(
            &CLASES,
            &[0.035, 0.039, 0.067],
            &[0.6, 0.6, 0.6],
            &[0.4, 0.44, 0.58, 0.54, 0.82, 0.52],
        )
        .unwrap();
        assert_eq!(p.num_colores(), 2);
        let u = p.uniforme();
        assert_eq!(u.clases[1], [0.3, 0.49, 1.0, 1.0]);
        assert_eq!(u.fondo, [0.035, 0.039, 0.067, 1.0]);
        assert_eq!(u.colores[1], [0.54, 0.82, 0.52, 1.0]);
        assert_eq!(u.colores[2], [0.0; 4]);
        assert_eq!(std::mem::size_of::<UniformePaleta>(), 352);
    }

    #[test]
    fn rechaza_longitudes_y_valores_malos() {
        let bien = [0.5f32; 3];
        type Caso<'a> = (&'a [f32], &'a [f32], &'a [f32], &'a [f32]);
        let casos: [Caso<'_>; 6] = [
            (&CLASES[..9], &bien, &bien, &bien),
            (&CLASES, &[0.5, 0.5], &bien, &bien),
            (&CLASES, &bien, &[0.5, f32::NAN, 0.5], &bien),
            (&CLASES, &bien, &bien, &[]),
            (&CLASES, &bien, &bien, &[1.5, 0.0, 0.0]),
            (&CLASES, &bien, &bien, &[0.5; 3 * (MAX_COLORES + 1)]),
        ];
        for (c, f, n, k) in casos {
            assert!(matches!(
                Paleta::nueva(c, f, n, k),
                Err(ErrorPintor::DatoInvalido { .. })
            ));
        }
    }
}
