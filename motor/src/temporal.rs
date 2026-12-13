//! Carpeta temporal del sistema, calculada como `os.tmpdir()` de Node.
//!
//! Por qué no `std::env::temp_dir`: los cerrojos y buzones de los hooks viven en la
//! carpeta que Node eligiría, y en Windows `std` consulta `TMP`, `TEMP` y
//! `USERPROFILE` (en ese orden) mientras Node consulta `TEMP`, `TMP` y el directorio
//! del sistema. Con las dos variables distintas, un hook de Rust y otro de Node
//! escribirían en carpetas diferentes y no compartirían cerrojo. Además el cálculo
//! sale de la [`Config`] y no del entorno global, de modo que las pruebas y el arnés
//! de paridad lo redirigen sin tocar el proceso.
//!
//! Puerta pública: [`directorio_temporal`].

use crate::compat_js::a_minusculas;
use crate::config::Config;
use crate::tuberia::Plataforma;

/// `os.tmpdir()` de Node: cadena sin barra final (salvo raíces).
///
/// POSIX: primer valor NO vacío de `TMPDIR`, `TMP`, `TEMP`; si no, `/tmp`.
/// Windows: primer valor no vacío de `TEMP`, `TMP`; si no, `<SystemRoot|windir>\temp`.
/// Los nombres de variable en Windows no distinguen mayúsculas (como `process.env`).
/// Si ni `SystemRoot` ni `windir` existen, Node concatena el texto `undefined`
/// (`undefined\temp`); se reproduce tal cual porque solo ocurre en un entorno roto y
/// lo que importa es que ambos binarios elijan la misma carpeta.
pub fn directorio_temporal(config: &Config, plataforma: Plataforma) -> String {
    match plataforma {
        Plataforma::Posix => {
            let mut t = ["TMPDIR", "TMP", "TEMP"]
                .iter()
                .filter_map(|k| config.texto(k))
                .find(|v| !v.is_empty())
                .unwrap_or("/tmp")
                .to_string();
            if t.len() > 1 && t.ends_with('/') {
                t.pop();
            }
            t
        }
        Plataforma::Windows => {
            let variable = |nombre: &str| {
                let minuscula = a_minusculas(nombre);
                config
                    .variables()
                    .find(|(k, v)| !v.is_empty() && a_minusculas(k) == minuscula)
                    .map(|(_, v)| v.to_string())
            };
            let mut t = variable("TEMP")
                .or_else(|| variable("TMP"))
                .unwrap_or_else(|| {
                    let raiz = variable("SystemRoot")
                        .or_else(|| variable("windir"))
                        .unwrap_or_else(|| "undefined".to_string());
                    format!("{raiz}\\temp")
                });
            if t.len() > 1 && t.ends_with('\\') && !t.ends_with(":\\") {
                t.pop();
            }
            t
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn cfg(pares: &[(&str, &str)]) -> Config {
        Config::desde_pares(pares.iter().map(|(k, v)| (k.to_string(), v.to_string())))
    }

    #[test]
    fn posix_orden_y_barra_final() {
        let p = Plataforma::Posix;
        assert_eq!(directorio_temporal(&cfg(&[]), p), "/tmp");
        assert_eq!(directorio_temporal(&cfg(&[("TMPDIR", "")]), p), "/tmp");
        assert_eq!(
            directorio_temporal(&cfg(&[("TEMP", "/c"), ("TMP", "/b")]), p),
            "/b"
        );
        assert_eq!(directorio_temporal(&cfg(&[("TMPDIR", "/a/")]), p), "/a");
        assert_eq!(directorio_temporal(&cfg(&[("TMPDIR", "/")]), p), "/");
    }

    #[test]
    fn windows_orden_y_raices() {
        let w = Plataforma::Windows;
        assert_eq!(
            directorio_temporal(&cfg(&[("SystemRoot", r"C:\Windows")]), w),
            r"C:\Windows\temp"
        );
        assert_eq!(
            directorio_temporal(&cfg(&[("TMP", r"D:\b"), ("Temp", r"D:\a\")]), w),
            r"D:\a"
        );
        assert_eq!(directorio_temporal(&cfg(&[("TEMP", r"D:\")]), w), r"D:\");
        assert_eq!(directorio_temporal(&cfg(&[]), w), r"undefined\temp");
    }
}
