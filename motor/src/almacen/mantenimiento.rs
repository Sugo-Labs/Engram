//! Mantenimiento del almacén abierto: lo que necesita `engram almacen` y no cabe en las
//! operaciones de dominio (especificación §3.6 y plan §11, paso 9). Son métodos de [`Almacen`]
//! escritos aquí, junto a la puerta y no en la orden: la orden de consola no contiene SQL ni lógica
//! de almacén, solo argumentos y presentación.
//!
//! - [`Almacen::salud`]: foto del estado (esquema, tamaños, vectores, avisos). No escribe.
//! - [`Almacen::verificar`]: integridad de SQLite, de FTS5, claves ajenas, vectores sueltos y
//!   coincidencia del índice en memoria con las tablas. No escribe.
//! - [`Almacen::copia`]: copia coherente y verificada a una ruta nueva (la misma implementación que
//!   la copia previa de la migración). No escribe en la base. [`copiar_fichero`] hace lo mismo
//!   sin abrir el almacén, para copiar una base que aún no se puede abrir (sin migrar).
//! - [`Almacen::reparar`]: retira los vectores sueltos (de memorias inexistentes, de tipos no
//!   embebibles o malformados) y cuenta las memorias sin vector.
//!
//! Por qué `verificar` no repara: un diagnóstico que escribe sorprende, y escribir exige el
//! cerrojo y el modo de mantenimiento; `reparar` es la única que toca datos y tiene su simulación.

use std::path::{Path, PathBuf};
use std::time::Instant;

use super::esquema::huella::{huellas_de_tablas, HuellaTabla};
use super::esquema::{
    copia_verificada, hay_vec0_declaradas, lateral, leer_version, tamano, CopiaPrevia, FK_CHECK,
    FTS_CHECK, INTEGRITY_CHECK, VERSION_MAXIMA,
};
use super::estadisticas::{estadisticas, memorias_sin_vector};
use super::id::IdMemoria;
use super::modelo::{tipos_no_embebibles_sql, tipos_sin_lesson_sql};
use super::sqlite::{Conexion, GuardaDeTransaccion, ModoApertura, Sincronizacion, TipoTransaccion};
use super::vectores::{ids_malformados, InformeEspacioIndice, InformeIndice, OrigenCarga};
use super::{cargar, Almacen, AvisoAlmacen, Espacio, Lectura, ModoAlmacen};
use crate::error::ErrorAlmacen;

/// Informe de [`Almacen::copia`]: es el mismo que el de la copia previa de la migración.
pub type InformeCopia = CopiaPrevia;

/// Vectores de memorias inexistentes o de tipos no embebibles (los que el `JOIN` de la carga deja
/// fuera). La cascada del esquema 2 impide los primeros, pero un visor externo sin
/// `foreign_keys = ON` puede dejarlos.
const AJENOS_TRIGGER: &str = concat!(
    "SELECT v.memory_id FROM memory_vectors_trigger v LEFT JOIN memories m ON m.id = v.memory_id WHERE m.id IS NULL OR COALESCE(m.type, 'memory') IN ",
    tipos_no_embebibles_sql!(),
    " ORDER BY v.memory_id"
);
const AJENOS_LESSON: &str = concat!(
    "SELECT v.memory_id FROM memory_vectors_lesson v LEFT JOIN memories m ON m.id = v.memory_id WHERE m.id IS NULL OR COALESCE(m.type, 'memory') IN ",
    tipos_sin_lesson_sql!(),
    " ORDER BY v.memory_id"
);

fn ajenos_de(e: Espacio) -> &'static str {
    match e {
        Espacio::Trigger => AJENOS_TRIGGER,
        Espacio::Lesson => AJENOS_LESSON,
    }
}

/// Posición de un espacio en los arrays `[trigger, lesson]` de los informes.
fn posicion(e: Espacio) -> usize {
    match e {
        Espacio::Trigger => 0,
        Espacio::Lesson => 1,
    }
}

