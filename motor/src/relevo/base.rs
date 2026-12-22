//! La instantánea del corpus de Node: una copia consistente y verificada en la instalación nueva,
//! sin escribir NI UN BYTE en la de origen.
//!
//! Dueño de la política de lectura del origen; la copia y su verificación son del almacén
//! (`esquema::copia_verificada`: API de copia en caliente de SQLite, `quick_check`, recuentos y
//! huellas de tablas iguales a las del origen, sincronización y renombrado atómico), que aquí se
//! reutiliza y no se repite. La migración a esquema 2 NO se hace aquí: la hace la primera apertura
//! del almacén sobre la COPIA, dejando su propia copia previa en `pre-5.0.0/` junto a ella.
//!
//! Cómo se lee el origen (la causa raíz de cada rama):
//! - SIN ficheros laterales (`-wal`, `-shm`, `-journal`) la base se cerró limpia y no hay escritor:
//!   se copian sus bytes a un cuaderno propio y se trabaja sobre esa copia. Abrir el origen, aun
//!   en solo lectura, puede CREARLE `-wal` y `-shm` en su carpeta, y la carpeta de Node debe quedar
//!   intacta.
//! - CON laterales alguien la tiene o la tuvo abierta y lo no volcado vive en el `-wal`: copiar a
//!   mano solo el principal perdería datos y copiar los tres a la vez puede salir incoherente. Se
//!   abre en SOLO LECTURA y se usa la copia en caliente de SQLite, que lee el `-wal` y entrega UN
//!   fichero coherente. Es lo que ya hace el actualizador con un demonio vivo.
//!
//! Garantías: el destino solo aparece con su nombre final cuando está entero y verificado; no se
//! pisa nunca una base que ya exista en el destino (puede ser más nueva que el origen); el cuaderno
//! temporal se borra siempre.
//!
//! Dueño también de «¿tiene ya corpus la instalación nueva?» ([`examinar_destino`]): lo preguntan
//! el relevo y la propuesta de `engram instalar`, y ninguno lo recalcula. Un corpus solo cuenta si
//! tiene memorias: instalar sin trasladar deja una base creada y vacía, y contarla como corpus
//! cerraba para siempre el camino de traer las memorias de la 4.x (D-737). Esa base vacía no se
//! pisa ni se borra: se aparta junto a ella con un nombre fechado ([`apartar_vacia`]).
//!
//! Puerta pública: [`instantanea`], [`Resultado`], [`Hecha`], [`examinar_destino`], [`Destino`],
//! [`apartar_vacia`], [`apartar_restos`], [`Foto`], [`preparar_sustituta`], [`sustituir`],
//! [`descartar_sustituta`].

use super::error::ErrorRelevo;
use crate::almacen::esquema::{comprobar_fichero_propio, copia_verificada};
use crate::almacen::sqlite::{Conexion, ModoApertura, ModoPuntoControl, Sincronizacion};
use crate::compat_js::iso_desde_ms;
use crate::error::{ClaseSqlite, ErrorAlmacen};
use crate::json::{self, Valor};
use std::path::{Path, PathBuf};

/// Una instantánea hecha.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hecha {
    /// Esquema (`user_version`) de la base de Node.
    pub esquema_origen: u32,
    /// Tamaño de la copia en bytes.
    pub bytes: u64,
    /// SHA-256 de la copia, en hexadecimal.
    pub sha256: String,
    /// ¿Se leyó el origen con la copia en caliente (había laterales) o por copia de bytes?
    pub en_caliente: bool,
}

/// Qué pasó con el corpus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resultado {
    /// Copia hecha y verificada.
    Hecha(Hecha),
    /// El origen no existe o está vacío: no hay nada que trasladar.
    SinBase,
    /// El destino ya tiene una base: no se toca.
    YaExiste,
}

/// Sufijos de los ficheros laterales de SQLite: delatan un escritor, presente o pasado, y son parte
/// de la base (lo no volcado vive en el `-wal`).
const SUFIJOS_LATERALES: [&str; 3] = ["-wal", "-shm", "-journal"];

/// `ruta` con `sufijo` pegado al nombre (como nombra SQLite sus laterales).
fn con_sufijo(ruta: &Path, sufijo: &str) -> PathBuf {
    let mut n = ruta.as_os_str().to_owned();
    n.push(sufijo);
    PathBuf::from(n)
}

/// Rutas de los ficheros que delatan un escritor, presente o pasado.
fn laterales(origen: &Path) -> [PathBuf; 3] {
    SUFIJOS_LATERALES.map(|s| con_sufijo(origen, s))
}

/// ¿Es `ruta` un fichero con algo dentro?
pub(super) fn tiene_contenido(ruta: &Path) -> bool {
    std::fs::metadata(ruta).is_ok_and(|m| m.is_file() && m.len() > 0)
}

/// Qué hay en la ruta de la base de la instalación nueva.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Destino {
    /// No hay base (o es un fichero de cero bytes, resto de un intento cortado): se copia sin más.
    Libre,
    /// Una base de Engram legible sin ninguna fila en `memories`: se puede apartar y sustituir.
    SinMemorias,
    /// Tiene al menos una fila en `memories` (memoria, preferencia, handoff o pendiente): no se toca.
    ConMemorias,
    /// No se puede leer o su esquema no es uno que se reconozca; el motivo. Ante la duda cuenta como
    /// corpus y no se toca.
    Dudosa(String),
}

impl Destino {
    /// ¿Cuenta como corpus existente, que el relevo no toca? Todo menos [`Destino::Libre`] y
    /// [`Destino::SinMemorias`].
    pub fn es_corpus(&self) -> bool {
        matches!(self, Self::ConMemorias | Self::Dudosa(_))
    }
}

/// Examina, SIN escribir, la base de la instalación nueva en `ruta` (conexión de solo lectura).
///
/// Conservador por construcción: cualquier fallo al abrirla o consultarla, una base ajena, de un
/// esquema futuro o sin las tablas de Engram es [`Destino::Dudosa`], que nadie sustituye. Se abre en
/// sitio (no copia los bytes como el origen): la base de la 5.0 puede ser grande y no hay carpeta
/// que proteger. Leer una base en WAL puede dejar junto a ella el `-shm` y el `-wal` que crea
/// SQLite; no cambian su contenido, y [`apartar_vacia`] los lleva consigo.
pub fn examinar_destino(ruta: &Path) -> Destino {
    if !tiene_contenido(ruta) {
        return Destino::Libre;
    }
    let dudosa = |e: &dyn std::fmt::Display| Destino::Dudosa(e.to_string());
    let c = match Conexion::abrir(ruta, ModoApertura::SoloLectura, Sincronizacion::Completa) {
        Ok(c) => c,
        Err(e) => return dudosa(&e),
    };
    match comprobar_fichero_propio(&c) {
        Ok((_, true)) => {}
        Ok((_, false)) => {
            return Destino::Dudosa("es una base SQLite sin las tablas de Engram".to_string())
        }
        Err(e) => return dudosa(&e),
    }
    let fila = c
        .preparar("SELECT 1 FROM memories LIMIT 1")
        .and_then(|mut s| s.una(&[], |_| Ok(())));
    match fila {
        Ok(Some(())) => Destino::ConMemorias,
        Ok(None) => Destino::SinMemorias,
        Err(e) => dudosa(&e),
    }
}

