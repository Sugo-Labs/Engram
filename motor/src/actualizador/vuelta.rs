//! Decisión de la VUELTA ATRÁS respecto a la base de datos (pieza P6; especificación del
//! actualizador, 3.8): dueño ÚNICO de las reglas «¿hace falta copia antes de colocar?» y «al volver
//! al ejecutable anterior, ¿se deja la base, se restaura la copia o se niega?».
//!
//! Por qué existe: un ejecutable se niega a abrir una base de esquema mayor que el suyo
//! (`ErrorAlmacen::EsquemaFuturo`). Si el nuevo migró la base y se vuelve al anterior, este no
//! arranca; la salida es restaurar la copia previa, que pierde lo escrito desde que se hizo. Esa
//! pérdida es aceptable en la vuelta automática (la prueba del nuevo falló con el demonio parado:
//! solo se pierde lo que escribió la propia prueba) y NO lo es en una vuelta manual días después
//! sin que el usuario lo confirme.
//!
//! Funciones PURAS, sin disco: quien llama observa (esquema de la base, esquema máximo del
//! conservado anotado en el diario, si la copia está y casa con su huella) y aplica.
//!
//! Puerta pública: [`decidir`] con [`Modo`], [`Decision`] y [`Negativa`];
//! [`copia_obligatoria`].

use std::fmt;

/// Cómo se pidió la vuelta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modo {
    /// La prueba del nuevo falló y el flujo vuelve solo (demonio parado durante la ventana).
    Automatica,
    /// El usuario la pide (`engram actualizar --volver`), quizá días después y con datos nuevos.
    Manual {
        /// ¿Confirmó expresamente que acepta perder lo escrito desde la copia?
        confirmada: bool,
    },
}

/// Por qué no se vuelve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Negativa {
    /// La base tiene esquema y el diario no sabe cuál abre el anterior (un conservado anotado
    /// antes de P6): no se puede saber si lo abrirá.
    EsquemaDelAnteriorDesconocido,
    /// Hace falta restaurar y no hay copia previa anotada que exista con su huella.
    SinCopiaVerificada,
    /// Vuelta manual que exige restaurar (pierde datos) sin confirmación expresa.
    FaltaConfirmacion,
}

impl fmt::Display for Negativa {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EsquemaDelAnteriorDesconocido => write!(
                f,
                "no consta qué esquema de base abre el ejecutable anterior; no se vuelve a ciegas"
            ),
            Self::SinCopiaVerificada => write!(
                f,
                "la base ya está migrada a un esquema que el ejecutable anterior no abre y no hay \
                 una copia previa verificada que restaurar"
            ),
            Self::FaltaConfirmacion => write!(
                f,
                "volver exige restaurar la copia previa de la base y se perdería todo lo escrito \
                 desde entonces; hace falta confirmarlo expresamente (o quedarse en la versión \
                 actual)"
            ),
        }
    }
}

/// Qué hacer con la base al volver al ejecutable anterior.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// El anterior abre la base tal cual (o no hay base): se vuelve sin tocarla.
    SinTocarBase,
    /// Se restaura la copia previa antes de volver.
    RestaurarCopia,
    /// No se vuelve, por este motivo.
    Negarse(Negativa),
}

/// La decisión de la vuelta. Entradas: el esquema de la base (`None` si no hay base), el esquema
/// máximo que abre el ejecutable conservado (`None` si el diario no lo sabe), si hay una copia
/// previa que existe con su huella anotada, y el modo. Reglas, en este orden:
///
/// | Base | Máximo del anterior | Copia | Modo | Decisión |
/// |---|---|---|---|---|
/// | no hay | cualquiera | cualquiera | cualquiera | sin tocar la base |
/// | `b` | `m` con `b <= m` | cualquiera | cualquiera | sin tocar la base |
/// | hay | desconocido | cualquiera | cualquiera | negarse: esquema del anterior desconocido |
/// | `b > m` | `m` | no | cualquiera | negarse: sin copia verificada |
/// | `b > m` | `m` | sí | automática | restaurar |
/// | `b > m` | `m` | sí | manual sin confirmar | negarse: falta confirmación |
/// | `b > m` | `m` | sí | manual confirmada | restaurar |
///
/// Jamás devuelve «restaurar» sin copia verificada.
pub fn decidir(
    esquema_base: Option<u32>,
    esquema_max: Option<u32>,
    copia_verificada: bool,
    modo: Modo,
) -> Decision {
    let Some(base) = esquema_base else {
        return Decision::SinTocarBase;
    };
    let Some(maximo) = esquema_max else {
        return Decision::Negarse(Negativa::EsquemaDelAnteriorDesconocido);
    };
    if base <= maximo {
        return Decision::SinTocarBase;
    }
    if !copia_verificada {
        return Decision::Negarse(Negativa::SinCopiaVerificada);
    }
    match modo {
        Modo::Automatica | Modo::Manual { confirmada: true } => Decision::RestaurarCopia,
        Modo::Manual { confirmada: false } => Decision::Negarse(Negativa::FaltaConfirmacion),
    }
}

/// ¿Exige colocar el nuevo una copia previa de la base? Sí si el esquema que declara el nuevo es
/// mayor que el máximo que abre el ejecutable que se deja: sin ella, volver sería imposible sin
/// perder la base (especificación 3.8, regla 2).
pub fn copia_obligatoria(esquema_nuevo: u32, esquema_max_actual: u32) -> bool {
    esquema_nuevo > esquema_max_actual
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// La tabla de [`decidir`] contra una transcripción independiente de la especificación,
    /// sobre todas las combinaciones de un dominio que cubre cada frontera (sin base, igual,
    /// menor, mayor y desconocido).
    #[test]
    fn tabla_exhaustiva() {
        let bases = [None, Some(0), Some(1), Some(2), Some(3)];
        let maximos = [None, Some(0), Some(2), Some(3)];
        let modos = [
            Modo::Automatica,
            Modo::Manual { confirmada: false },
            Modo::Manual { confirmada: true },
        ];
        let mut filas = 0;
        for base in bases {
            for maximo in maximos {
                for copia in [false, true] {
                    for modo in modos {
                        let esperado = match (base, maximo) {
                            (None, _) => Decision::SinTocarBase,
                            (Some(_), None) => {
                                Decision::Negarse(Negativa::EsquemaDelAnteriorDesconocido)
                            }
                            (Some(b), Some(m)) if b <= m => Decision::SinTocarBase,
                            _ if !copia => Decision::Negarse(Negativa::SinCopiaVerificada),
                            _ if modo == (Modo::Manual { confirmada: false }) => {
                                Decision::Negarse(Negativa::FaltaConfirmacion)
                            }
                            _ => Decision::RestaurarCopia,
                        };
                        let obtenido = decidir(base, maximo, copia, modo);
                        assert_eq!(obtenido, esperado, "{base:?} {maximo:?} {copia} {modo:?}");
                        if obtenido == Decision::RestaurarCopia {
                            assert!(copia, "jamás restaura sin copia verificada");
                        }
                        filas += 1;
                    }
                }
            }
        }
        assert_eq!(filas, 5 * 4 * 2 * 3);
    }

    #[test]
    fn copia_obligatoria_solo_si_sube() {
        assert!(copia_obligatoria(3, 2));
        assert!(!copia_obligatoria(2, 2));
        assert!(!copia_obligatoria(1, 2));
    }
}
