//! Índice de vectores en memoria y búsqueda de vecinos con código propio (especificación §4).
//!
//! Qué es: una COPIA en memoria de las dos tablas `memory_vectors_trigger` y
//! `memory_vectors_lesson`, recorrida por fuerza bruta (el corpus real son ~2.100 vectores por
//! espacio y la búsqueda cuesta décimas de milisegundo; el prototipo del estudio midió 0,16 ms).
//! Sustituye a sqlite-vec con las MISMAS distancias al bit (`bloques`).
//!
//! Reparto: `bloques` guarda los vectores en bloques de 8 intercalados y calcula la distancia;
//! `carga` llena el índice desde las tablas nuevas o, en solo lectura sobre un fichero de Node sin
//! migrar, desde las `vec0`; aquí viven el tipo [`IndiceVectorial`], la validación de vectores
//! (DA-5) y la búsqueda con sus desempates.
//!
//! Coherencia (no la gestiona este módulo, lo hace `transaccion.rs`): el índice solo cambia
//! cuando SQLite CONFIRMA la transacción, vía `IndiceVectorial::aplicar`; mientras la
//! transacción está abierta, sus cambios viajan aparte como una lista de [`Cambio`] y las
//! búsquedas de esa misma transacción los ven fusionados con el índice confirmado.
//!
//! Desempate (DA-1): las distancias iguales se ordenan por `id` ascendente. En sqlite-vec el
//! orden de empate depende del hueco que ocupa cada vector en sus trozos de `vec0` (dentro de un
//! trozo gana el último hueco por el `<=` de `min_idx`, entre trozos el anterior por
//! `merge_sorted_lists`); ese orden se pierde con la migración y no era un contrato de nadie.
//! Solo empatan vectores idénticos (o colineales con el mismo redondeo).
//!
//! Sin tope propio: los topes de Node (3×, 50, 2.000 y 4.096) existen por sqlite-vec y los
//! replica `motor::recall` mientras dure la paridad.
//!
//! Puerta pública: [`IndiceVectorial`], [`Cambio`], [`Vecino`], [`validar`], los informes de
//! carga ([`InformeIndice`], [`InformeEspacioIndice`], [`OrigenCarga`]) y [`distancia_plana`].

mod bloques;
mod carga;

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet};

pub use bloques::distancia_plana;
use bloques::EspacioVec;
pub(crate) use carga::ids_malformados;
pub use carga::{InformeEspacioIndice, InformeIndice, OrigenCarga};

use super::esquema::Espacio;
use super::id::IdMemoria;
use crate::error::{ErrorAlmacen, MotivoVector};

/// Un vecino: id de la memoria y distancia coseno (`1 - similitud`), el `f32` exacto de
/// sqlite-vec. `similitud = 1 - distancia`, como hoy en JavaScript.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vecino {
    /// Id de la memoria.
    pub id: IdMemoria,
    /// Distancia coseno.
    pub distancia: f32,
}

/// Cambio de un vector pendiente de que SQLite confirme: alta o cambio (`Some`) o baja (`None`).
///
/// Los campos son del crate (auditoría 09/12, M4-12): un `Cambio` solo lo crea la `Transaccion`
/// del almacén DESPUÉS de validar el vector ([`validar`]); `IndiceVectorial::aplicar` confía en
/// esa validación (no puede fallar). Fuera del crate el tipo se ve en las firmas de lectura, pero
/// no se puede fabricar uno con un vector sin validar.
#[derive(Debug, Clone, PartialEq)]
pub struct Cambio {
    /// Espacio afectado.
    pub(crate) espacio: Espacio,
    /// Id de la memoria.
    pub(crate) id: IdMemoria,
    /// Vector nuevo, o `None` si se da de baja.
    pub(crate) vector: Option<Vec<f32>>,
}

/// Los dos espacios vectoriales en memoria.
pub struct IndiceVectorial {
    dimension: usize,
    trigger: EspacioVec,
    lesson: EspacioVec,
}

/// Valida un vector antes de dejarlo entrar al índice (DA-5, F-7 de Node) y devuelve su norma al
/// cuadrado. Por qué cada comprobación: otra dimensión rompe el producto escalar; un componente
/// no finito o una norma cero/desbordada dan distancia `NaN`, que descoloca el orden de TODOS los
/// vecinos (`vec0` aceptaba el vector nulo en silencio). `id` va vacío en una consulta.
///
/// # Errors
///
/// [`ErrorAlmacen`] si la dimensión no coincide, algún componente no es finito o la norma es cero o
/// se desborda.
pub fn validar(
    espacio: Espacio,
    id: Option<IdMemoria>,
    vector: &[f32],
    dimension: usize,
) -> Result<f32, ErrorAlmacen> {
    let rechazo = |motivo| ErrorAlmacen::Vector {
        espacio: espacio.etiqueta().to_owned(),
        id,
        motivo,
    };
    if vector.len() != dimension {
        return Err(rechazo(MotivoVector::Dimension {
            esperada: dimension,
            encontrada: vector.len(),
        }));
    }
    if vector.iter().any(|x| !x.is_finite()) {
        return Err(rechazo(MotivoVector::NoFinito));
    }
    let norma2 = bloques::norma_cuadrada(vector);
    if norma2 == 0.0 {
        Err(rechazo(MotivoVector::NormaNula))
    } else if !norma2.is_finite() {
        Err(rechazo(MotivoVector::NormaDesbordada))
    } else {
        Ok(norma2)
    }
}

