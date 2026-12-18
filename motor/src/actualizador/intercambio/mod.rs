//! Intercambio del ejecutable: poner el nuevo en `bin/`, conservar el anterior, volver a él,
//! limpiar lo que sobra y recuperar tras un corte. Dueño ÚNICO de los nombres dentro de `bin/`
//! ([`nombres`]) y de toda mutación ahí ([`pasos`]): nadie más compone esos nombres ni renombra
//! en `bin/`. Absorbe lo que hacía `instalador::ejecutable` (copia atómica, apartado, limpieza,
//! comprobación de versión), que ahora llama aquí.
//!
//! Garantía que persigue (especificación del actualizador, 3.1 y 3.5): el usuario nunca se queda
//! sin un ejecutable que funcione. Cómo:
//! - Toda mutación de `bin/` con vuelta posible se anota ANTES en el diario
//!   ([`crate::actualizador::diario`]) y se hace con pasos guardados por huella ([`Paso`]).
//! - Tras un corte, [`recuperar`] decide con una función pura qué deshacer o completar, y solo
//!   renombra y anota; nunca borra.
//! - Solo [`limpiar`] borra, bajo la regla de oro (ver [`limpieza`]).
//!
//! Dos formas de colocar:
//! - [`colocar_conservando`] (el actualizador): el anterior queda como
//!   `engram-anterior-<versión>` para poder volver; con diario.
//! - [`colocar_desechando`] (el instalador): el anterior es basura; sin diario. Si falla a mitad,
//!   devuelve el anterior a su sitio en el mismo acto.
//!
//! EXCLUSIÓN: las operaciones que mutan `bin/` ([`preparar`], `colocar_*`, [`volver`],
//! [`recuperar`], [`limpiar`]) EXIGEN el [`Testigo`] del cerrojo de la instalación
//! ([`crate::actualizador::cerrojo`]) como argumento: dos pasadas a la vez se pisarían (una podría
//! ver el hueco de la otra en Windows y «recuperarlo»), y con el testigo en la firma quien llama
//! no puede olvidarse de tomarlo. No lo toman ellas: la exclusión abarca la pasada entera (diario,
//! descarga, base), no una operación suelta.
//!
//! La comprobación «arranca y dice su versión» entra inyectada ([`Comprobacion`]): en producto es
//! [`arranca`]; las pruebas usan una que no lanza procesos.
//!
//! Puerta pública: [`Bin`], [`Fichero`], [`preparar`], [`asentar_descargado`],
//! [`colocar_desechando`],
//! [`colocar_conservando`], [`volver`] con [`Vuelta`], [`recuperar`], [`diagnosticar`],
//! [`limpiar`] con [`Politica`], [`Limpieza`] y [`Bloqueo`], el [`Plan`] de recuperación y sus
//! tipos, [`version_del_ejecutable`], [`arranca`], [`ErrorIntercambio`].

pub mod comprobacion;
pub mod limpieza;
pub mod marca;
pub mod nombres;
pub mod pasos;
pub mod recuperacion;

pub use comprobacion::{arranca, version_del_ejecutable};
pub use limpieza::{limpiar, Bloqueo, Limpieza, Politica};
pub use nombres::{Bin, Fichero, MAX_BASURA};
pub use pasos::Paso;
pub use recuperacion::{Anomalia, Desenlace, Observacion, Plan, Presente, Situacion};

use crate::actualizador::cerrojo::Testigo;
use crate::actualizador::diario::{
    Diario, ErrorDiario, Fase, Lectura, Operacion, PasoRestauracion,
};
use crate::actualizador::version::Version;
use crate::cifra::Huella;
use crate::escritura_atomica::sincronizar_directorio_de;
use pasos::{cola_de_vuelta, ejecutar, huella_de, pasos_colocar, Estrategia};
use recuperacion::{decidir, observar};
use std::fmt;
use std::path::{Path, PathBuf};

/// La comprobación «arranca y dice su versión» de un ejecutable: `Some(versión)` si arranca.
pub type Comprobacion<'a> = &'a dyn Fn(&Path) -> Option<Version>;

