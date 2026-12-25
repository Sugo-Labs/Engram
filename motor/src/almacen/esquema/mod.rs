//! Esquema del almacén: `user_version`, lista de migraciones numeradas, negativa a abrir un
//! fichero ajeno o de esquema futuro, y las piezas de verificación (huellas) y de arreglo de datos.
//!
//! Significado de `user_version` (especificación §1.3):
//! - 0: Engram de Node anterior al volteo «open-by-default» (3.23), o base vacía;
//! - 1: Engram de Node 3.23+ y 4.x, y lo que deja la migración 1 de aquí;
//! - 2: esquema de Rust 5.0 con vectores propios (tablas normales en vez de `vec0`);
//! - 3: esquema de Rust 5.1 con las capas de preferencias (registro de capas, marcas de los hooks,
//!   historial y propuestas del conjunto, y las columnas `capa` y `orden` de `memories`);
//! - 4: esquema de Rust 5.2 con la vida de los pendientes (su estado y el histórico de cerrados);
//! - 5: esquema de Rust 5.3 con el tráfico de la Colmena (sumas por día).
//!
//! Reparto: `base` es la migración 1 (porte de `migrate` de Node, sin `vec0`); `vectores` es la
//! migración 2 y la absorción de lo que un Engram 4.x escriba después, apoyada en `vec0` (el
//! decodificador de las sombras de sqlite-vec) y en `copia_previa` (la copia antes y las
//! comprobaciones y el `VACUUM` después, que no caben en una transacción); `capas` es la
//! migración 3 (aditiva, con los ayudantes de `base`; su copia previa la hace también
//! `copia_previa`, sin cierre posterior); `vida_pendientes` es la migración 4 y
//! `trafico_colmena` la 5, con el mismo patrón que la 3; `arreglos` son los
//! arreglos de datos idempotentes (F-8, DA-9) que corren dentro de la 2 y de la absorción;
//! `huella` verifica.
//!
//! Para el actualizador (pieza P6), sin que tenga que abrir la base por su cuenta: qué esquema
//! tiene una base ([`esquema_de_fichero`], sin migrar ni escribir), la copia previa antes de subir
//! de esquema ([`hacer_copia_previa`]) y la restauración de esa copia al volver ([`restauracion`]:
//! sus ficheros y cómo se mueven; las decisiones son del actualizador). Qué esquema lleva ESTE
//! ejecutable es [`VERSION_MAXIMA`] (una sola fuente).
//!
//! Puerta pública: [`preparar`], [`MIGRACIONES`], [`VERSION_MAXIMA`], [`InformeEsquema`],
//! [`InformeMigracion`], [`leer_version`], [`esquema_de_fichero`], [`hacer_copia_previa`], los
//! módulos [`arreglos`], [`huella`], [`restauracion`] y [`vec0`], y de `vectores` y
//! `copia_previa` los tipos de sus informes.

mod anuncio;
pub mod arreglos;
mod base;
pub(crate) mod capas;
mod copia_previa;
pub mod huella;
pub mod restauracion;
pub(crate) mod trafico_colmena;
pub mod vec0;
mod vectores;
pub(crate) mod vida_pendientes;

pub use copia_previa::{
    apartar_previa_de_la_migracion, hacer_copia_previa, huella_antes_de_migrar, CierreMigracion,
    CopiaPrevia,
};
pub(crate) use copia_previa::{
    copia_verificada, lateral, tamano, FK_CHECK, FTS_CHECK, INTEGRITY_CHECK,
};
pub(crate) use vectores::{
    absorber, clasificar_vec0, hay_vec0_declaradas, leer_de_vec0, memorias_embebibles,
    retirar_vec0_sustituidas, DeVec0,
};
pub use vectores::{Espacio, InformeEspacio, InformeVectores, PerfilEmbebedor, PERFIL_POR_DEFECTO};

#[cfg(test)]
mod pruebas;
#[cfg(test)]
mod pruebas_capas;
#[cfg(test)]
pub(crate) mod pruebas_copia_previa;
#[cfg(test)]
mod pruebas_trafico_colmena;
#[cfg(test)]
mod pruebas_vectores;
#[cfg(test)]
mod pruebas_vida_pendientes;