/// Candidato del montón de selección. Orden total `(distancia, id)`: `total_cmp` para que ni un
/// `NaN` imprevisto pueda hacer entrar en pánico ni desordenar la selección.
#[derive(PartialEq)]
struct Candidato {
    distancia: f32,
    id: IdMemoria,
}

impl Eq for Candidato {}

impl PartialOrd for Candidato {
    fn partial_cmp(&self, otro: &Self) -> Option<Ordering> {
        Some(self.cmp(otro))
    }
}

impl Ord for Candidato {
    fn cmp(&self, otro: &Self) -> Ordering {
        self.distancia
            .total_cmp(&otro.distancia)
            .then(self.id.cmp(&otro.id))
    }
}

impl IndiceVectorial {
    /// Índice vacío para vectores de `dimension` componentes.
    pub fn vacio(dimension: usize) -> IndiceVectorial {
        IndiceVectorial {
            dimension,
            trigger: EspacioVec::nuevo(dimension),
            lesson: EspacioVec::nuevo(dimension),
        }
    }

    /// Dimensión de los vectores (la del perfil del embebedor).
    pub fn dimension(&self) -> usize {
        self.dimension
    }

    fn espacio(&self, e: Espacio) -> &EspacioVec {
        match e {
            Espacio::Trigger => &self.trigger,
            Espacio::Lesson => &self.lesson,
        }
    }

    fn espacio_mut(&mut self, e: Espacio) -> &mut EspacioVec {
        match e {
            Espacio::Trigger => &mut self.trigger,
            Espacio::Lesson => &mut self.lesson,
        }
    }

    /// Copia de un solo espacio (el otro queda vacío), para buscar en ella sin retener el almacén.
    pub(crate) fn copiar_espacio(&self, e: Espacio) -> IndiceVectorial {
        let mut copia = IndiceVectorial::vacio(self.dimension);
        *copia.espacio_mut(e) = self.espacio(e).clone();
        copia
    }

    /// Vectores confirmados en un espacio.
    pub fn len(&self, e: Espacio) -> usize {
        self.espacio(e).len()
    }

    /// ¿No hay ningún vector confirmado en ese espacio?
    pub fn esta_vacio(&self, e: Espacio) -> bool {
        self.espacio(e).len() == 0
    }

    /// ¿Hay vector confirmado para ese id?
    pub fn contiene(&self, e: Espacio, id: IdMemoria) -> bool {
        self.espacio(e).contiene(id)
    }

    /// Bytes aproximados que ocupa la copia en memoria (los dos espacios).
    pub fn bytes(&self) -> usize {
        self.trigger.bytes() + self.lesson.bytes()
    }

    /// Aplica los cambios de una transacción ya CONFIRMADA por SQLite, en el orden en que se
    /// anotaron. Solo toca memoria: no hay nada que pueda fallar. Los vectores ya se validaron
    /// al anotarlos; el `debug_assert` lo recuerda a quien construya un [`Cambio`] a mano. Es del
    /// crate (M4-12): su único llamador es `Almacen::escribir`, tras el `COMMIT`.
    pub(crate) fn aplicar(&mut self, cambios: Vec<Cambio>) {
        for c in cambios {
            match c.vector {
                Some(v) => {
                    let norma2 = bloques::norma_cuadrada(&v);
                    debug_assert!(norma2 > 0.0 && norma2.is_finite() && v.len() == self.dimension);
                    self.espacio_mut(c.espacio).poner(c.id, &v, norma2);
                }
                None => {
                    self.espacio_mut(c.espacio).quitar(c.id);
                }
            }
        }
    }

    /// El vector de `id` visto desde una transacción con `pendientes` (el último cambio anotado
    /// para ese id manda; sin cambio, el confirmado).
    pub fn vector(&self, e: Espacio, id: IdMemoria, pendientes: &[Cambio]) -> Option<Vec<f32>> {
        match pendientes
            .iter()
            .rev()
            .find(|c| c.espacio == e && c.id == id)
        {
            Some(c) => c.vector.clone(),
            None => self.espacio(e).vector(id),
        }
    }