/// Por qué falló una operación del intercambio.
#[derive(Debug)]
pub enum ErrorIntercambio {
    /// La ruta del ejecutable no es `<carpeta>/engram[.ext]`.
    Ruta {
        /// La ruta recibida.
        ruta: PathBuf,
    },
    /// El diario no está en la fase que la operación exige; no se tocó nada.
    FaseInesperada {
        /// Fase exigida.
        esperada: &'static str,
        /// Fase hallada.
        hallada: &'static str,
    },
    /// Un fichero que la operación exige no existe o no tiene la huella anotada; no se tocó
    /// nada.
    NoCoincide {
        /// El fichero.
        ruta: PathBuf,
    },
    /// Fallo de E/S.
    Io {
        /// Fichero implicado.
        ruta: PathBuf,
        /// Error del sistema.
        fuente: std::io::Error,
    },
    /// Fallo del diario (paso ilegal o no se pudo guardar).
    Diario(ErrorDiario),
    /// Un paso halló un fichero que no es el que el plan esperaba; no se tocó.
    Inconsistente {
        /// El paso.
        paso: Paso,
    },
    /// Un plan quería anotar y no hay diario válido.
    SinDiario,
    /// No queda número libre para la basura (ver [`MAX_BASURA`]).
    SinNombreLibre,
    /// La operación falló a mitad; se intentó recuperar en el acto.
    Interrumpido {
        /// Lo que falló.
        causa: Box<ErrorIntercambio>,
        /// Lo que hizo la recuperación inmediata, o por qué falló también.
        recuperacion: Result<Plan, Box<ErrorIntercambio>>,
    },
}

impl ErrorIntercambio {
    pub(crate) fn io(ruta: &Path, fuente: std::io::Error) -> Self {
        Self::Io {
            ruta: ruta.to_path_buf(),
            fuente,
        }
    }
}

impl fmt::Display for ErrorIntercambio {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ruta { ruta } => write!(
                f,
                "{} no es la ruta de un ejecutable «engram» dentro de una carpeta",
                ruta.display()
            ),
            Self::FaseInesperada { esperada, hallada } => write!(
                f,
                "el diario está en «{hallada}» y la operación exige «{esperada}»"
            ),
            Self::NoCoincide { ruta } => {
                write!(f, "{} no existe o no es el fichero anotado", ruta.display())
            }
            Self::Io { ruta, fuente } => write!(f, "{}: {fuente}", ruta.display()),
            Self::Diario(e) => write!(f, "{e}"),
            Self::Inconsistente { paso } => write!(
                f,
                "la carpeta no está como esperaba el paso «{paso}»; no se ha tocado"
            ),
            Self::SinDiario => write!(f, "hace falta un diario válido para este paso"),
            Self::SinNombreLibre => write!(
                f,
                "no queda nombre libre para apartar un ejecutable (hay {MAX_BASURA} sin limpiar)"
            ),
            Self::Interrumpido {
                causa,
                recuperacion,
            } => match recuperacion {
                Ok(plan) => write!(f, "{causa} (recuperación inmediata: {plan})"),
                Err(e) => write!(f, "{causa} (y la recuperación inmediata falló: {e})"),
            },
        }
    }
}

impl std::error::Error for ErrorIntercambio {}

impl From<ErrorDiario> for ErrorIntercambio {
    fn from(e: ErrorDiario) -> Self {
        Self::Diario(e)
    }
}

/// Qué vuelta se pide a [`volver`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Vuelta {
    /// Volver de la colocación anotada (diario en `colocado`): la prueba del nuevo falló.
    DeLaColocada,
    /// Volver tras restaurar la base (diario en `restaurando`, paso `hecha`): la de la colocación
    /// o la pedida a mano, según de dónde empezó la restauración.
    TrasRestaurar,
    /// Volver a mano a un conservado (diario en `reposo`).
    AConservado {
        /// Versión del conservado al que se vuelve.
        destino: Version,
        /// Versión del ejecutable que se retira (la anota el diario).
        actual: Version,
    },
}

