//! Qué plataforma y arquitectura es un ejecutable y cómo se llama su artefacto de release: dueño
//! único de la tabla «sistema + arquitectura → tripleta de Rust → nombre de fichero».
//!
//! El conjunto es CERRADO (los cinco objetivos que la especificación del actualizador lista en su
//! decisión (a)): añadir uno obliga a pasar por aquí, y todo `match` sobre [`Objetivo`] deja de
//! compilar hasta atenderlo. Que un objetivo esté en la tabla no significa que el CI lo compile
//! hoy: la matriz de `.github/workflows/publicacion.yml` declara una máquina nativa por cada
//! tripleta de [`Objetivo::TODOS`] y una prueba (más abajo) lo exige; lo que de verdad se publica
//! lo dice el manifiesto.
//!
//! Nombre del artefacto: `engram-<versión>-<tripleta>[.exe]`. Lleva la versión para que dos
//! releases no compartan nombre (un parcial o un conservado de otra versión nunca se confunde con
//! este) y la tripleta para que un manifiesto nunca apunte a un fichero de otra plataforma.
//! `.exe` solo en Windows, que es donde el sistema lo exige.
//!
//! Extensión de VS Code: cada objetivo tiene también su VSIX por plataforma, y esta tabla es el
//! ÚNICO sitio que casa objetivo, destino de VS Code (el de `vsce package --target`) e
//! identificador de activo en el manifiesto (`vsix-<destino>`). El nombre del fichero es
//! `sugo-engram-<destino>-<versión>.vsix`: lleva destino y versión por la misma razón que el
//! ejecutable lleva tripleta y versión (un manifiesto no puede apuntar a otra plataforma ni a otra
//! release). La versión de la VSIX es la del motor: una sola para todo.
//!
//! Puerta pública: [`Objetivo`], [`NombreArtefacto`], [`ErrorNombreArtefacto`].

use super::version::Version;
use std::fmt;

/// Máximo de caracteres de un nombre de artefacto. El real mide unos 50; el tope impide que un
/// manifiesto hostil meta nombres kilométricos en rutas y mensajes.
const MAX_NOMBRE: usize = 128;

/// Prefijo del `objetivo` con que una VSIX figura en el manifiesto. Un cliente anterior a la
/// extensión no conoce ninguna de estas cadenas como tripleta y por eso cuenta los activos como
/// ignorados en vez de rechazar el manifiesto (el formato no cambia; ver el manifiesto).
const PREFIJO_VSIX: &str = "vsix-";

/// Plataforma + arquitectura de un ejecutable de Engram.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Objetivo {
    /// Windows de 64 bits x86 (MSVC).
    WindowsX86_64,
    /// Linux de 64 bits x86 con glibc.
    LinuxX86_64,
    /// Linux de 64 bits ARM con glibc.
    LinuxAarch64,
    /// macOS sobre Apple Silicon.
    MacosAarch64,
    /// macOS sobre Intel.
    MacosX86_64,
}

impl Objetivo {
    /// Todos los objetivos conocidos, en un orden fijo (el de la especificación).
    pub const TODOS: [Objetivo; 5] = [
        Objetivo::WindowsX86_64,
        Objetivo::LinuxX86_64,
        Objetivo::LinuxAarch64,
        Objetivo::MacosAarch64,
        Objetivo::MacosX86_64,
    ];