/// La fecha `ahora_ms` en ISO con la forma que vale en un nombre de fichero (los dos puntos y el
/// punto de la hora no valen en Windows y se cambian por guiones). La usan los nombres fechados del
/// relevo: la base vacía apartada y la copia previa del `.env`.
pub(super) fn fecha_para_nombre(ahora_ms: i64) -> String {
    iso_desde_ms(ahora_ms).replace([':', '.'], "-")
}

/// Nombre con el que se aparta la base (o sus restos): `<nombre>.<etiqueta>-<fecha ISO>.<extensión>`,
/// en la misma carpeta.
fn ruta_apartada(ruta: &Path, etiqueta: &str, ahora_ms: i64) -> PathBuf {
    let sello = fecha_para_nombre(ahora_ms);
    let tronco = ruta
        .file_stem()
        .map_or_else(String::new, |t| t.to_string_lossy().into_owned());
    let nombre = match ruta.extension() {
        Some(ext) => format!("{tronco}.{etiqueta}-{sello}.{}", ext.to_string_lossy()),
        None => format!("{tronco}.{etiqueta}-{sello}"),
    };
    ruta.with_file_name(nombre)
}

/// Mueve `ruta` y los laterales suyos que existan a `apartada` (con los mismos sufijos), la base
/// primero: si otro proceso la tiene abierta (Windows no deja renombrarla), no se ha movido nada.
/// Todo o nada: si un renombrado falla, lo movido vuelve a su sitio; si tampoco puede volver, el
/// error lo nombra (antes ese fallo se callaba y la base quedaba partida sin aviso).
///
/// # Errors
/// [`ErrorRelevo::Destino`] si algún nombre apartado ya existe (no se pisa) o si no se pudo
/// deshacer un movimiento a medias; [`ErrorRelevo::Io`] si falla un renombrado (deshecho).
fn mover_con_laterales(ruta: &Path, apartada: &Path) -> Result<(), ErrorRelevo> {
    let pares: Vec<(PathBuf, PathBuf)> = std::iter::once("")
        .chain(SUFIJOS_LATERALES)
        .map(|s| (con_sufijo(ruta, s), con_sufijo(apartada, s)))
        .filter(|(de, _)| de.exists())
        .collect();
    if let Some((_, ocupado)) = pares.iter().find(|(_, a)| a.exists()) {
        return Err(ErrorRelevo::Destino {
            motivo: format!("ya existe {}: no se pisa", ocupado.display()),
        });
    }
    for (hechos, (de, a)) in pares.iter().enumerate() {
        let Err(e) = std::fs::rename(de, a) else {
            continue;
        };
        let atascados: Vec<String> = pares
            .iter()
            .take(hechos)
            .rev()
            .filter_map(|(de, a)| {
                std::fs::rename(a, de)
                    .err()
                    .map(|e2| format!("{} ({e2})", a.display()))
            })
            .collect();
        if atascados.is_empty() {
            return Err(ErrorRelevo::io("no se pudo apartar", de, &e));
        }
        return Err(ErrorRelevo::Destino {
            motivo: format!(
                "no se pudo apartar {} ({e}) ni devolver a su sitio lo ya movido: {}. Devuélvelo a mano junto a {} antes de abrir la instalación nueva",
                de.display(),
                atascados.join("; "),
                ruta.display()
            ),
        });
    }
    Ok(())
}

/// Despeja una ruta de base LIBRE de la instalación nueva antes de copiar: si junto a ella quedan
/// laterales sin su base (`-wal`, `-shm`, `-journal` de una base que se borró a mano o de un intento
/// cortado), se apartan con nombre fechado junto con la base de cero bytes si la hay, y se devuelve
/// la ruta apartada. Un `-wal` huérfano junto a la copia se APLICARÍA a ella al abrirla (SQLite no
/// comprueba de qué base es) y la corrompería; borrarlo perdería lo que tuviera: se aparta. Sin
/// laterales, una base de cero bytes se borra (no tiene nada) y se devuelve `None`.
///
/// # Errors
/// [`ErrorRelevo::Destino`] si la base ya no está libre o un nombre apartado está ocupado;
/// [`ErrorRelevo::Io`] si falla el borrado o un renombrado (deshecho).
pub fn apartar_restos(ruta: &Path, ahora_ms: i64) -> Result<Option<PathBuf>, ErrorRelevo> {
    if examinar_destino(ruta) != Destino::Libre {
        return Err(ErrorRelevo::Destino {
            motivo: format!(
                "la base de la instalación nueva ({}) ya no está libre: no se toca",
                ruta.display()
            ),
        });
    }
    if !hay_laterales(ruta) {
        return match std::fs::remove_file(ruta) {
            Ok(()) => Ok(None),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(ErrorRelevo::io("no se pudo borrar", ruta, &e)),
        };
    }
    let apartada = ruta_apartada(ruta, "restos", ahora_ms);
    mover_con_laterales(ruta, &apartada)?;
    Ok(Some(apartada))
}

/// Aparta la base SIN memorias de la instalación nueva (con sus laterales, si los hay) a un nombre
/// fechado junto a ella, para que el relevo deje en su sitio el corpus del usuario. Devuelve la ruta
/// apartada. No borra nada: es del usuario y apartarla es reversible.
///
/// Vuelve a examinarla justo antes (quien llama decidió un instante antes y la regla es de aquí): si
/// ya no está vacía no se mueve. Los laterales viajan con ella porque un `-wal` que se quedara
/// junto a la base nueva se aplicaría a ella al abrirla; por eso, si uno no se puede mover, se
/// deshace lo movido. En Windows una base abierta por otro proceso no se deja renombrar, y el error
/// para el relevo sin haber movido nada.
///
/// # Errors
/// [`ErrorRelevo::Destino`] si ya no está vacía o el nombre apartado está ocupado;
/// [`ErrorRelevo::Io`] si falla un renombrado (lo movido se devuelve a su sitio); ver
/// [`mover_con_laterales`].
pub fn apartar_vacia(ruta: &Path, ahora_ms: i64) -> Result<PathBuf, ErrorRelevo> {
    if examinar_destino(ruta) != Destino::SinMemorias {
        return Err(ErrorRelevo::Destino {
            motivo: format!(
                "la base de la instalación nueva ({}) ya no está vacía: no se aparta",
                ruta.display()
            ),
        });
    }
    let apartada = ruta_apartada(ruta, "vacia", ahora_ms);
    mover_con_laterales(ruta, &apartada)?;
    Ok(apartada)
}

