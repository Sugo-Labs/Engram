//! Identificadores de los algoritmos de `cifra` para los mensajes propios.
//!
//! Decisión del dueño: todo formato propio lleva el algoritmo identificado en cada mensaje, para
//! poder cambiarlo el día que haga falta sin ambigüedad (un receptor que lee un identificador que
//! no conoce rechaza el mensaje en vez de interpretarlo con el algoritmo de hoy). Los nombres son
//! frontera externa en texto, así que tienen aquí su único dueño (regla A.7). Los formatos AJENOS
//! (JWT, PEM/DER) llevan su propio identificador (`alg`, OID) y lo traduce su módulo.
//!
//! Puerta pública: [`Algoritmo`].

/// Algoritmo criptográfico de un mensaje propio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Algoritmo {
    /// Firmas Ed25519 puras (RFC 8032).
    Ed25519,
    /// Acuerdo de claves X25519 (RFC 7748).
    X25519,
    /// Cifrado autenticado ChaCha20-Poly1305 (RFC 8439).
    ChaCha20Poly1305,
}

impl Algoritmo {
    /// Todos, para recorrerlos (pruebas de ida y vuelta).
    pub const TODOS: [Algoritmo; 3] = [
        Algoritmo::Ed25519,
        Algoritmo::X25519,
        Algoritmo::ChaCha20Poly1305,
    ];

    /// El identificador en texto que viaja en el mensaje.
    pub fn identificador(self) -> &'static str {
        match self {
            Algoritmo::Ed25519 => "Ed25519",
            Algoritmo::X25519 => "X25519",
            Algoritmo::ChaCha20Poly1305 => "ChaCha20-Poly1305",
        }
    }

    /// El algoritmo de un identificador recibido; `None` si no se conoce (y el mensaje se rechaza).
    /// Exacto: ni mayúsculas ni espacios distintos.
    pub fn desde_identificador(texto: &str) -> Option<Algoritmo> {
        Algoritmo::TODOS
            .into_iter()
            .find(|a| a.identificador() == texto)
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn ida_y_vuelta_y_exactitud() {
        for a in Algoritmo::TODOS {
            assert_eq!(Algoritmo::desde_identificador(a.identificador()), Some(a));
        }
        assert_eq!(Algoritmo::desde_identificador("ed25519"), None);
        assert_eq!(Algoritmo::desde_identificador(" Ed25519"), None);
        assert_eq!(Algoritmo::desde_identificador(""), None);
    }
}
