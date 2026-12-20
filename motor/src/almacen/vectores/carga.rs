//! Carga del índice de vectores (especificación §4.2): desde las tablas nuevas, o desde las
//! `vec0` de un fichero de Node sin migrar (solo lectura, decisión 1 a del dueño).
//!
//! Por qué dos orígenes y no uno: tras la migración 2 la verdad son `memory_vectors_*`; pero Rust
//! puede abrir EN SOLO LECTURA el fichero real de un Engram 4.x aún sin migrar (órdenes de
//! consola de lectura, comparar en vivo contra Node), y ahí los vectores solo existen en las
//! tablas sombra de `vec0`, que se leen con el decodificador de la migración (DRY,
//! `esquema::vec0`). Los dos caminos aplican el MISMO criterio de admisión, así que la carga de
//! solo lectura desde `vec0` y la carga tras migrar dan el mismo índice (es una de las pruebas).
//!
//! Qué se deja fuera y se cuenta (nunca hay pánico): vectores de memorias inexistentes o de tipos
//! no embebibles (los deja una herramienta externa sin `foreign_keys`, o el F-1 de Node:
//! `ajenos`) y vectores con longitud distinta, valores no finitos o norma cero/desbordada
//! (`malformados`). Quien abre los lleva a `health` como aviso; `verificar` (paso 9) los limpia.
//!
//! Atomicidad: quien llama debe tener abierta una transacción de lectura (`leer_coherente`) para
//! que `COUNT(*)`, el `JOIN` y las lecturas de `vec0` vean la misma instantánea aunque otro
//! proceso esté escribiendo.

use std::time::Instant;

use super::{validar, IndiceVectorial};
use crate::almacen::esquema::{leer_de_vec0, memorias_embebibles, DeVec0, Espacio};
use crate::almacen::id::IdMemoria;
use crate::almacen::modelo::{tipos_no_embebibles_sql, tipos_sin_lesson_sql};
use crate::almacen::sqlite::Conexion;
use crate::error::ErrorAlmacen;

/// De dónde salieron los vectores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrigenCarga {
    /// `memory_vectors_trigger` y `memory_vectors_lesson` (esquema 2).
    Tablas,
    /// Las sombras de las `vec0` de sqlite-vec (fichero de Node sin migrar, solo lectura).
    Vec0,
}

/// Qué pasó al cargar un espacio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InformeEspacioIndice {
    /// El espacio.
    pub espacio: Espacio,
    /// Vectores que entraron al índice.
    pub cargados: u64,
    /// Vectores dejados fuera por ser de una memoria inexistente o de un tipo no embebible.
    pub ajenos: u64,
    /// Vectores dejados fuera por longitud, valores o norma inválidos.
    pub malformados: u64,
    /// Por qué no se cargó el espacio entero (sin `vec0`, forma desconocida, otra dimensión).
    pub omitido: Option<String>,
}

impl InformeEspacioIndice {
    fn nuevo(espacio: Espacio) -> InformeEspacioIndice {
        InformeEspacioIndice {
            espacio,
            cargados: 0,
            ajenos: 0,
            malformados: 0,
            omitido: None,
        }
    }
}

/// Resultado de una carga.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InformeIndice {
    /// Origen de los vectores.
    pub origen: OrigenCarga,
    /// Informe del espacio del trigger.
    pub trigger: InformeEspacioIndice,
    /// Informe del espacio de la lesson.
    pub lesson: InformeEspacioIndice,
    /// Tiempo de la carga, en milisegundos.
    pub milisegundos: u64,
}

impl InformeIndice {
    /// Informe de un espacio.
    pub fn de(&self, e: Espacio) -> &InformeEspacioIndice {
        match e {
            Espacio::Trigger => &self.trigger,
            Espacio::Lesson => &self.lesson,
        }
    }
}

const CARGAR_TRIGGER: &str = concat!(
    "SELECT v.memory_id, v.embedding FROM memory_vectors_trigger v JOIN memories m ON m.id = v.memory_id WHERE COALESCE(m.type, 'memory') NOT IN ",
    tipos_no_embebibles_sql!(),
    " ORDER BY v.memory_id"
);
const CARGAR_LESSON: &str = concat!(
    "SELECT v.memory_id, v.embedding FROM memory_vectors_lesson v JOIN memories m ON m.id = v.memory_id WHERE COALESCE(m.type, 'memory') NOT IN ",
    tipos_sin_lesson_sql!(),
    " ORDER BY v.memory_id"
);
const CONTAR_TRIGGER: &str = "SELECT COUNT(*) FROM memory_vectors_trigger";
const CONTAR_LESSON: &str = "SELECT COUNT(*) FROM memory_vectors_lesson";

fn sql_de(e: Espacio) -> (&'static str, &'static str) {
    match e {
        Espacio::Trigger => (CARGAR_TRIGGER, CONTAR_TRIGGER),
        Espacio::Lesson => (CARGAR_LESSON, CONTAR_LESSON),
    }
}

/// Bytes de un vector guardado a `f32` little-endian dentro de `vector` (se reutiliza el búfer).
/// Devuelve `false` si la longitud no era múltiplo de 4: sobra resto, el recuento de componentes ya
/// no cuadra y `validar` lo rechaza. Única decodificación de las tablas nuevas: la comparten la
/// carga y `ids_malformados` para que «cargable» y «reparable» no puedan discrepar.
fn decodificar(bytes: &[u8], vector: &mut Vec<f32>) -> bool {
    vector.clear();
    // `as_chunks`: grupos de 4 bytes.
    let (palabras, resto) = bytes.as_chunks::<4>();
    vector.extend(palabras.iter().map(|b| f32::from_le_bytes(*b)));
    resto.is_empty()
}

