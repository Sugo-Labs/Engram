//! Los pasos elementales con los que se muta `bin/` y su ejecutor: el ÚNICO sitio que renombra o
//! enlaza en `bin/`. Colocar, volver y recuperar son listas de pasos (datos) que este ejecutor
//! aplica en orden; así un corte deja siempre un prefijo de la lista, y las pruebas pueden
//! cortar tras cada paso.
//!
//! Cada paso es idempotente y está GUARDADO por la huella del fichero que mueve:
//! - `Renombrar{de, a, huella}`: si `de` tiene esa huella, se renombra; si no, y `a` ya la tiene,
//!   el paso ya estaba hecho y no hace nada; en otro caso es [`ErrorIntercambio::Inconsistente`]
//!   y no se toca nada. Nunca se renombra un fichero que no es el que el plan cree.
//! - `Enlazar{de, a, huella}`: lo mismo con un enlace duro.
//! - `Anotar(fase)`: anotar la fase en la que ya está el diario no hace nada.
//!
//! Por eso aplicar el mismo plan dos veces deja lo mismo que aplicarlo una.
//!
//! Estrategias de sustitución (sondeo P0, medido en Windows; POSIX deducido de una pasada en
//! Linux):
//! - `Estrategia::Apartar` (Windows): sustituir encima de un `.exe` en uso falla SIEMPRE
//!   (código 5), pero renombrarlo funciona aunque esté vivo; así que el actual se aparta y el
//!   nuevo ocupa su nombre. Entre los dos renombrados NO hay ejecutable: lo cubre el diario.
//! - `Estrategia::Enlazar` (POSIX): sin hueco. El actual se conserva con un enlace duro y el
//!   nuevo se renombra encima (el renombrado sustituye el destino de una vez); los procesos vivos
//!   siguen con su imagen.
//!
//! Nunca se copia encima de un ejecutable (en uso da «Text file busy» o código 32): lo nuevo
//! siempre entra por renombrado desde la misma carpeta.
//!
//! Puerta pública: [`Paso`].

use super::nombres::{Bin, Fichero};
use super::ErrorIntercambio;
use crate::actualizador::diario::{Diario, Fase, Operacion};
use crate::cifra::Huella;
use crate::escritura_atomica::sincronizar_directorio_de;
use std::io;
use std::path::Path;
use std::time::Duration;

/// Intentos de un renombrado o enlace ante un rechazo que puede ser transitorio (un antivirus
/// que retiene el fichero recién escrito). El sondeo P0 midió cero transitorios en 150 ciclos:
/// el reintento es corto y acotado (20 + 40 + 80 ms como mucho), no una espera larga.
const INTENTOS: u32 = 4;
const PAUSA_INICIAL: Duration = Duration::from_millis(20);

/// Violación de uso compartido de Windows (`ERROR_SHARING_VIOLATION`).
const ERROR_USO_COMPARTIDO: i32 = 32;

/// Un paso elemental sobre `bin/` o sobre el diario.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paso {
    /// Pasar el diario a esa fase (antes de la acción que anuncia).
    Anotar(Fase),
    /// Enlace duro de `de` en `a`, si `de` tiene `huella`.
    Enlazar {
        /// Origen.
        de: Fichero,
        /// Nombre nuevo.
        a: Fichero,
        /// Huella que debe tener el fichero.
        huella: Huella,
    },
    /// Renombrar `de` a `a` (sustituyendo `a` si existe), si `de` tiene `huella`.
    Renombrar {
        /// Origen.
        de: Fichero,
        /// Destino.
        a: Fichero,
        /// Huella que debe tener el fichero.
        huella: Huella,
    },
}

/// El paso en palabras para el usuario (sale en «la carpeta no está como esperaba el paso …»),
/// no el volcado de depuración del `enum`.
impl std::fmt::Display for Paso {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Anotar(fase) => write!(f, "anotar la fase «{}» en el diario", fase.nombre()),
            Self::Enlazar { de, a, .. } => write!(f, "enlazar «{de}» como «{a}»"),
            Self::Renombrar { de, a, .. } => write!(f, "renombrar «{de}» a «{a}»"),
        }
    }
}

/// Cómo se sustituye el ejecutable en esta plataforma (ver la cabecera).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Estrategia {
    /// Apartar el actual con otro nombre y renombrar el nuevo al suyo.
    Apartar,
    /// Enlace duro del actual al conservado y renombrado del nuevo encima.
    Enlazar,
}