use crate::almacen::sqlite::{Conexion, GuardaDeTransaccion, TipoTransaccion};
use crate::error::ErrorAlmacen;

/// Qué hizo una migración (para el informe de apertura y de `health`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InformeMigracion {
    /// Tablas que no existían y se crearon.
    pub tablas_creadas: Vec<&'static str>,
    /// Columnas añadidas con `ALTER TABLE`, como `tabla.columna`.
    pub columnas_anadidas: Vec<String>,
    /// Filas de datos tocadas (volteo de visibilidad, arreglos de datos...).
    pub filas_tocadas: u64,
    /// Lo que hizo con los vectores (solo la migración 2).
    pub vectores: Option<InformeVectores>,
}

impl InformeMigracion {
    /// ¿No cambió nada? (la base ya estaba en condiciones)
    pub fn es_vacio(&self) -> bool {
        self.tablas_creadas.is_empty()
            && self.columnas_anadidas.is_empty()
            && self.filas_tocadas == 0
            && self.vectores.is_none()
    }
}

/// Una migración numerada: `(número, nombre, función)`. La función corre DENTRO de una
/// transacción `IMMEDIATE` que abre y confirma [`preparar`]; si devuelve error se deshace todo,
/// incluido el número de versión. Regla: una migración publicada no se edita nunca; los cambios
/// van en otra con el número siguiente (el `base` de la 1 se mantiene idéntico a Node).
pub type Migracion = (
    u32,
    &'static str,
    fn(&Conexion) -> Result<InformeMigracion, ErrorAlmacen>,
);

/// Migraciones conocidas, en orden.
pub const MIGRACIONES: &[Migracion] = &[
    (1, "esquema de Node", migracion_1),
    (2, "vectores propios", vectores::migracion_2),
    (VERSION_CAPAS, "capas de preferencias", capas::migracion_3),
    (
        VERSION_PENDIENTES,
        "vida de los pendientes",
        vida_pendientes::migracion_4,
    ),
    (
        VERSION_TRAFICO,
        "tráfico de la Colmena",
        trafico_colmena::migracion_5,
    ),
];

/// Mayor `user_version` que este ejecutable sabe llevar. Un fichero con una versión mayor lo
/// dejó una versión posterior de Engram y no se toca ([`ErrorAlmacen::EsquemaFuturo`]).
pub const VERSION_MAXIMA: u32 = 5;

/// Número de la migración 1 y de la versión en la que Node deja la base («esquema de Node»).
const VERSION_NODE: u32 = 1;

/// Versión de la migración de vectores: a partir de ella no hay `vec0` (salvo las que un Node
/// 4.x recree, que se absorben).
const VERSION_VECTORES: u32 = 2;

/// Versión de la migración de las capas de preferencias (5.1.0).
const VERSION_CAPAS: u32 = 3;

/// Versión de la migración de la vida de los pendientes (5.2.0).
const VERSION_PENDIENTES: u32 = 4;

/// Versión de la migración del tráfico de la Colmena (5.3.0). Debe coincidir con
/// [`VERSION_MAXIMA`] mientras sea la última.
const VERSION_TRAFICO: u32 = 5;

/// Resultado de [`preparar`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InformeEsquema {
    /// `user_version` al abrir.
    pub version_inicial: u32,
    /// `user_version` al terminar.
    pub version_final: u32,
    /// Migraciones aplicadas, en orden: número, nombre e informe.
    pub migraciones: Vec<(u32, &'static str, InformeMigracion)>,
    /// Lo que añadió la reparación del esquema de Node en una base que YA estaba en su versión
    /// (ver [`preparar`]); `None` si no hizo falta correrla (versión 0 o ya superior).
    pub completado: Option<InformeMigracion>,
    /// Copia previa hecha antes de subir de esquema a partir de la migración 2 (solo si el fichero ya
    /// tenía objetos): una por pasada, aunque suba varios esquemas.
    pub copia_previa: Option<CopiaPrevia>,
    /// Comprobaciones, `VACUUM` e informe posteriores a la migración 2 (con copia previa).
    pub cierre: Option<CierreMigracion>,
    /// Lo absorbido de las `vec0` que un Engram 4.x recreó y rellenó en un fichero ya migrado
    /// (constancia para el aviso de `health`); `None` si no había ninguna.
    pub absorcion: Option<InformeVectores>,
}

