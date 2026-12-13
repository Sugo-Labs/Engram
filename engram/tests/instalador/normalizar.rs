//! Normalización de la salida y del árbol del instalador para compararlos con los vectores.
//!
//! Se normaliza SOLO lo inherentemente variable o lo que difiere a propósito:
//! - Marcas de tiempo (`<ISO>`) y nombres de copia de seguridad (`.bak-<ISO->`, con un ordinal por
//!   nombre repetido: lo que se compara es cuántas copias quedan y qué contienen).
//! - Rutas del banco (`<RAIZ>`, `<WS>`, `<HOME>`), para los vectores.
//! - El número de versión del producto (`<VERSION>`): ver [`sin_version`].
//! - La identidad del corpus del espejo (`<CORPUS>`): ver [`sin_id_de_corpus`].
//!
//! La acción del espejo y la verificación posterior YA NO se normalizan: Rust abre la base y corre
//! el mismo autodiagnóstico que Node, así que su salida y el espejo escrito se comparan enteros.

use super::banco::{sin_marcas_de_tiempo, tokenizar_rutas, Arbol, Banco, Hoja};

/// Sustituye la versión vigente del producto por `<VERSION>`.
///
/// Causa raíz: el instalador imprime la versión (`versión X.Y.Z`) y esa salida se congela en los
/// vectores y en su huella, así que CADA subida de versión los invalidaba (189 sitios). La versión
/// tiene un solo dueño (`CARGO_PKG_VERSION`, atada a `package.json` por el cerrojo
/// `cargo-version`) y no es lo que el vector prueba; se normaliza en ambas salidas, Node y Rust.
fn sin_version(texto: &str) -> String {
    texto.replace(env!("CARGO_PKG_VERSION"), "<VERSION>")
}

/// Sustituye la identidad del corpus que el espejo declara (`Corpus: <12 hex> -->`) por `<CORPUS>`.
///
/// Causa raíz: la identidad es un hash del usuario del sistema y de la RUTA de la base, y el banco
/// crea una raíz temporal nueva en cada ejecución, así que los vectores congelados (que viajan a
/// otras máquinas y usuarios) fallaban siempre en este valor. Node y Rust siguen comparándose
/// enteros en el resto del fichero; el id lo calcula `espejo_preferencias`, con sus propias pruebas.
fn sin_id_de_corpus(texto: &str) -> String {
    con_id_de_corpus(texto, "<CORPUS>")
}

/// Sustituye la identidad del corpus del espejo por `nuevo`. Dueño único de cómo se reconoce (12
/// hex seguidos de ` -->`); lo usa también el estado inicial de la segunda pasada, que necesita un
/// id FIJO válido en vez de un marcador.
pub fn con_id_de_corpus(texto: &str, nuevo: &str) -> String {
    const MARCA: &str = "Corpus: ";
    let mut salida = String::with_capacity(texto.len());
    let mut resto = texto;
    while let Some(i) = resto.find(MARCA) {
        let (antes, desde) = resto.split_at(i + MARCA.len());
        salida.push_str(antes);
        let hex = desde.bytes().take_while(u8::is_ascii_hexdigit).count();
        if hex == 12 && desde[hex..].starts_with(" -->") {
            salida.push_str(nuevo);
            resto = &desde[hex..];
        } else {
            resto = desde;
        }
    }
    salida.push_str(resto);
    salida
}

/// Salida estándar en forma comparable.
pub fn comparable(stdout: &str, banco: &Banco) -> String {
    sin_id_de_corpus(&sin_version(&sin_marcas_de_tiempo(&tokenizar_rutas(
        stdout, banco,
    ))))
}

fn hoja_normalizada(h: &Hoja, banco: &Banco) -> Hoja {
    match h {
        Hoja::Texto(t) => Hoja::Texto(sin_id_de_corpus(&sin_version(&sin_marcas_de_tiempo(
            &tokenizar_rutas(t, banco),
        )))),
        Hoja::Enlace(d) => Hoja::Enlace(tokenizar_rutas(d, banco)),
        otro => otro.clone(),
    }
}

/// Árbol de ficheros en forma comparable: sin el espejo, con las copias de seguridad numeradas y
/// los textos sin marcas de tiempo ni rutas.
pub fn arbol_comparable(a: &Arbol, banco: &Banco) -> Arbol {
    let mut salida = Arbol::new();
    let mut vistos: std::collections::HashMap<String, usize> = Default::default();
    // `Arbol` es un BTreeMap: ya está ordenado por nombre original (el orden cronológico).
    for (k, h) in a {
        let clave = sin_marcas_de_tiempo(k);
        let n = vistos.entry(clave.clone()).or_insert(0);
        *n += 1;
        let clave = if clave.contains(".bak-<ISO->") {
            format!("{clave}#{n}")
        } else {
            clave
        };
        salida.insert(clave, hoja_normalizada(h, banco));
    }
    salida
}
