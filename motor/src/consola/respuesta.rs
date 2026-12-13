//! Cómo se lee una respuesta de sí o no escrita por el usuario. Dueño ÚNICO de la regla.
//!
//! Por qué existe: `engram actualizar`, el instalador (`¿Es correcto?`, `¿Aplicar este plan?`) y la
//! propuesta de traslado de `engram instalar` preguntan sí/no y deben aceptar exactamente lo mismo:
//! si una aceptara «y» y otra no, el mismo usuario recibiría reglas distintas según la orden.
//! Quien pregunta decide qué hacer con una respuesta que no es ni sí ni no (valor por defecto,
//! repetir la pregunta, tomarlo como no); aquí solo se clasifica.
//!
//! Puerta pública: [`Respuesta`], [`interpretar`].

/// Lo que dijo el usuario.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Respuesta {
    /// `s`, `si`, `sí`, `y` o `yes`.
    Si,
    /// `n` o `no`.
    No,
    /// Vacía o cualquier otra cosa.
    Otra,
}

/// Clasifica `texto` sin distinguir mayúsculas ni espacios alrededor.
pub fn interpretar(texto: &str) -> Respuesta {
    match texto.trim().to_lowercase().as_str() {
        "s" | "si" | "sí" | "y" | "yes" => Respuesta::Si,
        "n" | "no" => Respuesta::No,
        _ => Respuesta::Otra,
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn clasifica_sin_mirar_mayusculas_ni_espacios() {
        for si in ["s", "S", "si", "SÍ", " yes ", "Y", "sí\n"] {
            assert_eq!(interpretar(si), Respuesta::Si, "{si:?}");
        }
        for no in ["n", "N", "no", " No\r\n"] {
            assert_eq!(interpretar(no), Respuesta::No, "{no:?}");
        }
        for otra in ["", "  ", "quizá", "ok", "sip", "nope"] {
            assert_eq!(interpretar(otra), Respuesta::Otra, "{otra:?}");
        }
    }
}