impl Estrategia {
    /// La de esta plataforma.
    pub(crate) const DE_LA_PLATAFORMA: Estrategia = if cfg!(windows) {
        Estrategia::Apartar
    } else {
        Estrategia::Enlazar
    };
}

/// Pasos para conservar el anterior y colocar el nuevo de `op`. `previo` es la huella de un
/// conservado de la misma versión que el anterior que ya estuviera en `bin/` (de otra pasada):
/// se manda a la basura antes, para que el nombre quede libre y no se sustituya a ciegas un
/// fichero que quizá esté en uso. `libre` es un número de basura libre.
pub(crate) fn pasos_colocar(
    op: &Operacion,
    estrategia: Estrategia,
    previo: Option<Huella>,
    libre: u32,
) -> Vec<Paso> {
    let conservado = Fichero::Conservado(op.anterior());
    let mut pasos = vec![Paso::Anotar(Fase::Colocando(*op))];
    if let Some(huella) = previo {
        pasos.push(Paso::Renombrar {
            de: conservado,
            a: Fichero::Viejo(libre),
            huella,
        });
    }
    let actual = Fichero::Ejecutable;
    let huella = op.huella_anterior();
    pasos.push(match estrategia {
        Estrategia::Apartar => Paso::Renombrar {
            de: actual,
            a: conservado,
            huella,
        },
        Estrategia::Enlazar => Paso::Enlazar {
            de: actual,
            a: conservado,
            huella,
        },
    });
    pasos.push(Paso::Renombrar {
        de: Fichero::Nuevo(op.nueva_version()),
        a: Fichero::Ejecutable,
        huella: op.huella_nueva(),
    });
    pasos.push(Paso::Anotar(Fase::Colocado(*op)));
    pasos
}

/// Pasos para volver al anterior de `op` cuando el nuevo aún ocupa `bin/engram` (la fase
/// `volviendo` ya anotada). Con [`Estrategia::Apartar`] el nuevo se aparta a
/// `engram-fallida-<libre>`; con [`Estrategia::Enlazar`] el renombrado del conservado lo
/// sustituye sin hueco.
pub(crate) fn cola_de_vuelta(op: &Operacion, estrategia: Estrategia, libre: u32) -> Vec<Paso> {
    let mut pasos = match estrategia {
        Estrategia::Apartar => vec![Paso::Renombrar {
            de: Fichero::Ejecutable,
            a: Fichero::Fallida(libre),
            huella: op.huella_nueva(),
        }],
        Estrategia::Enlazar => Vec::new(),
    };
    pasos.extend(vuelta_sin_ejecutable(op));
    pasos
}

/// Pasos para volver al anterior de `op` cuando `bin/engram` no existe.
pub(crate) fn vuelta_sin_ejecutable(op: &Operacion) -> [Paso; 2] {
    [
        Paso::Renombrar {
            de: Fichero::Conservado(op.anterior()),
            a: Fichero::Ejecutable,
            huella: op.huella_anterior(),
        },
        Paso::Anotar(Fase::Reposo),
    ]
}