/// Foto del estado del almacén (`engram almacen estado`).
#[derive(Debug, Clone, PartialEq)]
pub struct SaludAlmacen {
    /// Ruta del fichero.
    pub ruta: PathBuf,
    /// Modo en que está abierto.
    pub modo: ModoAlmacen,
    /// `user_version` tal cual está en el fichero.
    pub version_esquema: i64,
    /// Última versión que conoce este ejecutable.
    pub version_maxima: u32,
    /// ¿Falta migrar? (versión menor que la máxima)
    pub necesita_migracion: bool,
    /// Tamaño del fichero principal en bytes.
    pub bytes_base: u64,
    /// Tamaño del WAL en bytes (0 si no hay).
    pub bytes_wal: u64,
    /// ¿Está el diario en WAL?
    pub wal_activo: bool,
    /// De dónde salen los vectores del índice (tablas, o `vec0` de un fichero sin migrar).
    pub origen: OrigenCarga,
    /// Memorias totales.
    pub memorias: i64,
    /// Memorias activas (no supersedidas).
    pub memorias_activas: i64,
    /// Vectores en el índice por espacio: `[trigger, lesson]`.
    pub vectores: [usize; 2],
    /// ¿Hay `vec0` declaradas? (fichero sin migrar, o un Engram 4.x las recreó)
    pub vec0_declaradas: bool,
    /// Avisos vigentes.
    pub avisos: Vec<AvisoAlmacen>,
}

/// Resultado de una comprobación de SQLite y su detalle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comprobacion {
    /// ¿Pasó?
    pub correcta: bool,
    /// Primeras líneas del problema (vacío si pasó).
    pub detalle: Vec<String>,
}

/// Informe de [`Almacen::verificar`].
#[derive(Debug, Clone, PartialEq)]
pub struct InformeVerificacion {
    /// `user_version` del fichero.
    pub version_esquema: i64,
    /// `PRAGMA integrity_check`.
    pub integridad: Comprobacion,
    /// `integrity-check` de FTS5 (ver `comprobar_fts`).
    pub fts: Comprobacion,
    /// Violaciones de clave ajena (informativo: una base de un usuario puede traerlas de antes).
    pub claves_ajenas_violadas: u64,
    /// ¿Coincide el índice en memoria con lo que se carga ahora de las tablas?
    pub indice_coherente: bool,
    /// Qué dejó fuera la carga, por espacio: `[trigger, lesson]`.
    pub vectores: [InformeEspacioIndice; 2],
    /// Memorias activas embebibles sin vector de trigger (`None` con el esquema 1: aún no hay
    /// tablas de vectores propias).
    pub sin_vector: Option<i64>,
    /// Recuento y huella de las tablas de datos (comparable entre ejecuciones y con la copia).
    pub huellas: Vec<HuellaTabla>,
    /// Milisegundos que costó.
    pub milisegundos: u64,
}

impl InformeVerificacion {
    /// ¿Hay un fallo DURO? Integridad, FTS5 o índice incoherente. Las claves ajenas, los vectores
    /// sueltos y las memorias sin vector son avisos: no impiden usar el almacén y tienen arreglo
    /// (`reparar`, el demonio).
    pub fn es_correcto(&self) -> bool {
        self.integridad.correcta && self.fts.correcta && self.indice_coherente
    }
}

/// Lo que `reparar` retira (o retiraría) de un espacio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReparacionEspacio {
    /// Espacio.
    pub espacio: Espacio,
    /// Vectores de memorias inexistentes o de tipos no embebibles.
    pub ajenos: u64,
    /// Vectores de longitud, valores o norma inválidos de memorias embebibles.
    pub malformados: u64,
}

/// Informe de [`Almacen::reparar`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InformeReparacion {
    /// `true` si solo se diagnosticó (no se escribió nada).
    pub simulado: bool,
    /// Por espacio: `[trigger, lesson]`.
    pub espacios: [ReparacionEspacio; 2],
    /// Memorias activas embebibles sin vector de trigger DESPUÉS de la reparación (en simulación,
    /// las de ahora). Esta reparación no las reembebe (no hay modelo aquí): las rellena la del
    /// corpus (`herramientas::consulta::reparar_corpus`), que corren `engram preparar` y `repair`.
    pub sin_vector: i64,
}

impl InformeReparacion {
    /// Vectores que se retiraron (o se retirarían).
    pub fn total_retirado(&self) -> u64 {
        self.espacios.iter().map(|e| e.ajenos + e.malformados).sum()
    }
}

/// Ids sueltos de cada espacio (`[trigger, lesson]`), en el instante de la lectura.
struct Sueltos {
    ajenos: [Vec<IdMemoria>; 2],
    malformados: [Vec<IdMemoria>; 2],
}

