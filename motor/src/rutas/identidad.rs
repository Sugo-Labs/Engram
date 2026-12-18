//! Identidad de una ruta: ¿son dos rutas la misma carpeta?, ¿cae una dentro de otra? Dueño ÚNICO
//! de esa regla para el relevo y el instalador.
//!
//! Por qué por identidad real y no por texto: una carpeta puede escribirse de muchas formas (una
//! unidad de red frente a su ruta UNC, una unidad de `subst`, un nombre corto de Windows `RUNNER~1`,
//! un enlace `/var` → `/private/var` en macOS) y el sello del traslado guarda la forma canónica.
//! Comparadas como texto, ninguna de esas formas «era» la carpeta del sello: el instalador no
//! migraba ni bloqueaba nada de una 4.x instalada así. Se resuelve cada ruta con el sistema de
//! ficheros y se compara la forma resultante ([`clave`]).
//!
//! La resolución entra por un [`Resolutor`] para poder probar unidades de red y `subst` sin
//! montarlas: producción usa [`resolver_real`].
//!
//! Puerta pública: [`Resolutor`], [`resolver_real`], [`canonica`], [`canonica_con`], [`clave`],
//! [`misma_ruta`], [`misma_ruta_con`], [`dentro_de_con`], [`resto_dentro_de_con`].

use std::path::{Path, PathBuf};

/// Resuelve una ruta EXISTENTE a su forma canónica (lo que hace `Path::canonicalize`).
pub type Resolutor = fn(&Path) -> std::io::Result<PathBuf>;

/// El resolutor de producción: el del sistema de ficheros.
///
/// # Errors
///
/// El de `Path::canonicalize` (la ruta no existe o no se puede resolver).
pub fn resolver_real(ruta: &Path) -> std::io::Result<PathBuf> {
    ruta.canonicalize()
}

/// Ruta canónica SIN el prefijo literal de Windows: es la que se enseña al usuario, la que se
/// compara con rutas escritas a mano y la única identidad de carpeta del relevo.
pub fn canonica(ruta: &Path) -> PathBuf {
    canonica_con(ruta, resolver_real)
}

/// [`canonica`] con el resolutor dado.
///
/// Una ruta que aún no existe (destino nuevo, modelo ya retirado de un `.env`) no se puede
/// canonicalizar entera: se canonicaliza su ancestro existente más profundo y se le añade el resto
/// tal cual. Sin esto, el destino `<enlace>/nueva` y la raíz canónica no coincidían y la guarda de
/// «destino dentro de Node» dejaba pasar escribir dentro de la instalación de Node.
pub fn canonica_con(ruta: &Path, resolutor: Resolutor) -> PathBuf {
    let mut resto: Vec<&std::ffi::OsStr> = Vec::new();
    let mut actual = ruta;
    loop {
        if let Ok(c) = resolutor(actual) {
            let mut base = sin_prefijo_literal(c);
            base.extend(resto.iter().rev());
            return base;
        }
        // Sin padre o sin nombre (raíz, `..`, vacía) no hay más ancestros que probar: tal cual.
        let (Some(padre), Some(nombre)) = (actual.parent(), actual.file_name()) else {
            return ruta.to_path_buf();
        };
        resto.push(nombre);
        actual = padre;
    }
}

/// Quita el prefijo literal de Windows (`\\?\`) para que no llegue a textos que ve el usuario ni a
/// ficheros. Una ruta UNC (`\\?\UNC\...`) se deja como está.
fn sin_prefijo_literal(c: PathBuf) -> PathBuf {
    let texto = c.to_string_lossy();
    match texto.strip_prefix(r"\\?\") {
        Some(resto) if !resto.starts_with("UNC") => PathBuf::from(resto),
        _ => c,
    }
}