const VERSION: &str = "PRAGMA user_version";
const EXISTE_TABLA: &str = "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1";
/// Cualquier objeto de usuario (los internos de SQLite empiezan por `sqlite_`).
const HAY_OBJETOS: &str =
    "SELECT 1 FROM sqlite_master WHERE name NOT LIKE 'sqlite\\_%' ESCAPE '\\' LIMIT 1";

/// `user_version` del fichero tal cual (puede ser negativo en un fichero extraño).
///
/// # Errors
///
/// [`ErrorAlmacen::Migracion`] si SQLite no devuelve el `user_version`; [`ErrorAlmacen`] si falla
/// la lectura.
pub fn leer_version(c: &Conexion) -> Result<i64, ErrorAlmacen> {
    c.preparar(VERSION)?
        .una(&[], |f| f.entero(0))?
        .ok_or_else(|| ErrorAlmacen::Migracion {
            paso: "user_version".to_owned(),
            detalle: "PRAGMA user_version no devolvió fila".to_owned(),
        })
}

/// ¿Tiene este fichero ya el esquema de las capas de preferencias (migración 3 o posterior)?
///
/// Único dueño de la pregunta. Causa raíz que evita: quien abre el almacén en SOLO LECTURA sobre una
/// base recién actualizada y aún sin migrar (el demonio o una apertura de escritura la migran más
/// tarde) fallaba al leer preferencias, capas o marcas porque faltaban las columnas y las tablas. Los
/// dueños de esas lecturas preguntan aquí y, si no, devuelven «base sin migrar» (todas las
/// preferencias en la base, sin capas ni marcas) en vez de repetir la comparación de versiones.
///
/// # Errors
///
/// Los de [`leer_version`].
pub fn tiene_esquema_de_capas(c: &Conexion) -> Result<bool, ErrorAlmacen> {
    Ok(leer_version(c)? >= i64::from(VERSION_CAPAS))
}

/// ¿Tiene este fichero ya las tablas de la vida de los pendientes (migración 4 o posterior)? Mismo
/// papel que [`tiene_esquema_de_capas`]: en solo lectura sobre una base sin migrar, sus dueños
/// devuelven los valores por defecto en vez de fallar por una tabla que aún no existe.
///
/// # Errors
///
/// Los de [`leer_version`].
pub(crate) fn tiene_vida_de_pendientes(c: &Conexion) -> Result<bool, ErrorAlmacen> {
    Ok(leer_version(c)? >= i64::from(VERSION_PENDIENTES))
}

/// ¿Tiene este fichero ya la tabla del tráfico de la Colmena (migración 5 o posterior)? Mismo papel
/// que [`tiene_esquema_de_capas`]: en solo lectura sobre una base sin migrar, las cifras son cero.
///
/// # Errors
///
/// Los de [`leer_version`].
pub(crate) fn tiene_trafico_de_colmena(c: &Conexion) -> Result<bool, ErrorAlmacen> {
    Ok(leer_version(c)? >= i64::from(VERSION_TRAFICO))
}