/// Ids de las filas de un espacio que la carga dejaría fuera por MALFORMADAS (longitud, valores o
/// norma inválidos) y que SÍ pertenecen a una memoria embebible (las de memoria inexistente o de
/// tipo no embebible son «ajenas» y las cuenta otro criterio). Es lo que retira `reparar`.
pub(crate) fn ids_malformados(
    c: &Conexion,
    e: Espacio,
    dimension: usize,
) -> Result<Vec<IdMemoria>, ErrorAlmacen> {
    let mut ids = Vec::new();
    let mut vector: Vec<f32> = Vec::with_capacity(dimension);
    c.preparar(sql_de(e).0)?.filas(&[], |f| {
        // Una fila con id < 1 no puede pertenecer a una memoria: es «ajena», no reparable aquí.
        let Ok(id) = IdMemoria::nuevo(f.entero(0)?) else {
            return Ok(());
        };
        let completo = decodificar(f.bytes(1)?, &mut vector);
        if !completo || validar(e, Some(id), &vector, dimension).is_err() {
            ids.push(id);
        }
        Ok(())
    })?;
    Ok(ids)
}

impl IndiceVectorial {
    /// Carga el índice desde las tablas del esquema 2. El `JOIN` con `memories` descarta de un
    /// golpe huérfanos y tipos no embebibles; `COUNT(*)` dice cuántos eran para el aviso.
    pub(crate) fn cargar_de_tablas(
        c: &Conexion,
        dimension: usize,
    ) -> Result<(IndiceVectorial, InformeIndice), ErrorAlmacen> {
        let inicio = Instant::now();
        let mut indice = IndiceVectorial::vacio(dimension);
        let mut informes = Espacio::TODOS.map(InformeEspacioIndice::nuevo);
        for informe in &mut informes {
            let e = informe.espacio;
            let (cargar, contar) = sql_de(e);
            let total = c
                .preparar(contar)?
                .una(&[], |f| f.entero(0))?
                .map_or(0, |n| u64::try_from(n).unwrap_or(0));
            let espacio = indice.espacio_mut(e);
            // Un solo búfer reutilizado: sin una asignación por vector.
            let mut vector: Vec<f32> = Vec::with_capacity(dimension);
            c.preparar(cargar)?.filas(&[], |f| {
                // Id < 1: no es de ninguna memoria, cae en el balance de «ajenos» (total - resto).
                let Ok(id) = IdMemoria::nuevo(f.entero(0)?) else {
                    return Ok(());
                };
                let bytes = f.bytes(1)?;
                let completo = decodificar(bytes, &mut vector);
                match validar(e, Some(id), &vector, dimension) {
                    Ok(norma2) if completo => {
                        espacio.poner(id, &vector, norma2);
                        informe.cargados += 1;
                    }
                    _ => informe.malformados += 1,
                }
                Ok(())
            })?;
            informe.ajenos = total.saturating_sub(informe.cargados + informe.malformados);
        }
        let [trigger, lesson] = informes;
        let informe = InformeIndice {
            origen: OrigenCarga::Tablas,
            trigger,
            lesson,
            milisegundos: milisegundos(inicio),
        };
        Ok((indice, informe))
    }

    /// Carga el índice desde las `vec0` de un fichero de Node sin migrar, con el decodificador de
    /// la migración y los mismos descartes que ella (memoria inexistente, tipo no embebible,
    /// vector nulo). Solo lee.
    pub(crate) fn cargar_de_vec0(
        c: &Conexion,
        dimension: usize,
    ) -> Result<(IndiceVectorial, InformeIndice), ErrorAlmacen> {
        let inicio = Instant::now();
        let mut indice = IndiceVectorial::vacio(dimension);
        let mut informes = Espacio::TODOS.map(InformeEspacioIndice::nuevo);
        for informe in &mut informes {
            let e = informe.espacio;
            // Por espacio: el índice de una base sin migrar debe dejar fuera lo mismo que el de una
            // ya migrada, y esa carga excluye del lesson a las pendientes.
            let memorias = memorias_embebibles(c, e)?;
            let lectura = match leer_de_vec0(c, e)? {
                DeVec0::NoDeclarada => {
                    informe.omitido = Some("no hay vec0 declarada".to_owned());
                    continue;
                }
                DeVec0::Omitida(motivo) => {
                    informe.omitido = Some(motivo);
                    continue;
                }
                DeVec0::Leida(l) => l,
            };
            if lectura.dimension != dimension {
                informe.omitido = Some(format!(
                    "dimensión {} en la vec0 y {dimension} en el perfil",
                    lectura.dimension
                ));
                continue;
            }
            let espacio = indice.espacio_mut(e);
            for (id, vector) in lectura.vectores {
                // El decodificador de `vec0` da rowids crudos: uno < 1 no es de ninguna memoria.
                let Ok(id) = IdMemoria::nuevo(id) else {
                    informe.ajenos += 1;
                    continue;
                };
                if memorias.get(&id.valor()) != Some(&true) {
                    informe.ajenos += 1;
                    continue;
                }
                match validar(e, Some(id), &vector, dimension) {
                    Ok(norma2) => {
                        espacio.poner(id, &vector, norma2);
                        informe.cargados += 1;
                    }
                    Err(_) => informe.malformados += 1,
                }
            }
        }
        let [trigger, lesson] = informes;
        let informe = InformeIndice {
            origen: OrigenCarga::Vec0,
            trigger,
            lesson,
            milisegundos: milisegundos(inicio),
        };
        Ok((indice, informe))
    }
}

fn milisegundos(inicio: Instant) -> u64 {
    u64::try_from(inicio.elapsed().as_millis()).unwrap_or(u64::MAX)
}