/// Forma comparable de una ruta: barras normales, sin el prefijo «literal» de Windows (`\\?\`),
/// sin barra final y, en Windows, sin distinguir mayúsculas (el sistema de ficheros no las
/// distingue; en los demás sí).
///
/// Causa raíz del prefijo: `canonicalize` en Windows devuelve `\\?\C:\...` y una ruta escrita por
/// el usuario (en un `.env`, en `--en`) es `C:\...`: comparadas como texto no coinciden, y una
/// carpeta de destino DENTRO de la de Node pasaría la guarda.
pub fn clave(ruta: &str) -> String {
    let normal = ruta.trim().replace('\\', "/");
    let normal = match normal.strip_prefix("//?/") {
        Some(resto) => match resto.strip_prefix("UNC/") {
            Some(unc) => format!("//{unc}"),
            None => resto.to_string(),
        },
        None => normal,
    };
    let normal = normal.trim_end_matches('/');
    if cfg!(windows) {
        normal.to_lowercase()
    } else {
        normal.to_string()
    }
}

/// ¿Son `a` y `b` la misma ruta? Compara identidades reales (enlaces, nombres cortos, unidades de
/// red y prefijo literal resueltos; mayúsculas solo donde el sistema las distingue).
pub fn misma_ruta(a: &Path, b: &Path) -> bool {
    misma_ruta_con(a, b, resolver_real)
}

/// [`misma_ruta`] con el resolutor dado.
pub fn misma_ruta_con(a: &Path, b: &Path, resolutor: Resolutor) -> bool {
    clave(&canonica_con(a, resolutor).to_string_lossy())
        == clave(&canonica_con(b, resolutor).to_string_lossy())
}

/// ¿Está `ruta` dentro de `raiz` (o es ella)? Con la identidad de [`misma_ruta`] y la barra como
/// frontera: un prefijo de texto no es contención (`/a/engram2` no está dentro de `/a/engram`).
///
/// Una ruta sin raíz (`data/x.db`, la de un `.env`) no se resuelve: hacerlo la anclaría al
/// directorio de trabajo de quien pregunta y la volvería «absoluta» sin serlo donde está escrita;
/// se compara tal cual y nunca cae dentro de una raíz absoluta. Una `raiz` vacía no contiene nada.
pub fn dentro_de_con(ruta: &str, raiz: &str, resolutor: Resolutor) -> bool {
    dentro(ruta, raiz, resolutor).is_some()
}

/// Lo que queda de `ruta` dentro de `raiz` (con la regla de [`dentro_de_con`]), sin barra inicial
/// y con la grafía de la ruta (resuelta si tiene raíz): `Some("")` si es la misma, `None` si cae
/// fuera. Lo pide quien necesita la parte relativa (el relevo, para recolocar una ruta de un `.env`
/// en la instalación nueva) sin repetir la regla de contención.
///
/// La parte se recorta de la forma sin pasar a minúsculas con el largo de la comparada: [`clave`]
/// solo quita el principio (prefijo literal) y la barra final, así que miden lo mismo. Si un
/// carácter cambiara de largo al pasar a minúsculas (no ocurre en rutas habituales), `None` antes
/// que acertar mal.
pub fn resto_dentro_de_con(ruta: &str, raiz: &str, resolutor: Resolutor) -> Option<String> {
    let (forma, largo) = dentro(ruta, raiz, resolutor)?;
    let normal = forma.replace('\\', "/");
    let normal = normal.trim_end_matches('/');
    let inicio = normal.len().checked_sub(largo)?;
    Some(normal.get(inicio..)?.trim_start_matches('/').to_string())
}

