//! Marcador de «aquí hay una instalación 5.0 de Engram»: la señal con la que [`super::Rutas`]
//! reconoce una raíz sin repositorio (sin `package.json`), es decir, el ejecutable descargado.
//!
//! Por qué un fichero propio y no «el padre de `bin/`»: un ejecutable suelto en `/usr/local/bin` o
//! en `~/.cargo/bin` también está en un `bin/`, y tomar su padre como raíz escribiría `data/` en
//! `/usr/local`. El marcador solo lo escribe el instalador ([`marcar`]) y solo lo lee [`es_raiz`]:
//! quien no pasó por el instalador no lo tiene, así que no hay falsos positivos.
//!
//! Vive en `data/` y no en la raíz: el instalador ya crea esa carpeta, y en un clon de desarrollo
//! (donde también se escribe) `data/` es estado local que no ensucia el árbol del repositorio.
//!
//! También es el dueño de la carpeta de instalación POR DEFECTO de cada sistema
//! ([`carpeta_por_defecto`]): la sugiere `engram instalar --ruta-por-defecto` y la extensión de
//! VS Code solo la muestra, para que ninguna otra capa lleve su propia tabla.
//!
//! Puerta pública: [`NOMBRE_MARCADOR`], [`es_raiz`], [`marcar`], [`carpeta_por_defecto`],
//! [`carpeta_por_defecto_en`].

use crate::carpeta_privada;
use crate::config::Config;
use crate::escritura_atomica;
use crate::json::{self, Valor};
use crate::rutas::directorio_personal_de;
use crate::servicio::PlataformaServicio;
use crate::tuberia::Plataforma;
use std::path::{Path, PathBuf};

/// Nombre del marcador dentro de `<raíz>/data/`.
pub const NOMBRE_MARCADOR: &str = "engram-raiz.json";

/// Versión del formato del marcador; se sube solo si cambia lo que significa.
const FORMATO: f64 = 1.0;

/// Tope de lectura: el marcador real mide unas decenas de bytes. Lo leído de disco es entrada no
/// fiable y un fichero ajeno enorme con ese nombre no debe cargarse entero.
const TOPE_BYTES: u64 = 4096;

/// La carpeta de instalación que se sugiere en el sistema en el que corre el ejecutable, con el
/// entorno real del proceso. `None` si el sistema no es uno de los tres soportados o no hay
/// directorio personal del que colgarla (ver [`carpeta_por_defecto_en`]).
pub fn carpeta_por_defecto() -> Option<PathBuf> {
    carpeta_por_defecto_en(
        PlataformaServicio::del_sistema().ok()?,
        &Config::desde_proceso(),
    )
}

/// Tabla de la carpeta por defecto, con el sistema y el entorno inyectados (la prueba no lee el
/// del usuario). Una por usuario, fuera de Documentos y de cualquier carpeta que un servicio de
/// nube sincronice (la raíz guarda la base y los modelos, cientos de MB que no deben viajar), y
/// sin espacios cuando el sistema lo permite (Antigravity no admite comillas en la orden de un
/// hook, así que una ruta con espacios rompería el cableado):
///
/// | Sistema | Carpeta |
/// |---|---|
/// | Windows | `%LOCALAPPDATA%\Engram` (sin la variable: `<perfil>\AppData\Local\Engram`) |
/// | macOS | `~/Library/Application Support/Engram` (el espacio es el de la convención del sistema) |
/// | Linux | `$XDG_DATA_HOME/engram` si es absoluta; si no, `~/.local/share/engram` |
///
/// Si el perfil del usuario lleva espacios y no hay alternativa, se devuelve igual: avisar o
/// pedir otra es cosa de quien pregunta, no de la tabla. `None` si no hay directorio personal.
pub fn carpeta_por_defecto_en(sistema: PlataformaServicio, config: &Config) -> Option<PathBuf> {
    let plataforma = match sistema {
        PlataformaServicio::Windows => Plataforma::Windows,
        PlataformaServicio::Linux | PlataformaServicio::Mac => Plataforma::Posix,
    };
    // Una variable vacía es una variable ausente: unir a "" daría una ruta relativa al cwd.
    let variable = |clave: &str| config.texto(clave).filter(|v| !v.is_empty());
    let hogar = || directorio_personal_de(plataforma, config).map(PathBuf::from);
    match sistema {
        PlataformaServicio::Windows => Some(
            variable("LOCALAPPDATA")
                .map(PathBuf::from)
                .or_else(|| hogar().map(|h| h.join("AppData").join("Local")))?
                .join("Engram"),
        ),
        PlataformaServicio::Mac => Some(
            hogar()?
                .join("Library")
                .join("Application Support")
                .join("Engram"),
        ),
        PlataformaServicio::Linux => {
            // La especificación XDG manda ignorar una ruta no absoluta.
            let datos = variable("XDG_DATA_HOME")
                .map(PathBuf::from)
                .filter(|r| r.is_absolute())
                .or_else(|| hogar().map(|h| h.join(".local").join("share")))?;
            Some(datos.join("engram"))
        }
    }
}

