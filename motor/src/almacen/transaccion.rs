//! Lectura y transacción del almacén: lo que la puerta [`Almacen`](super::Almacen) entrega a las
//! funciones de dominio (especificación §3.6 y §4.5).
//!
//! La pieza delicada es la COHERENCIA entre SQLite y la copia en memoria de los vectores: la
//! copia solo cambia cuando SQLite confirma. Mientras la transacción está abierta, sus cambios
//! de vectores se anotan en una lista ([`Cambio`]) y las búsquedas de esa misma transacción los
//! ven fusionados con el índice confirmado (como veía los suyos sqlite-vec dentro de su
//! conexión); ningún otro hilo los ve. Reglas:
//! - `COMMIT` correcto: el llamador (`Almacen::escribir`) entrega los pendientes al índice, que
//!   los aplica en memoria sin poder fallar;
//! - error, `ROLLBACK` o pánico: el `Drop` deshace en SQLite y los pendientes se tiran con la
//!   transacción; la copia en memoria no llegó a tocarse;
//! - punto de guardado que se deshace: la lista se recorta a la longitud que tenía al abrirlo; si
//!   ni siquiera se puede volver al punto (o liberarlo, cuando la función fue bien), la
//!   transacción se deshace entera, la lista se vacía y queda ENVENENADA (toda operación
//!   posterior falla hasta soltarla);
//! - `COMMIT` que falla (disco lleno...): si SQLite ya deshizo por su cuenta, nada que hacer; si
//!   no, `ROLLBACK`; en los dos casos los pendientes se tiran;
//! - caída del proceso tras el `COMMIT` y antes de aplicar: da igual, la copia se reconstruye
//!   desde las tablas al arrancar.
//!
//! Puerta pública: [`Lectura`] y [`Transaccion`].

use std::cell::Cell;
use std::collections::HashSet;

use super::esquema::Espacio;
use super::id::IdMemoria;
use super::modelo::lleva_vector;
use super::sqlite::Conexion;
use super::vectores::{validar, Cambio, IndiceVectorial, Vecino};
use crate::error::{ErrorAlmacen, MotivoVector};

/// Tipo de la memoria a la que pertenecería un vector (`COALESCE` porque las filas previas a la
/// columna `type` guardan NULL, que es `'memory'`). Falta la fila → la memoria no existe.
const TIPO_DE_MEMORIA: &str = "SELECT COALESCE(type, 'memory') FROM memories WHERE id = ?1";
const BORRAR_TRIGGER: &str = "DELETE FROM memory_vectors_trigger WHERE memory_id = ?1";
const BORRAR_LESSON: &str = "DELETE FROM memory_vectors_lesson WHERE memory_id = ?1";

fn borrar_de(e: Espacio) -> &'static str {
    match e {
        Espacio::Trigger => BORRAR_TRIGGER,
        Espacio::Lesson => BORRAR_LESSON,
    }
}

/// Vista de solo lectura del almacén: la conexión (para las funciones de dominio, que traen su
/// SQL) y el índice de vectores, con los cambios pendientes de la transacción en curso si la
/// hay. Es barata de copiar (cuatro referencias y un puntero a función).
#[derive(Clone, Copy)]
pub struct Lectura<'a> {
    conexion: &'a Conexion,
    indice: &'a IndiceVectorial,
    pendientes: &'a [Cambio],
    reloj: fn() -> i64,
}

