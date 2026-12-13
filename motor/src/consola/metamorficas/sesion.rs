//! Lo que comparten las propiedades: el almacén (una copia), los modelos y las dos operaciones
//! que repiten (recuperar una frase, insertar una memoria de prueba).
//!
//! El recall entra por [`recuperar_con_opciones`] y las altas por [`alta`], las mismas puertas que
//! usan las herramientas: el banco prueba el producto real, no un camino paralelo.
//!
//! Puerta pública: [`Sesion`].

use crate::almacen::memorias::{alta, NuevaMemoria};
use crate::almacen::Almacen;
use crate::consola::recuperar::recuperar_con_opciones;
use crate::herramientas::{EntornoHerramientas, FuenteDeDocumento};
use crate::json::{Objeto, Valor};
use crate::recall::{EntornoRecall, FilaRecall, FuenteDeConsulta};

/// Estado de una ejecución del banco metamórfico.
pub struct Sesion<'a> {
    /// La copia de la base sobre la que se mide (se muta: distractores, aristas, exposiciones).
    pub almacen: Almacen,
    /// Quien embebe consultas.
    pub consultas: &'a dyn FuenteDeConsulta,
    /// Quien embebe documentos.
    pub documentos: &'a dyn FuenteDeDocumento,
    /// Entorno del recall.
    pub recall: EntornoRecall,
    /// Umbrales de captura (el dueño del aviso de casi-duplicado).
    pub captura: EntornoHerramientas,
    /// Instante de las llamadas.
    pub ahora: i64,
}

impl Sesion<'_> {
    /// Recall de `texto` con las opciones dadas (en forma de Node).
    ///
    /// # Errors
    /// El mensaje del fallo del embebedor o del recall.
    pub fn recuperar(&mut self, texto: &str, opciones: &Objeto) -> Result<Vec<FilaRecall>, String> {
        let vector = self
            .consultas
            .vector_de_consulta(texto)
            .map_err(|e| e.to_string())?;
        recuperar_con_opciones(
            &mut self.almacen,
            &vector,
            texto,
            opciones,
            &self.recall,
            self.ahora,
        )
    }

    /// Recall con solo `top_k`, que es lo que piden casi todas las propiedades.
    ///
    /// # Errors
    /// Como [`Sesion::recuperar`].
    pub fn recuperar_top(&mut self, texto: &str, top_k: usize) -> Result<Vec<FilaRecall>, String> {
        let mut o = Objeto::new();
        o.insertar("top_k", Valor::Numero(top_k as f64));
        self.recuperar(texto, &o)
    }

    /// Inserta una memoria con los vectores de su trigger y su lesson. Devuelve su id.
    ///
    /// # Errors
    /// El mensaje del fallo del embebedor o del almacén.
    pub fn insertar(&mut self, mut memoria: NuevaMemoria) -> Result<i64, String> {
        memoria.vector = self
            .documentos
            .vector_de_documento(&memoria.trigger)
            .map_err(|e| e.to_string())?;
        memoria.vector_leccion = Some(
            self.documentos
                .vector_de_documento(&memoria.lesson)
                .map_err(|e| e.to_string())?,
        );
        self.almacen
            .escribir(|t| alta(t, &memoria))
            .map(|r| r.id.valor())
            .map_err(|e| e.mensaje_cliente())
    }
}

/// Posición de `id` en las filas, si está.
pub fn posicion(filas: &[FilaRecall], id: i64) -> Option<usize> {
    filas.iter().position(|f| f.memoria.id.valor() == id)
}

/// Ids de las filas, en orden.
pub fn ids(filas: &[FilaRecall]) -> Vec<i64> {
    filas.iter().map(|f| f.memoria.id.valor()).collect()
}

/// Id del primero de las filas, si hay.
pub fn primero(filas: &[FilaRecall]) -> Option<i64> {
    filas.first().map(|f| f.memoria.id.valor())
}
