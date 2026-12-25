//! Lo que rodea a la migración 2 y no cabe dentro de su transacción (especificación §2.4, pasos
//! 1, 11, 12 y 13): la COPIA PREVIA antes de tocar nada, y la reapertura con comprobaciones, el
//! `VACUUM` y el informe después.
//!
//! Copia previa (decisión 4 a del dueño): copia coherente del fichero con la API de copia en
//! caliente de SQLite (página a página, incluye lo que aún está en el WAL) a
//! `<carpeta de la base>/pre-<versión>/<nombre>`. La de la migración 2 va SIEMPRE a `pre-5.0.0/`
//! (la versión que introdujo el esquema 2; su nombre no cambia); el actualizador, antes de colocar
//! un ejecutable que sube el esquema, la pide con la versión que se deja
//! ([`hacer_copia_previa`], pieza P6). Este módulo es el ÚNICO que sabe copiar la base en caliente,
//! verificarla y dejarla por renombrado atómico. Garantías, cada una por una razón:
//! - se escribe en `<nombre>.tmp`, se verifica (`quick_check` y huellas de las tablas de datos
//!   iguales a las de origen, tomadas en la MISMA instantánea que la copia), se sincroniza a
//!   disco y se RENOMBRA: un corte durante la copia deja un `.tmp` (que se rehace) y nunca una
//!   copia a medias con el nombre bueno; un fallo que el programa ve borra el `.tmp`;
//! - los `-wal` y `-shm` de un `.tmp` anterior se borran antes de copiar: un WAL ajeno aplicado
//!   a la copia nueva la corrompería;
//! - si ya existe una copia con ese nombre se añade una marca de tiempo: nunca se pisa;
//! - NUNCA se borra sola: es la vuelta atrás de la migración.
//!
//! Cierre: tras el `COMMIT` se abre una conexión NUEVA (la que migró conserva en memoria la
//! definición vieja de las `vec0`: da `no such module` hasta que se reabre), se comprueba
//! `integrity_check`, el `integrity-check` de FTS5 y `foreign_key_check` (informativo), se hace
//! `VACUUM` (las tablas de vectores viejas dejan ~25 MB de páginas libres) con punto de control
//! del WAL, y se escribe el informe `migracion.json` junto a la copia. Antes y después del
//! `VACUUM` se compara la huella con `rowid` de `memory_entities`: SQLite no garantiza que
//! `VACUUM` conserve el `rowid` de una tabla sin `INTEGER PRIMARY KEY` y algunos resultados del
//! grafo dependen de ese orden; si cambiara se AVISA (en las pruebas no cambió).
//!
//! Puerta pública: [`hacer_copia_previa`] (el actualizador), [`CopiaPrevia`] y
//! [`CierreMigracion`], [`huella_antes_de_migrar`] y [`apartar_previa_de_la_migracion`] (el relevo); para el resto del almacén, [`copiar`] y [`cerrar`] (la migración 2),
//! [`copia_verificada`] (también la usa `Almacen::copia`) y [`carpeta_previa`].

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::huella::{huella_tabla, huellas_de_tablas, HuellaTabla};
use super::vectores::{Espacio, InformeVectores};
use crate::actualizador::cerrojo::Testigo;
use crate::actualizador::version::Version;
use crate::almacen::sqlite::{Conexion, ModoApertura, ModoPuntoControl, Sincronizacion};
use crate::carpeta_privada;
use crate::cifra::{hex_codificar, Huella};
use crate::error::ErrorAlmacen;
use crate::json::{self, objeto, Valor};

/// Versión de Engram que introdujo el esquema 2: la copia previa de la migración 2 va siempre a
/// `pre-5.0.0/`, la carpeta que ya conocen la documentación y quien haya migrado.
const VERSION_DE_LA_MIGRACION_2: Version = Version::nueva(5, 0, 0);

const QUICK_CHECK: &str = "PRAGMA quick_check";
pub(crate) const INTEGRITY_CHECK: &str = "PRAGMA integrity_check";
pub(crate) const FK_CHECK: &str = "PRAGMA foreign_key_check";
pub(crate) const FTS_CHECK: &str =
    "INSERT INTO memories_fts(memories_fts) VALUES('integrity-check')";

