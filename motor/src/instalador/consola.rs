//! Salida de texto del instalador: iconos por nivel y cabeceras de sección.
//!
//! El formato es EXACTAMENTE el de `bin/init-engram.js` (`log` y `section`): quien automatiza la
//! instalación (la extensión de VS Code, el actualizador) lee esa salida, y el arnés diferencial
//! la compara con la de Node carácter a carácter. Los fallos de escritura (tubería cerrada) se
//! ignoran a propósito: un instalador que muere por no poder imprimir dejaría el cableado a medias.
//!
//! Puerta pública: [`Consola`], [`Nivel`].

use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;

/// Nivel de un mensaje (su icono).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nivel {
    /// Información.
    Info,
    /// Paso hecho.
    Exito,
    /// Aviso.
    Aviso,
    /// Error.
    Error,
    /// Cabecera de un paso o acción.
    Paso,
    /// Detalle de una acción del plan.
    Plan,
}

impl Nivel {
    /// Icono del nivel, tal cual lo imprime Node (los símbolos llevan su selector de variación).
    fn icono(self) -> &'static str {
        match self {
            Nivel::Info => "  \u{2139}\u{FE0F}",
            Nivel::Exito => "\u{2705}",
            Nivel::Aviso => "\u{26A0}\u{FE0F}",
            Nivel::Error => "\u{274C}",
            Nivel::Paso => "\u{25B6}\u{FE0F}",
            Nivel::Plan => "  \u{B7}",
        }
    }
}

/// Búfer compartido para capturar la salida en las pruebas y en el arnés.
#[derive(Clone, Default)]
pub struct Memoria(Rc<RefCell<Vec<u8>>>);

impl Memoria {
    /// Lo escrito hasta ahora, como texto.
    pub fn texto(&self) -> String {
        String::from_utf8_lossy(&self.0.borrow()).into_owned()
    }
}

impl Write for Memoria {
    fn write(&mut self, datos: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(datos);
        Ok(datos.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Destino de los mensajes.
pub struct Consola {
    destino: Box<dyn Write>,
}

impl Consola {
    /// Consola sobre un destino cualquiera.
    pub fn nueva(destino: Box<dyn Write>) -> Self {
        Self { destino }
    }

    /// Consola sobre la salida estándar.
    pub fn estandar() -> Self {
        Self::nueva(Box::new(std::io::stdout()))
    }

    /// Consola sobre un búfer en memoria, y el asa para leerlo.
    pub fn en_memoria() -> (Self, Memoria) {
        let memoria = Memoria::default();
        (Self::nueva(Box::new(memoria.clone())), memoria)
    }

    /// `console.log(texto)`: el texto y un salto de línea.
    pub fn linea(&mut self, texto: &str) {
        let _ = writeln!(self.destino, "{texto}");
    }

    /// Texto SIN salto de línea (la pregunta de una entrada interactiva).
    pub fn pregunta(&mut self, texto: &str) {
        let _ = write!(self.destino, "{texto}");
        let _ = self.destino.flush();
    }

    /// `log(msg, nivel)`: icono, un espacio y el mensaje.
    pub fn log(&mut self, nivel: Nivel, mensaje: &str) {
        self.linea(&format!("{} {mensaje}", nivel.icono()));
    }

    /// Cabecera de sección: línea en blanco, 64 `═`, título, 64 `═` y línea en blanco.
    pub fn seccion(&mut self, titulo: &str) {
        let barra = "═".repeat(64);
        self.linea(&format!("\n{barra}"));
        self.linea(&format!("  {titulo}"));
        self.linea(&format!("{barra}\n"));
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn formato_de_node() {
        let (mut c, memoria) = Consola::en_memoria();
        c.log(Nivel::Exito, "hecho");
        c.log(Nivel::Plan, "detalle");
        c.log(Nivel::Aviso, "ojo");
        c.seccion("Paso");
        let t = memoria.texto();
        assert!(t.starts_with("\u{2705} hecho\n  \u{B7} detalle\n\u{26A0}\u{FE0F} ojo\n"));
        assert!(t.ends_with(
            "  Paso\n════════════════════════════════════════════════════════════════\n\n"
        ));
    }
}
