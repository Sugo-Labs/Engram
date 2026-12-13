//! Generación de PTX: el constructor genérico (`emisor`), sus instrucciones de reales (`reales`),
//! el contrato numérico del texto ([`contrato`]), las piezas comunes (`comun`, numéricas
//! incluidas) y un fichero por núcleo. En pruebas, además, `sondas`: núcleos que aplican cada
//! pieza numérica a un vector.
//!
//! El texto se genera en ejecución (decisión G-3) y las copias de `tests/datos/ptx/` solo sirven
//! para que cada cambio del PTX sea visible en git y para que una prueba exija que emisor y copia
//! coincidan; se regeneran con `cargo run --example emitir_ptx`.
//!
//! Puerta pública: [`modulo`], [`ModuloPtx`], [`Firma`], [`TipoParam`] y
//! [`contrato::revisar_texto`].

mod atencion;
mod comun;
pub mod contrato;
mod cuantizar;
mod emisor;
mod exp_rapida;
mod filas;
mod norma;
mod producto;
mod reales;
#[cfg(test)]
pub(super) mod sondas;
pub use atencion::{
    pareja as pareja_atencion, D_CAB as D_CAB_ATENCION, HILOS as HILOS_ATENCION,
    NOMBRE as ATENCION, PALABRAS_PAREJA,
};
pub use cuantizar::{BLOQUES_Q8_POR_BLOQUE, HILOS as HILOS_CUANTIZAR, NOMBRE as CUANTIZAR_Q8};
pub use filas::{HILOS as HILOS_REUNIR, NOMBRE as REUNIR_FILAS};
pub use norma::{
    COLUMNAS as COLUMNAS_NORMA, FILAS_POR_BLOQUE as FILAS_POR_BLOQUE_NORMA, HILOS as HILOS_NORMA,
    NOMBRE as RESIDUO_NORMA,
};
pub use producto::{Epilogo, TESELA};

use crate::error::ErrorPtx;
use crate::inferencia::dispositivo::Variante;
use emisor::{Destino, Isa, Modulo, Nucleo};
pub use emisor::{Firma, TipoParam};
pub(super) use exp_rapida::tabla as tabla_exp;

/// Módulo emitido: el texto que se entrega al controlador y la firma de cada núcleo, en el orden
/// del texto. Salen de la MISMA construcción, así que no pueden divergir.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuloPtx {
    /// Texto PTX del módulo.
    pub texto: String,
    /// Firmas de los núcleos que declara.
    pub firmas: Vec<Firma>,
}

/// Módulo PTX de la variante dada.
///
/// ISA 7.0 en las dos variantes (la de CUDA 11.0): exige controlador 450.36.06 en Linux o
/// 451.22 en Windows, o posterior, y `mma` m16n8k32 s8 existe desde ahí. Se elige la ISA más
/// baja que sirve, y no la del `nvcc` actual (9.3, que pide un controlador de 2026), para no
/// dejar fuera los controladores de las gráficas que aún se usan.
///
/// Las dos variantes tienen los mismos siete núcleos con los mismos nombres y firmas: solo cambia
/// el bucle del producto (y el destino del módulo), así que el anfitrión no las distingue.
///
/// # Errors
///
/// [`ErrorPtx::ContratoIncumplido`] si el texto emitido incumple el contrato numérico.
pub fn modulo(variante: Variante) -> Result<ModuloPtx, ErrorPtx> {
    let mut nucleos: Vec<Nucleo> = Epilogo::TODOS
        .into_iter()
        .map(|e| producto::nucleo(variante, e))
        .collect();
    nucleos.extend([
        cuantizar::nucleo(),
        norma::nucleo(),
        atencion::nucleo(),
        filas::nucleo(),
    ]);
    ensamblar(variante, nucleos)
}

/// Escribe un módulo con la ISA y el destino de la variante y lo entrega con sus firmas. Único
/// sitio que fija la cabecera: el de producción y el de las sondas de prueba salen de aquí.
fn ensamblar(variante: Variante, nucleos: Vec<Nucleo>) -> Result<ModuloPtx, ErrorPtx> {
    let modulo = Modulo {
        isa: Isa { mayor: 7, menor: 0 },
        destino: Destino::para(variante),
        nucleos,
    };
    Ok(ModuloPtx {
        texto: modulo.texto()?,
        firmas: modulo.nucleos.iter().map(Nucleo::firma).collect(),
    })
}