/// La copia previa ya hecha y verificada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopiaPrevia {
    /// Ruta final de la copia.
    pub ruta: PathBuf,
    /// Tamaño de la copia en bytes.
    pub bytes: u64,
    /// SHA-256 de la copia, en hexadecimal.
    pub sha256: String,
    /// Tamaño del origen al empezar (fichero principal más su WAL).
    pub bytes_origen: u64,
    /// Recuento y huella de las tablas de datos del origen (lo que la copia debe repetir).
    pub huellas: Vec<HuellaTabla>,
    /// Milisegundos que costó.
    pub milisegundos: u64,
}

/// Lo que se comprobó y se hizo tras confirmar la migración.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CierreMigracion {
    /// Tamaño del fichero principal tras el `VACUUM` y el punto de control (sin WAL).
    pub bytes_despues: u64,
    /// Violaciones de clave ajena (informativo: una base de un usuario puede traerlas de antes).
    pub claves_ajenas_violadas: u64,
    /// ¿La huella con `rowid` de `memory_entities` es la misma antes y después del `VACUUM`?
    pub huella_entidades_igual: bool,
    /// Avisos para el usuario (`health`): lo que no impidió migrar pero conviene saber.
    pub avisos: Vec<String>,
    /// Ruta del informe `migracion.json`.
    pub ruta_informe: PathBuf,
    /// Milisegundos del cierre (reapertura, comprobaciones, `VACUUM`, informe).
    pub milisegundos: u64,
}

pub(super) fn io(operacion: &str, ruta: &Path, e: &std::io::Error) -> ErrorAlmacen {
    ErrorAlmacen::Io {
        operacion: operacion.to_owned(),
        ruta: ruta.display().to_string(),
        detalle: e.to_string(),
    }
}

fn ms(t: Instant) -> u64 {
    u64::try_from(t.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Laterales de SQLite que acompañan a una base en WAL (único dueño de la lista).
pub(crate) const LATERALES: [&str; 2] = ["-wal", "-shm"];

/// Ruta de un fichero lateral de SQLite (`-wal`, `-shm`): el nombre con el sufijo pegado.
pub(crate) fn lateral(ruta: &Path, sufijo: &str) -> PathBuf {
    let mut s = ruta.as_os_str().to_owned();
    s.push(sufijo);
    PathBuf::from(s)
}

pub(super) fn borrar_si_existe(ruta: &Path) -> Result<(), ErrorAlmacen> {
    match fs::remove_file(ruta) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io("no se pudo borrar", ruta, &e)),
    }
}

/// Fuerza a disco el contenido de un fichero (la regla es de [`crate::escritura_atomica`]).
pub(super) fn sincronizar(ruta: &Path) -> Result<(), ErrorAlmacen> {
    crate::escritura_atomica::sincronizar_fichero(ruta)
        .map_err(|e| io("no se pudo sincronizar", ruta, &e))
}

/// SHA-256 de un fichero en hexadecimal (la forma de [`CopiaPrevia::sha256`]). La huella la
/// calcula su dueño, [`Huella::de_fichero`], que lee por trozos (la copia puede pesar cientos de
/// MB).
fn sha256_fichero(ruta: &Path) -> Result<String, ErrorAlmacen> {
    Huella::de_fichero(ruta)
        .map(|h| h.to_string())
        .map_err(|e| io("no se pudo leer", ruta, &e))
}

/// Tamaño de un fichero, 0 si no existe (un lateral `-wal` ausente pesa 0).
pub(crate) fn tamano(ruta: &Path) -> u64 {
    fs::metadata(ruta).map(|m| m.len()).unwrap_or(0)
}

/// Nombre libre para `nombre` dentro de `carpeta`: el propio, o con la marca de tiempo (ms
/// desde la época) si ya existe, para no pisar jamás una copia o un informe anteriores.
fn nombre_libre(carpeta: &Path, nombre: &str) -> PathBuf {
    let directo = carpeta.join(nombre);
    if !directo.exists() {
        return directo;
    }
    let marca = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_millis();
    carpeta.join(format!("{nombre}.{marca}"))
}

pub(super) fn una_cadena(c: &Conexion, sql: &'static str) -> Result<Option<String>, ErrorAlmacen> {
    Ok(c.preparar(sql)?
        .una(&[], |f| f.texto(0).map(str::to_owned))?)
}

/// Carpeta de la copia previa hecha al dejar la versión `version`: `<carpeta de la base>/pre-<v>`.
/// Único dueño del nombre (la migración 2 y el actualizador la piden aquí).
pub(crate) fn carpeta_previa(base: &Path, version: Version) -> PathBuf {
    base.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .join(format!("pre-{version}"))
}