/// Esquema (`user_version`) de la base de `ruta` SIN migrar ni escribir nada: `None` si el fichero
/// no existe o está vacío (no hay base). Lee también esquemas FUTUROS (mayores que
/// [`VERSION_MAXIMA`]): es justo lo que necesita saber quien vuelve a un ejecutable anterior con la
/// base ya migrada. No comprueba que sea de Engram (eso es de quien abre para usarla).
///
/// Abre en solo lectura: SQLite puede crear los ficheros `-wal` y `-shm` vacíos de una base en WAL
/// que no los tenga, pero no escribe en la base.
///
/// # Errors
/// [`ErrorAlmacen::Sqlite`] si no se puede abrir o leer; [`ErrorAlmacen::NoEsEngram`] si el
/// `user_version` es negativo (ninguna versión de Engram lo escribe).
pub fn esquema_de_fichero(ruta: &std::path::Path) -> Result<Option<u32>, ErrorAlmacen> {
    if !std::fs::metadata(ruta).is_ok_and(|m| m.len() > 0) {
        return Ok(None);
    }
    let c = Conexion::abrir(
        ruta,
        crate::almacen::sqlite::ModoApertura::SoloLectura,
        crate::almacen::sqlite::Sincronizacion::Completa,
    )?;
    let version = leer_version(&c)?;
    u32::try_from(version)
        .map(Some)
        .map_err(|_| ErrorAlmacen::NoEsEngram {
            ruta: ruta.display().to_string(),
        })
}

/// ¿Existe una tabla con ese nombre? Compartida por `base` y `huella` (DRY).
pub(super) fn existe_tabla(c: &Conexion, nombre: &str) -> Result<bool, ErrorAlmacen> {
    Ok(c.preparar(EXISTE_TABLA)?
        .una(&[&nombre], |_| Ok(()))?
        .is_some())
}

/// Fija `user_version`. El número no admite parámetro en `PRAGMA`, así que se compone el SQL:
/// es un `u32` del programa, nunca texto de nadie (excepción auditada a «todo SQL es constante»).
pub(crate) fn fijar_version(c: &Conexion, version: u32) -> Result<(), ErrorAlmacen> {
    c.preparar_sin_cache(&format!("PRAGMA user_version = {version}"))?
        .ejecutar(&[])?;
    Ok(())
}

/// Corre `f` dentro de una transacción `IMMEDIATE`: confirma si va bien y deshace si falla (o si
/// el `COMMIT` falla). Toma el cerrojo de escritura al empezar (DA-7): dos procesos que abran a
/// la vez no se pisan, y un corte antes del `COMMIT` deja el fichero como estaba (lo garantiza
/// el WAL). Es `pub(crate)` para que el paso 4 y las pruebas la reutilicen en vez de copiarla.
pub(crate) fn en_transaccion_inmediata<T>(
    c: &Conexion,
    f: impl FnOnce(&Conexion) -> Result<T, ErrorAlmacen>,
) -> Result<T, ErrorAlmacen> {
    // La guarda deshace si `f` falla, si el `COMMIT` falla (salvo que SQLite ya deshiciera por su
    // cuenta) o si `f` entra en pánico (auditoría 09/12, M4-01: antes quedaba el `BEGIN` abierto).
    // El error que importa es el primero, así que el del `ROLLBACK` se descarta.
    let guarda = GuardaDeTransaccion::abrir(c, TipoTransaccion::Inmediata, None)?;
    let valor = f(c)?;
    guarda.confirmar()?;
    Ok(valor)
}

/// Migración 1: el esquema de Node (ver `base`).
fn migracion_1(c: &Conexion) -> Result<InformeMigracion, ErrorAlmacen> {
    // Solo corre con `user_version` 0, así que el volteo de visibilidad siempre procede.
    base::aplicar(c, 0)
}

/// Comprueba, SIN escribir, que el fichero es de Engram y de un esquema que este ejecutable sabe
/// llevar (DA-10). Devuelve `(user_version, ¿tenía objetos?)`.
///
/// Se mira antes que la versión porque una base ajena puede traer cualquier `user_version`: base
/// con objetos pero sin `memories` es ajena ([`ErrorAlmacen::NoEsEngram`]); una versión mayor que
/// [`VERSION_MAXIMA`] es futura ([`ErrorAlmacen::EsquemaFuturo`]). Un fichero vacío es una base
/// nueva. Es `pub(crate)` porque `Almacen::abrir` la ejecuta sobre una conexión de SOLO LECTURA
/// antes de abrir en escritura: abrir en escritura ya cambia el fichero (el diario pasa a WAL), y
/// una base ajena no debe salir tocada ni siquiera de una negativa.
pub(crate) fn comprobar_fichero_propio(c: &Conexion) -> Result<(u32, bool), ErrorAlmacen> {
    let version = leer_version(c)?;
    let hay_objetos = c.preparar(HAY_OBJETOS)?.una(&[], |_| Ok(()))?.is_some();
    if hay_objetos && !existe_tabla(c, "memories")? {
        return Err(ErrorAlmacen::NoEsEngram {
            ruta: c.ruta().display().to_string(),
        });
    }
    match u32::try_from(version) {
        Ok(v) if v <= VERSION_MAXIMA => Ok((v, hay_objetos)),
        _ => Err(ErrorAlmacen::EsquemaFuturo {
            version,
            maxima: VERSION_MAXIMA,
        }),
    }
}