/// Cuántas filas tiene la tabla `memories` de la base de `ruta` (solo lectura, en su sitio): TODAS,
/// de cualquier tipo (ver [`super::recuento::registros`] para cómo se dice); `None` si no se puede
/// leer.
pub fn contar_registros(ruta: &Path) -> Option<u64> {
    let c = Conexion::abrir(ruta, ModoApertura::SoloLectura, Sincronizacion::Completa).ok()?;
    let n = c
        .preparar("SELECT COUNT(*) FROM memories")
        .and_then(|mut s| s.una(&[], |f| f.entero(0)))
        .ok()??;
    u64::try_from(n).ok()
}

/// Sufijo de la copia nueva del origen mientras se prepara la sustitución de la base de la nueva.
const SUFIJO_SUSTITUTA: &str = ".relevo-nueva";

/// Prepara, JUNTO a la base de la instalación nueva y sin tocarla, una copia nueva y verificada
/// del corpus de `origen` (la misma instantánea de [`instantanea`]), para sustituir después una base
/// que está tal como la dejó el relevo ([`sustituir`]). Borra antes los restos de un intento cortado. `None` si
/// el origen no tiene corpus.
///
/// # Errors
/// Los de [`instantanea`]. La base de la nueva no se ha tocado.
pub fn preparar_sustituta(
    origen: &Path,
    base: &Path,
    cuaderno: &Path,
) -> Result<Option<Hecha>, ErrorRelevo> {
    descartar_sustituta(base);
    match instantanea(origen, &con_sufijo(base, SUFIJO_SUSTITUTA), cuaderno)? {
        Resultado::Hecha(h) => Ok(Some(h)),
        Resultado::SinBase => Ok(None),
        // Se acaba de borrar: solo si otro proceso la recrea a la vez. No se pisa.
        Resultado::YaExiste => Err(ErrorRelevo::Destino {
            motivo: format!(
                "{} ha aparecido mientras se preparaba: no se pisa",
                con_sufijo(base, SUFIJO_SUSTITUTA).display()
            ),
        }),
    }
}

/// Borra la copia preparada por [`preparar_sustituta`] (y su temporal), si la hay: es nuestra.
pub fn descartar_sustituta(base: &Path) {
    let s = con_sufijo(base, SUFIJO_SUSTITUTA);
    for sufijo in ["", ".tmp"].into_iter().chain(SUFIJOS_LATERALES) {
        let _ = std::fs::remove_file(con_sufijo(&s, sufijo));
    }
}

/// Sustituye la base de la instalación nueva por la copia preparada con [`preparar_sustituta`].
/// Quien llama ya ha comprobado que nadie ha usado esa base (huella del sello), ha parado su demonio y tiene el
/// cerrojo. Devuelve cuántas filas (registros) tenía la base vieja y, si no se pudo borrar su copia de
/// seguridad al final, su ruta (residuo que nombrar).
///
/// Garantía: en la ruta de la base hay SIEMPRE una base entera, la vieja o la nueva, nunca nada ni
/// una a medias:
/// 1. Se vuelca la vieja (punto de control del WAL) para que su fichero principal la contenga
///    entera: sin eso, retirar su `-wal` perdería lo no volcado. Si después queda un lateral con
///    contenido, no se sigue.
/// 2. Se hace una copia de seguridad de la vieja junto a ella (sincronizada). Mientras dure, la
///    vieja existe dos veces.
/// 3. Se borran sus laterales, ya vacíos (un `-wal` o un `-shm` de la vieja no deben aplicarse a la
///    nueva). La vieja sigue entera en su sitio.
/// 4. La nueva sustituye a la vieja con un solo renombrado atómico y duradero
///    ([`crate::escritura_atomica::renombrar_duradero`]).
/// 5. Solo entonces se borra la copia de seguridad.
///
/// Si algo falla antes del paso 4, la vieja sigue en su sitio, se descarta la nueva y se devuelve
/// el error; un corte en cualquier punto deja en la ruta la vieja o la nueva, y como mucho la copia
/// de seguridad o la nueva preparada como restos con su nombre propio.
///
/// # Errors
/// [`ErrorRelevo::Destino`] si la vieja no se deja volcar o le quedan cambios sin volcar;
/// [`ErrorRelevo::Io`] si falla la copia de seguridad, el borrado de los laterales o el
/// renombrado. En todos los casos la base vieja queda en su sitio.
pub fn sustituir(base: &Path, ahora_ms: i64) -> Result<(u64, Option<PathBuf>), ErrorRelevo> {
    let nueva = con_sufijo(base, SUFIJO_SUSTITUTA);
    let resultado = sustituir_con(base, &nueva, ahora_ms);
    if resultado.is_err() {
        descartar_sustituta(base);
    }
    resultado
}

fn sustituir_con(
    base: &Path,
    nueva: &Path,
    ahora_ms: i64,
) -> Result<(u64, Option<PathBuf>), ErrorRelevo> {
    let no_se_vuelca = |e: &dyn std::fmt::Display| ErrorRelevo::Destino {
        motivo: format!(
            "la base de la instalación nueva ({}) no se deja volcar antes de sustituirla: {e}",
            base.display()
        ),
    };
    // 1. Contar sus memorias (para el mensaje) y volcarla.
    let antes = contar_registros(base).unwrap_or(0);
    {
        let c = Conexion::abrir(
            base,
            ModoApertura::EscrituraSinDiario,
            Sincronizacion::Completa,
        )
        .map_err(|e| no_se_vuelca(&e))?;
        c.punto_de_control(ModoPuntoControl::Truncar)
            .map_err(|e| no_se_vuelca(&e))?;
    }
    // El `-shm` no guarda datos (es el índice del WAL): solo cuentan `-wal` y `-journal`.
    if ["-wal", "-journal"]
        .iter()
        .any(|s| tiene_contenido(&con_sufijo(base, s)))
    {
        return Err(ErrorRelevo::Destino {
            motivo: format!(
                "la base de la instalación nueva ({}) sigue con cambios sin volcar tras cerrarla: no se sustituye",
                base.display()
            ),
        });
    }
    // 2. Copia de seguridad de la vieja, sincronizada.
    let seguridad = con_sufijo(
        base,
        &format!(".sustituida-{}", fecha_para_nombre(ahora_ms)),
    );
    if seguridad.exists() {
        return Err(ErrorRelevo::Destino {
            motivo: format!("ya existe {}: no se pisa", seguridad.display()),
        });
    }
    let copiada = crate::escritura_atomica::copiar_privada(base, &seguridad)
        .and_then(|_| crate::escritura_atomica::sincronizar_fichero(&seguridad));
    if let Err(e) = copiada {
        let _ = std::fs::remove_file(&seguridad);
        return Err(ErrorRelevo::io("no se pudo copiar", base, &e));
    }
    // 3. Laterales de la vieja (vacíos): fuera.
    for l in laterales(base) {
        match std::fs::remove_file(&l) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                let _ = std::fs::remove_file(&seguridad);
                return Err(ErrorRelevo::io("no se pudo borrar", &l, &e));
            }
        }
    }
    // 4. La nueva en su sitio, de una vez.
    if let Err(e) = crate::escritura_atomica::renombrar_duradero(nueva, base) {
        let _ = std::fs::remove_file(&seguridad);
        return Err(ErrorRelevo::io("no se pudo colocar", base, &e));
    }
    // 5. La copia de seguridad ya no hace falta; si no se deja borrar, se nombra como residuo.
    let residuo = std::fs::remove_file(&seguridad).err().map(|_| seguridad);
    Ok((antes, residuo))
}