/// Huella de un fichero, o `None` si no existe.
pub(crate) fn huella_de(ruta: &Path) -> Result<Option<Huella>, ErrorIntercambio> {
    match Huella::de_fichero(ruta) {
        Ok(h) => Ok(Some(h)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(ErrorIntercambio::io(ruta, e)),
    }
}

/// Aplica `pasos` en orden y se detiene en el primero que falla. `diario` es el diario en
/// memoria y su ruta; sin él, un `Anotar` es [`ErrorIntercambio::SinDiario`].
pub(crate) fn ejecutar(
    bin: &Bin,
    mut diario: Option<(&mut Diario, &Path)>,
    pasos: &[Paso],
) -> Result<(), ErrorIntercambio> {
    for paso in pasos {
        match *paso {
            Paso::Anotar(fase) => {
                let Some((d, ruta)) = diario.as_mut() else {
                    return Err(ErrorIntercambio::SinDiario);
                };
                d.anotar(ruta, fase)?;
            }
            Paso::Enlazar { de, a, huella } => {
                // Un enlace duro NO consume el origen: con el paso ya hecho, `de` conserva la
                // huella y `hard_link` fallaría con `AlreadyExists` en vez de darlo por hecho
                // (que es lo que promete la cabecera). Por eso aquí se mira antes el destino,
                // a diferencia de `Renombrar`, donde el origen desaparece al aplicarse.
                if huella_de(&bin.ruta(a))? == Some(huella) {
                    continue;
                }
                mover(bin, *paso, de, a, huella, |o, d| std::fs::hard_link(o, d))?;
            }
            Paso::Renombrar { de, a, huella } => {
                mover(bin, *paso, de, a, huella, |o, d| std::fs::rename(o, d))?;
            }
        }
    }
    Ok(())
}

/// Cuerpo común de enlazar y renombrar: la guarda por huella, el reintento y la sincronización
/// de la carpeta (sin ella, tras un corte de luz en POSIX el renombrado podría no estar en disco
/// aunque el diario siguiente sí).
fn mover(
    bin: &Bin,
    paso: Paso,
    de: Fichero,
    a: Fichero,
    huella: Huella,
    operacion: impl Fn(&Path, &Path) -> io::Result<()>,
) -> Result<(), ErrorIntercambio> {
    let (origen, destino) = (bin.ruta(de), bin.ruta(a));
    if huella_de(&origen)? == Some(huella) {
        con_reintento(|| operacion(&origen, &destino))
            .map_err(|e| ErrorIntercambio::io(&origen, e))?;
        sincronizar_directorio_de(&destino);
        return Ok(());
    }
    if huella_de(&destino)? == Some(huella) {
        return Ok(());
    }
    Err(ErrorIntercambio::Inconsistente { paso })
}

/// Repite `op` mientras falle con un rechazo que puede ser transitorio, hasta [`INTENTOS`].
fn con_reintento(op: impl Fn() -> io::Result<()>) -> io::Result<()> {
    let mut pausa = PAUSA_INICIAL;
    let mut restantes = INTENTOS;
    loop {
        match op() {
            Ok(()) => return Ok(()),
            Err(e) => {
                restantes = restantes.saturating_sub(1);
                if restantes == 0 || !transitorio(&e) {
                    return Err(e);
                }
                std::thread::sleep(pausa);
                pausa = pausa.saturating_mul(2);
            }
        }
    }
}

/// Acceso denegado o (en Windows) uso compartido: lo que da un fichero retenido un instante por
/// otro proceso. El código 32 solo significa eso en Windows (en POSIX es otra cosa).
fn transitorio(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::PermissionDenied
        || (cfg!(windows) && e.raw_os_error() == Some(ERROR_USO_COMPARTIDO))
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::actualizador::intercambio::recuperacion::{Desenlace, Plan, Situacion};
    use std::cell::Cell;

    #[test]
    fn paso_y_plan_se_leen_en_palabras_y_no_como_depuracion() {
        let huella = Huella::de_contenido(b"x");
        let paso = Paso::Renombrar {
            de: Fichero::Viejo(3),
            a: Fichero::Ejecutable,
            huella,
        };
        assert_eq!(paso.to_string(), "renombrar «engram-viejo-3» a «engram»");
        let plan = Plan::Reparar {
            pasos: vec![paso],
            desenlace: Desenlace::VueltaCompletada,
        };
        assert_eq!(
            plan.to_string(),
            "se termina de volver al ejecutable anterior (1 paso(s))"
        );
        assert!(Plan::Nada(Situacion::SinOperacion)
            .to_string()
            .starts_with("no hay nada que reparar"));
    }

    #[test]
    fn el_reintento_esta_acotado_y_solo_ante_rechazos_transitorios() {
        let veces = Cell::new(0);
        let r = con_reintento(|| {
            veces.set(veces.get() + 1);
            Err(io::Error::from(io::ErrorKind::PermissionDenied))
        });
        assert!(r.is_err());
        assert_eq!(veces.get(), INTENTOS);
        veces.set(0);
        let r = con_reintento(|| {
            veces.set(veces.get() + 1);
            Err(io::Error::from(io::ErrorKind::NotFound))
        });
        assert!(r.is_err());
        assert_eq!(veces.get(), 1, "un error definitivo no se reintenta");
        veces.set(0);
        let r = con_reintento(|| {
            veces.set(veces.get() + 1);
            if veces.get() < 3 {
                Err(io::Error::from(io::ErrorKind::PermissionDenied))
            } else {
                Ok(())
            }
        });
        assert!(r.is_ok());
        assert_eq!(veces.get(), 3);
        assert_eq!(
            transitorio(&io::Error::from_raw_os_error(ERROR_USO_COMPARTIDO)),
            cfg!(windows)
        );
    }
}
