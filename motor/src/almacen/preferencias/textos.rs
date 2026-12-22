//! Textos validados que entran por un plan o una revisión: [`Trigger`], [`Leccion`], [`Motivo`] y
//! [`Resumen`]. Un tipo por campo para que no se puedan cruzar (regla A.3), con una sola regla
//! común ([`validar`]): no vacío tras recortar espacios y dentro de su tope en caracteres. El texto
//! se guarda TAL CUAL, sin recortar: recortar es para decidir si está vacío, no para reescribir lo
//! que el usuario o el modelo escribió.
//!
//! Lo ya guardado no pasa por aquí: una preferencia antigua con un `trigger` más largo que el tope
//! sigue siendo legible; el tope rige para lo que se escribe a partir de un plan.
//!
//! Puerta pública: [`Trigger`], [`Leccion`], [`Motivo`], [`Resumen`], [`TRIGGER_MAX`],
//! [`MOTIVO_MAX`], [`RESUMEN_MAX`], [`CUANDO_PALABRAS_AVISO`], [`CUERPO_AVISO`], [`palabras`] y
//! [`medida_del_cuerpo`].

use super::{error, TOPE_DE_CAPA};
use crate::error::{ErrorAlmacen, MotivoPreferencias};

/// Tope del `trigger` de una preferencia escrita por un plan, en caracteres.
pub const TRIGGER_MAX: usize = 300;
/// Palabras de un «Cuándo» a partir de las cuales la propuesta avisa (no rechaza).
pub const CUANDO_PALABRAS_AVISO: usize = 25;
/// Caracteres de un cuerpo ([`medida_del_cuerpo`]) a partir de los cuales la propuesta avisa.
pub const CUERPO_AVISO: usize = 900;
/// Tope del `motivo` de una operación, en caracteres.
pub const MOTIVO_MAX: usize = 500;
/// Tope del resumen de una revisión, en caracteres.
pub const RESUMEN_MAX: usize = 500;

/// La regla común: `texto` no queda vacío al recortar espacios y tiene como mucho `maximo`
/// caracteres. Devuelve el detalle de lo que incumple para que cada llamador lo envuelva con su
/// operación y su campo.
pub(super) fn validar(texto: &str, maximo: usize) -> Result<(), String> {
    if texto.trim().is_empty() {
        return Err("está vacío".to_owned());
    }
    let largo = texto.chars().count();
    if largo > maximo {
        return Err(format!("tiene {largo} caracteres y el máximo es {maximo}"));
    }
    Ok(())
}

/// Palabras de un texto (lo separado por espacios o saltos).
pub fn palabras(texto: &str) -> usize {
    texto.split_whitespace().count()
}

/// Caracteres del cuerpo de una preferencia: «Cuándo», regla y «Permitido», sin los ejemplos
/// («Ejemplo:») ni las notas de un cliente («Nota …:»). Cada uno de esos bloques llega hasta una
/// línea en blanco o hasta el siguiente «Permitido:».
pub fn medida_del_cuerpo(trigger: &str, leccion: &str) -> usize {
    let mut aparte = false;
    let regla: Vec<&str> = leccion
        .lines()
        .filter(|l| {
            let l = l.trim_start();
            if l.starts_with("Ejemplo:") || (l.starts_with("Nota ") && l.contains(':')) {
                aparte = true;
            } else if l.is_empty() || l.starts_with("Permitido:") {
                aparte = false;
            }
            !aparte
        })
        .collect();
    trigger.chars().count() + regla.join("\n").trim_end().chars().count()
}

/// Cuándo aplica una preferencia escrita por un plan: de 1 a [`TRIGGER_MAX`] caracteres.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trigger(String);

impl Trigger {
    /// Valida `texto`; el error es el detalle de lo que incumple.
    ///
    /// # Errors
    ///
    /// El detalle si queda vacío al recortarlo o pasa de [`TRIGGER_MAX`] caracteres.
    pub fn nuevo(texto: &str) -> Result<Trigger, String> {
        validar(texto, TRIGGER_MAX).map(|()| Trigger(texto.to_owned()))
    }

    /// El texto.
    pub fn como_texto(&self) -> &str {
        &self.0
    }
}

/// La regla de una preferencia escrita por un plan: no vacía y acotada por [`TOPE_DE_CAPA`] (una
/// lección más larga no cabría en ninguna capa).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leccion(String);

impl Leccion {
    /// Valida `texto`; el error es el detalle de lo que incumple.
    ///
    /// # Errors
    ///
    /// El detalle si queda vacía al recortarla o pasa de [`TOPE_DE_CAPA`] caracteres.
    pub fn nueva(texto: &str) -> Result<Leccion, String> {
        validar(texto, TOPE_DE_CAPA).map(|()| Leccion(texto.to_owned()))
    }

    /// El texto.
    pub fn como_texto(&self) -> &str {
        &self.0
    }
}

/// Por qué se retoca, funde, parte o retira una entrada: de 1 a [`MOTIVO_MAX`] caracteres.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Motivo(String);

impl Motivo {
    /// Valida `texto`; el error es el detalle de lo que incumple.
    ///
    /// # Errors
    ///
    /// El detalle si queda vacío al recortarlo o pasa de [`MOTIVO_MAX`] caracteres.
    pub fn nuevo(texto: &str) -> Result<Motivo, String> {
        validar(texto, MOTIVO_MAX).map(|()| Motivo(texto.to_owned()))
    }

    /// El texto.
    pub fn como_texto(&self) -> &str {
        &self.0
    }
}

/// Resumen de una revisión: de 1 a [`RESUMEN_MAX`] caracteres.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resumen(String);

impl Resumen {
    /// Valida `texto`.
    ///
    /// # Errors
    ///
    /// [`MotivoPreferencias::ResumenInvalido`] si queda vacío al recortarlo o pasa de
    /// [`RESUMEN_MAX`] caracteres.
    pub fn nuevo(texto: &str) -> Result<Resumen, ErrorAlmacen> {
        validar(texto, RESUMEN_MAX)
            .map(|()| Resumen(texto.to_owned()))
            .map_err(|detalle| error(MotivoPreferencias::ResumenInvalido { detalle }))
    }

    /// El texto.
    pub fn como_texto(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn el_cuerpo_no_cuenta_ejemplos_ni_notas() {
        let leccion =
            "Regla.\nPermitido: algo.\nEjemplo: Incorrecto: x\nCorrecto: y\nNota Un Cliente: z";
        assert_eq!(
            medida_del_cuerpo("cuando", leccion),
            "cuandoRegla.\nPermitido: algo.".len()
        );
        assert_eq!(
            medida_del_cuerpo("c", "Ejemplo: x\nPermitido: y"),
            1 + "Permitido: y".len()
        );
        assert_eq!(palabras(" uno  dos\ntres "), 3);
    }
}