/// Exige que `fichero` exista con `huella`.
fn exigir(bin: &Bin, fichero: Fichero, huella: Huella) -> Result<(), ErrorIntercambio> {
    let ruta = bin.ruta(fichero);
    if huella_de(&ruta)? == Some(huella) {
        Ok(())
    } else {
        Err(ErrorIntercambio::NoCoincide { ruta })
    }
}

/// Copia `origen` como el nuevo de la versión `version` en `bin/` (`.engram-nuevo-<versión>`),
/// listo para colocarlo, y devuelve su ruta. Se copia a la MISMA carpeta porque solo ahí el
/// renombrado posterior es atómico; se sincroniza a disco antes de devolver, para que un corte
/// tras colocarlo no deje un `engram` vacío; en POSIX se fija `0o755` (nadie garantiza que la
/// copia conserve el modo).
///
/// # Errors
/// [`ErrorIntercambio::Io`] si la copia, el modo o la sincronización fallan; el nuevo a medias
/// se borra.
pub fn preparar(
    _cerrojo: &Testigo,
    bin: &Bin,
    origen: &Path,
    version: Version,
) -> Result<PathBuf, ErrorIntercambio> {
    let destino = bin.nuevo(version);
    // Causa raíz: `fs::copy` abre el destino con truncado ANTES de leer; si `origen` es el propio
    // `.engram-nuevo` (el flujo ya lo descargó ahí), el fichero verificado quedaría en 0 bytes, y
    // el borrado del camino de error lo eliminaría. Para ese caso existe `asentar_descargado`.
    if mismo_fichero(origen, &destino) {
        return Err(ErrorIntercambio::io(
            origen,
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "el origen es el propio destino; usa asentar_descargado",
            ),
        ));
    }
    if let Err(e) = std::fs::copy(origen, &destino).and_then(|_| asentar(&destino)) {
        // Si el borrado falla queda un `.engram-nuevo` a medias: es nombre de «nuevo» y la
        // limpieza lo retira en la pasada siguiente (no hay nada más útil que hacer con él).
        let _ = std::fs::remove_file(&destino);
        return Err(ErrorIntercambio::io(origen, e));
    }
    // La copia puede arrastrar la marca de «descargado de internet» (Windows: `:Zone.Identifier`;
    // macOS: cuarentena) y el sistema bloquearía o preguntaría por el ejecutable nuevo.
    marca::quitar_marca_de_descarga(&destino);
    sincronizar_directorio_de(&destino);
    Ok(destino)
}

/// ¿Son la misma ruta o el mismo fichero (enlaces, `..`)? Solo si ambos existen se puede resolver;
/// uno inexistente no puede ser el otro.
fn mismo_fichero(a: &Path, b: &Path) -> bool {
    a == b
        || matches!(
            (std::fs::canonicalize(a), std::fs::canonicalize(b)),
            (Ok(x), Ok(y)) if x == y
        )
}

/// Deja listo para colocar el nuevo de la versión `version` que el flujo ya DESCARGÓ en
/// [`Bin::nuevo`] (la descarga lo deja verificado por huella, pero sin modo de ejecución en POSIX:
/// el descargador escribe un fichero de datos). Es la mitad de [`preparar`] que no copia: copiar
/// el fichero sobre sí mismo lo truncaría.
///
/// # Errors
/// [`ErrorIntercambio::NoCoincide`] si el nuevo no está; [`ErrorIntercambio::Io`] si el modo o la
/// sincronización fallan (el fichero no se borra: lo verificado sigue valiendo y la limpieza de
/// basura lo retira si el flujo se abandona).
pub fn asentar_descargado(
    _cerrojo: &Testigo,
    bin: &Bin,
    version: Version,
) -> Result<PathBuf, ErrorIntercambio> {
    let destino = bin.nuevo(version);
    if !destino.is_file() {
        return Err(ErrorIntercambio::NoCoincide { ruta: destino });
    }
    asentar(&destino).map_err(|e| ErrorIntercambio::io(&destino, e))?;
    sincronizar_directorio_de(&destino);
    Ok(destino)
}