/// Detecta los vectores sueltos (ajenos y malformados). Una sola función para la simulación y la
/// reparación (DRY): lo que se cuenta en seco es exactamente lo que se borra.
fn detectar_sueltos(l: &Lectura<'_>, dimension: usize) -> Result<Sueltos, ErrorAlmacen> {
    let mut sueltos = Sueltos {
        ajenos: [Vec::new(), Vec::new()],
        malformados: [Vec::new(), Vec::new()],
    };
    for e in Espacio::TODOS {
        let i = posicion(e);
        // Una fila con memory_id < 1 no puede referirse a ninguna memoria ni la retira el camino
        // tipado de borrado (`quitar_vector`): solo un escritor externo la dejaría, y se ignora.
        sueltos.ajenos[i] = l
            .conexion()
            .preparar(ajenos_de(e))?
            .filas(&[], |f| f.entero(0))?
            .into_iter()
            .filter_map(|n| IdMemoria::nuevo(n).ok())
            .collect();
        sueltos.malformados[i] = ids_malformados(l.conexion(), e, dimension)?;
    }
    Ok(sueltos)
}

/// Líneas (tope 10) de una comprobación de SQLite que responde `ok` cuando todo va bien.
fn lineas_de_comprobacion(c: &Conexion, sql: &'static str) -> Result<Comprobacion, ErrorAlmacen> {
    let lineas = c
        .preparar(sql)?
        .filas(&[], |f| f.texto(0).map(str::to_owned))?;
    let correcta = lineas.len() == 1 && lineas[0] == "ok";
    Ok(Comprobacion {
        correcta,
        detalle: if correcta {
            Vec::new()
        } else {
            lineas.into_iter().take(10).collect()
        },
    })
}

/// Intentos de comparar índice y tablas mientras otro proceso escribe: cada escritura ajena entre
/// la carga fresca y la comparación haría un falso «incoherente».
const INTENTOS_INDICE: usize = 3;

impl Almacen {
    /// Foto del estado. Recarga el índice antes si otro proceso escribió, para no contar de menos.
    ///
    /// # Errors
    ///
    /// [`ErrorAlmacen`] si falla la recarga del índice o alguna lectura en SQLite.
    pub fn salud(&mut self) -> Result<SaludAlmacen, ErrorAlmacen> {
        let version = leer_version(&self.conexion)?;
        let totales = self.leer(|l| estadisticas(l, false))?;
        Ok(SaludAlmacen {
            ruta: self.opciones.ruta.clone(),
            modo: self.opciones.modo,
            version_esquema: version,
            version_maxima: VERSION_MAXIMA,
            necesita_migracion: version < i64::from(VERSION_MAXIMA),
            bytes_base: tamano(&self.opciones.ruta),
            bytes_wal: tamano(&lateral(&self.opciones.ruta, "-wal")),
            wal_activo: self.conexion.wal_activo(),
            origen: self.origen,
            memorias: totales.total,
            memorias_activas: totales.total_active,
            vectores: Espacio::TODOS.map(|e| self.indice.len(e)),
            vec0_declaradas: hay_vec0_declaradas(&self.conexion)?,
            avisos: self.avisos.clone(),
        })
    }

    /// Comprueba la coherencia del almacén sin escribir. Ver [`InformeVerificacion`] para qué es
    /// fallo duro y qué es aviso.
    ///
    /// # Errors
    ///
    /// [`ErrorAlmacen`] si no se puede ejecutar alguna comprobación (lectura de SQLite o del
    /// índice). Las incoherencias halladas no son error: van en el informe.
    pub fn verificar(&mut self) -> Result<InformeVerificacion, ErrorAlmacen> {
        let inicio = Instant::now();
        let version = leer_version(&self.conexion)?;
        let integridad = lineas_de_comprobacion(&self.conexion, INTEGRITY_CHECK)?;
        let fts = self.comprobar_fts();
        let claves_ajenas_violadas = self
            .conexion
            .preparar(FK_CHECK)?
            .filas(&[], |_| Ok(()))?
            .len() as u64;
        let (indice_coherente, informe) = self.comparar_indice()?;
        let sin_vector = if version >= 2 {
            Some(self.leer(memorias_sin_vector)?)
        } else {
            None
        };
        Ok(InformeVerificacion {
            version_esquema: version,
            integridad,
            fts,
            claves_ajenas_violadas,
            indice_coherente,
            vectores: [informe.trigger, informe.lesson],
            sin_vector,
            huellas: huellas_de_tablas(&self.conexion)?,
            milisegundos: u64::try_from(inicio.elapsed().as_millis()).unwrap_or(u64::MAX),
        })
    }

