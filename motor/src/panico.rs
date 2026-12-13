//! Dueño de cómo se captura un pánico y de cómo se lee su causa.
//!
//! Los hilos de trabajo del demonio (conexiones, aceptadores, descarga...) capturan el pánico en su
//! cima (rust.md B.6). Esa captura y el texto de su causa estaban repetidos en tres sitios; vive aquí
//! una vez para que todos los hilos registren lo mismo y de la misma manera.
//!
//! Puerta pública: [`capturar`], [`mensaje`].

use std::any::Any;
use std::panic::{catch_unwind, AssertUnwindSafe};

/// Texto de la causa de un pánico (`&str` o `String`, que es lo que lleva `panic!`).
pub fn mensaje(causa: &(dyn Any + Send)) -> String {
    causa
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| causa.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "causa desconocida".to_string())
}

/// Ejecuta `f` y devuelve su resultado, o el texto del pánico si lo hubo.
///
/// `AssertUnwindSafe` es correcto aquí por construcción: el llamante descarta lo que `f` tocaba a
/// medias o lo comparte solo tras cerrojos que ignoran el veneno ([`crate::sincro::bloquear`]).
///
/// # Errors
///
/// El texto del pánico si `f` entró en pánico.
pub fn capturar<R>(f: impl FnOnce() -> R) -> Result<R, String> {
    catch_unwind(AssertUnwindSafe(f)).map_err(|causa| mensaje(causa.as_ref()))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn mensaje_de_str_de_string_y_de_otra_cosa() {
        let a: Box<dyn Any + Send> = Box::new("literal");
        let b: Box<dyn Any + Send> = Box::new(String::from("formateado"));
        let c: Box<dyn Any + Send> = Box::new(42u8);
        assert_eq!(mensaje(a.as_ref()), "literal");
        assert_eq!(mensaje(b.as_ref()), "formateado");
        assert_eq!(mensaje(c.as_ref()), "causa desconocida");
    }

    #[test]
    fn capturar_devuelve_el_valor_o_la_causa() {
        assert_eq!(capturar(|| 7), Ok(7));
        let previo = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let r: Result<(), String> = capturar(|| std::panic::panic_any("fallo inducido"));
        std::panic::set_hook(previo);
        assert_eq!(r, Err("fallo inducido".to_string()));
    }
}
