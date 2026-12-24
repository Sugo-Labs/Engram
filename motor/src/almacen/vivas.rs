//! Las memorias VIVAS (activas y con vector de trigger): dueño ÚNICO de qué es una vecina admisible
//! y de que las supersedidas se excluyan ANTES del corte de los `k` vecinos (DA-8, 5.1.0).
//!
//! Causa raíz que cierra: Node (y este motor hasta la 5.0) pedía los `k` vecinos a TODO el índice y
//! descartaba las supersedidas DESPUÉS. Una memoria muy corregida tiene gemelas supersedidas casi
//! idénticas que ocupan los primeros puestos del corte; ya tiradas, quedaban menos de `k` (o
//! ninguna) vecinas vivas aunque hubiera cupo. Aquí el conjunto de admitidas se pasa a la búsqueda
//! (`admitidos` del índice): los puestos los ocupan solo memorias vivas. Quien necesite vecinas
//! (aristas semánticas, contradicciones, reflexión; el recall queda pendiente de decisión) se las pide a este
//! módulo; ninguno recalcula «activas» ni decide su propio orden de corte y filtro. Las diferencias
//! legítimas entrarán como parámetro y los demás filtros (topic,
//! sector, fechas, `since`) siguen aplicándose DESPUÉS, sobre los `k`, como en Node.
//!
//! También es dueño de saber si las vivas han cambiado ([`HuellaDeVivas`]) y de la copia con la que
//! se buscan vecinas sin retener el almacén ([`CopiaDeVivas`]).
//!
//! Puerta pública: [`Vivas`], [`CopiaDeVivas`] y [`HuellaDeVivas`].

use std::collections::HashSet;

use super::id::IdMemoria;
use super::modelo::CampoFila;
use super::transaccion::Lectura;
use super::vectores::{IndiceVectorial, Vecino};
use super::Espacio;
use crate::error::ErrorAlmacen;

/// Única definición de «viva»: activa y con vector de trigger.
macro_rules! de_las_vivas {
    () => {
        " FROM memories m JOIN memory_vectors_trigger v ON v.memory_id = m.id WHERE m.superseded_by IS NULL"
    };
}

/// Los ids de las vivas, ascendentes (el orden en que Node recorre `memories_vec`: las sumas del
/// blanqueo y el orden de inserción de las aristas dependen de él).
pub(crate) const ACTIVAS_CON_VECTOR: &str =
    concat!("SELECT m.id", de_las_vivas!(), " ORDER BY m.id");

/// Cuántas vivas hay y su último cambio.
const HUELLA: &str = concat!(
    "SELECT COUNT(*), COALESCE(MAX(m.updated_at), 0)",
    de_las_vivas!()
);

/// Resumen barato de las vivas para saber si han cambiado. Un alta, una corrección o deshacer una
/// supersesión mueven la fecha; un borrado o una supersesión, la cuenta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HuellaDeVivas {
    cuantas: i64,
    ultimo_cambio: i64,
}

impl HuellaDeVivas {
    /// Lee la huella actual.
    ///
    /// # Errors
    ///
    /// [`ErrorAlmacen`] si falla la lectura en SQLite.
    pub fn de(l: &Lectura<'_>) -> Result<Self, ErrorAlmacen> {
        let fila = l.conexion().preparar(HUELLA)?.una(&[], |f| {
            Ok(Self {
                cuantas: f.entero(0)?,
                ultimo_cambio: f.entero(1)?,
            })
        })?;
        Ok(fila.unwrap_or(Self {
            cuantas: 0,
            ultimo_cambio: 0,
        }))
    }
}

/// Las vivas con una copia de sus vectores de trigger: permite buscar vecinas durante un cálculo
/// largo sin retener el almacén. Es una foto: quien escriba con ella comprueba antes qué sigue vivo.
pub struct CopiaDeVivas {
    vivas: Vivas,
    indice: IndiceVectorial,
}

impl CopiaDeVivas {
    /// Copia las vivas y sus vectores.
    ///
    /// # Errors
    ///
    /// [`ErrorAlmacen`] si falla la lectura en SQLite.
    pub fn de(l: &Lectura<'_>) -> Result<Self, ErrorAlmacen> {
        Ok(Self {
            vivas: Vivas::de(l)?,
            indice: l.copiar_espacio(Espacio::Trigger),
        })
    }

    /// Los ids de las vivas, ascendentes.
    pub fn ids(&self) -> &[IdMemoria] {
        self.vivas.ids()
    }

    /// Como [`Vivas::vecinos_de`], sobre la copia.
    ///
    /// # Errors
    ///
    /// [`ErrorAlmacen`] si el vector de `id` no es válido como consulta.
    pub fn vecinos_de(&self, id: IdMemoria, k: usize) -> Result<Vec<Vecino>, ErrorAlmacen> {
        self.indice
            .vecinos_de(Espacio::Trigger, id, k, Some(&self.vivas.miembros), &[])
    }
}

/// El conjunto de memorias vivas en un instante de lectura.
#[derive(Debug, Clone)]
pub struct Vivas {
    /// Ids en orden ascendente.
    orden: Vec<IdMemoria>,
    miembros: HashSet<IdMemoria>,
}

impl Vivas {
    /// Lee las memorias vivas (activas con vector de trigger).
    ///
    /// # Errors
    ///
    /// [`ErrorAlmacen`] si falla la lectura en SQLite.
    pub fn de(l: &Lectura<'_>) -> Result<Self, ErrorAlmacen> {
        let orden = l
            .conexion()
            .preparar(ACTIVAS_CON_VECTOR)?
            .filas(&[], |f| IdMemoria::leer(f, 0))?;
        let miembros = orden.iter().copied().collect();
        Ok(Self { orden, miembros })
    }

    /// Los ids de las vivas, ascendentes.
    pub fn ids(&self) -> &[IdMemoria] {
        &self.orden
    }

    /// ¿Es `id` una memoria viva?
    pub fn contiene(&self, id: IdMemoria) -> bool {
        self.miembros.contains(&id)
    }

    /// Los `k` vecinos más próximos del vector de trigger de `id` entre las vivas, ya sin
    /// supersedidas en el corte. Incluye al propio `id` si es viva (distancia ~0): quien lo descarta
    /// reserva su puesto con el `k + 1`.
    ///
    /// # Errors
    ///
    /// [`ErrorAlmacen`] si el vector de `id` no es válido como consulta.
    pub fn vecinos_de(
        &self,
        l: &Lectura<'_>,
        id: IdMemoria,
        k: usize,
    ) -> Result<Vec<Vecino>, ErrorAlmacen> {
        l.vecinos_de(Espacio::Trigger, id, k, Some(&self.miembros))
    }
}