/// Deja el esquema del fichero en la última versión que conoce este ejecutable, con el perfil del
/// embebedor por defecto ([`PERFIL_POR_DEFECTO`]). Ver [`preparar_con_perfil`].
///
/// # Errors
///
/// Los de [`preparar_con_perfil`].
pub fn preparar(c: &Conexion) -> Result<InformeEsquema, ErrorAlmacen> {
    preparar_con_perfil(c, &PERFIL_POR_DEFECTO, true)
}

/// Como [`preparar`], con el perfil del embebedor que se va a usar (el demonio pasará el real,
/// derivado del entorno): lo comparan la migración de vectores y la absorción con el sellado en
/// `corpus_meta`. `retirar` dice si la absorción de las `vec0` que un Engram 4.x recreara sobre un
/// fichero ya migrado también las BORRA (mantenimiento: quien llama es el único escritor) o las
/// deja (demonio: otro proceso puede estar usándolas; ver `ModoAlmacen::retira_vec0`).
///
/// 1. Lee `user_version` y comprueba el fichero ANTES de escribir nada: base con objetos pero
///    sin `memories` es ajena ([`ErrorAlmacen::NoEsEngram`], DA-10; se mira antes que la
///    versión porque una base ajena puede traer cualquier `user_version`), y una versión mayor
///    que [`VERSION_MAXIMA`] es futura ([`ErrorAlmacen::EsquemaFuturo`]). Un fichero vacío o
///    inexistente es una base nueva.
/// 2. Si hay que subir al esquema 2 o posterior y el fichero ya tenía objetos, hace la COPIA PREVIA antes
///    de escribir nada (si falla, no se migra).
/// 3. Si la base está en la versión 1 (la dejó Node o una pasada anterior), vuelve a pasar el
///    esquema de Node, que es idempotente. Causa raíz: Node lo hacía en CADA apertura y la
///    versión 1 se estampó en 3.23, así que una base de 3.23 abierta por última vez con un Node
///    anterior a 4.x no tiene columnas ni tablas que Node añadió después (`cue_kind`, `hive_serves`,
///    `client_surface`...); confiar en el número la dejaría incompleta. En una base completa no
///    cambia nada y no vuelve a hacer el volteo (solo corre con versión 0).
/// 4. Aplica en orden las migraciones de [`MIGRACIONES`] con número mayor que la versión, cada
///    una en su transacción `IMMEDIATE` que termina con `PRAGMA user_version = N`.
/// 5. Tras la migración 2 sobre un fichero con datos: reabre, comprueba, compacta e informa.
/// 6. Si el fichero ya estaba en la versión 2 y un Engram 4.x recreó `vec0`, las absorbe.
///
/// Idempotente y no destructivo: dos pasadas dan el mismo fichero y la segunda no cambia nada.
///
/// IMPORTANTE para quien llame: tras la migración 2 la conexión `c` conserva en memoria la
/// definición vieja de las `vec0` (el cierre ya fuerza su recarga al compactar con otra
/// conexión, pero lo prudente es reabrir antes de usar el almacén).
///
/// # Errors
///
/// [`ErrorAlmacen::NoEsEngram`] si la base trae objetos ajenos sin `memories`;
/// [`ErrorAlmacen::EsquemaFuturo`] si su versión supera [`VERSION_MAXIMA`]; [`ErrorAlmacen`] si
/// falla la copia previa, alguna migración, la comprobación posterior o la compactación.
pub fn preparar_con_perfil(
    c: &Conexion,
    perfil: &PerfilEmbebedor,
    retirar: bool,
) -> Result<InformeEsquema, ErrorAlmacen> {
    preparar_hasta(c, perfil, VERSION_MAXIMA, retirar)
}

