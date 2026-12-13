//! Resultado de un hook (lo que irá a stdout, a stderr y el código de salida) y su emisión.
//!
//! Por qué un valor y no escribir directamente: el demonio de Rust reutilizará los
//! hooks dentro de su proceso (`hook.event`) y las pruebas de paridad comparan
//! bytes; un hook que devuelve datos sirve a los tres sin tocar el proceso real.
//!
//! Puerta pública: [`Resultado`], [`emitir`].

use crate::json::{escribir, Valor};
use std::io::Write;

/// Lo que un hook entrega al proceso que lo lanzó.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Resultado {
    /// Texto de la salida estándar, byte a byte.
    pub stdout: String,
    /// Texto de la salida de error (avisos propios; no se reproducen los de V8).
    pub stderr: String,
    /// Código de salida del proceso.
    pub codigo: i32,
}

impl Resultado {
    /// JSON compacto SIN salto de línea (el `emitJson` de los hooks de Claude Code).
    ///
    /// Si el valor no se pudiera serializar (profundidad o no finitos, imposibles con
    /// las formas que construyen los hooks) sale `{}`: un hook nunca rompe al cliente.
    pub fn json(valor: &Valor) -> Self {
        Self {
            stdout: escribir(valor).unwrap_or_else(|_| "{}".to_string()),
            ..Self::default()
        }
    }

    /// El objeto vacío `{}`: «no hay nada que inyectar».
    pub fn vacio() -> Self {
        Self {
            stdout: "{}".to_string(),
            ..Self::default()
        }
    }

    /// Salida muda: stdout y stderr vacíos, código 0.
    pub fn muda() -> Self {
        Self::default()
    }

    /// Añade un salto de línea final a stdout (el emisor único de Antigravity).
    pub fn con_salto(mut self) -> Self {
        self.stdout.push('\n');
        self
    }

    /// Añade una línea a stderr (con su salto final).
    pub fn con_aviso(mut self, aviso: &str) -> Self {
        self.stderr.push_str(aviso);
        self.stderr.push('\n');
        self
    }
}

/// Escribe el resultado en los flujos reales del proceso y devuelve el código.
///
/// Los fallos de escritura se ignoran: si el cliente ya cerró el extremo de lectura
/// no hay nadie a quien avisar, y lanzar solo convertiría el cierre en un fallo.
/// Se vuelca stderr antes que stdout, como hacían los guiones de Node al caer en su
/// `catch`.
pub fn emitir(resultado: &Resultado) -> i32 {
    if !resultado.stderr.is_empty() {
        let mut err = std::io::stderr().lock();
        let _ = err.write_all(resultado.stderr.as_bytes());
        let _ = err.flush();
    }
    if !resultado.stdout.is_empty() {
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(resultado.stdout.as_bytes());
        let _ = out.flush();
    }
    resultado.codigo
}
