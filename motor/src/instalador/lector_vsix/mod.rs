//! Versión de una VSIX leída de su interior: dueño ÚNICO de abrir una VSIX (un zip) para sacar la
//! `version` de su `extension/package.json`.
//!
//! Por qué existe: `engram instalar-extension --vsix <fichero>` instalaba con `--force` sin mirar qué
//! versión traía el fichero, así que una VSIX vieja retrocedía la extensión y una de la 4.x
//! sustituía a la 5.x (y después se retiraba por obsoleta, dejando el editor sin extensión). Quien
//! decide si se instala ([`super::extension_editor`]) necesita la versión ANTES de lanzar el editor.
//!
//! El fichero lo pasa el usuario: es entrada HOSTIL. Solo se lee lo imprescindible (el final del
//! fichero, el directorio central y una entrada), con todo acotado: tamaño del fichero, del
//! directorio, número de entradas, longitud de los nombres y de la entrada descomprimida; los
//! desplazamientos se comprueban contra el fichero antes de usarlos y lo descomprimido se valida con
//! su CRC-32. Ningún índice sin comprobar (lo impone el `deny` de `clippy::indexing_slicing`).
//! Zip64, cifrado, multivolumen y métodos que no sean «almacenado» o «deflate» no se leen: son
//! [`ErrorVsix`], nunca una suposición.
//!
//! Puerta pública: [`version_de_vsix`], [`ErrorVsix`], [`MAX_PACKAGE_JSON`].

#![deny(clippy::indexing_slicing)]

mod crc32;
#[cfg(test)]
pub(crate) mod fabrica;
mod inflado;
#[cfg(test)]
mod pruebas;

use crate::actualizador::manifiesto::TOPE_ACTIVO;
use crate::actualizador::{ErrorVersion, Version};
use crc32::crc32;
use inflado::{inflar, ErrorInflado};
use std::fmt;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Tope del `package.json` descomprimido: uno real ocupa pocos KiB y uno muy grande, unos cientos.
pub const MAX_PACKAGE_JSON: usize = 1024 * 1024;

/// Entrada del zip que lleva la versión de la extensión (la que lee el propio VS Code).
const NOMBRE_PACKAGE_JSON: &[u8] = b"extension/package.json";

/// Tope del directorio central: una VSIX real lleva cientos de entradas (decenas de KiB).
const MAX_DIRECTORIO: usize = 16 * 1024 * 1024;
/// Tope de entradas del directorio central (por debajo del máximo de un zip sin zip64).
const MAX_ENTRADAS: usize = 50_000;
/// Tope de la longitud del nombre de una entrada.
const MAX_NOMBRE: usize = 1024;
/// Margen de lo comprimido sobre lo descomprimido: deflate solo crece unos bytes por bloque.
const MARGEN_COMPRIMIDO: usize = 1024;

/// Fin del directorio central: firma, tamaño fijo y comentario máximo.
const FIRMA_FIN: u32 = 0x0605_4b50;
const LARGO_FIN: usize = 22;
const MAX_COMENTARIO: usize = 0xFFFF;
/// Localizador del fin zip64: si precede al fin normal, el zip es zip64.
const FIRMA_LOCALIZADOR_ZIP64: u32 = 0x0706_4b50;
const LARGO_LOCALIZADOR_ZIP64: usize = 20;
/// Entrada del directorio central.
const FIRMA_CENTRAL: u32 = 0x0201_4b50;
const LARGO_CENTRAL: usize = 46;
/// Cabecera local de una entrada.
const FIRMA_LOCAL: u32 = 0x0403_4b50;
const LARGO_LOCAL: usize = 30;

/// Métodos de compresión que se saben leer.
const ALMACENADO: u16 = 0;
const DEFLATE: u16 = 8;
/// Bits de las marcas de una entrada: cifrado y cifrado fuerte.
const MARCA_CIFRADO: u16 = 0x0001;
const MARCA_CIFRADO_FUERTE: u16 = 0x0040;