/// Modo de ejecución (POSIX: nadie garantiza que la copia o la descarga lo dejen) y escritura a
/// disco del nuevo, para que un corte tras colocarlo no deje un `engram` vacío.
fn asentar(destino: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(destino, std::fs::Permissions::from_mode(0o755))?;
    }
    crate::escritura_atomica::sincronizar_fichero(destino)
}

/// Coloca el nuevo de la versión `nueva` (ya en `bin/` por [`preparar`]) como `bin/engram`
/// DESECHANDO el actual (queda como basura si hubo que apartarlo). Sin diario: es el camino del
/// instalador, que no conserva versiones.
///
/// # Errors
/// [`ErrorIntercambio::NoCoincide`] si no está el nuevo; [`ErrorIntercambio::Interrumpido`] si
/// el actual se apartó y el nuevo no entró (el actual se devuelve a su sitio en el acto);
/// [`ErrorIntercambio::Io`] y demás si falla antes de tocar nada.
pub fn colocar_desechando(
    cerrojo: &Testigo,
    bin: &Bin,
    nueva: Version,
) -> Result<(), ErrorIntercambio> {
    colocar_desechando_con(cerrojo, bin, nueva, Estrategia::DE_LA_PLATAFORMA)
}

pub(crate) fn colocar_desechando_con(
    _cerrojo: &Testigo,
    bin: &Bin,
    nueva: Version,
    estrategia: Estrategia,
) -> Result<(), ErrorIntercambio> {
    let ruta_nuevo = bin.nuevo(nueva);
    let huella_nueva =
        huella_de(&ruta_nuevo)?.ok_or(ErrorIntercambio::NoCoincide { ruta: ruta_nuevo })?;
    let poner = Paso::Renombrar {
        de: Fichero::Nuevo(nueva),
        a: Fichero::Ejecutable,
        huella: huella_nueva,
    };
    let (Some(huella_actual), Estrategia::Apartar) = (huella_de(bin.ejecutable())?, estrategia)
    else {
        // Sin ejecutable que apartar, o en POSIX: el renombrado sustituye sin hueco.
        return ejecutar(bin, None, &[poner]);
    };
    let basura = Fichero::Viejo(bin.libre()?);
    ejecutar(
        bin,
        None,
        &[Paso::Renombrar {
            de: Fichero::Ejecutable,
            a: basura,
            huella: huella_actual,
        }],
    )?;
    if let Err(causa) = ejecutar(bin, None, &[poner]) {
        // Apartado el actual y sin entrar el nuevo, `bin/` está sin ejecutable: los hooks ya
        // cableados fallarían en cada evento. Se devuelve el actual a su sitio.
        let devolver = Paso::Renombrar {
            de: basura,
            a: Fichero::Ejecutable,
            huella: huella_actual,
        };
        let recuperacion = ejecutar(bin, None, &[devolver])
            .map(|()| Plan::Reparar {
                pasos: vec![devolver],
                desenlace: Desenlace::ColocacionDeshecha,
            })
            .map_err(Box::new);
        return Err(ErrorIntercambio::Interrumpido {
            causa: Box::new(causa),
            recuperacion,
        });
    }
    Ok(())
}

/// Coloca el nuevo de la operación anotada CONSERVANDO el actual como
/// `engram-anterior-<versión>`. Exige el diario en `preparando` con la operación, `bin/engram`
/// con la huella del anterior y el nuevo en [`Bin::nuevo`] con la suya; si algo no casa no toca
/// nada. Anota `colocando` antes de mover y `colocado` al terminar (la prueba y la confirmación
/// son del flujo).
///
/// # Errors
/// [`ErrorIntercambio::FaseInesperada`], [`ErrorIntercambio::NoCoincide`] sin tocar nada;
/// [`ErrorIntercambio::Interrumpido`] si falla a mitad (se recupera en el acto: vuelve el
/// anterior o se completa, según [`recuperar`]).
pub fn colocar_conservando(
    cerrojo: &Testigo,
    bin: &Bin,
    diario: &mut Diario,
    ruta_diario: &Path,
    comprobar: Comprobacion<'_>,
) -> Result<(), ErrorIntercambio> {
    let pasos = planificar_colocar(bin, diario, Estrategia::DE_LA_PLATAFORMA)?;
    ejecutar_o_recuperar(
        cerrojo,
        bin,
        diario,
        ruta_diario,
        comprobar,
        Estrategia::DE_LA_PLATAFORMA,
        &pasos,
    )
}