/// Versión de Engram que introdujo cada esquema que exige copia previa antes de migrarlo. Única
/// fuente del nombre de la carpeta `pre-<versión>/` de la copia que hace la propia migración (la
/// 1 no la exige: Node ya la dejaba migrada en cada apertura). Una entrada nueva por cada
/// migración posterior a la 2.
const RELEASES_DE_ESQUEMA: [(u32, Version); 4] = [
    (2, VERSION_DE_LA_MIGRACION_2),
    (3, Version::nueva(5, 1, 0)),
    (4, Version::nueva(5, 2, 0)),
    (5, Version::nueva(5, 3, 0)),
];

/// Copia previa verificada (paso 1 de §2.4) de un fichero que está en el esquema `inicial` y va a
/// subir. Si falla, NO se migra: el llamador propaga el error antes de tocar nada. Va a
/// `<carpeta de la base>/pre-<versión>/<nombre>` (con marca de tiempo si ya hay una: nunca se
/// pisa), donde la versión es la que introdujo el PRIMER esquema que se va a aplicar: así una base
/// del esquema 1 sigue yendo a `pre-5.0.0/` (que es donde la buscan el relevo y la documentación)
/// y una del 3 a `pre-5.2.0/`. Una sola copia cubre toda la subida, sea cual sea el salto.
///
/// # Errors
/// [`ErrorAlmacen::Migracion`] si `inicial` ya es el último esquema conocido (no hay nada que
/// proteger: es un fallo de quien llama) o si falla la copia.
pub(super) fn copiar(c: &Conexion, inicial: u32) -> Result<CopiaPrevia, ErrorAlmacen> {
    let version = RELEASES_DE_ESQUEMA
        .iter()
        .find(|(esquema, _)| *esquema > inicial)
        .map(|(_, v)| *v)
        .ok_or_else(|| ErrorAlmacen::Migracion {
            paso: "copia previa".to_owned(),
            detalle: format!(
                "el esquema {inicial} no tiene ninguna migración posterior que proteger"
            ),
        })?;
    copiar_en(c, version)
}

/// Copia previa de la base que el actualizador pide ANTES de colocar un ejecutable que sube el
/// esquema (especificación del actualizador, 3.4 paso 5 y 3.8): misma copia verificada que la de
/// la migración 2, en `<carpeta de la base>/pre-<version>/<nombre>`, donde `version` es la del
/// ejecutable que se deja. Nunca pisa una copia anterior (marca de tiempo si ya hay una) y nunca se
/// borra sola: es el camino de vuelta.
///
/// Abre la base en SOLO LECTURA (la copia en caliente no necesita más y sirve con el demonio
/// vivo); antes comprueba, sin escribir, que es de Engram y de un esquema que este ejecutable
/// entiende. Exige el testigo del cerrojo: la copia escribe en la carpeta de datos que una
/// restauración de otra pasada estaría moviendo.
///
/// # Errors
/// [`ErrorAlmacen::Io`] si la base no existe o está vacía (no hay nada que proteger; quien llama
/// decide) o si falla la escritura; [`ErrorAlmacen::NoEsEngram`] y
/// [`ErrorAlmacen::EsquemaFuturo`] si no es una base que entienda; [`ErrorAlmacen::Migracion`] si
/// la copia no pasa su verificación (y entonces no queda con el nombre bueno).
pub fn hacer_copia_previa(
    _cerrojo: &Testigo,
    base: &Path,
    version: Version,
) -> Result<CopiaPrevia, ErrorAlmacen> {
    if !fs::metadata(base).is_ok_and(|m| m.len() > 0) {
        return Err(ErrorAlmacen::Io {
            operacion: "no hay base que copiar".to_owned(),
            ruta: base.display().to_string(),
            detalle: "el fichero no existe o está vacío".to_owned(),
        });
    }
    let c = Conexion::abrir(base, ModoApertura::SoloLectura, Sincronizacion::Completa)?;
    super::comprobar_fichero_propio(&c)?;
    copiar_en(&c, version)
}

