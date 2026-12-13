//! Errores de lectura y escritura de JSON: [`MotivoJson`] y [`ErrorJson`].
//!
//! Familia propia porque es la única con posición en el texto (desplazamiento en bytes) y la
//! comparten todos los módulos que parsean entradas externas.

use std::fmt;

/// Causa concreta de un fallo al leer o escribir JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MotivoJson {
    /// El documento termina antes de cerrar un valor.
    FinInesperado,
    /// Un carácter que no encaja en la gramática en ese punto.
    CaracterInesperado(char),
    /// Número que incumple la gramática de RFC 8259 (ceros a la izquierda, `1.`, `.5`...).
    NumeroInvalido,
    /// Escape de cadena desconocido o `\u` sin cuatro dígitos hexadecimales.
    EscapeInvalido,
    /// Carácter de control (menor que U+0020) sin escapar dentro de una cadena.
    ControlEnCadena,
    /// Anidamiento por encima de [`crate::json::LIMITE_PROFUNDIDAD`].
    ProfundidadExcedida,
    /// Contenido tras el valor raíz.
    DatosTrasValor,
}

/// Fallo de JSON con la posición (desplazamiento en bytes desde el inicio) donde se detectó.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorJson {
    /// Qué falló.
    pub motivo: MotivoJson,
    /// Desplazamiento en bytes sobre el texto de entrada (0 para errores de escritura).
    pub posicion: usize,
}

impl fmt::Display for ErrorJson {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let causa = match &self.motivo {
            MotivoJson::FinInesperado => "fin de documento inesperado".to_string(),
            MotivoJson::CaracterInesperado(c) => format!("carácter inesperado {c:?}"),
            MotivoJson::NumeroInvalido => "número inválido".to_string(),
            MotivoJson::EscapeInvalido => "escape inválido en cadena".to_string(),
            MotivoJson::ControlEnCadena => "carácter de control sin escapar en cadena".to_string(),
            MotivoJson::ProfundidadExcedida => "anidamiento demasiado profundo".to_string(),
            MotivoJson::DatosTrasValor => "datos tras el valor raíz".to_string(),
        };
        write!(f, "JSON inválido en el byte {}: {}", self.posicion, causa)
    }
}

impl std::error::Error for ErrorJson {}