/// Comprueba las precondiciones de [`colocar_conservando`] y devuelve sus pasos.
pub(crate) fn planificar_colocar(
    bin: &Bin,
    diario: &Diario,
    estrategia: Estrategia,
) -> Result<Vec<Paso>, ErrorIntercambio> {
    let Fase::Preparando(op) = *diario.fase() else {
        return Err(ErrorIntercambio::FaseInesperada {
            esperada: "preparando",
            hallada: diario.fase().nombre(),
        });
    };
    exigir(bin, Fichero::Ejecutable, op.huella_anterior())?;
    exigir(bin, Fichero::Nuevo(op.nueva_version()), op.huella_nueva())?;
    let previo = huella_de(&bin.conservado(op.anterior()))?;
    Ok(pasos_colocar(&op, estrategia, previo, bin.libre()?))
}

/// Vuelve al ejecutable conservado: el de la colocación anotada o uno pedido a mano. Exige
/// `bin/engram` y el conservado con sus huellas; si no casan, no toca nada. Anota `volviendo`
/// antes de mover y `reposo` al terminar; el que se retira es basura (`engram-fallida-<n>` en
/// Windows; en POSIX lo sustituye el renombrado).
///
/// # Errors
/// [`ErrorIntercambio::FaseInesperada`], [`ErrorIntercambio::NoCoincide`],
/// [`ErrorIntercambio::Diario`] (conservado no anotado) sin tocar nada;
/// [`ErrorIntercambio::Interrumpido`] si falla a mitad (se recupera en el acto).
pub fn volver(
    cerrojo: &Testigo,
    bin: &Bin,
    diario: &mut Diario,
    ruta_diario: &Path,
    vuelta: Vuelta,
    comprobar: Comprobacion<'_>,
) -> Result<(), ErrorIntercambio> {
    let pasos = planificar_volver(bin, diario, vuelta, Estrategia::DE_LA_PLATAFORMA)?;
    ejecutar_o_recuperar(
        cerrojo,
        bin,
        diario,
        ruta_diario,
        comprobar,
        Estrategia::DE_LA_PLATAFORMA,
        &pasos,
    )
}

/// Comprueba las precondiciones de [`volver`] y devuelve sus pasos.
pub(crate) fn planificar_volver(
    bin: &Bin,
    diario: &Diario,
    vuelta: Vuelta,
    estrategia: Estrategia,
) -> Result<Vec<Paso>, ErrorIntercambio> {
    let inesperada = |esperada| ErrorIntercambio::FaseInesperada {
        esperada,
        hallada: diario.fase().nombre(),
    };
    let op = match vuelta {
        Vuelta::DeLaColocada => {
            let Fase::Colocado(op) = *diario.fase() else {
                return Err(inesperada("colocado"));
            };
            op
        }
        Vuelta::TrasRestaurar => match diario.fase().restauracion() {
            Some(r) if r.paso == PasoRestauracion::Hecha => r.op,
            _ => return Err(inesperada("restaurando (hecha)")),
        },
        Vuelta::AConservado { destino, actual } => {
            if *diario.fase() != Fase::Reposo {
                return Err(inesperada("reposo"));
            }
            let conservado = diario
                .conservado(destino)
                .ok_or(ErrorDiario::SinConservado { version: destino })?;
            let ruta = bin.ejecutable().to_path_buf();
            let huella_actual = huella_de(&ruta)?.ok_or(ErrorIntercambio::NoCoincide { ruta })?;
            Operacion::nueva(destino, conservado.huella, actual, huella_actual)?
        }
    };
    exigir(bin, Fichero::Ejecutable, op.huella_nueva())?;
    exigir(
        bin,
        Fichero::Conservado(op.anterior()),
        op.huella_anterior(),
    )?;
    let mut pasos = vec![Paso::Anotar(Fase::Volviendo(op))];
    pasos.extend(cola_de_vuelta(&op, estrategia, bin.libre()?));
    Ok(pasos)
}