/// Copia verificada de `c` en `pre-<version>/` junto a la base, sin pisar ninguna anterior.
fn copiar_en(c: &Conexion, version: Version) -> Result<CopiaPrevia, ErrorAlmacen> {
    let origen = c.ruta();
    let nombre =
        origen
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| ErrorAlmacen::Migracion {
                paso: "copia previa".to_owned(),
                detalle: "la ruta de la base no tiene nombre de fichero".to_owned(),
            })?;
    let carpeta = carpeta_previa(origen, version);
    carpeta_privada::crear(&carpeta).map_err(|e| io("no se pudo crear", &carpeta, &e))?;
    copia_verificada(c, &nombre_libre(&carpeta, nombre))
}

/// Copia coherente de `c` a `destino`, verificada y renombrada en un solo acto: la base de la copia
/// previa de la migración y de `engram almacen copia` (DRY: una sola implementación de «copia en la
/// que se puede confiar»). El destino NO debe existir (quien llama lo garantiza o elige un nombre
/// libre): una copia nunca pisa a otra.
///
/// Causa raíz de cada paso (ver la cabecera del módulo): temporal + verificación + sincronización +
/// renombrado, para que un corte deje un `.tmp` y nunca una copia a medias con el nombre bueno.
///
/// CAUSA RAÍZ (auditoría 09/12, M4-04): las huellas del origen se calculaban ANTES y FUERA de la
/// instantánea de la copia en caliente; con el demonio vivo (`Almacen::copia` lo admite) una
/// escritura entre las dos cosas hacía fallar la verificación de una copia buena, o comparaba la
/// copia con un estado que no era el suyo. Las huellas y la copia van en UNA misma transacción de
/// lectura: la copia en caliente reutiliza la instantánea ya abierta en la conexión de origen.
/// Además, cualquier fallo tras empezar a escribir el `.tmp` lo borra (con sus laterales): no
/// queda basura junto a la base ni una copia a medias que alguien pueda tomar por buena.
pub(crate) fn copia_verificada(c: &Conexion, destino: &Path) -> Result<CopiaPrevia, ErrorAlmacen> {
    let inicio = Instant::now();
    let origen = c.ruta();
    let bytes_origen = tamano(origen) + tamano(&lateral(origen, "-wal"));

    let tmp = lateral(destino, ".tmp");
    borrar_temporal(&tmp)?;
    let huellas = match copiar_y_verificar(c, &tmp) {
        Ok(h) => h,
        Err(e) => {
            // El error que importa es el de la copia; si además el `.tmp` no se deja borrar, la
            // siguiente pasada lo borra antes de empezar (arriba) o falla diciendo por qué.
            let _ = borrar_temporal(&tmp);
            return Err(e);
        }
    };
    // Un solo dueño de la regla «el renombrado no es duradero hasta sincronizar la carpeta».
    if let Err(e) = crate::escritura_atomica::renombrar_duradero(&tmp, destino) {
        // Mismo criterio que arriba: el error del renombrado es el que se devuelve.
        let _ = borrar_temporal(&tmp);
        return Err(io("no se pudo renombrar la copia a", destino, &e));
    }
    Ok(CopiaPrevia {
        bytes: tamano(destino),
        sha256: sha256_fichero(destino)?,
        ruta: destino.to_path_buf(),
        bytes_origen,
        huellas,
        milisegundos: ms(inicio),
    })
}

/// Borra el `.tmp` de una copia y sus laterales (`-wal`, `-shm`): antes de copiar, porque un WAL
/// ajeno aplicado a la copia nueva la corrompería, y después de un fallo, para no dejar residuos.
fn borrar_temporal(tmp: &Path) -> Result<(), ErrorAlmacen> {
    for sufijo in ["", "-wal", "-shm"] {
        borrar_si_existe(&lateral(tmp, sufijo))?;
    }
    Ok(())
}