    /// El objetivo de ESTE ejecutable, o `None` si se compiló para uno sin artefacto (Windows ARM,
    /// Linux con musl, otros sistemas): el actualizador lo dice con claridad en vez de buscar un
    /// activo que no existe.
    pub fn actual() -> Option<Objetivo> {
        // `cfg!` y no atributos: las cinco ramas se compilan en todas partes y no hay variantes
        // que solo existan en algunos sistemas.
        if cfg!(all(
            target_os = "windows",
            target_arch = "x86_64",
            target_env = "msvc"
        )) {
            Some(Objetivo::WindowsX86_64)
        } else if cfg!(all(
            target_os = "linux",
            target_arch = "x86_64",
            target_env = "gnu"
        )) {
            Some(Objetivo::LinuxX86_64)
        } else if cfg!(all(
            target_os = "linux",
            target_arch = "aarch64",
            target_env = "gnu"
        )) {
            Some(Objetivo::LinuxAarch64)
        } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            Some(Objetivo::MacosAarch64)
        } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
            Some(Objetivo::MacosX86_64)
        } else {
            None
        }
    }

    /// La tripleta de Rust del objetivo.
    pub const fn tripleta(&self) -> &'static str {
        match self {
            Objetivo::WindowsX86_64 => "x86_64-pc-windows-msvc",
            Objetivo::LinuxX86_64 => "x86_64-unknown-linux-gnu",
            Objetivo::LinuxAarch64 => "aarch64-unknown-linux-gnu",
            Objetivo::MacosAarch64 => "aarch64-apple-darwin",
            Objetivo::MacosX86_64 => "x86_64-apple-darwin",
        }
    }

    /// El objetivo de una tripleta, o `None` si no es uno de los conocidos. Coincidencia EXACTA:
    /// ni mayúsculas ni espacios.
    pub fn desde_tripleta(texto: &str) -> Option<Objetivo> {
        Objetivo::TODOS.into_iter().find(|o| o.tripleta() == texto)
    }

    /// Sufijo del ejecutable en este sistema: `.exe` en Windows, nada en el resto.
    pub const fn extension(&self) -> &'static str {
        match self {
            Objetivo::WindowsX86_64 => ".exe",
            Objetivo::LinuxX86_64
            | Objetivo::LinuxAarch64
            | Objetivo::MacosAarch64
            | Objetivo::MacosX86_64 => "",
        }
    }

    /// Nombre del artefacto de `version` para este objetivo: `engram-<versión>-<tripleta>[.exe]`.
    pub fn artefacto(&self, version: &Version) -> NombreArtefacto {
        NombreArtefacto(format!(
            "engram-{version}-{}{}",
            self.tripleta(),
            self.extension()
        ))
    }

    /// El destino de VS Code (`vsce package --target`) de este objetivo. `match` exhaustivo y sin
    /// comodín: un objetivo nuevo no compila hasta que se decide aquí cuál es su destino.
    pub const fn destino_vsix(&self) -> &'static str {
        match self {
            Objetivo::WindowsX86_64 => "win32-x64",
            Objetivo::LinuxX86_64 => "linux-x64",
            Objetivo::LinuxAarch64 => "linux-arm64",
            Objetivo::MacosAarch64 => "darwin-arm64",
            Objetivo::MacosX86_64 => "darwin-x64",
        }
    }

    /// El `objetivo` con que la VSIX de este objetivo figura en el manifiesto: `vsix-<destino>`.
    pub fn id_vsix(&self) -> String {
        format!("{PREFIJO_VSIX}{}", self.destino_vsix())
    }

    /// El objetivo cuya VSIX se identifica con `texto` en un manifiesto, o `None` si no es un
    /// `vsix-<destino>` de un destino conocido (un destino que este ejecutable no conoce se
    /// ignora, como una tripleta desconocida). Coincidencia EXACTA.
    pub fn desde_id_vsix(texto: &str) -> Option<Objetivo> {
        let destino = texto.strip_prefix(PREFIJO_VSIX)?;
        Objetivo::TODOS
            .into_iter()
            .find(|o| o.destino_vsix() == destino)
    }

    /// Nombre de la VSIX de `version` para este objetivo:
    /// `sugo-engram-<destino>-<versión>.vsix`.
    pub fn vsix(&self, version: &Version) -> NombreArtefacto {
        NombreArtefacto(format!(
            "sugo-engram-{}-{version}.vsix",
            self.destino_vsix()
        ))
    }
}

/// Por qué un texto no es un nombre de artefacto.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorNombreArtefacto {
    /// Vacío o de más de `MAX_NOMBRE` caracteres.
    Largo {
        /// Bytes recibidos.
        encontrado: usize,
    },
    /// Lleva un carácter fuera de `[A-Za-z0-9._-]`, empieza por punto o es `..`: con eso el nombre
    /// no puede salirse de una carpeta ni esconderse.
    Caracteres,
}

impl fmt::Display for ErrorNombreArtefacto {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Largo { encontrado } => write!(
                f,
                "un nombre de artefacto tiene entre 1 y {MAX_NOMBRE} caracteres (recibidos {encontrado})"
            ),
            Self::Caracteres => write!(
                f,
                "un nombre de artefacto solo admite letras, cifras, «.», «_» y «-», y no empieza por punto"
            ),
        }
    }
}

impl std::error::Error for ErrorNombreArtefacto {}

/// Nombre de fichero de un artefacto de release. Invariante: de 1 a `MAX_NOMBRE` caracteres
/// ASCII de `[A-Za-z0-9._-]` y sin punto inicial; sirve tal cual como último segmento de una URL
/// y de una ruta sin que pueda escapar de su carpeta ni llevar separadores.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NombreArtefacto(String);