/// Traduce un fallo del almacén al leer o copiar el origen. Lo que dice que el ORIGEN no vale (está
/// dañado, no es de Engram, es de un esquema futuro o la copia no reproduce sus tablas) es
/// [`ErrorRelevo::OrigenInvalido`]: repetir el relevo no lo arregla. El resto (disco lleno, permisos,
/// base ocupada) es [`ErrorRelevo::Base`], que sí puede salir bien al repetir.
fn de_almacen(e: &ErrorAlmacen) -> ErrorRelevo {
    let detalle = e.to_string();
    match e {
        ErrorAlmacen::Sqlite(s) if s.clase() == ClaseSqlite::Corrupto => {
            ErrorRelevo::OrigenInvalido { detalle }
        }
        ErrorAlmacen::EsquemaFuturo { .. }
        | ErrorAlmacen::NoEsEngram { .. }
        | ErrorAlmacen::Migracion { .. }
        | ErrorAlmacen::Vec0 { .. } => ErrorRelevo::OrigenInvalido { detalle },
        _ => ErrorRelevo::Base { detalle },
    }
}

/// Abre la base de `origen` en SOLO LECTURA con la política del módulo (ver la cabecera: sin
/// laterales se trabaja sobre una copia de sus bytes en `cuaderno`, que se borra siempre; con ellos,
/// en sitio con la lectura de SQLite) y le pasa la conexión a `f`. `Ok(None)` si el origen no existe
/// o está vacío. Es la única puerta al origen: la copia y el recuento entran por aquí.
///
/// # Errors
/// Los de abrir la base (traducidos como en el resto del módulo), los de copiar los bytes y los de
/// `f`.
pub(super) fn leer_origen<T>(
    origen: &Path,
    cuaderno: &Path,
    f: impl FnOnce(&Conexion) -> Result<T, ErrorRelevo>,
) -> Result<Option<T>, ErrorRelevo> {
    if !tiene_contenido(origen) {
        return Ok(None);
    }
    let abrir = |ruta: &Path| {
        Conexion::abrir(ruta, ModoApertura::SoloLectura, Sincronizacion::Completa)
            .map_err(|e| de_almacen(&e))
    };
    if hay_laterales(origen) {
        return f(&abrir(origen)?).map(Some);
    }
    limpiar_cuaderno(cuaderno);
    let hecho = crate::escritura_atomica::copiar_privada(origen, cuaderno)
        .map_err(|e| ErrorRelevo::io("no se pudo copiar", origen, &e))
        .and_then(|_| {
            let c = abrir(cuaderno)?;
            let r = f(&c);
            drop(c);
            r
        });
    limpiar_cuaderno(cuaderno);
    hecho.map(Some)
}

/// ¿Tiene la base de `origen` ficheros laterales (un escritor presente o pasado)?
fn hay_laterales(origen: &Path) -> bool {
    laterales(origen).iter().any(|l| l.exists())
}

/// Tamaño y fecha de modificación de un fichero; la fecha en microsegundos desde la época, si el
/// sistema la da. Microsegundos y no la fecha del sistema tal cual: caben exactos en un número JSON
/// (el sello guarda la foto) y una foto leída del sello se compara igual que una tomada ahora.
type Estado = (u64, Option<i64>);

/// Tamaño y fecha de modificación de la base de origen y de cada lateral (`None` si no existe):
/// lo que se anota al copiar (y al sellar) para comprobar después, solo con `stat` y sin abrir
/// nada, que nadie ha escrito en ella desde entonces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Foto {
    /// Nombre del fichero de la base (para nombrar lo que cambió).
    nombre: String,
    /// Estado de la base (`""`) y de cada lateral, por su sufijo.
    estados: Vec<(&'static str, Option<Estado>)>,
}

impl Foto {
    /// Anota ahora la base `origen` y sus laterales.
    pub fn de(origen: &Path) -> Foto {
        let estados = std::iter::once("")
            .chain(SUFIJOS_LATERALES)
            .map(|s| {
                let estado = std::fs::metadata(con_sufijo(origen, s)).ok().map(|m| {
                    let us = m
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .and_then(|d| i64::try_from(d.as_micros()).ok());
                    (m.len(), us)
                });
                (s, estado)
            })
            .collect();
        Foto {
            nombre: origen
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
            estados,
        }
    }

    /// Nombres de los ficheros que han cambiado (aparecido, desaparecido, otro tamaño u otra fecha)
    /// entre esta foto y `despues`.
    pub fn cambios(&self, despues: &Foto) -> Vec<String> {
        self.estados
            .iter()
            .zip(&despues.estados)
            .filter(|((_, a), (_, b))| a != b)
            .map(|((sufijo, _), _)| format!("{}{sufijo}", self.nombre))
            .collect()
    }

    /// ¿Alguien ha escrito en la base entre esta foto y `despues`? Como [`Foto::cambios`], sin el
    /// `-shm`: es el índice del WAL, no guarda datos, y lo toca cualquier lectura (también la
    /// nuestra, al copiar o contar).
    pub fn escrita_desde(&self, despues: &Foto) -> bool {
        self.cambios(despues).iter().any(|f| !f.ends_with("-shm"))
    }