    /// Los `k` vecinos más cercanos de `consulta` en un espacio, ordenados por `(distancia, id)`.
    /// Devuelve `min(k, n)`. Con `admitidos` (filtrar ANTES, decisión 7) solo compiten esos ids;
    /// sin él, compiten todos (filtrar después: lo hace quien llama, con los mismos topes de Node).
    ///
    /// `pendientes` son los cambios de la transacción abierta (vacío fuera de una): lo
    /// confirmado, menos los ids tocados, más los vectores pendientes, fusionado, que es lo que
    /// ve una búsqueda de sqlite-vec dentro de su propia conexión.
    ///
    /// La consulta se valida como un vector que se escribe (dimensión, finitos, norma): una
    /// consulta nula daría `NaN` en todas las distancias.
    ///
    /// # Errors
    ///
    /// [`ErrorAlmacen`] si la consulta no es un vector válido (dimensión, componentes finitos,
    /// norma no nula).
    pub fn vecinos(
        &self,
        e: Espacio,
        consulta: &[f32],
        k: usize,
        admitidos: Option<&HashSet<IdMemoria>>,
        pendientes: &[Cambio],
    ) -> Result<Vec<Vecino>, ErrorAlmacen> {
        let norma2_consulta = validar(e, None, consulta, self.dimension)?;
        if k == 0 {
            return Ok(Vec::new());
        }
        let raiz_consulta = f64::from(norma2_consulta).sqrt();

        // Estado vigente de los ids que la transacción ha tocado: el último cambio manda.
        let mut tocados: HashMap<IdMemoria, Option<&[f32]>> = HashMap::new();
        for c in pendientes.iter().filter(|c| c.espacio == e) {
            tocados.insert(c.id, c.vector.as_deref());
        }
        let ocultos: HashSet<IdMemoria> = tocados.keys().copied().collect();

        // Montón máximo de tamaño k: la raíz es el PEOR de los k mejores y se descarta al llegar
        // uno mejor. O(n log k) sin ordenar todo.
        let mut mejores: BinaryHeap<Candidato> = BinaryHeap::with_capacity(k.min(4_096) + 1);
        let mut ofrecer = |id: IdMemoria, distancia: f32| {
            let c = Candidato { distancia, id };
            if mejores.len() < k {
                mejores.push(c);
            } else if mejores.peek().is_some_and(|peor| c < *peor) {
                mejores.pop();
                mejores.push(c);
            }
        };
        self.espacio(e)
            .recorrer(consulta, raiz_consulta, admitidos, &ocultos, &mut ofrecer);
        for (id, vector) in tocados {
            if let Some(v) = vector.filter(|_| admitidos.is_none_or(|a| a.contains(&id))) {
                ofrecer(id, distancia_plana(v, consulta));
            }
        }
        Ok(mejores
            .into_sorted_vec()
            .into_iter()
            .map(|c| Vecino {
                id: c.id,
                distancia: c.distancia,
            })
            .collect())
    }

    /// Como [`IndiceVectorial::vecinos`] con el vector guardado de `id` como consulta. INCLUYE al
    /// propio `id` (distancia ~0), igual que `MATCH (SELECT embedding ...)` de sqlite-vec: Node lo
    /// excluye después, con el `k` ya gastado, y la paridad lo exige. Sin vector, no hay vecinos.
    ///
    /// # Errors
    ///
    /// [`ErrorAlmacen`] si el vector de `id` no es válido como consulta.
    pub fn vecinos_de(
        &self,
        e: Espacio,
        id: IdMemoria,
        k: usize,
        admitidos: Option<&HashSet<IdMemoria>>,
        pendientes: &[Cambio],
    ) -> Result<Vec<Vecino>, ErrorAlmacen> {
        match self.vector(e, id, pendientes) {
            Some(v) => self.vecinos(e, &v, k, admitidos, pendientes),
            None => Ok(Vec::new()),
        }
    }

    /// ¿Tienen los dos índices exactamente los mismos vectores (mismos ids y mismos bits)? Es la
    /// comprobación «índice == tablas» de `verificar` y de las pruebas de propiedades.
    pub fn equivale(&self, otro: &IndiceVectorial) -> bool {
        self.dimension == otro.dimension
            && Espacio::TODOS.iter().all(|e| {
                let (a, b) = (self.espacio(*e), otro.espacio(*e));
                a.len() == b.len()
                    && a.ids().iter().all(|id| {
                        let (va, vb) = (a.vector(*id), b.vector(*id));
                        match (va, vb) {
                            (Some(x), Some(y)) => {
                                x.iter().zip(&y).all(|(p, q)| p.to_bits() == q.to_bits())
                            }
                            _ => false,
                        }
                    })
            })
    }
}

#[cfg(test)]
mod pruebas;