    /// `integrity-check` de FTS5. Es un `INSERT` sobre la tabla virtual (SQLite no ofrece otra
    /// forma: `PRAGMA integrity_check` no detecta, por ejemplo, un `docsize` incompleto), así que
    /// una conexión de solo lectura la rechaza. Por eso se hace en una conexión de escritura PROPIA
    /// y de vida corta (sin fijar WAL: el modo del diario es del fichero y una comprobación no lo
    /// cambia), dentro de una transacción que se DESHACE siempre: no queda nada escrito, y el
    /// almacén verificado puede seguir abierto en solo lectura. Si esa conexión no se puede abrir
    /// (medio de solo lectura, permisos), la comprobación se declara no hecha: falla en voz alta en
    /// vez de dar por bueno lo que no se miró.
    fn comprobar_fts(&self) -> Comprobacion {
        let no_hecha = |m: String| Comprobacion {
            correcta: false,
            detalle: vec![m],
        };
        let aparte = match Conexion::abrir(
            &self.opciones.ruta,
            ModoApertura::EscrituraSinDiario,
            Sincronizacion::Normal,
        ) {
            Ok(c) => c,
            Err(e) => return no_hecha(format!("no se pudo abrir para comprobarlo: {e}")),
        };
        // La guarda es el único dueño de «`BEGIN` ... `ROLLBACK` si no se confirma» (auditoría 09/12,
        // M4-15 d): nunca se confirma, así que al soltarla deshace siempre, también ante un pánico.
        // Un fallo de ese `ROLLBACK` no cambia el veredicto (la conexión es de vida corta y se
        // cierra justo después, y SQLite deshace al cerrar lo que siga abierto): por eso no hay
        // quien reabra (`None`).
        let _guarda = match GuardaDeTransaccion::abrir(&aparte, TipoTransaccion::Diferida, None) {
            Ok(g) => g,
            Err(e) => return no_hecha(e.to_string()),
        };
        match aparte.ejecutar(FTS_CHECK) {
            Ok(()) => Comprobacion {
                correcta: true,
                detalle: Vec::new(),
            },
            Err(e) => no_hecha(e.to_string()),
        }
    }

    /// Carga el índice de nuevo desde las tablas y lo compara con el que tiene el almacén. Solo
    /// compara si, entre las dos cargas, nadie más escribió (`data_version` igual): si no, repite
    /// con el índice recargado; si no se estabiliza, error (la base cambia sin parar: repetir).
    fn comparar_indice(&mut self) -> Result<(bool, InformeIndice), ErrorAlmacen> {
        for _ in 0..INTENTOS_INDICE {
            self.antes_de_operar()?;
            let (fresco, informe, version) =
                cargar(&self.conexion, self.origen, self.opciones.perfil.dimension)?;
            if version == self.version_datos {
                return Ok((self.indice.equivale(&fresco), informe));
            }
        }
        Err(ErrorAlmacen::Regla {
            mensaje: "la base cambia mientras se verifica el índice; vuelve a ejecutarlo"
                .to_owned(),
        })
    }

    /// Consolida el WAL en el fichero principal y lo vacía (`PRAGMA wal_checkpoint(TRUNCATE)`).
    /// Devuelve las páginas que había en el WAL y las que se trasladaron. Es lo que hace falta
    /// antes de copiar la base como fichero único a otra máquina: sin esto las transacciones
    /// recientes se quedarían en el `-wal`.
    ///
    /// # Errors
    ///
    /// [`ErrorAlmacen`] si SQLite rechaza el punto de control (base ocupada o error de disco).
    pub fn consolidar_wal(&mut self) -> Result<(i32, i32), ErrorAlmacen> {
        Ok(self
            .conexion
            .punto_de_control(super::sqlite::ModoPuntoControl::Truncar)?)
    }

    /// Copia coherente y verificada del almacén a `destino` (un fichero que NO existe: una copia
    /// nunca pisa a otra). Usa la API de copia en caliente de SQLite, que incluye lo que está en el
    /// WAL y no bloquea a los escritores: sirve con el demonio vivo. Crea la carpeta destino si
    /// falta. La copia se verifica (`quick_check` y huellas iguales a las del origen) antes de
    /// recibir su nombre definitivo.
    ///
    /// # Errors
    ///
    /// [`ErrorAlmacen::Io`] si el destino ya existe o no se puede crear su carpeta;
    /// [`ErrorAlmacen`] si falla la copia o su verificación.
    pub fn copia(&mut self, destino: &Path) -> Result<InformeCopia, ErrorAlmacen> {
        preparar_destino(destino)?;
        copia_verificada(&self.conexion, destino)
    }