fn ruta_del_marcador(raiz: &Path) -> PathBuf {
    super::datos_de(raiz).join(NOMBRE_MARCADOR)
}

/// Cierto si `raiz` lleva un marcador válido: JSON objeto con `"formato": 1`. Un fichero con el
/// nombre pero otro contenido (o ilegible) no es la señal.
pub fn es_raiz(raiz: &Path) -> bool {
    let Ok(bytes) = crate::lectura_acotada::leer_acotado(ruta_del_marcador(raiz), TOPE_BYTES)
    else {
        return false;
    };
    json::leer(&String::from_utf8_lossy(&bytes))
        .ok()
        .is_some_and(|v| v.campo("formato").and_then(Valor::como_numero) == Some(FORMATO))
}

/// Deja el marcador en `raiz` si no hay uno válido (idempotente: no reescribe uno bueno). Crea
/// `data/`, cerrada a otras cuentas, si falta.
///
/// # Errors
/// El `io::Error` de crear la carpeta o escribir el fichero.
pub fn marcar(raiz: &Path) -> std::io::Result<()> {
    if es_raiz(raiz) {
        return Ok(());
    }
    let ruta = ruta_del_marcador(raiz);
    if let Some(carpeta) = ruta.parent() {
        carpeta_privada::crear(carpeta)?;
    }
    escritura_atomica::escribir(&ruta, b"{\"formato\":1}\n")
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn carpeta(nombre: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("engram-marcador-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn marcar_crea_data_y_es_idempotente() {
        let d = carpeta("crea");
        assert!(!es_raiz(&d));
        marcar(&d).unwrap();
        assert!(es_raiz(&d));
        let antes = std::fs::read(ruta_del_marcador(&d)).unwrap();
        marcar(&d).unwrap();
        assert_eq!(std::fs::read(ruta_del_marcador(&d)).unwrap(), antes);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn un_fichero_ajeno_con_ese_nombre_no_es_la_senal_y_se_repara() {
        let d = carpeta("ajeno");
        std::fs::create_dir_all(d.join("data")).unwrap();
        for malo in [
            "",
            "no es json",
            "{\"formato\":2}",
            "[1]",
            "{\"formato\":\"1\"}",
        ] {
            std::fs::write(ruta_del_marcador(&d), malo).unwrap();
            assert!(!es_raiz(&d), "{malo:?} no debe valer");
        }
        marcar(&d).unwrap();
        assert!(es_raiz(&d));
        let _ = std::fs::remove_dir_all(&d);
    }

    fn entorno(pares: &[(&str, &str)]) -> Config {
        Config::desde_pares(pares.iter().copied())
    }

    #[test]
    fn la_tabla_de_carpetas_por_defecto_de_cada_sistema() {
        use PlataformaServicio::{Linux, Mac, Windows};
        let en = |s, pares: &[(&str, &str)]| carpeta_por_defecto_en(s, &entorno(pares));
        assert_eq!(
            en(
                Windows,
                &[
                    ("USERPROFILE", "C:\\Users\\ana"),
                    ("LOCALAPPDATA", "D:\\Datos\\Local")
                ]
            ),
            Some(PathBuf::from("D:\\Datos\\Local").join("Engram"))
        );
        // Sin la variable, la ruta estándar del perfil; vacía cuenta como ausente.
        let esperada = PathBuf::from("C:\\Users\\ana")
            .join("AppData")
            .join("Local")
            .join("Engram");
        assert_eq!(
            en(Windows, &[("USERPROFILE", "C:\\Users\\ana")]),
            Some(esperada.clone())
        );
        assert_eq!(
            en(
                Windows,
                &[("USERPROFILE", "C:\\Users\\ana"), ("LOCALAPPDATA", "")]
            ),
            Some(esperada)
        );
        assert_eq!(
            en(Mac, &[("HOME", "/Users/ana")]),
            Some(
                PathBuf::from("/Users/ana")
                    .join("Library")
                    .join("Application Support")
                    .join("Engram")
            )
        );
        assert_eq!(
            en(Linux, &[("HOME", "/home/ana")]),
            Some(
                PathBuf::from("/home/ana")
                    .join(".local")
                    .join("share")
                    .join("engram")
            )
        );
    }

    #[test]
    fn linux_respeta_xdg_solo_si_es_absoluta() {
        let en = |pares: &[(&str, &str)]| {
            carpeta_por_defecto_en(PlataformaServicio::Linux, &entorno(pares))
        };
        // `Path::is_absolute` depende del sistema que compila: la ruta de prueba lo es en todos.
        let absoluta = std::env::temp_dir().join("xdg");
        let dada = absoluta.to_string_lossy().into_owned();
        assert_eq!(
            en(&[("HOME", "/home/ana"), ("XDG_DATA_HOME", &dada)]),
            Some(absoluta.join("engram"))
        );
        let por_defecto = PathBuf::from("/home/ana")
            .join(".local")
            .join("share")
            .join("engram");
        assert_eq!(
            en(&[("HOME", "/home/ana"), ("XDG_DATA_HOME", "relativa/xdg")]),
            Some(por_defecto.clone())
        );
        assert_eq!(
            en(&[("HOME", "/home/ana"), ("XDG_DATA_HOME", "")]),
            Some(por_defecto)
        );
    }

    #[test]
    fn sin_directorio_personal_no_se_inventa_una_carpeta() {
        for s in [
            PlataformaServicio::Windows,
            PlataformaServicio::Mac,
            PlataformaServicio::Linux,
        ] {
            assert_eq!(carpeta_por_defecto_en(s, &entorno(&[])), None, "{s:?}");
        }
        // Windows no necesita el perfil si LOCALAPPDATA basta.
        assert!(carpeta_por_defecto_en(
            PlataformaServicio::Windows,
            &entorno(&[("LOCALAPPDATA", "C:\\L")])
        )
        .is_some());
    }

    #[test]
    fn un_perfil_con_espacios_se_devuelve_igual() {
        let ruta = carpeta_por_defecto_en(
            PlataformaServicio::Windows,
            &entorno(&[("USERPROFILE", "C:\\Users\\Ana Lopez")]),
        );
        assert!(ruta.is_some_and(|r| r.to_string_lossy().contains("Ana Lopez")));
    }

    #[test]
    fn el_tope_de_lectura_corta_un_fichero_enorme() {
        let d = carpeta("enorme");
        std::fs::create_dir_all(d.join("data")).unwrap();
        // Válido al principio pero con basura tras el tope: leído solo el tope no cierra el JSON.
        let mut t = String::from("{\"formato\":1,\"x\":\"");
        t.push_str(&"a".repeat(10_000));
        t.push_str("\"}");
        std::fs::write(ruta_del_marcador(&d), t).unwrap();
        assert!(!es_raiz(&d));
        let _ = std::fs::remove_dir_all(&d);
    }
}