impl<'a> Lectura<'a> {
    pub(super) fn nueva(
        conexion: &'a Conexion,
        indice: &'a IndiceVectorial,
        pendientes: &'a [Cambio],
        reloj: fn() -> i64,
    ) -> Lectura<'a> {
        Lectura {
            conexion,
            indice,
            pendientes,
            reloj,
        }
    }

    /// Conexión de SQLite, para las funciones de dominio del almacén (las únicas que escriben SQL).
    pub(crate) fn conexion(&self) -> &'a Conexion {
        self.conexion
    }

    /// Los `k` vecinos más cercanos de `consulta`, ordenados por `(distancia, id)`; con
    /// `admitidos`, solo entre esos ids. Ver [`IndiceVectorial::vecinos`].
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
    ) -> Result<Vec<Vecino>, ErrorAlmacen> {
        self.indice
            .vecinos(e, consulta, k, admitidos, self.pendientes)
    }

    /// Vecinos del vector guardado de `id` (incluye al propio `id`). Ver
    /// [`IndiceVectorial::vecinos_de`].
    ///
    /// # Errors
    ///
    /// [`ErrorAlmacen`] si el índice no puede resolver los vecinos del vector de `id`.
    pub fn vecinos_de(
        &self,
        e: Espacio,
        id: IdMemoria,
        k: usize,
        admitidos: Option<&HashSet<IdMemoria>>,
    ) -> Result<Vec<Vecino>, ErrorAlmacen> {
        self.indice.vecinos_de(e, id, k, admitidos, self.pendientes)
    }

    /// El vector guardado de `id`, con el `f32` exacto (sustituye a `vec_to_json`, que daba
    /// texto con 6 decimales: DA-2).
    pub fn vector(&self, e: Espacio, id: IdMemoria) -> Option<Vec<f32>> {
        self.indice.vector(e, id, self.pendientes)
    }

    /// Copia de los vectores de un espacio tal como se ven desde aquí, con los cambios pendientes.
    pub(crate) fn copiar_espacio(&self, e: Espacio) -> IndiceVectorial {
        let mut copia = self.indice.copiar_espacio(e);
        let pendientes = self.pendientes.iter().filter(|c| c.espacio == e);
        copia.aplicar(pendientes.cloned().collect());
        copia
    }

    /// Dimensión de los vectores del almacén. Las consultas de recuperación la comprueban ANTES de
    /// buscar para devolver el mensaje propio de cada consulta de Node («queryEmbedding debe tener
    /// N dimensiones»), no el error genérico de vector rechazado.
    pub fn dimension(&self) -> usize {
        self.indice.dimension()
    }

    /// Milisegundos desde la época según el reloj de las opciones (congelable en pruebas).
    pub fn ahora(&self) -> i64 {
        (self.reloj)()
    }
}

/// Transacción de escritura abierta con `BEGIN IMMEDIATE`. La crea [`Almacen::escribir`](super::Almacen::escribir)
/// y la confirma o deshace al volver la función del llamador.
pub struct Transaccion<'a> {
    conexion: &'a Conexion,
    indice: &'a IndiceVectorial,
    pendientes: Vec<Cambio>,
    reloj: fn() -> i64,
    /// Marca compartida con el almacén: si el `ROLLBACK` de un `Drop` falla (conexión rota) la
    /// siguiente operación reabre la conexión en vez de seguir sobre un estado dudoso.
    para_reabrir: &'a Cell<bool>,
    /// `true` cuando `COMMIT` ya terminó la transacción: el `Drop` no debe deshacer nada.
    terminada: bool,
}

