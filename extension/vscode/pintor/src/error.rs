//! Dueño del vocabulario de errores del pintor.
//!
//! Cada error lleva un CÓDIGO estable (lo que lee JS para decidir, p. ej. caer al pintor 2D) y un
//! texto en español para la línea discreta de la vista o la consola. La conversión a `Error` de JS
//! vive en la puerta de wasm; aquí no hay nada del navegador, para poder probarlo en nativo.

use std::fmt;

/// Todo lo que puede salir mal en el pintor. Ninguna variante es un pánico: todas vuelven a JS.
#[derive(Debug, Clone, PartialEq)]
pub enum ErrorPintor {
    /// El navegador no expone `navigator.gpu` (sin WebGPU). JS cae al pintor 2D.
    SinWebGpu,
    /// `requestAdapter` no dio adaptador (sin GPU utilizable o lista negra del navegador).
    SinAdaptador(String),
    /// El adaptador no concedió dispositivo con los límites pedidos.
    SinDispositivo(String),
    /// No se pudo crear o configurar la superficie del lienzo.
    Superficie(String),
    /// El dispositivo se perdió (controlador reiniciado, GPU retirada, `liberar`). Hay que caer al 2D.
    DispositivoPerdido,
    /// La superficie del lienzo se perdió; el fotograma no se pintó.
    SuperficiePerdida,
    /// Un dato recibido de JS no es válido. `campo` es el argumento; `detalle`, qué le pasa.
    DatoInvalido {
        /// Argumento de la puerta que falla.
        campo: &'static str,
        /// Qué le pasa, con la cifra que lo demuestra.
        detalle: String,
    },
    /// Se supera un tope (nodos, pares, lado del lienzo...).
    TopeSuperado {
        /// Qué se ha pasado del tope.
        que: &'static str,
        /// Tope admitido.
        tope: usize,
        /// Lo recibido.
        recibido: usize,
    },
    /// Falta un paso previo (p. ej. pintar sin haber fijado los colores).
    FaltaDato(&'static str),
}

impl ErrorPintor {
    /// Código estable para JS (`Error.name`). Es contrato: no se renombra sin cambiar la vista.
    pub fn codigo(&self) -> &'static str {
        match self {
            Self::SinWebGpu => "SinWebGpu",
            Self::SinAdaptador(_) => "SinAdaptador",
            Self::SinDispositivo(_) => "SinDispositivo",
            Self::Superficie(_) => "Superficie",
            Self::DispositivoPerdido => "DispositivoPerdido",
            Self::SuperficiePerdida => "SuperficiePerdida",
            Self::DatoInvalido { .. } => "DatoInvalido",
            Self::TopeSuperado { .. } => "TopeSuperado",
            Self::FaltaDato(_) => "FaltaDato",
        }
    }

    /// Atajo para construir un [`ErrorPintor::DatoInvalido`].
    pub fn dato(campo: &'static str, detalle: impl Into<String>) -> Self {
        Self::DatoInvalido {
            campo,
            detalle: detalle.into(),
        }
    }
}

impl fmt::Display for ErrorPintor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SinWebGpu => write!(f, "el navegador no ofrece WebGPU (navigator.gpu)"),
            Self::SinAdaptador(m) => write!(f, "sin adaptador de GPU: {m}"),
            Self::SinDispositivo(m) => write!(f, "el adaptador no dio dispositivo: {m}"),
            Self::Superficie(m) => write!(f, "superficie del lienzo: {m}"),
            Self::DispositivoPerdido => write!(f, "se perdió el dispositivo de GPU"),
            Self::SuperficiePerdida => write!(f, "se perdió la superficie del lienzo"),
            Self::DatoInvalido { campo, detalle } => {
                write!(f, "dato no válido en «{campo}»: {detalle}")
            }
            Self::TopeSuperado {
                que,
                tope,
                recibido,
            } => {
                write!(f, "{que}: {recibido} supera el tope de {tope}")
            }
            Self::FaltaDato(que) => write!(f, "falta {que}"),
        }
    }
}

impl std::error::Error for ErrorPintor {}

/// Resultado del pintor.
pub type Resultado<T> = Result<T, ErrorPintor>;

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn cada_variante_tiene_codigo_y_texto() {
        let todas = [
            ErrorPintor::SinWebGpu,
            ErrorPintor::SinAdaptador("x".into()),
            ErrorPintor::SinDispositivo("x".into()),
            ErrorPintor::Superficie("x".into()),
            ErrorPintor::DispositivoPerdido,
            ErrorPintor::SuperficiePerdida,
            ErrorPintor::dato("xs", "NaN en 3"),
            ErrorPintor::TopeSuperado {
                que: "nodos",
                tope: 1,
                recibido: 2,
            },
            ErrorPintor::FaltaDato("colores"),
        ];
        let mut codigos: Vec<&str> = todas.iter().map(ErrorPintor::codigo).collect();
        codigos.sort_unstable();
        codigos.dedup();
        assert_eq!(codigos.len(), todas.len(), "códigos repetidos");
        for e in &todas {
            assert!(!e.to_string().is_empty());
        }
    }
}