/// Huellas del origen y copia en caliente en la MISMA instantánea (ver [`copia_verificada`]),
/// verificación de la copia con una conexión aparte y sincronización a disco. Devuelve las huellas
/// del origen, que la copia ya ha demostrado tener.
fn copiar_y_verificar(c: &Conexion, tmp: &Path) -> Result<Vec<HuellaTabla>, ErrorAlmacen> {
    let huellas = crate::almacen::en_instantanea(c, |c| {
        let huellas = huellas_de_tablas(c)?;
        c.copiar_a(tmp)?;
        Ok(huellas)
    })?;
    super::vectores::corte("copia-verificada")?;
    {
        // Se verifica la copia con una conexión aparte; al soltarla con punto de control
        // `TRUNCATE` desaparecen sus ficheros laterales y queda un único fichero que renombrar.
        let copia = Conexion::abrir(tmp, ModoApertura::LecturaEscritura, Sincronizacion::Normal)?;
        let estado = una_cadena(&copia, QUICK_CHECK)?;
        if estado.as_deref() != Some("ok") {
            return Err(ErrorAlmacen::Migracion {
                paso: "copia previa".to_owned(),
                detalle: format!("la copia no pasa quick_check: {estado:?}"),
            });
        }
        if huellas_de_tablas(&copia)? != huellas {
            return Err(ErrorAlmacen::Migracion {
                paso: "copia previa".to_owned(),
                detalle: "los recuentos o huellas de la copia no coinciden con los del origen"
                    .to_owned(),
            });
        }
        copia.punto_de_control(ModoPuntoControl::Truncar)?;
    }
    sincronizar(tmp)?;
    Ok(huellas)
}

/// Pasos 11 a 13 de §2.4: reabrir, comprobar, `VACUUM` e informe. `c` es la conexión que migró;
/// `milisegundos_migracion` lo mide `mod.rs` (la transacción de la migración 2).
pub(super) fn cerrar(
    c: &Conexion,
    copia: &CopiaPrevia,
    vectores: Option<&InformeVectores>,
    milisegundos_migracion: u64,
) -> Result<CierreMigracion, ErrorAlmacen> {
    let inicio = Instant::now();
    super::vectores::corte("cierre")?;
    let v = Conexion::abrir(
        c.ruta(),
        ModoApertura::LecturaEscritura,
        Sincronizacion::Completa,
    )?;
    // Desde aquí la migración YA está confirmada: un fallo significa «aplicada pero dudosa», y el
    // mensaje dice dónde está la vuelta atrás (la copia previa).
    let fallo = |paso: &str, detalle: String| ErrorAlmacen::Migracion {
        paso: paso.to_owned(),
        detalle: format!(
            "{detalle}; la migración está aplicada, la copia previa está en {}",
            copia.ruta.display()
        ),
    };
    let integridad = una_cadena(&v, INTEGRITY_CHECK)?;
    if integridad.as_deref() != Some("ok") {
        return Err(fallo("integrity_check", format!("{integridad:?}")));
    }
    v.ejecutar(FTS_CHECK)
        .map_err(|e| fallo("integrity-check de FTS5", e.to_string()))?;
    let claves_ajenas_violadas = v.preparar(FK_CHECK)?.filas(&[], |_| Ok(()))?.len() as u64;
    // Solo deben haber desaparecido las `vec0` de los espacios copiados: la de un espacio omitido
    // se conserva a propósito (M4-03). Sin informe de vectores se exige la retirada de las dos.
    let retiradas: Vec<Espacio> = match vectores {
        Some(vec) => vec
            .espacios
            .iter()
            .filter(|e| e.declarada && e.omitido.is_none())
            .map(|e| e.espacio)
            .collect(),
        None => Espacio::TODOS.to_vec(),
    };
    for espacio in retiradas {
        if super::existe_tabla(&v, espacio.nombre_vec0())? {
            return Err(fallo(
                "retirada de vec0",
                format!("{} sigue en sqlite_schema", espacio.nombre_vec0()),
            ));
        }
    }

    let entidades_antes = huella_tabla(&v, "memory_entities")?;
    v.ejecutar("VACUUM")?;
    v.punto_de_control(ModoPuntoControl::Truncar)?;
    let huella_entidades_igual = huella_tabla(&v, "memory_entities")? == entidades_antes;
    let mut avisos = Vec::new();
    if !huella_entidades_igual {
        avisos.push(
            "VACUUM cambió el rowid de memory_entities: algunos resultados del grafo pueden salir en otro orden"
                .to_owned(),
        );
    }
    if claves_ajenas_violadas > 0 {
        avisos.push(format!(
            "{claves_ajenas_violadas} violaciones de clave ajena heredadas del fichero original"
        ));
    }
    if let Some(vec) = vectores {
        for e in &vec.espacios {
            if let Some(motivo) = &e.omitido {
                avisos.push(format!(
                    "vectores de {} sin copiar ({motivo}): los rellena `engram preparar`",
                    e.espacio.etiqueta()
                ));
            }
        }
    }
    let huellas_finales = huellas_de_tablas(&v)?;
    drop(v);

    let mut cierre = CierreMigracion {
        bytes_despues: tamano(c.ruta()),
        claves_ajenas_violadas,
        huella_entidades_igual,
        avisos,
        ruta_informe: PathBuf::new(),
        milisegundos: 0,
    };
    let carpeta = copia
        .ruta
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let informe = escribir_informe(
        &carpeta,
        c.ruta(),
        copia,
        vectores,
        &huellas_finales,
        &cierre,
        milisegundos_migracion,
        ms(inicio),
    )?;
    cierre.ruta_informe = informe;
    cierre.milisegundos = ms(inicio);
    Ok(cierre)
}