/// Por qué no se pudo leer la versión de una VSIX. Toda variante se dice como «no se puede leer la
/// versión de esta VSIX» más su motivo: ninguna se instala.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorVsix {
    /// Error de lectura del fichero (lleva el del sistema).
    Lectura(String),
    /// El fichero supera el tope de una VSIX.
    DemasiadoGrande(u64),
    /// No tiene el final de un zip: no es una VSIX o está cortada.
    NoEsZip,
    /// Zip64: no lo usa ningún empaquetador de VSIX y no se lee.
    Zip64,
    /// Zip partido en varios volúmenes.
    Multivolumen,
    /// La estructura del zip es incoherente; lleva qué parte.
    Corrupta(&'static str),
    /// No lleva `extension/package.json`.
    SinPackageJson,
    /// Lleva más de un `extension/package.json` (ambigua: no se elige uno).
    PackageJsonDuplicado,
    /// La entrada está cifrada.
    Cifrada,
    /// Método de compresión que no es «almacenado» ni «deflate».
    Metodo(u16),
    /// La entrada declara un tamaño fuera de tope.
    Tamano(u64),
    /// Los datos comprimidos no se pudieron descomprimir.
    Inflado(ErrorInflado),
    /// Lo descomprimido no cumple su CRC-32.
    Crc,
    /// El `package.json` no es JSON UTF-8 o no tiene `version` de texto.
    PackageJson(&'static str),
    /// La `version` no es `X.Y.Z`.
    Version(ErrorVersion),
}

impl fmt::Display for ErrorVsix {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("no se puede leer la versión de esta VSIX: ")?;
        match self {
            Self::Lectura(m) => write!(f, "{m}"),
            Self::DemasiadoGrande(b) => {
                write!(f, "ocupa {b} bytes y el tope es {TOPE_ACTIVO}")
            }
            Self::NoEsZip => f.write_str("no es un fichero zip (¿está cortada?)"),
            Self::Zip64 => f.write_str("es un zip64, que no se admite"),
            Self::Multivolumen => f.write_str("es un zip de varios volúmenes, que no se admite"),
            Self::Corrupta(que) => write!(f, "el zip está dañado ({que})"),
            Self::SinPackageJson => f.write_str("no lleva extension/package.json"),
            Self::PackageJsonDuplicado => f.write_str("lleva más de un extension/package.json"),
            Self::Cifrada => f.write_str("extension/package.json está cifrado"),
            Self::Metodo(m) => write!(
                f,
                "extension/package.json usa la compresión {m}, que no se admite"
            ),
            Self::Tamano(b) => write!(
                f,
                "extension/package.json declara {b} bytes (el tope es {MAX_PACKAGE_JSON})"
            ),
            Self::Inflado(e) => write!(f, "extension/package.json: {e}"),
            Self::Crc => f.write_str("extension/package.json no cumple su CRC-32"),
            Self::PackageJson(que) => write!(f, "extension/package.json {que}"),
            Self::Version(e) => write!(f, "la versión de extension/package.json: {e}"),
        }
    }
}

impl std::error::Error for ErrorVsix {}

/// Lee la `version` del `extension/package.json` de la VSIX `ruta`, sin descomprimir nada más.
///
/// # Errors
/// [`ErrorVsix`] si no se puede abrir o leer, no es un zip que se sepa leer, no lleva un único
/// `extension/package.json` válido o su `version` no es `X.Y.Z`.
pub fn version_de_vsix(ruta: &Path) -> Result<Version, ErrorVsix> {
    let mut fichero = std::fs::File::open(ruta).map_err(|e| ErrorVsix::Lectura(e.to_string()))?;
    version_de(&mut fichero)
}

/// Lo mismo sobre cualquier fuente con posición (las pruebas usan un `Cursor`).
fn version_de<F: Read + Seek>(fuente: &mut F) -> Result<Version, ErrorVsix> {
    let largo = fuente.seek(SeekFrom::End(0)).map_err(lectura)?;
    // Una VSIX es un activo de la release: el mismo tope que el actualizador admite para uno.
    if largo > TOPE_ACTIVO {
        return Err(ErrorVsix::DemasiadoGrande(largo));
    }
    let fin = buscar_fin(fuente, largo)?;
    let directorio = leer_en(fuente, fin.inicio_directorio, fin.largo_directorio)?;
    let entrada = buscar_package_json(&directorio, fin.entradas)?;
    let datos = extraer(fuente, &entrada, fin.inicio_directorio)?;
    let texto = std::str::from_utf8(&datos).map_err(|_| ErrorVsix::PackageJson("no es UTF-8"))?;
    let json = crate::json::leer(texto).map_err(|_| ErrorVsix::PackageJson("no es JSON válido"))?;
    let version = json
        .campo("version")
        .and_then(|v| v.como_texto())
        .ok_or(ErrorVsix::PackageJson("no tiene «version»"))?;
    Version::leer(version).map_err(ErrorVsix::Version)
}

fn lectura(e: std::io::Error) -> ErrorVsix {
    ErrorVsix::Lectura(e.to_string())
}

/// `u16` en little-endian en `p`, si cabe.
fn u16_en(b: &[u8], p: usize) -> Option<u16> {
    let t = b.get(p..p.checked_add(2)?)?;
    Some(u16::from_le_bytes([*t.first()?, *t.get(1)?]))
}

/// `u32` en little-endian en `p`, si cabe.
fn u32_en(b: &[u8], p: usize) -> Option<u32> {
    let t: [u8; 4] = b.get(p..p.checked_add(4)?)?.try_into().ok()?;
    Some(u32::from_le_bytes(t))
}