/// [`preparar_con_perfil`] pero deteniéndose en la migración `tope`. Existe para que las pruebas
/// de la migración 1 (que comparan con lo que deja Node, sin tablas de vectores propias) la
/// ejerciten aislada; el resto del programa usa [`preparar`].
pub(crate) fn preparar_hasta(
    c: &Conexion,
    perfil: &PerfilEmbebedor,
    tope: u32,
    retirar: bool,
) -> Result<InformeEsquema, ErrorAlmacen> {
    let (inicial, hay_objetos) = comprobar_fichero_propio(c)?;

    // Copia previa ANTES de la primera escritura (también antes de completar el esquema de Node):
    // si no se puede hacer, no se migra. Una base nueva no tiene nada que proteger.
    // Hay copia si el fichero tiene datos y esta pasada va a subirlo a un esquema que la exige (2 o
    // posterior): una sola copia por pasada, aunque suba varios esquemas de golpe.
    let copia_previa = if hay_objetos && inicial < tope && tope >= VERSION_VECTORES {
        Some(copia_previa::copiar(c, inicial)?)
    } else {
        None
    };

    let completado = if inicial == VERSION_NODE {
        Some(en_transaccion_inmediata(c, |c| base::aplicar(c, inicial))?)
    } else {
        None
    };

    let mut migraciones = Vec::new();
    let mut actual = inicial;
    let mut ms_vectores = None;
    for (numero, nombre, aplicar) in MIGRACIONES {
        if *numero <= actual || *numero > tope {
            continue;
        }
        let inicio = std::time::Instant::now();
        let informe = en_transaccion_inmediata(c, |c| {
            // La 2 recibe el perfil del llamador; el resto de migraciones no lo necesitan.
            let informe = if *numero == VERSION_VECTORES {
                vectores::migrar(c, perfil)?
            } else {
                aplicar(c)?
            };
            fijar_version(c, *numero)?;
            if *numero == VERSION_VECTORES {
                vectores::corte("antes-del-commit")?;
            }
            Ok(informe)
        })?;
        if *numero == VERSION_VECTORES {
            ms_vectores = Some(u64::try_from(inicio.elapsed().as_millis()).unwrap_or(u64::MAX));
        }
        migraciones.push((*numero, *nombre, informe));
        actual = *numero;
    }

    let cierre = match (&copia_previa, ms_vectores) {
        (Some(copia), Some(ms)) => {
            let vectores = migraciones
                .iter()
                .find(|(n, _, _)| *n == VERSION_VECTORES)
                .and_then(|(_, _, i)| i.vectores.as_ref());
            Some(copia_previa::cerrar(c, copia, vectores, ms)?)
        }
        _ => None,
    };

    // Absorción: solo con el fichero que YA estaba en la 2 (tras migrar solo puede quedar la `vec0`
    // de un espacio omitido, que se conserva a propósito: M4-03).
    let absorcion = if inicial == VERSION_VECTORES
        && tope >= VERSION_VECTORES
        && vectores::hay_vec0_declaradas(c)?
    {
        // Causa raíz del fallo corregido: aquí iba `true` fijo y el demonio retiraba las `vec0`
        // que un Node 4.x vivo acababa de recrear (sus escrituras siguientes fallaban). La regla
        // «quién retira» tiene un solo dueño, `ModoAlmacen::retira_vec0`, que también usa `recargar`.
        vectores::absorber(c, perfil, retirar)?
    } else {
        None
    };
    Ok(InformeEsquema {
        version_inicial: inicial,
        version_final: actual,
        migraciones,
        completado,
        copia_previa,
        cierre,
        absorcion,
    })
}