    /// La foto en JSON, para guardarla (el sello): `{"nombre", "ficheros": [{"sufijo", "bytes",
    /// "us"}]}` con solo los ficheros que existían.
    pub fn a_json(&self) -> Valor {
        let num = |n: f64| Valor::Numero(n);
        let ficheros = self
            .estados
            .iter()
            .filter_map(|(sufijo, e)| {
                let (bytes, us) = (*e)?;
                Some(json::objeto([
                    ("sufijo", Valor::Texto((*sufijo).to_string())),
                    ("bytes", num(bytes as f64)),
                    ("us", us.map_or(Valor::Nulo, |t| num(t as f64))),
                ]))
            })
            .collect();
        json::objeto([
            ("nombre", Valor::Texto(self.nombre.clone())),
            ("ficheros", Valor::Lista(ficheros)),
        ])
    }

    /// La foto guardada con [`Foto::a_json`]. `None` si no tiene esa forma (un sufijo que no es de
    /// SQLite, números que no son enteros…): ante la duda no hay foto con la que comparar.
    pub fn de_json(v: &Valor) -> Option<Foto> {
        let entero = |v: &Valor| {
            v.como_numero()
                .filter(|n| n.is_finite() && n.fract() == 0.0 && n.abs() < 9.0e15)
        };
        let mut estados: Vec<(&'static str, Option<Estado>)> = std::iter::once("")
            .chain(SUFIJOS_LATERALES)
            .map(|s| (s, None))
            .collect();
        for f in v.campo("ficheros")?.como_lista()? {
            let sufijo = f.campo("sufijo")?.como_texto()?;
            let hueco = estados.iter_mut().find(|(s, _)| *s == sufijo)?;
            let bytes = entero(f.campo("bytes")?).filter(|n| *n >= 0.0)? as u64;
            let us = match f.campo("us")? {
                Valor::Nulo => None,
                otro => Some(entero(otro)? as i64),
            };
            hueco.1 = Some((bytes, us));
        }
        Some(Foto {
            nombre: v.campo("nombre")?.como_texto()?.to_string(),
            estados,
        })
    }
}

/// Prefijo del cuaderno de cada proceso (le sigue su PID y `.db`).
const PREFIJO_CUADERNO: &str = ".relevo-cuaderno-";

/// Nombres de cuaderno de versiones anteriores de la 5.0: el del recuento del sello (ya con PID) y
/// el fijo del relevo, sin él.
const PREFIJO_CUADERNO_ANTERIOR: &str = ".relevo-recuento-";
const CUADERNO_FIJO_ANTERIOR: &str = ".relevo-cuaderno.db";

/// El cuaderno de ESTE proceso en la carpeta de datos `datos` de la instalación nueva: la copia
/// temporal del origen para leerlo sin tocarlo. Un nombre por proceso y un solo dueño del nombre:
/// con el nombre fijo de antes, un plan del relevo (que cuenta sin cerrojo) o una consulta de la
/// salud a la vez que un relevo en marcha borraba el cuaderno que el otro estaba leyendo.
pub(super) fn cuaderno_en(datos: &Path) -> PathBuf {
    datos.join(format!("{PREFIJO_CUADERNO}{}.db", std::process::id()))
}

/// Borra de `datos` los cuadernos de procesos que ya no viven (un relevo o una consulta cortados
/// de golpe no limpian el suyo), con sus laterales. Nunca toca el de un proceso vivo ni uno cuyo
/// PID no se pueda comprobar; el nombre fijo de versiones anteriores no tiene PID y solo lo borra
/// quien tiene el cerrojo de la instalación (el relevo, que lo llama así). Devuelve lo que no se
/// pudo borrar, para avisar.
pub(super) fn limpiar_cuadernos_de_muertos(datos: &Path) -> Vec<String> {
    let Ok(entradas) = std::fs::read_dir(datos) else {
        return Vec::new();
    };
    let mio = std::process::id();
    let mut fallos = Vec::new();
    for e in entradas.flatten() {
        let nombre = e.file_name().to_string_lossy().into_owned();
        let principal = SUFIJOS_LATERALES
            .iter()
            .find_map(|s| nombre.strip_suffix(s))
            .unwrap_or(&nombre);
        let muerto = if principal == CUADERNO_FIJO_ANTERIOR {
            true
        } else {
            let pid = [PREFIJO_CUADERNO, PREFIJO_CUADERNO_ANTERIOR]
                .iter()
                .find_map(|p| principal.strip_prefix(p))
                .and_then(|r| r.strip_suffix(".db"))
                .and_then(|p| p.parse::<u32>().ok());
            pid.is_some_and(|p| p != mio && crate::proceso::sigue_vivo(p) == Some(false))
        };
        if muerto {
            if let Err(err) = std::fs::remove_file(e.path()) {
                fallos.push(format!("{} ({err})", e.path().display()));
            }
        }
    }
    fallos
}

/// Borra el cuaderno y sus laterales (son nuestros, no del origen).
fn limpiar_cuaderno(cuaderno: &Path) {
    for sufijo in std::iter::once("").chain(SUFIJOS_LATERALES) {
        let _ = std::fs::remove_file(con_sufijo(cuaderno, sufijo));
    }
}

/// Copia el corpus de `origen` a `destino`. `cuaderno` es la ruta (inexistente) de un fichero
/// temporal propio, en el volumen del destino, que se usa solo en la rama de copia de bytes.
///
/// # Errors
/// [`ErrorRelevo::OrigenInvalido`] si el origen no es una base de Engram que este ejecutable entienda
/// (ajena, de un esquema futuro, corrupta) o la copia no pasa su verificación; [`ErrorRelevo::Base`]
/// si la copia falla por otra causa de la base y [`ErrorRelevo::Io`] si falla el disco. En todo error
/// el origen no se ha tocado y el destino no existe.
pub fn instantanea(
    origen: &Path,
    destino: &Path,
    cuaderno: &Path,
) -> Result<Resultado, ErrorRelevo> {
    if tiene_contenido(destino) {
        return Ok(Resultado::YaExiste);
    }
    let en_caliente = hay_laterales(origen);
    let leida = leer_origen(origen, cuaderno, |c| copiar(c, destino, en_caliente))?;
    Ok(match leida.flatten() {
        Some(h) => Resultado::Hecha(h),
        None => Resultado::SinBase,
    })
}

/// Comprueba que la base abierta `c` es de Engram y la copia con el almacén. `None` si es un
/// fichero SQLite sin objetos (nada que trasladar).
fn copiar(c: &Conexion, destino: &Path, en_caliente: bool) -> Result<Option<Hecha>, ErrorRelevo> {
    let (esquema_origen, hay_objetos) = comprobar_fichero_propio(c).map_err(|e| de_almacen(&e))?;
    if !hay_objetos {
        return Ok(None);
    }
    // Un destino de cero bytes (resto de un intento cortado) estorbaría al renombrado. Un fallo al
    // borrarlo se dice aquí: callado, el renombrado fallaba después con un error que no lo nombraba.
    match std::fs::remove_file(destino) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            return Err(ErrorRelevo::io("no se pudo borrar", destino, &e));
        }
        _ => {}
    }
    let copia = copia_verificada(c, destino).map_err(|e| de_almacen(&e))?;
    Ok(Some(Hecha {
        esquema_origen,
        bytes: copia.bytes,
        sha256: copia.sha256,
        en_caliente,
    }))
}