/// La regla de contención (ver [`dentro_de_con`]): si `ruta` cae dentro de `raiz`, su forma
/// comparada (resuelta si tiene raíz, sin pasar por [`clave`]) y el largo de lo que sobra.
fn dentro(ruta: &str, raiz: &str, resolutor: Resolutor) -> Option<(String, usize)> {
    let ruta = ruta.trim();
    let raiz = raiz.trim();
    if raiz.is_empty() {
        return None;
    }
    let forma = if Path::new(ruta).has_root() {
        canonica_con(Path::new(ruta), resolutor)
            .to_string_lossy()
            .into_owned()
    } else {
        ruta.to_string()
    };
    let base = clave(&canonica_con(Path::new(raiz), resolutor).to_string_lossy());
    if base.is_empty() {
        return None;
    }
    let comparada = clave(&forma);
    let resto = comparada.strip_prefix(&base)?;
    (resto.is_empty() || resto.starts_with('/')).then_some((forma, resto.len()))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// Una unidad de red (`Z:`) y una de `subst` (`S:`) que el sistema resolvería a su ruta UNC y a
    /// la carpeta real; lo demás no existe. Sin montar nada. Solo Windows: son rutas de Windows y
    /// solo allí la barra inversa separa.
    #[cfg(windows)]
    fn unidades(ruta: &Path) -> std::io::Result<PathBuf> {
        let t = ruta.to_string_lossy().replace('/', "\\");
        let t = t.trim_end_matches('\\');
        let mapa = [
            ("z:", r"\\?\UNC\servidor\recurso"),
            ("s:", r"\\?\C:\Real"),
            (r"c:\real", r"\\?\C:\Real"),
            (r"\\servidor\recurso", r"\\?\UNC\servidor\recurso"),
        ];
        let minus = t.to_lowercase();
        mapa.iter()
            .find_map(|(de, a)| {
                let resto = minus.strip_prefix(de)?;
                (resto.is_empty() || resto.starts_with('\\'))
                    .then(|| PathBuf::from(format!("{a}{}", &t[de.len()..])))
            })
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))
    }

    #[cfg(windows)]
    #[test]
    fn la_misma_carpeta_por_unidad_de_red_unc_y_subst() {
        let m = |a: &str, b: &str| misma_ruta_con(Path::new(a), Path::new(b), unidades);
        assert!(m(r"Z:\Engram", r"\\servidor\recurso\Engram"));
        assert!(m(r"\\?\UNC\servidor\recurso\Engram", r"Z:\Engram\"));
        assert!(m(r"S:\Engram", r"C:\Real\Engram"));
        assert!(!m(r"S:\Engram", r"C:\Real\Engram2"));
        // Lo que no existe se compara por su ancestro resuelto más el resto.
        assert!(m(
            r"Z:\Engram\bin\nueva",
            r"\\servidor\recurso\Engram\bin\nueva"
        ));
    }

    #[cfg(windows)]
    #[test]
    fn la_contencion_usa_la_misma_identidad_y_la_barra_como_frontera() {
        let d = |r: &str, base: &str| dentro_de_con(r, base, unidades);
        assert!(d(r"Z:\Engram\data\m.gguf", r"\\servidor\recurso\Engram"));
        assert!(d(r"C:\Real\Engram", r"S:\Engram"));
        assert!(!d(r"Z:\Engram2\x", r"Z:\Engram"));
        assert!(!d("data/x.db", r"Z:\Engram"));
        assert!(!d(r"Z:\Engram", ""));
        // La parte relativa sale de la misma regla, con la grafía de la ruta resuelta.
        let r = |r: &str, base: &str| resto_dentro_de_con(r, base, unidades);
        assert_eq!(
            r(r"Z:\Engram\Data\M.gguf", r"\\servidor\recurso\Engram").as_deref(),
            Some("Data/M.gguf")
        );
        assert_eq!(r(r"Z:\Engram", r"Z:\Engram").as_deref(), Some(""));
        assert_eq!(r(r"Z:\Engram2\x", r"Z:\Engram"), None);
        assert_eq!(r("data/x.db", r"Z:\Engram"), None);
    }

    #[test]
    fn la_clave_quita_el_prefijo_literal_y_la_barra_final() {
        assert_eq!(clave(r"\\?\C:\X\"), clave("C:/X"));
        assert_eq!(clave(r"\\?\UNC\s\r\x"), clave(r"\\s\r\x"));
    }
}
