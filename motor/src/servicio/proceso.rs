//! Adaptador fino del lanzado con tope al tipo del servicio (el `_run` de `base.js`, que usaba
//! `spawnSync` con `timeout`): la regla de lanzar, esperar y matar es de [`crate::proceso`]; aquí
//! solo se traduce su [`Resultado`](crate::proceso::Resultado) a una [`Ejecucion`] y se pone el
//! texto propio del tope vencido.
//!
//! Puerta pública: [`lanzar`], [`TOPE`].

use super::sistema::Ejecucion;
use crate::proceso::{self, Desenlace};
use std::path::Path;
use std::time::Duration;

/// Tiempo máximo por programa (Node: 30 s).
pub const TOPE: Duration = Duration::from_secs(30);

/// Lanza `programa` con `args` en `directorio` y espera su final hasta `tope`. Nunca falla: lo que
/// no se pudo hacer queda descrito en la [`Ejecucion`] (`no_encontrado` si el programa o el
/// directorio no existen, como el `ENOENT` de Node).
pub fn lanzar(
    programa: &str,
    args: &[String],
    directorio: Option<&Path>,
    tope: Duration,
) -> Ejecucion {
    let r = proceso::lanzar(programa, args, directorio, tope);
    let (status, stderr) = match r.desenlace {
        Desenlace::Termino(codigo) => (codigo, r.stderr),
        Desenlace::NoEncontrado | Desenlace::Fallo => (None, r.stderr),
        // Texto propio (D-5): el de Node era el de V8.
        Desenlace::Vencio => (
            None,
            format!(
                "{programa}: sin respuesta tras {} s, se ha cancelado",
                tope.as_secs()
            ),
        ),
    };
    Ejecucion {
        status,
        stdout: r.stdout,
        stderr,
        no_encontrado: r.desenlace == Desenlace::NoEncontrado,
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use std::time::Instant;

    fn directorio() -> std::path::PathBuf {
        std::env::temp_dir()
    }

    /// Programa que existe en todos los sistemas de prueba: el propio ejecutable de la prueba con
    /// una opción que no hace nada peligroso.
    fn yo() -> String {
        std::env::current_exe()
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn un_programa_ausente_se_marca_como_no_encontrado() {
        // Ruta absoluta y no un nombre suelto: con un nombre, `execvp` recorre el PATH y, si UN
        // directorio de éste no se puede atravesar (típico de WSL, que hereda el PATH de Windows
        // con carpetas de otros usuarios), devuelve EACCES en vez de ENOENT aunque el programa no
        // exista en ninguna parte. Esa variante es del entorno, no de `lanzar`.
        let ausente = directorio().join("este-programa-no-existe-engram");
        let r = lanzar(&ausente.to_string_lossy(), &[], Some(&directorio()), TOPE);
        assert!(r.no_encontrado, "{r:?}");
        assert!(!r.ok());
        assert_eq!(r.status, None);
    }

    #[test]
    fn recoge_codigo_y_salidas() {
        // La propia prueba con un filtro que no casa nada sale con 0 y escribe en stdout.
        let r = lanzar(
            &yo(),
            &["--list".to_string(), "--format=terse".to_string()],
            Some(&directorio()),
            TOPE,
        );
        assert!(r.ok(), "{r:?}");
        assert!(!r.no_encontrado);
    }

    #[test]
    fn un_programa_que_no_termina_se_cancela_con_el_texto_propio() {
        let (programa, args) = if cfg!(windows) {
            ("ping", vec!["-n", "10", "127.0.0.1"])
        } else {
            ("sleep", vec!["10"])
        };
        let args: Vec<String> = args.into_iter().map(String::from).collect();
        let t = Instant::now();
        let r = lanzar(
            programa,
            &args,
            Some(&directorio()),
            Duration::from_millis(300),
        );
        assert!(t.elapsed() < Duration::from_secs(5), "no cortó a tiempo");
        assert_eq!(r.status, None);
        assert!(!r.ok());
        assert!(r.stderr.contains("se ha cancelado"), "{r:?}");
    }

    #[test]
    fn el_directorio_inexistente_cuenta_como_no_encontrado_igual_que_node() {
        let r = lanzar(
            &yo(),
            &[],
            Some(&directorio().join("no-existe-engram-xyz")),
            TOPE,
        );
        assert!(r.no_encontrado);
    }
}