impl<'a> Transaccion<'a> {
    pub(super) fn nueva(
        conexion: &'a Conexion,
        indice: &'a IndiceVectorial,
        reloj: fn() -> i64,
        para_reabrir: &'a Cell<bool>,
    ) -> Transaccion<'a> {
        Transaccion {
            conexion,
            indice,
            pendientes: Vec::new(),
            reloj,
            para_reabrir,
            terminada: false,
        }
    }

    /// Lectura que ve los cambios de esta transacción, también los de vectores. Se devuelve por
    /// valor (es una vista de referencias) porque debe tomar prestada la lista de pendientes en
    /// cada llamada: guardarla dentro obligaría a un `RefCell` por un gesto sin coste.
    pub fn lectura(&self) -> Lectura<'_> {
        Lectura::nueva(self.conexion, self.indice, &self.pendientes, self.reloj)
    }

    /// Conexión de SQLite, para las funciones de dominio.
    pub(crate) fn conexion(&self) -> &'a Conexion {
        self.conexion
    }

    /// Valida un vector contra la dimensión del índice SIN escribirlo (DA-5). Las funciones de
    /// dominio lo llaman en el punto donde Node comprobaba la longitud del embedding, para que el
    /// orden de los errores sea el suyo (primero el vector, luego los rangos).
    ///
    /// # Errors
    ///
    /// [`ErrorAlmacen`] si el vector no cumple la dimensión del índice, trae componentes no finitos
    /// o tiene norma nula.
    pub fn validar_vector(
        &self,
        e: Espacio,
        id: Option<IdMemoria>,
        v: &[f32],
    ) -> Result<(), ErrorAlmacen> {
        validar(e, id, v, self.indice.dimension()).map(|_| ())
    }

    /// Alta o cambio del vector de una memoria. Valida (dimensión, finitos, norma > 0, DA-5),
    /// exige que la memoria exista y sea embebible, escribe con `ON CONFLICT DO UPDATE` (también
    /// crea el vector de una memoria que no lo tenía: DA-6, F-6 de Node, que hacía `UPDATE` y
    /// cambiaba 0 filas en silencio) y anota el cambio para el índice.
    ///
    /// # Errors
    ///
    /// [`ErrorAlmacen`] si el vector no es válido, la memoria no existe o no es embebible, o falla
    /// la escritura en SQLite.
    pub fn poner_vector(
        &mut self,
        e: Espacio,
        id: IdMemoria,
        v: &[f32],
    ) -> Result<(), ErrorAlmacen> {
        let rechazo = |motivo| ErrorAlmacen::Vector {
            espacio: e.etiqueta().to_owned(),
            id: Some(id),
            motivo,
        };
        validar(e, Some(id), v, self.indice.dimension())?;
        let tipo = self
            .conexion
            .preparar(TIPO_DE_MEMORIA)?
            .una(&[&id], |f| f.texto(0).map(str::to_owned))?;
        match tipo {
            None => return Err(rechazo(MotivoVector::SinMemoria)),
            // El dueño de la regla es `modelo::lleva_vector`: por espacio, porque una pendiente lleva
            // trigger pero no lesson.
            Some(t) if !lleva_vector(Some(&t), e) => {
                return Err(rechazo(MotivoVector::NoEmbebible))
            }
            Some(_) => {}
        }
        let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
        self.conexion
            .preparar(e.insertar())?
            .ejecutar(&[&id, &bytes])?;
        self.pendientes.push(Cambio {
            espacio: e,
            id,
            vector: Some(v.to_vec()),
        });
        Ok(())
    }

    /// Baja del vector de una memoria. Devuelve si había fila que borrar.
    ///
    /// # Errors
    ///
    /// [`ErrorAlmacen`] si falla la escritura en SQLite.
    pub fn quitar_vector(&mut self, e: Espacio, id: IdMemoria) -> Result<bool, ErrorAlmacen> {
        let borradas = self.conexion.preparar(borrar_de(e))?.ejecutar(&[&id])?;
        if borradas > 0 {
            self.pendientes.push(Cambio {
                espacio: e,
                id,
                vector: None,
            });
        }
        Ok(borradas > 0)
    }

    /// Anota la baja de los DOS vectores de una memoria que la función de dominio acaba de
    /// borrar (`memorias::borrar`, paso 7): la cascada del esquema ya quitó las filas en SQLite y
    /// solo falta que el índice se entere. Es el ÚNICO camino de borrado de memorias, por eso la
    /// anotación vive aquí y no se repite en cada borrado.
    pub(crate) fn anotar_baja(&mut self, id: IdMemoria) {
        for e in Espacio::TODOS {
            self.pendientes.push(Cambio {
                espacio: e,
                id,
                vector: None,
            });
        }
    }

    /// Ejecuta `f` dentro de un punto de guardado (`SAVEPOINT`): si devuelve error, SQLite vuelve
    /// al punto y la lista de vectores pendientes se recorta a lo que tenía al abrirlo. Es lo que
    /// hace better-sqlite3 cuando una función transaccional llama a otra (`insertMemory` →
    /// `setMemoryEntities`, `SparkStore.js:235-240`).
    ///
    /// # Errors
    ///
    /// El de `f` o el del propio punto de guardado en SQLite; en ambos casos se deshace lo hecho
    /// dentro.
    pub fn anidada<T>(
        &mut self,
        f: impl FnOnce(&mut Transaccion<'a>) -> Result<T, ErrorAlmacen>,
    ) -> Result<T, ErrorAlmacen> {
        let punto = self.conexion.punto()?;
        let marca = self.pendientes.len();
        match f(self) {
            Ok(valor) => match self.conexion.liberar_punto(punto) {
                Ok(()) => Ok(valor),
                Err(e) => {
                    // CAUSA RAÍZ (auditoría 09/12, M4-19): el `?` salía aquí sin deshacer ni
                    // recortar los pendientes; un llamador que se tragara el error seguía sobre un
                    // punto en estado desconocido y podía confirmar a medias. Un `RELEASE` fallido
                    // se trata igual que un `ROLLBACK TO` fallido: un solo camino de salida.
                    self.envenenar();
                    Err(e.into())
                }
            },
            Err(error) => {
                self.pendientes.truncate(marca);
                // El error que importa es el primero. Pero si volver al punto falla, el llamador
                // puede tragarse ese `Err` (p. ej. `migrar_hashes_legacy`) y seguir: ver
                // [`Transaccion::envenenar`].
                if self.conexion.volver_al_punto(punto).is_err() {
                    self.envenenar();
                }
                Err(error)
            }
        }
    }

    /// Deshace AHORA la transacción entera y la ENVENENA (la conexión rechaza toda sentencia hasta
    /// soltarla) cuando un punto de guardado no se pudo cerrar, ni hacia atrás ni hacia delante.
    /// Sin ello SQLite podría quedar en autocommit y las escrituras siguientes de un llamador que
    /// se tragase el error se confirmarían sueltas, a trozos. Los pendientes se tiran todos: la
    /// transacción que los respaldaba ya no existe. Si ni el `ROLLBACK` completo funciona, además
    /// la conexión se marca para reabrirla.
    fn envenenar(&mut self) {
        self.pendientes.clear();
        if self.conexion.deshacer().is_err() {
            self.para_reabrir.set(true);
        }
        self.conexion.bloquear();
    }

    /// `COMMIT`. Con éxito devuelve los pendientes para que el almacén los aplique al índice; con
    /// fallo deshace lo que SQLite no hubiera deshecho ya y tira los pendientes.
    pub(super) fn confirmar(mut self) -> Result<Vec<Cambio>, ErrorAlmacen> {
        match self.conexion.confirmar() {
            Ok(()) => {
                self.terminada = true;
                Ok(std::mem::take(&mut self.pendientes))
            }
            // `terminada` sigue en `false`: el `Drop` mira `en_transaccion` y hace el ROLLBACK
            // si SQLite no se adelantó (disco lleno: a veces ya deshizo por su cuenta).
            Err(e) => Err(e.into()),
        }
    }
}

impl Drop for Transaccion<'_> {
    fn drop(&mut self) {
        // Levanta el veneno de `anidada` ANTES de nada: el `ROLLBACK` de abajo también pasaría
        // por la conexión bloqueada, y la siguiente transacción debe partir de una limpia.
        self.conexion.desbloquear();
        if self.terminada || !self.conexion.en_transaccion() {
            return;
        }
        // Error o pánico de la función del llamador: la transacción no se confirmó. Si el propio
        // ROLLBACK falla, la conexión no es de fiar: se marca para reabrirla.
        if self.conexion.deshacer().is_err() {
            self.para_reabrir.set(true);
        }
    }
}
