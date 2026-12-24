//! Lo que una orden del servicio le cuenta al usuario, como datos y no como texto ya pintado.
//!
//! Node escribía en `process.stdout` desde dentro de cada operación; aquí cada operación emite
//! [`Mensaje`] por un [`Emisor`] y la consola los pinta (con o sin color). Así las pruebas ven el
//! texto exacto sin capturar la salida del proceso, y los mensajes salen a medida que ocurren
//! (si una operación falla a medias, lo ya dicho ya se dijo, como en Node).
//!
//! Puerta pública: [`Nivel`], [`Mensaje`], [`Emisor`].

use crate::colores::Paleta;

/// Qué clase de línea es.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nivel {
    /// Hecho: `✓` en verde.
    Exito,
    /// Hecho con reservas o no hacía falta: `⚠` en amarillo.
    Aviso,
    /// Nota secundaria: atenuada y con dos espacios de sangría.
    Detalle,
}

/// Una línea de salida de una operación.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mensaje {
    /// Clase.
    pub nivel: Nivel,
    /// Texto sin marca ni sangría.
    pub texto: String,
}

/// Por dónde salen los mensajes de una operación.
pub type Emisor<'a> = &'a mut dyn FnMut(Mensaje);

impl Mensaje {
    /// Mensaje de éxito.
    pub fn exito(texto: impl Into<String>) -> Self {
        Self {
            nivel: Nivel::Exito,
            texto: texto.into(),
        }
    }

    /// Mensaje de aviso.
    pub fn aviso(texto: impl Into<String>) -> Self {
        Self {
            nivel: Nivel::Aviso,
            texto: texto.into(),
        }
    }

    /// Nota secundaria.
    pub fn detalle(texto: impl Into<String>) -> Self {
        Self {
            nivel: Nivel::Detalle,
            texto: texto.into(),
        }
    }

    /// El único texto de «se ha quitado el arranque automático».
    pub fn arranque_retirado() -> Self {
        Self::exito("se ha quitado el arranque automático de Engram: ya no hace falta, porque arranca solo cuando un cliente lo usa.")
    }

    /// La línea tal como la imprimía Node (`✓ ...`, `⚠ ...` o `  ...` atenuado), con su salto.
    pub fn pintar(&self, p: &Paleta) -> String {
        match self.nivel {
            Nivel::Exito => format!("{}✓{} {}\n", p.green, p.reset, self.texto),
            Nivel::Aviso => format!("{}⚠{} {}\n", p.yellow, p.reset, self.texto),
            Nivel::Detalle => format!("{}  {}{}\n", p.dim, self.texto, p.reset),
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn pintar_sin_color_es_el_texto_de_node() {
        let p = Paleta::SIN_COLOR;
        assert_eq!(Mensaje::exito("hecho").pintar(&p), "✓ hecho\n");
        assert_eq!(Mensaje::aviso("ojo").pintar(&p), "⚠ ojo\n");
        assert_eq!(Mensaje::detalle("nota").pintar(&p), "  nota\n");
    }

    #[test]
    fn pintar_con_color_envuelve_como_colors_js() {
        let p = Paleta::CON_COLOR;
        assert_eq!(Mensaje::exito("x").pintar(&p), "\x1b[32m✓\x1b[0m x\n");
        assert_eq!(Mensaje::detalle("x").pintar(&p), "\x1b[2m  x\x1b[0m\n");
    }
}