impl NombreArtefacto {
    /// Valida un nombre.
    ///
    /// # Errors
    /// [`ErrorNombreArtefacto`] si es vacío, largo o lleva caracteres no admitidos.
    pub fn leer(texto: &str) -> Result<NombreArtefacto, ErrorNombreArtefacto> {
        if texto.is_empty() || texto.len() > MAX_NOMBRE {
            return Err(ErrorNombreArtefacto::Largo {
                encontrado: texto.len(),
            });
        }
        let valido = texto
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
            && !texto.starts_with('.');
        if valido {
            Ok(NombreArtefacto(texto.to_string()))
        } else {
            Err(ErrorNombreArtefacto::Caracteres)
        }
    }

    /// El nombre.
    pub fn como_texto(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for NombreArtefacto {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn tripletas_ida_y_vuelta_y_sin_repetidos() {
        for o in Objetivo::TODOS {
            assert_eq!(Objetivo::desde_tripleta(o.tripleta()), Some(o));
        }
        let mut t: Vec<_> = Objetivo::TODOS.iter().map(Objetivo::tripleta).collect();
        t.sort_unstable();
        t.dedup();
        assert_eq!(t.len(), Objetivo::TODOS.len());
    }

    /// Cerrojo de la cadena de publicación: la matriz de máquinas de `publicacion.yml` declara
    /// EXACTAMENTE las tripletas de `TODOS`. Añadir un objetivo en Rust sin una máquina que lo
    /// compile (o dejar en el flujo uno que ya no existe) rompe esta prueba, y con ella la batería,
    /// en vez de descubrirlo el día de la release. Sin analizador de YAML (cero dependencias):
    /// la clave `tripleta:` solo aparece en la matriz y los comentarios empiezan por `#`.
    #[test]
    fn la_matriz_de_publicacion_declara_exactamente_los_objetivos() {
        let ruta = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../.github/workflows/publicacion.yml");
        let texto = std::fs::read_to_string(&ruta)
            .unwrap_or_else(|e| panic!("no se pudo leer {}: {e}", ruta.display()));
        let mut declaradas: Vec<&str> = texto
            .lines()
            .map(str::trim_start)
            .map(|l| l.strip_prefix("- ").unwrap_or(l).trim_start())
            .filter_map(|l| l.strip_prefix("tripleta:"))
            .map(|v| v.split('#').next().unwrap_or("").trim())
            .collect();
        declaradas.sort_unstable();
        let mut esperadas: Vec<&str> = Objetivo::TODOS.iter().map(Objetivo::tripleta).collect();
        esperadas.sort_unstable();
        assert_eq!(
            declaradas, esperadas,
            "la matriz de publicacion.yml no coincide con Objetivo::TODOS"
        );
    }

    #[test]
    fn tripleta_exacta_o_nada() {
        for mala in [
            "",
            "X86_64-PC-WINDOWS-MSVC",
            " x86_64-pc-windows-msvc",
            "x86_64-pc-windows-gnu",
            "aarch64-pc-windows-msvc",
            "x86_64-unknown-linux-musl",
        ] {
            assert_eq!(Objetivo::desde_tripleta(mala), None, "{mala:?}");
        }
    }

    #[test]
    fn nombre_del_artefacto_de_cada_objetivo() {
        let v = Version::nueva(5, 0, 0);
        let nombres: Vec<String> = Objetivo::TODOS
            .iter()
            .map(|o| o.artefacto(&v).to_string())
            .collect();
        assert_eq!(
            nombres,
            [
                "engram-5.0.0-x86_64-pc-windows-msvc.exe",
                "engram-5.0.0-x86_64-unknown-linux-gnu",
                "engram-5.0.0-aarch64-unknown-linux-gnu",
                "engram-5.0.0-aarch64-apple-darwin",
                "engram-5.0.0-x86_64-apple-darwin",
            ]
        );
        // Dos versiones nunca comparten nombre.
        let o = Objetivo::LinuxX86_64;
        assert_ne!(o.artefacto(&v), o.artefacto(&Version::nueva(5, 0, 1)));
    }

    #[test]
    fn todo_artefacto_generado_es_un_nombre_valido() {
        let v = Version::nueva(4_294_967_295, 4_294_967_295, 4_294_967_295);
        for o in Objetivo::TODOS {
            let n = o.artefacto(&v);
            assert_eq!(NombreArtefacto::leer(n.como_texto()).unwrap(), n);
            let n = o.vsix(&v);
            assert_eq!(NombreArtefacto::leer(n.como_texto()).unwrap(), n);
        }
    }

    /// `TODOS` es un array de longitud fija y no se entera de una variante nueva. Este `match`
    /// exhaustivo sí: añadir un objetivo no compila hasta darle su posición aquí, y la prueba exige
    /// que esa posición exista en `TODOS` (con él, su tripleta y su destino de VSIX, que también
    /// son `match` exhaustivos, quedan atendidos).
    #[test]
    fn todos_trae_cada_variante_en_su_posicion() {
        let posicion = |o: Objetivo| match o {
            Objetivo::WindowsX86_64 => 0,
            Objetivo::LinuxX86_64 => 1,
            Objetivo::LinuxAarch64 => 2,
            Objetivo::MacosAarch64 => 3,
            Objetivo::MacosX86_64 => 4,
        };
        for (i, o) in Objetivo::TODOS.into_iter().enumerate() {
            assert_eq!(posicion(o), i, "{o:?}");
        }
        // La posición más alta del `match` es la última de `TODOS`: una variante nueva con la
        // posición 5 no cabe en un array de cinco.
        assert_eq!(Objetivo::TODOS.len(), 5);
    }

    #[test]
    fn destinos_de_vsix_ida_y_vuelta_y_sin_repetidos() {
        for o in Objetivo::TODOS {
            assert_eq!(Objetivo::desde_id_vsix(&o.id_vsix()), Some(o));
        }
        let mut d: Vec<_> = Objetivo::TODOS.iter().map(Objetivo::destino_vsix).collect();
        d.sort_unstable();
        d.dedup();
        assert_eq!(d.len(), Objetivo::TODOS.len());
        // Ninguna id de VSIX es una tripleta conocida: así un cliente anterior las ignora.
        for o in Objetivo::TODOS {
            assert_eq!(Objetivo::desde_tripleta(&o.id_vsix()), None);
        }
    }

    #[test]
    fn id_de_vsix_exacta_o_nada() {
        for mala in [
            "",
            "vsix-",
            "VSIX-win32-x64",
            "vsix-win32-x64 ",
            "vsix-win32-arm64",
            "win32-x64",
            "x86_64-pc-windows-msvc",
        ] {
            assert_eq!(Objetivo::desde_id_vsix(mala), None, "{mala:?}");
        }
    }

    #[test]
    fn nombre_de_la_vsix_de_cada_objetivo() {
        let v = Version::nueva(5, 0, 0);
        let nombres: Vec<String> = Objetivo::TODOS
            .iter()
            .map(|o| o.vsix(&v).to_string())
            .collect();
        assert_eq!(
            nombres,
            [
                "sugo-engram-win32-x64-5.0.0.vsix",
                "sugo-engram-linux-x64-5.0.0.vsix",
                "sugo-engram-linux-arm64-5.0.0.vsix",
                "sugo-engram-darwin-arm64-5.0.0.vsix",
                "sugo-engram-darwin-x64-5.0.0.vsix",
            ]
        );
        let o = Objetivo::LinuxX86_64;
        assert_ne!(o.vsix(&v), o.vsix(&Version::nueva(5, 0, 1)));
    }

    #[test]
    fn el_objetivo_actual_es_el_de_esta_maquina() {
        // En las tres plataformas del CI el ejecutable tiene objetivo; el sufijo coincide con el
        // que el sistema exige.
        let Some(o) = Objetivo::actual() else {
            return;
        };
        assert_eq!(o.extension() == ".exe", cfg!(windows));
        assert!(o.tripleta().contains(std::env::consts::ARCH));
    }

    #[test]
    fn nombres_invalidos() {
        assert_eq!(
            NombreArtefacto::leer(""),
            Err(ErrorNombreArtefacto::Largo { encontrado: 0 })
        );
        assert!(matches!(
            NombreArtefacto::leer(&"a".repeat(MAX_NOMBRE + 1)),
            Err(ErrorNombreArtefacto::Largo { .. })
        ));
        for mal in [
            "..", ".oculto", "a/b", "a\\b", "a b", "a:b", "ñ", "a\0b", "a\n", "../x", "a%2fb",
        ] {
            assert_eq!(
                NombreArtefacto::leer(mal),
                Err(ErrorNombreArtefacto::Caracteres),
                "{mal:?}"
            );
        }
        assert!(NombreArtefacto::leer(&"a".repeat(MAX_NOMBRE)).is_ok());
    }
}