#[cfg(test)]
pub(crate) mod pruebas {
    use super::*;
    use crate::almacen::esquema::{preparar_hasta, PERFIL_POR_DEFECTO};
    use crate::almacen::pruebas_comunes::Carpeta;

    /// Fabrica una base de Node de juguete (esquema 1, el de Node) con `n` memorias. La base queda
    /// cerrada limpia (sin `-wal`).
    pub(crate) fn base_de_node(ruta: &Path, n: i64) {
        let c =
            Conexion::abrir(ruta, ModoApertura::LecturaEscritura, Sincronizacion::Normal).unwrap();
        preparar_hasta(&c, &PERFIL_POR_DEFECTO, 1, true).unwrap();
        for id in 1..=n {
            c.preparar(
                "INSERT INTO memories(id, trigger, lesson, content_hash, created_at, updated_at, type) VALUES (?1, 'disparador', 'leccion', ?2, 0, 0, NULL)",
            )
            .unwrap()
            .ejecutar(&[&id, &format!("h{id}")])
            .unwrap();
        }
        c.punto_de_control(crate::almacen::sqlite::ModoPuntoControl::Truncar)
            .unwrap();
    }

    pub(crate) fn contar(ruta: &Path) -> i64 {
        let c = Conexion::abrir(ruta, ModoApertura::SoloLectura, Sincronizacion::Completa).unwrap();
        let n = c
            .preparar("SELECT COUNT(*) FROM memories")
            .unwrap()
            .una(&[], |f| f.entero(0))
            .unwrap()
            .unwrap();
        n
    }