    /// Retira los vectores sueltos y cuenta las memorias sin vector. Con `simular` solo
    /// diagnostica. Exige el esquema 2 (las tablas de vectores propias; antes, `migrar`) y, para
    /// escribir, el modo de mantenimiento.
    ///
    /// La detección y el borrado van en LA MISMA transacción: así lo borrado es exactamente lo
    /// detectado aunque el demonio esté escribiendo, y el borrado pasa por
    /// [`super::Transaccion::quitar_vector`], que también avisa al índice en memoria. Idempotente:
    /// una segunda ejecución no encuentra nada.
    ///
    /// # Errors
    ///
    /// [`ErrorAlmacen::Regla`] si el esquema no es el 2 o se pide escribir fuera del modo de
    /// mantenimiento; [`ErrorAlmacen`] si falla la lectura o el borrado en SQLite.
    pub fn reparar(&mut self, simular: bool) -> Result<InformeReparacion, ErrorAlmacen> {
        let version = leer_version(&self.conexion)?;
        if version < 2 {
            return Err(ErrorAlmacen::Regla {
                mensaje: format!(
                    "el esquema del fichero es el {version} y la reparación necesita el 2: ejecuta antes `engram almacen migrar`"
                ),
            });
        }
        let dimension = self.opciones.perfil.dimension;
        let informe = |sueltos: &Sueltos, sin_vector: i64| InformeReparacion {
            simulado: simular,
            espacios: Espacio::TODOS.map(|e| ReparacionEspacio {
                espacio: e,
                ajenos: sueltos.ajenos[posicion(e)].len() as u64,
                malformados: sueltos.malformados[posicion(e)].len() as u64,
            }),
            sin_vector,
        };
        if simular {
            return self.leer(|l| {
                let sueltos = detectar_sueltos(l, dimension)?;
                Ok(informe(&sueltos, memorias_sin_vector(l)?))
            });
        }
        if self.opciones.modo != ModoAlmacen::Mantenimiento {
            return Err(ErrorAlmacen::Regla {
                mensaje: "reparar escribe: hay que abrir el almacén en modo de mantenimiento"
                    .to_owned(),
            });
        }
        self.escribir(|t| {
            let sueltos = detectar_sueltos(&t.lectura(), dimension)?;
            for e in Espacio::TODOS {
                let i = posicion(e);
                for id in sueltos.ajenos[i].iter().chain(&sueltos.malformados[i]) {
                    t.quitar_vector(e, *id)?;
                }
            }
            // Después de borrar: los malformados retirados pasan a contar como «sin vector».
            let sin_vector = memorias_sin_vector(&t.lectura())?;
            Ok(informe(&sueltos, sin_vector))
        })
    }
}

/// Copia coherente y verificada del FICHERO `origen` a `destino`, sin abrir el almacén: la misma
/// copia en caliente que [`Almacen::copia`] (sirve con el demonio vivo) sobre una conexión de solo
/// lectura que no carga el índice ni lee columnas del esquema.
///
/// Existe para quien copia una base para trabajar sobre la copia (`evaluar --db`,
/// `metamorficas`): abrir el ALMACÉN de una base de Node sin migrar falla en cuanto una consulta
/// nombra una columna que esa versión aún no tenía (`type` en una 0.6.5), y la migración que la
/// añade solo puede correr sobre la copia. Aquí solo se exige que sea una base de Engram de un
/// esquema conocido.
///
/// # Errors
///
/// [`ErrorAlmacen::NoEsEngram`] o [`ErrorAlmacen::EsquemaFuturo`] si el origen no es una base de
/// Engram legible; [`ErrorAlmacen::Io`] si el destino ya existe o no se puede crear su carpeta;
/// [`ErrorAlmacen`] si falla la apertura, la copia o su verificación.
pub fn copiar_fichero(origen: &Path, destino: &Path) -> Result<InformeCopia, ErrorAlmacen> {
    let conexion = Conexion::abrir(origen, ModoApertura::SoloLectura, Sincronizacion::Completa)?;
    super::comprobar_fichero(&conexion)?;
    preparar_destino(destino)?;
    copia_verificada(&conexion, destino)
}

/// Una copia nunca pisa a otra: el destino no debe existir; su carpeta se crea si falta.
fn preparar_destino(destino: &Path) -> Result<(), ErrorAlmacen> {
    if destino.exists() {
        return Err(ErrorAlmacen::Io {
            operacion: "el destino de la copia ya existe y no se pisa".to_owned(),
            ruta: destino.display().to_string(),
            detalle: "elige otra ruta".to_owned(),
        });
    }
    if let Some(carpeta) = destino.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(carpeta).map_err(|e| ErrorAlmacen::Io {
            operacion: "no se pudo crear".to_owned(),
            ruta: carpeta.display().to_string(),
            detalle: e.to_string(),
        })?;
    }
    Ok(())
}
