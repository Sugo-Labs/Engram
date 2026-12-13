//! La comprobación «arranca y dice su versión» de un ejecutable de Engram: dueño único de cómo
//! se lanza `engram --version` y de cómo se lee lo que imprime. La usan el intercambio (la regla
//! de oro de la limpieza y la recuperación), el instalador (tras copiar) y `health` (compara el
//! instalado con la versión esperada).
//!
//! Por qué un solo dueño: con dos lecturas, una salida con espacios de más sería «buena» para una
//! y «corrupta» para la otra.
//!
//! Puerta pública: [`version_del_ejecutable`], [`arranca`].

use crate::actualizador::version::Version;
use crate::compat_js::es_espacio_js;
use crate::proceso::lanzar;
use std::path::Path;
use std::time::Duration;

/// Tope de `engram --version`: es instantáneo; uno que tarda más está roto.
const TOPE_VERSION: Duration = Duration::from_secs(10);

/// Versión que declara un ejecutable de Engram (`versionDelEjecutable` de `src/engram-exe.js`):
/// `engram --version` debe imprimir `engram X.Y.Z` y nada más. `None` si no existe, no arranca,
/// termina con error, tarda más de `TOPE_VERSION` o su salida no tiene esa forma.
pub fn version_del_ejecutable(ruta: &Path) -> Option<String> {
    if !ruta.exists() {
        return None;
    }
    let salida = lanzar(&ruta.to_string_lossy(), ["--version"], None, TOPE_VERSION);
    if !salida.exito() {
        return None;
    }
    version_declarada(&salida.stdout)
}

/// La comprobación de producto que reciben inyectada las operaciones de
/// [`super`]: el ejecutable arranca y declara una versión válida. Es
/// [`version_del_ejecutable`] compuesta con [`Version::leer`]; las pruebas inyectan otra que no
/// lanza procesos.
pub fn arranca(ruta: &Path) -> Option<Version> {
    version_del_ejecutable(ruta).and_then(|t| Version::leer(&t).ok())
}

/// La versión de una salida de `engram --version`, o `None` si no tiene la forma
/// `/^engram (\S+)\s*$/` (sin bandera `m`: un solo token tras `engram ` y solo blancos de
/// JavaScript hasta el final). Aparte del lanzamiento para que los dobles de prueba lean igual.
pub(crate) fn version_declarada(salida: &str) -> Option<String> {
    let resto = salida.strip_prefix("engram ")?;
    let fin = resto.find(es_espacio_js).unwrap_or(resto.len());
    let (version, cola) = resto.split_at(fin);
    (!version.is_empty() && cola.chars().all(es_espacio_js)).then(|| version.to_string())
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;

    #[test]
    fn version_declarada_con_la_forma_de_node() {
        assert_eq!(
            version_declarada("engram 4.22.1\n").as_deref(),
            Some("4.22.1")
        );
        assert_eq!(
            version_declarada("engram 4.22.1 \r\n\t").as_deref(),
            Some("4.22.1")
        );
        for mala in [
            "engram ",
            "engram  4.1",
            "engram 4.1 x",
            "Engram 4.1",
            " engram 4.1",
            "",
        ] {
            assert_eq!(version_declarada(mala), None, "{mala:?}");
        }
    }

    #[test]
    fn lo_que_no_arranca_no_tiene_version() {
        let d = Carpeta::nueva();
        assert_eq!(version_del_ejecutable(&d.fichero("no-existe")), None);
        assert_eq!(arranca(&d.fichero("no-existe")), None);
        // Un fichero que no es ejecutable no arranca: sin versión, sin error.
        let texto = d.fichero("engram-de-texto.exe");
        std::fs::write(&texto, "engram 1.0.0").unwrap();
        assert_eq!(version_del_ejecutable(&texto), None);
        assert_eq!(arranca(&texto), None);
    }
}
