//! Rutas con las reglas del módulo `path` de Node.
//!
//! Por qué no `std::path`: el plan del instalador IMPRIME las rutas y varias se comparan como
//! texto (`normPath`, las órdenes de hook de los `settings.json`). Node normaliza al unir
//! (`join('C:/x', '.claude')` da `C:\x\.claude` en Windows) y `Path::join` no; con dos formas de
//! escribir la misma ruta, un reinstalado tras mover la carpeta vería «órdenes distintas» donde
//! no las hay. Se reutilizan los algoritmos ya portados de la tubería
//! ([`ContextoRutas`]) en vez de repetirlos: `join` es `resolve` sin directorio actual.
//!
//! La plataforma es un PARÁMETRO (no `cfg!`): así las órdenes de Windows se generan y prueban
//! también desde Linux y al revés, como hace `ordenDeScript` con su argumento `plataforma`.
//!
//! Puerta pública: [`unir`], [`resolver`], [`nombre_base`], [`directorio_de`], [`norm_path`],
//! [`separador`].

use crate::compat_js::a_minusculas;
use crate::tuberia::{ContextoRutas, Plataforma};

/// Separador de la plataforma.
pub fn separador(p: Plataforma) -> char {
    match p {
        Plataforma::Windows => '\\',
        Plataforma::Posix => '/',
    }
}

/// `path.join(...partes)`: une las partes no vacías con el separador y normaliza (`.`, `..`,
/// separadores repetidos). Sin partes (o todas vacías) da `.`, como Node.
///
/// Divergencia con Node, sin efecto en el instalador: `join` conserva una barra final y esta
/// versión la quita; ninguna llamada termina en barra.
pub fn unir(p: Plataforma, partes: &[&str]) -> String {
    let sep = separador(p).to_string();
    let no_vacias: Vec<&str> = partes.iter().copied().filter(|s| !s.is_empty()).collect();
    if no_vacias.is_empty() {
        return ".".to_string();
    }
    // Sin cwd: el resultado de un camino relativo queda relativo, como en `join`.
    ContextoRutas::nuevo(p, "").resolver(&no_vacias.join(&sep))
}

/// `path.resolve(ruta)` con el `cwd` indicado.
pub fn resolver(p: Plataforma, cwd: &str, ruta: &str) -> String {
    ContextoRutas::nuevo(p, cwd).resolver(ruta)
}

/// `path.basename(ruta)`.
pub fn nombre_base(p: Plataforma, ruta: &str) -> String {
    ContextoRutas::nuevo(p, "").nombre_base(ruta)
}

/// `path.dirname(ruta)`.
pub fn directorio_de(p: Plataforma, ruta: &str) -> String {
    ContextoRutas::nuevo(p, "").directorio_de(ruta)
}

/// `normPath` del instalador: forma canónica para COMPARAR rutas y órdenes en cualquier SO.
///
/// Quita el prefijo extendido `\\?\`, unifica separadores (`\` pasa a `/`), quita barras finales
/// y pasa a minúsculas. Por qué: `c:\x` y `C:\x` son la misma ruta en Windows y el `===` crudo las
/// veía distintas y colaba hooks duplicados; los junctions de Windows devuelven su destino con el
/// prefijo extendido y habría que reenlazarlos a cada pasada.
pub fn norm_path(p: &str) -> String {
    let sin_prefijo = p.strip_prefix("\\\\?\\").unwrap_or(p);
    let unificada = sin_prefijo.replace('\\', "/");
    a_minusculas(unificada.trim_end_matches('/'))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn unir_normaliza_como_node() {
        assert_eq!(
            unir(Plataforma::Windows, &["C:/x/home", ".claude", "CLAUDE.md"]),
            "C:\\x\\home\\.claude\\CLAUDE.md"
        );
        assert_eq!(unir(Plataforma::Posix, &["/x//y/", "a", "../b"]), "/x/y/b");
        assert_eq!(unir(Plataforma::Posix, &[]), ".");
        assert_eq!(
            unir(Plataforma::Windows, &["D:\\Mis Programas\\Engram", "bin"]),
            "D:\\Mis Programas\\Engram\\bin"
        );
    }

    #[test]
    fn nombre_y_directorio() {
        assert_eq!(nombre_base(Plataforma::Posix, "/a/b/.env"), ".env");
        assert_eq!(directorio_de(Plataforma::Posix, "/a/b/.env"), "/a/b");
        assert_eq!(
            nombre_base(Plataforma::Windows, "C:\\a\\engram.exe"),
            "engram.exe"
        );
        assert_eq!(
            directorio_de(Plataforma::Windows, "C:\\a\\engram.exe"),
            "C:\\a"
        );
    }

    #[test]
    fn norm_path_vectores_del_instalador() {
        // Vector 12.5 de la especificación.
        assert_eq!(
            norm_path("\\\\?\\C:\\Users\\U\\skills\\"),
            norm_path("c:/users/U/skills")
        );
        assert_eq!(norm_path("C:\\A\\B\\"), "c:/a/b");
        assert_eq!(norm_path("/Home/X//"), "/home/x");
    }
}