/// Lee `largo` bytes desde `inicio` (ya comprobados contra el fichero por quien llama).
fn leer_en<F: Read + Seek>(
    fuente: &mut F,
    inicio: u64,
    largo: usize,
) -> Result<Vec<u8>, ErrorVsix> {
    let mut b = Vec::new();
    b.try_reserve_exact(largo)
        .map_err(|_| ErrorVsix::Corrupta("tamaño imposible de reservar"))?;
    b.resize(largo, 0);
    fuente.seek(SeekFrom::Start(inicio)).map_err(lectura)?;
    fuente.read_exact(&mut b).map_err(lectura)?;
    Ok(b)
}

/// Lo que dice el registro de fin del directorio central.
struct Fin {
    entradas: usize,
    inicio_directorio: u64,
    largo_directorio: usize,
}

/// Busca el registro de fin del directorio central en la cola del fichero y lo valida.
fn buscar_fin<F: Read + Seek>(fuente: &mut F, largo: u64) -> Result<Fin, ErrorVsix> {
    let cola_max = (LARGO_FIN + MAX_COMENTARIO) as u64;
    let cola_largo = largo.min(cola_max);
    if cola_largo < LARGO_FIN as u64 {
        return Err(ErrorVsix::NoEsZip);
    }
    let inicio_cola = largo - cola_largo;
    // `cola_largo` ≤ 65 557: cabe en `usize` en cualquier plataforma.
    let cola = leer_en(fuente, inicio_cola, cola_largo as usize)?;
    // De atrás adelante, el primero cuya longitud de comentario llega justo al final: una firma
    // suelta dentro del comentario no engaña.
    let pos = (0..=cola.len() - LARGO_FIN)
        .rev()
        .find(|&p| {
            u32_en(&cola, p) == Some(FIRMA_FIN)
                && u16_en(&cola, p + 20).map(usize::from) == Some(cola.len() - p - LARGO_FIN)
        })
        .ok_or(ErrorVsix::NoEsZip)?;
    let campo16 = |d| u16_en(&cola, pos + d).ok_or(ErrorVsix::NoEsZip);
    let campo32 = |d| u32_en(&cola, pos + d).ok_or(ErrorVsix::NoEsZip);
    let (disco, disco_directorio) = (campo16(4)?, campo16(6)?);
    let (en_este_disco, total) = (campo16(8)?, campo16(10)?);
    let (largo_directorio, inicio_directorio) = (campo32(12)?, campo32(16)?);
    let es_zip64 = [en_este_disco, total].contains(&0xFFFF)
        || [largo_directorio, inicio_directorio].contains(&0xFFFF_FFFF)
        || (pos >= LARGO_LOCALIZADOR_ZIP64
            && u32_en(&cola, pos - LARGO_LOCALIZADOR_ZIP64) == Some(FIRMA_LOCALIZADOR_ZIP64));
    if es_zip64 {
        return Err(ErrorVsix::Zip64);
    }
    if disco != 0 || disco_directorio != 0 || en_este_disco != total {
        return Err(ErrorVsix::Multivolumen);
    }
    let entradas = usize::from(total);
    let largo_directorio = largo_directorio as usize;
    if entradas > MAX_ENTRADAS {
        return Err(ErrorVsix::Corrupta("demasiadas entradas"));
    }
    if largo_directorio > MAX_DIRECTORIO {
        return Err(ErrorVsix::Corrupta("directorio central demasiado grande"));
    }
    // El directorio tiene que acabar antes de su registro de fin.
    let inicio_directorio = u64::from(inicio_directorio);
    let posicion_fin = inicio_cola + pos as u64;
    if inicio_directorio + largo_directorio as u64 > posicion_fin {
        return Err(ErrorVsix::Corrupta("directorio central fuera del fichero"));
    }
    Ok(Fin {
        entradas,
        inicio_directorio,
        largo_directorio,
    })
}

/// La entrada `extension/package.json` tal como la describe el directorio central.
#[derive(Debug)]
struct Entrada {
    marcas: u16,
    metodo: u16,
    crc: u32,
    comprimido: u32,
    descomprimido: u32,
    disco: u16,
    cabecera_local: u32,
}

