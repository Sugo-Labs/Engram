//! Dueño de las reglas de veredicto del canario: a partir de qué cifra un Gini es preocupante y a
//! partir de qué solape el grafo se lee como redundante o como aportación nueva.
//!
//! Por qué un módulo aparte: el informe pintaba y decidía a la vez, con los mismos literales
//! repetidos en dos ramas (color y lectura) y otra vez en los rótulos de texto, de modo que
//! retocar un umbral exigía acordarse de todos los sitios. Quien necesita un veredicto se lo pide
//! a este módulo; `informe` solo elige el color y compone la línea. Las calibraciones que SÍ
//! vienen del entorno (`ubicuo_pct`, `min_turnos`) no se duplican aquí: su dueño es
//! `concentracion::Calibracion`.
//!
//! Puerta pública: [`NivelGini`], [`sin_firma_de_crowding`], [`LecturaSolape`],
//! [`rotulo_umbrales_solape`].

/// Gini a partir del cual la inyección se considera concentrada (crowding).
pub const GINI_CROWDING: f64 = 0.5;

/// Gini a partir del cual la inyección merece atención; por debajo se considera baja.
pub const GINI_ATENCION: f64 = 0.3;

/// Tasa de solape con el top-K primario por encima (o igual) de la cual los vecinos del grafo
/// son redundantes: el ranking ya los traía.
pub const SOLAPE_REDUNDANTE: f64 = 0.70;

/// Tasa de solape por debajo (o igual) de la cual el grafo aporta señal nueva.
pub const SOLAPE_APORTA: f64 = 0.40;

/// Lectura de un Gini de frecuencia de inyección.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NivelGini {
    /// Reparto sano.
    Bajo,
    /// Empieza a concentrarse.
    Atencion,
    /// Crowding: pocos ids acaparan las inyecciones.
    Crowding,
}

impl NivelGini {
    /// Clasifica un Gini (ya redondeado como lo muestra el informe). Un `NaN` cae en `Bajo`,
    /// como el `else` del porte original.
    pub fn de(gini: f64) -> NivelGini {
        if gini >= GINI_CROWDING {
            NivelGini::Crowding
        } else if gini >= GINI_ATENCION {
            NivelGini::Atencion
        } else {
            NivelGini::Bajo
        }
    }
}

/// `true` si no hay firma de crowding: ningún id ubicuo y Gini por debajo del umbral de atención.
/// Compara con `<` y no con `NivelGini::Bajo` para que un `NaN` NO se lea como «sin firma», que
/// es lo que hacía el informe de Node.
pub fn sin_firma_de_crowding(gini: f64, ubicuos: usize) -> bool {
    ubicuos == 0 && gini < GINI_ATENCION
}

/// Lectura de la tasa de solape de un canal de expansión con el top-K primario.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LecturaSolape {
    /// El ranking primario ya traía esos vecinos: el grafo aún no aporta.
    Redundante,
    /// El grafo alcanza vecinos que el ranking entierra.
    AportaSenal,
    /// Ni una cosa ni otra: seguir acumulando.
    Intermedia,
}

impl LecturaSolape {
    /// Clasifica una tasa en `[0, 1]`. Un `NaN` (canal sin medidos) cae en `Intermedia`.
    pub fn de(tasa: f64) -> LecturaSolape {
        if tasa >= SOLAPE_REDUNDANTE {
            LecturaSolape::Redundante
        } else if tasa <= SOLAPE_APORTA {
            LecturaSolape::AportaSenal
        } else {
            LecturaSolape::Intermedia
        }
    }

    /// Frase de veredicto que enseña el informe.
    pub fn texto(self) -> &'static str {
        match self {
            LecturaSolape::Redundante => {
                "REDUNDANTE a esta escala: el ranking primario ya los traía → el grafo aún no aporta."
            }
            LecturaSolape::AportaSenal => {
                "APORTA SEÑAL NUEVA: el grafo alcanza vecinos que el ranking entierra."
            }
            LecturaSolape::Intermedia => "zona intermedia: seguir acumulando antes de concluir.",
        }
    }
}

/// Rótulo de los umbrales de solape (`>70% redundante · <40% aporta`), derivado de las constantes
/// para que el texto no pueda discrepar de la regla.
pub fn rotulo_umbrales_solape() -> String {
    format!(
        ">{:.0}% redundante · <{:.0}% aporta",
        SOLAPE_REDUNDANTE * 100.0,
        SOLAPE_APORTA * 100.0
    )
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn el_gini_se_clasifica_en_los_umbrales() {
        assert_eq!(NivelGini::de(0.29), NivelGini::Bajo);
        assert_eq!(NivelGini::de(0.3), NivelGini::Atencion);
        assert_eq!(NivelGini::de(0.5), NivelGini::Crowding);
        assert_eq!(NivelGini::de(f64::NAN), NivelGini::Bajo);
    }

    #[test]
    fn sin_firma_exige_ningun_ubicuo_y_gini_bajo() {
        assert!(sin_firma_de_crowding(0.1, 0));
        assert!(!sin_firma_de_crowding(0.3, 0));
        assert!(!sin_firma_de_crowding(0.1, 1));
        assert!(!sin_firma_de_crowding(f64::NAN, 0));
    }

    #[test]
    fn el_solape_se_lee_en_los_umbrales() {
        assert_eq!(LecturaSolape::de(0.70), LecturaSolape::Redundante);
        assert_eq!(LecturaSolape::de(0.40), LecturaSolape::AportaSenal);
        assert_eq!(LecturaSolape::de(0.55), LecturaSolape::Intermedia);
        assert_eq!(LecturaSolape::de(f64::NAN), LecturaSolape::Intermedia);
    }

    #[test]
    fn el_rotulo_conserva_el_texto_de_node() {
        assert_eq!(rotulo_umbrales_solape(), ">70% redundante · <40% aporta");
    }
}
