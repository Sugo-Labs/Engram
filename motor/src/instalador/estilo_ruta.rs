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
/// y, SOLO donde el sistema de ficheros no distingue mayúsculas ([`ignora_mayusculas`]), pasa a
/// minúsculas: una ruta con forma de Windows (letra de unidad, `\\?\` o UNC) siempre, y una con forma
/// de POSIX solo en Windows y macOS. Por qué: `c:\x` y `C:\x` son la misma ruta en Windows y el `===` crudo las veía
/// distintas y colaba hooks duplicados; los junctions de Windows devuelven su destino con el prefijo
/// extendido y habría que reenlazarlos a cada pasada. Causa raíz del límite: en Linux `/srv/App` y
/// `/srv/app` son carpetas distintas y bajarlas a minúsculas las confundía (Node lo hacía en todos
/// los sistemas; divergencia deliberada).
pub fn norm_path(p: &str) -> String {
    let sin_prefijo = p.strip_prefix("\\\\?\\").unwrap_or(p);
    let unificada = sin_prefijo.replace('\\', "/");
    let recortada = unificada.trim_end_matches('/');
    if ignora_mayusculas(p) {
        a_minusculas(recortada)
    } else {
        recortada.to_string()
    }
}

/// ¿Se compara `ruta` sin distinguir mayúsculas? Depende de a qué sistema de ficheros pertenece:
/// una ruta con forma de Windows (letra de unidad, prefijo `\\?\` o UNC) vive en uno que no las
/// distingue, también cuando el instalador la maneja desde otro sistema (las órdenes de Windows se
/// generan y prueban desde Linux); una con forma de POSIX, según el sistema donde corre el
/// instalador: Windows y macOS (volumen por defecto) no las distinguen, Linux sí. Va por `cfg!` y
/// no por `Plataforma` porque esta junta macOS con Linux bajo `Posix`.
fn ignora_mayusculas(ruta: &str) -> bool {
    cfg!(any(windows, target_os = "macos")) || con_forma_de_windows(ruta)
}

/// ¿Es, o contiene, una ruta de Windows (`C:\x`, `C:/x`, `\\?\C:\x`, `\\servidor\recurso`)? Se
/// mira también DENTRO del texto porque `norm_path` compara órdenes enteras
/// (`node "C:\...\hook.js"`). La letra de unidad solo vale donde EMPIEZA una ruta: al principio del
/// texto, tras un espacio, una comilla, `=`, `;`, `,` o `(`, o tras el prefijo `\\?\`. Causa raíz: se
/// aceptaba tras cualquier carácter que no fuera alfanumérico, y en un `PATH` de Linux
/// (`/opt/A:/usr/Bin`) el `A:/` es una carpeta y un separador, no una unidad: el texto entero se
/// pasaba a minúsculas. Por eso la letra tampoco puede ir tras `/`, `\` ni `:` (`http://x` no cuenta).
fn con_forma_de_windows(ruta: &str) -> bool {
    if ruta.starts_with("\\\\") {
        return true;
    }
    let bytes = ruta.as_bytes();
    bytes.windows(3).enumerate().any(|(i, w)| {
        w[0].is_ascii_alphabetic()
            && w[1] == b':'
            && (w[2] == b'/' || w[2] == b'\\')
            && empieza_una_ruta(&ruta[..i])
    })
}

/// ¿Puede una unidad de Windows empezar justo después de `antes`? Ver [`con_forma_de_windows`].
fn empieza_una_ruta(antes: &str) -> bool {
    match antes.chars().next_back() {
        None => true,
        Some(c) => {
            c.is_whitespace()
                || matches!(c, '"' | '\'' | '=' | ';' | ',' | '(')
                || antes.ends_with("\\\\?\\")
        }
    }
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

    /// Donde el sistema de ficheros no distingue mayúsculas (Windows; macOS por defecto) las
    /// rutas que solo difieren en ellas son la misma. Vector 12.5 de la especificación.
    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn norm_path_vectores_del_instalador() {
        assert_eq!(
            norm_path("\\\\?\\C:\\Users\\U\\skills\\"),
            norm_path("c:/users/U/skills")
        );
        assert_eq!(norm_path("C:\\A\\B\\"), "c:/a/b");
        assert_eq!(norm_path("/Home/X//"), "/home/x");
    }

    /// DIVERGENCIA DELIBERADA con Node, que pasaba a minúsculas en todos los sistemas: en Linux las
    /// rutas distinguen mayúsculas y `/srv/App` y `/srv/app` son carpetas distintas; igualarlas
    /// colaba como «ya hecho» lo que no lo estaba. Se sigue unificando separadores y prefijo.
    #[cfg(not(any(windows, target_os = "macos")))]
    #[test]
    fn norm_path_en_linux_conserva_las_mayusculas() {
        assert_ne!(norm_path("/srv/App"), norm_path("/srv/app"));
        assert_eq!(norm_path("/Home/X//"), "/Home/X");
    }

    /// Una ruta con forma de Windows se compara sin mayúsculas desde cualquier sistema: las órdenes
    /// de Windows se generan y prueban también desde Linux.
    #[test]
    fn norm_path_de_una_ruta_de_windows_ignora_mayusculas_en_todas_partes() {
        assert_eq!(norm_path("C:\\A\\B\\"), "c:/a/b");
        assert_eq!(
            norm_path("\\\\?\\C:\\Users\\U\\skills\\"),
            norm_path("c:/users/U/skills")
        );
        assert_eq!(norm_path("\\\\Servidor\\Recurso"), "//servidor/recurso");
        // Una orden entera que lleva una ruta de Windows dentro; una URL no cuenta como tal.
        assert_eq!(
            norm_path("node \"C:/Otra/Bin/Hook.js\""),
            "node \"c:/otra/bin/hook.js\""
        );
        if !cfg!(any(windows, target_os = "macos")) {
            assert_eq!(norm_path("curl http://X/Y"), "curl http://X/Y");
        }
    }

    /// Causa raíz: la unidad de Windows se buscaba en cualquier parte del texto, y en un `PATH` de
    /// Linux el `A:/` de `/opt/A:/usr/Bin` (la carpeta `A` y el separador `:`) parecía una ruta de
    /// Windows y todo el texto se pasaba a minúsculas.
    #[test]
    fn un_path_de_posix_no_se_confunde_con_una_ruta_de_windows() {
        for texto in ["PATH=/opt/A:/usr/Bin", "/opt/A:/usr/Bin", "/srv/X:\\Y"] {
            assert!(!con_forma_de_windows(texto), "{texto}");
        }
        if !cfg!(any(windows, target_os = "macos")) {
            assert_eq!(norm_path("PATH=/opt/A:/usr/Bin"), "PATH=/opt/A:/usr/Bin");
        }
    }

    /// La unidad sigue reconociéndose donde de verdad empieza una ruta: al principio, tras un
    /// espacio, una comilla, `=` (`--opcion=C:\x`), `;` (un `PATH` de Windows) o el prefijo `\\?\`.
    #[test]
    fn la_unidad_de_windows_se_reconoce_donde_empieza_una_ruta() {
        for texto in [
            "C:\\x",
            "c:/x",
            "node C:\\x\\hook.js",
            "node \"C:\\x\\hook.js\"",
            "node 'C:/x'",
            "--opcion=C:\\x",
            "C:\\a;D:\\b",
            "(C:\\x)",
            "ruta \\\\?\\C:\\x",
            "\\\\servidor\\recurso",
        ] {
            assert!(con_forma_de_windows(texto), "{texto}");
        }
    }
}