/// Recorre las `entradas` del directorio central y devuelve la única `extension/package.json`.
/// El recorrido tiene que cubrir el directorio exacto: lo que sobre o falte es un zip dañado.
fn buscar_package_json(directorio: &[u8], entradas: usize) -> Result<Entrada, ErrorVsix> {
    let corrupto = || ErrorVsix::Corrupta("directorio central");
    let mut p = 0usize;
    let mut hallada = None;
    for _ in 0..entradas {
        if u32_en(directorio, p) != Some(FIRMA_CENTRAL) {
            return Err(corrupto());
        }
        let c16 = |d: usize| u16_en(directorio, p + d).ok_or_else(corrupto);
        let c32 = |d: usize| u32_en(directorio, p + d).ok_or_else(corrupto);
        let largo_nombre = usize::from(c16(28)?);
        let largo_extra = usize::from(c16(30)?);
        let largo_comentario = usize::from(c16(32)?);
        if largo_nombre > MAX_NOMBRE {
            return Err(ErrorVsix::Corrupta("nombre de entrada demasiado largo"));
        }
        let inicio_nombre = p + LARGO_CENTRAL;
        let nombre = directorio
            .get(inicio_nombre..inicio_nombre + largo_nombre)
            .ok_or_else(corrupto)?;
        if nombre == NOMBRE_PACKAGE_JSON {
            if hallada.is_some() {
                return Err(ErrorVsix::PackageJsonDuplicado);
            }
            hallada = Some(Entrada {
                marcas: c16(8)?,
                metodo: c16(10)?,
                crc: c32(16)?,
                comprimido: c32(20)?,
                descomprimido: c32(24)?,
                disco: c16(34)?,
                cabecera_local: c32(42)?,
            });
        }
        // Las tres longitudes son `u16` y `p` ≤ `MAX_DIRECTORIO`: la suma no desborda.
        p = inicio_nombre + largo_nombre + largo_extra + largo_comentario;
        if p > directorio.len() {
            return Err(corrupto());
        }
    }
    if p != directorio.len() {
        return Err(corrupto());
    }
    hallada.ok_or(ErrorVsix::SinPackageJson)
}

/// Lee y descomprime la entrada, comprobando su cabecera local, su tamaño y su CRC-32.
/// `fin_datos` es donde empieza el directorio central: los datos de la entrada acaban antes.
fn extraer<F: Read + Seek>(
    fuente: &mut F,
    e: &Entrada,
    fin_datos: u64,
) -> Result<Vec<u8>, ErrorVsix> {
    if e.marcas & (MARCA_CIFRADO | MARCA_CIFRADO_FUERTE) != 0 {
        return Err(ErrorVsix::Cifrada);
    }
    if e.disco != 0 {
        return Err(ErrorVsix::Multivolumen);
    }
    if [e.comprimido, e.descomprimido, e.cabecera_local].contains(&0xFFFF_FFFF) {
        return Err(ErrorVsix::Zip64);
    }
    if e.metodo != ALMACENADO && e.metodo != DEFLATE {
        return Err(ErrorVsix::Metodo(e.metodo));
    }
    let descomprimido = e.descomprimido as usize;
    let comprimido = e.comprimido as usize;
    if descomprimido > MAX_PACKAGE_JSON {
        return Err(ErrorVsix::Tamano(u64::from(e.descomprimido)));
    }
    if comprimido > MAX_PACKAGE_JSON + MARGEN_COMPRIMIDO
        || (e.metodo == ALMACENADO && comprimido != descomprimido)
    {
        return Err(ErrorVsix::Tamano(u64::from(e.comprimido)));
    }
    let local = u64::from(e.cabecera_local);
    if local + LARGO_LOCAL as u64 > fin_datos {
        return Err(ErrorVsix::Corrupta("cabecera local fuera del fichero"));
    }
    let cabecera = leer_en(fuente, local, LARGO_LOCAL)?;
    let corrupta = || ErrorVsix::Corrupta("cabecera local");
    if u32_en(&cabecera, 0) != Some(FIRMA_LOCAL) {
        return Err(corrupta());
    }
    let largo_nombre = usize::from(u16_en(&cabecera, 26).ok_or_else(corrupta)?);
    let largo_extra = u64::from(u16_en(&cabecera, 28).ok_or_else(corrupta)?);
    let inicio_nombre = local + LARGO_LOCAL as u64;
    let inicio_datos = inicio_nombre + largo_nombre as u64 + largo_extra;
    // Los datos (y antes el nombre y el extra) tienen que caber antes del directorio central.
    if inicio_datos + comprimido as u64 > fin_datos {
        return Err(ErrorVsix::Corrupta("datos de la entrada fuera del fichero"));
    }
    // El nombre local tiene que ser el mismo: si no, el desplazamiento apunta a otra entrada.
    if leer_en(fuente, inicio_nombre, largo_nombre)? != NOMBRE_PACKAGE_JSON {
        return Err(corrupta());
    }
    let crudos = leer_en(fuente, inicio_datos, comprimido)?;
    let datos = if e.metodo == ALMACENADO {
        crudos
    } else {
        inflar(&crudos, descomprimido).map_err(ErrorVsix::Inflado)?
    };
    if datos.len() != descomprimido {
        return Err(ErrorVsix::Corrupta("tamaño descomprimido"));
    }
    if crc32(&datos) != e.crc {
        return Err(ErrorVsix::Crc);
    }
    Ok(datos)
}