fn num(n: u64) -> Valor {
    Valor::Numero(n as f64)
}

fn texto(s: &str) -> Valor {
    Valor::Texto(s.to_owned())
}

/// Aparta la carpeta de la copia previa de la migración 2 de `base` (`pre-5.0.0/`) a
/// `pre-5.0.0.<sufijo>`, junto a ella, cuando la base de esa ruta se ha SUSTITUIDO por otra: así la
/// nueva migra como la primera vez (su copia previa y su `migracion.json` sin marca de tiempo) y
/// [`huella_antes_de_migrar`] no lee las huellas de la base anterior. No se borra nada: es la vuelta
/// atrás de aquella base. `Ok(None)` si no había carpeta.
///
/// # Errors
/// El `io::Error` del renombrado (`AlreadyExists` si el nombre apartado está ocupado: no se pisa).
pub fn apartar_previa_de_la_migracion(
    base: &Path,
    sufijo: &str,
) -> std::io::Result<Option<PathBuf>> {
    let carpeta = carpeta_previa(base, VERSION_DE_LA_MIGRACION_2);
    if !carpeta.is_dir() {
        return Ok(None);
    }
    let mut nombre = carpeta.as_os_str().to_owned();
    nombre.push(format!(".{sufijo}"));
    let apartada = PathBuf::from(nombre);
    if apartada.exists() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            format!("ya existe {}", apartada.display()),
        ));
    }
    crate::escritura_atomica::renombrar_duradero(&carpeta, &apartada)?;
    Ok(Some(apartada))
}

/// Nombre del informe de la migración 2 dentro de `pre-5.0.0/` (el primero: los siguientes llevan
/// marca de tiempo, ver `nombre_libre`).
const INFORME: &str = "migracion.json";

/// La huella de `tabla` que el informe de la migración 2 de `base` anotó ANTES de migrar
/// (`huellas_antes` de `<carpeta de la base>/pre-5.0.0/migracion.json`): es la de la base tal como
/// llegó, por ejemplo la copia que dejó el relevo desde una 4.x. `None` si no hay informe, si es de
/// otro fichero de base o si no se entiende. Única puerta de lectura de ese dato: su formato es de
/// este módulo, que lo escribe ([`escribir_informe`]).
pub fn huella_antes_de_migrar(base: &Path, tabla: &str) -> Option<HuellaTabla> {
    let ruta = carpeta_previa(base, VERSION_DE_LA_MIGRACION_2).join(INFORME);
    let texto = crate::lectura_acotada::leer_texto_estricto(
        &ruta,
        crate::lectura_acotada::TOPE_CONFIGURACION,
    )
    .ok()?;
    let v = json::leer(&texto).ok()?;
    // El informe dice de qué base es; en la misma carpeta solo vale el del mismo fichero.
    let de = v.campo("base").and_then(Valor::como_texto)?;
    if Path::new(de).file_name() != base.file_name() {
        return None;
    }
    let tabla = super::huella::TABLAS_DE_DATOS
        .iter()
        .copied()
        .find(|t| *t == tabla)?;
    let anotada = v
        .campo("huellas_antes")
        .and_then(Valor::como_lista)?
        .iter()
        .find(|h| h.campo("tabla").and_then(Valor::como_texto) == Some(tabla))?;
    let filas = anotada
        .campo("filas")
        .and_then(Valor::como_numero)
        .filter(|n| n.is_finite() && *n >= 0.0 && n.fract() == 0.0)?;
    let huella =
        crate::cifra::hex_decodificar(anotada.campo("huella").and_then(Valor::como_texto)?)
            .ok()?
            .try_into()
            .ok()?;
    Some(HuellaTabla {
        tabla,
        filas: filas as u64,
        huella,
    })
}