/// Ejecuta `pasos` con el diario; si uno falla, recupera en el acto desde lo último anotado
/// (que es lo que hay en disco: anotar no cambia la memoria si el guardado falla).
fn ejecutar_o_recuperar(
    cerrojo: &Testigo,
    bin: &Bin,
    diario: &mut Diario,
    ruta_diario: &Path,
    comprobar: Comprobacion<'_>,
    estrategia: Estrategia,
    pasos: &[Paso],
) -> Result<(), ErrorIntercambio> {
    let Err(causa) = ejecutar(bin, Some((diario, ruta_diario)), pasos) else {
        return Ok(());
    };
    let mut lectura = Lectura::Valido(diario.clone());
    let recuperacion = recuperar_con(
        cerrojo,
        bin,
        &mut lectura,
        ruta_diario,
        comprobar,
        estrategia,
    )
    .map_err(Box::new);
    if let Lectura::Valido(d) = lectura {
        *diario = d;
    }
    Err(ErrorIntercambio::Interrumpido {
        causa: Box::new(causa),
        recuperacion,
    })
}

/// Recupera `bin/` tras un corte: observa, decide con la tabla pura de
/// [`recuperacion`] y aplica el plan (solo renombra y anota; nunca borra). Devuelve el plan
/// decidido. Idempotente: recuperar dos veces deja lo mismo que una. Con el diario ausente o
/// ilegible no toca nada.
///
/// # Errors
/// [`ErrorIntercambio::Io`] al observar o al mover; [`ErrorIntercambio::Diario`] si no se pudo
/// anotar (lo hecho hasta ahí es un prefijo del plan: otra recuperación lo continúa).
pub fn recuperar(
    cerrojo: &Testigo,
    bin: &Bin,
    lectura: &mut Lectura,
    ruta_diario: &Path,
    comprobar: Comprobacion<'_>,
) -> Result<Plan, ErrorIntercambio> {
    recuperar_con(
        cerrojo,
        bin,
        lectura,
        ruta_diario,
        comprobar,
        Estrategia::DE_LA_PLATAFORMA,
    )
}

pub(crate) fn recuperar_con(
    _cerrojo: &Testigo,
    bin: &Bin,
    lectura: &mut Lectura,
    ruta_diario: &Path,
    comprobar: Comprobacion<'_>,
    estrategia: Estrategia,
) -> Result<Plan, ErrorIntercambio> {
    let obs = observar(bin, lectura, comprobar)?;
    let plan = decidir(lectura, &obs, estrategia);
    if let Plan::Reparar { pasos, .. } = &plan {
        let diario = match lectura {
            Lectura::Valido(d) => Some((d, ruta_diario)),
            Lectura::Ausente | Lectura::Ilegible(_) => None,
        };
        ejecutar(bin, diario, pasos)?;
    }
    Ok(plan)
}

/// Lo que haría [`recuperar`], sin hacerlo (para `doctor` y `verificar`, que solo informan).
///
/// # Errors
/// [`ErrorIntercambio::Io`] si un fichero existe pero no se puede leer.
pub fn diagnosticar(
    bin: &Bin,
    lectura: &Lectura,
    comprobar: Comprobacion<'_>,
) -> Result<Plan, ErrorIntercambio> {
    let obs = observar(bin, lectura, comprobar)?;
    Ok(decidir(lectura, &obs, Estrategia::DE_LA_PLATAFORMA))
}

#[cfg(test)]
pub(crate) mod pruebas_comunes;
#[cfg(test)]
mod pruebas_cortes;
#[cfg(test)]
mod pruebas_operaciones;
#[cfg(test)]
mod pruebas_recuperacion;