    /// Contenido de la carpeta (nombre y tamaño), para probar que el origen no cambia.
    pub(crate) fn foto(dir: &Path) -> Vec<(String, u64)> {
        let mut v: Vec<(String, u64)> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                (
                    e.file_name().to_string_lossy().into_owned(),
                    e.metadata().unwrap().len(),
                )
            })
            .collect();
        v.sort();
        v
    }

    #[test]
    fn la_base_limpia_se_copia_por_bytes_sin_abrir_el_origen_y_queda_verificada() {
        let c = Carpeta::nueva();
        let (o, d, cu) = (
            c.fichero("nodo").join("memories.db"),
            c.fichero("nueva").join("memories.db"),
            c.fichero("nueva").join("cuaderno.db"),
        );
        std::fs::create_dir_all(o.parent().unwrap()).unwrap();
        std::fs::create_dir_all(d.parent().unwrap()).unwrap();
        base_de_node(&o, 5);
        let antes = foto(o.parent().unwrap());
        assert!(!antes
            .iter()
            .any(|(n, _)| n.ends_with("-wal") || n.ends_with("-shm")));
        let bytes_antes = std::fs::read(&o).unwrap();

        let r = instantanea(&o, &d, &cu).unwrap();
        let Resultado::Hecha(h) = r else {
            panic!("{r:?}");
        };
        assert_eq!(h.esquema_origen, 1);
        assert!(!h.en_caliente);
        assert_eq!(contar(&d), 5);
        // El origen quedó exactamente igual: mismos ficheros, mismos tamaños, mismos bytes.
        assert_eq!(foto(o.parent().unwrap()), antes);
        assert_eq!(std::fs::read(&o).unwrap(), bytes_antes);
        // El cuaderno desapareció y el destino no dejó restos.
        assert!(!cu.exists());
        assert!(!d.with_extension("db.tmp").exists());
        // Repetir no pisa.
        assert_eq!(instantanea(&o, &d, &cu).unwrap(), Resultado::YaExiste);
    }

    #[test]
    fn con_wal_sin_volcar_la_copia_en_caliente_lo_incluye() {
        let c = Carpeta::nueva();
        let (o, d, cu) = (
            c.fichero("nodo").join("memories.db"),
            c.fichero("nueva").join("memories.db"),
            c.fichero("nueva").join("cuaderno.db"),
        );
        std::fs::create_dir_all(o.parent().unwrap()).unwrap();
        std::fs::create_dir_all(d.parent().unwrap()).unwrap();
        base_de_node(&o, 3);
        // Un escritor que se queda sin cerrar: sus altas viven solo en el `-wal`.
        let escritor =
            Conexion::abrir(&o, ModoApertura::LecturaEscritura, Sincronizacion::Normal).unwrap();
        escritor
            .preparar(
                "INSERT INTO memories(id, trigger, lesson, content_hash, created_at, updated_at, type) VALUES (100, 'nueva', 'solo en el wal', 'hx', 0, 0, NULL)",
            )
            .unwrap()
            .ejecutar(&[])
            .unwrap();
        assert!(o.with_extension("db-wal").exists());
        let Resultado::Hecha(h) = instantanea(&o, &d, &cu).unwrap() else {
            panic!("sin copia");
        };
        assert!(h.en_caliente);
        assert_eq!(
            contar(&d),
            4,
            "la memoria que solo estaba en el -wal debe entrar"
        );
        drop(escritor);
    }

    #[test]
    fn origen_ausente_o_vacio_no_es_un_error_y_uno_ajeno_o_corrupto_se_niega_sin_dejar_destino() {
        let c = Carpeta::nueva();
        let (d, cu) = (c.fichero("memories.db"), c.fichero("cuaderno.db"));
        assert_eq!(
            instantanea(&c.fichero("no-esta.db"), &d, &cu).unwrap(),
            Resultado::SinBase
        );
        let vacio = c.fichero("vacio.db");
        std::fs::write(&vacio, b"").unwrap();
        assert_eq!(instantanea(&vacio, &d, &cu).unwrap(), Resultado::SinBase);

        let basura = c.fichero("basura.db");
        std::fs::write(
            &basura,
            b"esto no es sqlite, ni de lejos, y mide mas de cien bytes ".repeat(10),
        )
        .unwrap();
        assert!(matches!(
            instantanea(&basura, &d, &cu),
            Err(ErrorRelevo::OrigenInvalido { .. })
        ));
        // Una SQLite ajena (con tablas pero sin `memories`).
        let ajena = c.fichero("ajena.db");
        {
            let a = Conexion::abrir(
                &ajena,
                ModoApertura::LecturaEscritura,
                Sincronizacion::Normal,
            )
            .unwrap();
            a.ejecutar("CREATE TABLE otra(x)").unwrap();
        }
        assert!(matches!(
            instantanea(&ajena, &d, &cu),
            Err(ErrorRelevo::OrigenInvalido { .. })
        ));
        assert!(!d.exists() && !cu.exists());
    }

    #[test]
    fn el_destino_solo_cuenta_como_corpus_con_memorias_y_ante_la_duda_tambien() {
        let c = Carpeta::nueva();
        assert_eq!(examinar_destino(&c.fichero("no-esta.db")), Destino::Libre);
        let cero = c.fichero("cero.db");
        std::fs::write(&cero, b"").unwrap();
        assert_eq!(examinar_destino(&cero), Destino::Libre);

        let vacia = c.fichero("vacia.db");
        base_de_node(&vacia, 0);
        assert_eq!(examinar_destino(&vacia), Destino::SinMemorias);
        assert!(!Destino::SinMemorias.es_corpus());

        // Una sola fila de cualquier tipo (aquí una preferencia) ya es corpus.
        let con_una = c.fichero("una.db");
        base_de_node(&con_una, 0);
        {
            let e = Conexion::abrir(
                &con_una,
                ModoApertura::LecturaEscritura,
                Sincronizacion::Normal,
            )
            .unwrap();
            e.ejecutar("INSERT INTO memories(id, trigger, lesson, content_hash, created_at, updated_at, type) VALUES (1, 't', 'l', 'h1', 0, 0, 'preference')").unwrap();
        }
        assert_eq!(examinar_destino(&con_una), Destino::ConMemorias);
        assert!(Destino::ConMemorias.es_corpus());

        // Basura, SQLite ajena y SQLite sin tablas: dudosas, que cuentan como corpus.
        let basura = c.fichero("basura.db");
        std::fs::write(&basura, "no es sqlite ".repeat(40)).unwrap();
        let ajena = c.fichero("ajena.db");
        Conexion::abrir(
            &ajena,
            ModoApertura::LecturaEscritura,
            Sincronizacion::Normal,
        )
        .unwrap()
        .ejecutar("CREATE TABLE otra(x)")
        .unwrap();
        let sin_tablas = c.fichero("sin-tablas.db");
        Conexion::abrir(
            &sin_tablas,
            ModoApertura::LecturaEscritura,
            Sincronizacion::Normal,
        )
        .unwrap()
        .ejecutar("PRAGMA user_version = 0")
        .unwrap();
        for r in [basura, ajena, sin_tablas] {
            let d = examinar_destino(&r);
            assert!(matches!(d, Destino::Dudosa(_)), "{}: {d:?}", r.display());
            assert!(d.es_corpus());
        }
    }

    /// Una base vacía cuyo `-wal` (de un cierre sucio) sigue junto a ella: se fabrica copiando los
    /// tres ficheros mientras un escritor los tiene abiertos, con un alta y su baja solo en el `-wal`.
    fn vacia_con_laterales(dir: &Path) -> PathBuf {
        let vivo = dir.join("viva.db");
        base_de_node(&vivo, 0);
        let escritor = Conexion::abrir(
            &vivo,
            ModoApertura::LecturaEscritura,
            Sincronizacion::Normal,
        )
        .unwrap();
        escritor.ejecutar("INSERT INTO memories(id, trigger, lesson, content_hash, created_at, updated_at, type) VALUES (7, 't', 'l', 'h7', 0, 0, NULL); DELETE FROM memories WHERE id = 7").unwrap();
        let base = dir.join("memories.db");
        for sufijo in ["", "-wal", "-shm"] {
            std::fs::copy(con_sufijo(&vivo, sufijo), con_sufijo(&base, sufijo)).unwrap();
        }
        drop(escritor);
        base
    }

    #[test]
    fn la_base_vacia_se_aparta_con_sus_laterales_y_una_con_memorias_no_se_mueve() {
        let c = Carpeta::nueva();
        let dir = c.fichero("datos");
        std::fs::create_dir_all(&dir).unwrap();
        let base = vacia_con_laterales(&dir);
        assert!(con_sufijo(&base, "-wal").exists());
        assert_eq!(examinar_destino(&base), Destino::SinMemorias);

        let apartada = apartar_vacia(&base, 1_765_000_000_123).unwrap();
        assert_eq!(
            apartada,
            dir.join("memories.vacia-2025-12-06T05-46-40-123Z.db")
        );
        for sufijo in ["", "-wal", "-shm"] {
            assert!(
                !con_sufijo(&base, sufijo).exists(),
                "{sufijo} sigue en su sitio"
            );
        }
        assert!(
            con_sufijo(&apartada, "-wal").exists(),
            "el -wal viaja con ella"
        );
        // La apartada sigue siendo la misma base, entera y vacía.
        assert_eq!(examinar_destino(&apartada), Destino::SinMemorias);

        // Con memorias no se mueve ni un byte; y no se pisa un nombre apartado ya ocupado.
        let llena = dir.join("llena.db");
        base_de_node(&llena, 2);
        let bytes = std::fs::read(&llena).unwrap();
        assert!(matches!(
            apartar_vacia(&llena, 0),
            Err(ErrorRelevo::Destino { .. })
        ));
        assert_eq!(std::fs::read(&llena).unwrap(), bytes);
        let otra = dir.join("otra.db");
        base_de_node(&otra, 0);
        std::fs::write(ruta_apartada(&otra, "vacia", 5), b"ocupado").unwrap();
        assert!(matches!(
            apartar_vacia(&otra, 5),
            Err(ErrorRelevo::Destino { .. })
        ));
        assert!(otra.exists());
    }

    /// Si un lateral no se deja mover, lo ya movido vuelve a su sitio: un `-wal` separado de su base
    /// se aplicaría a la base nueva al abrirla. En Windows un fichero abierto sin compartir el
    /// borrado no se deja renombrar (pero sí leer, como hace el examen), que es como se provoca aquí.
    #[cfg(windows)]
    #[test]
    fn si_un_lateral_no_se_deja_mover_se_deshace_lo_movido() {
        use std::os::windows::fs::OpenOptionsExt;
        let c = Carpeta::nueva();
        let dir = c.fichero("datos");
        std::fs::create_dir_all(&dir).unwrap();
        let base = vacia_con_laterales(&dir);
        let bloqueo = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1 | 2) // FILE_SHARE_READ | FILE_SHARE_WRITE, sin FILE_SHARE_DELETE
            .open(con_sufijo(&base, "-shm"))
            .unwrap();
        assert!(matches!(
            apartar_vacia(&base, 9),
            Err(ErrorRelevo::Io { .. })
        ));
        drop(bloqueo);
        for sufijo in ["", "-wal", "-shm"] {
            assert!(con_sufijo(&base, sufijo).exists(), "{sufijo} no volvió");
            assert!(!con_sufijo(&ruta_apartada(&base, "vacia", 9), sufijo).exists());
        }
        assert_eq!(examinar_destino(&base), Destino::SinMemorias);
    }

    /// Una ruta libre con laterales huérfanos (y una base de cero bytes): se apartan juntos con
    /// nombre fechado; sin laterales, la de cero bytes se borra; con base de verdad, no se toca.
    #[test]
    fn los_restos_de_una_base_libre_se_apartan_antes_de_copiar() {
        let c = Carpeta::nueva();
        let dir = c.fichero("datos");
        std::fs::create_dir_all(&dir).unwrap();
        let base = dir.join("memories.db");
        std::fs::write(&base, b"").unwrap();
        std::fs::write(con_sufijo(&base, "-wal"), b"wal ajeno").unwrap();
        std::fs::write(con_sufijo(&base, "-shm"), b"shm ajeno").unwrap();
        let apartada = apartar_restos(&base, 7).unwrap().unwrap();
        assert_eq!(apartada, ruta_apartada(&base, "restos", 7));
        for sufijo in ["", "-wal", "-shm"] {
            assert!(!con_sufijo(&base, sufijo).exists(), "{sufijo} sigue");
            assert!(
                con_sufijo(&apartada, sufijo).exists(),
                "{sufijo} no se apartó"
            );
        }
        assert_eq!(
            std::fs::read(con_sufijo(&apartada, "-wal")).unwrap(),
            b"wal ajeno"
        );
        // Sin laterales: la de cero bytes se borra y no queda nada que apartar.
        std::fs::write(&base, b"").unwrap();
        assert_eq!(apartar_restos(&base, 8).unwrap(), None);
        assert!(!base.exists());
        assert_eq!(apartar_restos(&base, 8).unwrap(), None);
        // Una base con contenido no es libre: no se toca.
        base_de_node(&base, 1);
        assert!(matches!(
            apartar_restos(&base, 9),
            Err(ErrorRelevo::Destino { .. })
        ));
        assert!(base.exists());
    }

    /// Nombres de la carpeta de la base (para ver que no quedan restos).
    /// Los laterales de la propia base no cuentan: los deja SQLite al leerla (aquí, al contar).
    fn nombres(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n != "memories.db-wal" && n != "memories.db-shm")
            .collect();
        v.sort();
        v
    }

    /// Origen con 4 memorias y destino con 2 de ellas (lo que deja un relevo cortado).
    fn origen_y_vieja(c: &Carpeta) -> (PathBuf, PathBuf, PathBuf) {
        let (o, d) = (c.fichero("nodo"), c.fichero("nueva"));
        std::fs::create_dir_all(&o).unwrap();
        std::fs::create_dir_all(&d).unwrap();
        let (o, b, cu) = (
            o.join("memories.db"),
            d.join("memories.db"),
            d.join("cuaderno.db"),
        );
        base_de_node(&o, 4);
        base_de_node(&b, 2);
        (o, b, cu)
    }

    #[test]
    fn la_sustitucion_deja_la_nueva_en_su_sitio_y_ningun_resto() {
        let c = Carpeta::nueva();
        let (o, b, cu) = origen_y_vieja(&c);
        let h = preparar_sustituta(&o, &b, &cu).unwrap().unwrap();
        assert_eq!(contar(&b), 2, "preparar no toca la vieja");
        let (antes, residuo) = sustituir(&b, 1_765_000_000_123).unwrap();
        assert_eq!((antes, residuo), (2, None));
        assert_eq!(contar(&b), 4);
        assert_eq!(contar_registros(&b), Some(4));
        assert!(h.bytes > 0);
        assert_eq!(
            nombres(b.parent().unwrap()),
            ["memories.db"],
            "ni copia de seguridad ni nueva preparada"
        );
    }

    /// Si la nueva no se deja colocar, la vieja sigue en su sitio, entera, y no quedan restos. En
    /// Windows un fichero abierto sin compartir el borrado no se deja sustituir: así se provoca.
    #[cfg(windows)]
    #[test]
    fn si_la_nueva_no_se_deja_colocar_la_vieja_sigue_en_su_sitio() {
        use std::os::windows::fs::OpenOptionsExt;
        let c = Carpeta::nueva();
        let (o, b, cu) = origen_y_vieja(&c);
        preparar_sustituta(&o, &b, &cu).unwrap().unwrap();
        let bytes = std::fs::read(&b).unwrap();
        let bloqueo = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1 | 2) // FILE_SHARE_READ | FILE_SHARE_WRITE, sin FILE_SHARE_DELETE
            .open(&b)
            .unwrap();
        assert!(sustituir(&b, 7).is_err());
        drop(bloqueo);
        assert_eq!(std::fs::read(&b).unwrap(), bytes, "la vieja, intacta");
        assert_eq!(contar(&b), 2);
        assert_eq!(nombres(b.parent().unwrap()), ["memories.db"], "sin restos");
    }

    /// Una vieja con cambios sin volcar en su `-wal` se vuelca antes de sustituirla: cuenta con ellos
    /// y no deja su `-wal` ni su `-shm` junto a la nueva.
    #[test]
    fn una_vieja_con_wal_se_vuelca_antes_de_sustituirla() {
        let c = Carpeta::nueva();
        let (o, b, cu) = origen_y_vieja(&c);
        let dir = b.parent().unwrap().to_path_buf();
        let viva = dir.join("viva.db");
        base_de_node(&viva, 2);
        let escritor = Conexion::abrir(
            &viva,
            ModoApertura::LecturaEscritura,
            Sincronizacion::Normal,
        )
        .unwrap();
        escritor.ejecutar("INSERT INTO memories(id, trigger, lesson, content_hash, created_at, updated_at, type) VALUES (3, 't', 'l', 'h3', 0, 0, NULL)").unwrap();
        for sufijo in ["", "-wal", "-shm"] {
            std::fs::copy(con_sufijo(&viva, sufijo), con_sufijo(&b, sufijo)).unwrap();
        }
        drop(escritor);
        for sufijo in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(con_sufijo(&viva, sufijo));
        }
        assert!(tiene_contenido(&con_sufijo(&b, "-wal")));
        preparar_sustituta(&o, &b, &cu).unwrap().unwrap();
        assert_eq!(sustituir(&b, 8).unwrap().0, 3, "contaba lo del -wal");
        assert_eq!(contar(&b), 4);
        assert_eq!(nombres(&dir), ["memories.db"]);
    }
}