fn huellas_json(huellas: &[HuellaTabla]) -> Valor {
    Valor::Lista(
        huellas
            .iter()
            .map(|h| {
                objeto([
                    ("tabla", texto(h.tabla)),
                    ("filas", num(h.filas)),
                    ("huella", Valor::Texto(hex_codificar(&h.huella))),
                ])
            })
            .collect(),
    )
}

/// Escribe `migracion.json` (paso 13): rutas, tamaños, SHA-256 de la copia, recuentos, huellas,
/// descartes, arreglos y tiempos. Mismo patrón que la copia: temporal, sincronizar y renombrar.
#[expect(
    clippy::too_many_arguments,
    reason = "cada argumento es un dato distinto del cierre; agruparlos solo movería la lista a una estructura de un único uso"
)]
fn escribir_informe(
    carpeta: &Path,
    base: &Path,
    copia: &CopiaPrevia,
    vectores: Option<&InformeVectores>,
    huellas_finales: &[HuellaTabla],
    cierre: &CierreMigracion,
    ms_migracion: u64,
    ms_cierre: u64,
) -> Result<PathBuf, ErrorAlmacen> {
    let espacios = vectores.map_or_else(Vec::new, |v| {
        v.espacios
            .iter()
            .map(|e| {
                objeto([
                    ("espacio", texto(e.espacio.etiqueta())),
                    ("declarada", Valor::Booleano(e.declarada)),
                    ("leidos", num(e.leidos)),
                    ("copiados", num(e.copiados)),
                    ("huerfanos", num(e.huerfanos)),
                    ("no_embebibles", num(e.no_embebibles)),
                    ("invalidos", num(e.invalidos)),
                    ("omitido", e.omitido.as_deref().map_or(Valor::Nulo, texto)),
                    ("huella", Valor::Texto(hex_codificar(&e.huella))),
                ])
            })
            .collect()
    });
    let arreglos = vectores.map_or(Valor::Nulo, |v| {
        objeto([
            ("tipos_normalizados", num(v.arreglos.tipos_normalizados)),
            ("experimentos_aa", num(v.arreglos.experimentos_aa)),
            ("topics_cambiados", num(v.arreglos.topics_cambiados as u64)),
            ("filas_de_topic", num(v.arreglos.filas_de_topic)),
            ("riqueza_recalculada", num(v.arreglos.riqueza_recalculada)),
        ])
    });
    let informe = objeto([
        ("base", Valor::Texto(base.display().to_string())),
        (
            "copia_previa",
            objeto([
                ("ruta", Valor::Texto(copia.ruta.display().to_string())),
                ("bytes", num(copia.bytes)),
                ("sha256", Valor::Texto(copia.sha256.clone())),
            ]),
        ),
        ("bytes_origen", num(copia.bytes_origen)),
        ("bytes_despues", num(cierre.bytes_despues)),
        ("vectores", Valor::Lista(espacios)),
        (
            "perfil_incompatible",
            Valor::Lista(
                vectores
                    .map(|v| v.perfil_incompatible.iter().map(|s| texto(s)).collect())
                    .unwrap_or_default(),
            ),
        ),
        (
            "vec0_retiradas",
            num(u64::from(vectores.map_or(0, |v| v.vec0_retiradas))),
        ),
        (
            "sombras_retiradas",
            num(u64::from(vectores.map_or(0, |v| v.sombras_retiradas))),
        ),
        ("arreglos", arreglos),
        ("huellas_antes", huellas_json(&copia.huellas)),
        ("huellas_despues", huellas_json(huellas_finales)),
        ("claves_ajenas_violadas", num(cierre.claves_ajenas_violadas)),
        (
            "huella_entidades_igual",
            Valor::Booleano(cierre.huella_entidades_igual),
        ),
        (
            "avisos",
            Valor::Lista(cierre.avisos.iter().map(|s| texto(s)).collect()),
        ),
        (
            "milisegundos",
            objeto([
                ("copia_previa", num(copia.milisegundos)),
                ("migracion", num(ms_migracion)),
                ("cierre", num(ms_cierre)),
            ]),
        ),
    ]);
    let contenido = json::escribir(&informe).map_err(|e| ErrorAlmacen::Migracion {
        paso: "informe".to_owned(),
        detalle: e.to_string(),
    })?;
    let destino = nombre_libre(carpeta, "migracion.json");
    crate::escritura_atomica::escribir(&destino, contenido.as_bytes())
        .map_err(|e| io("no se pudo escribir", &destino, &e))?;
    Ok(destino)
}
