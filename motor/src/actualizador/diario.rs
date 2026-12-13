//! Diario de la sustitución del ejecutable: dueño ÚNICO de `data/actualizador.json`, de su forma,
//! de su lectura estricta, de su escritura atómica y de las FASES por las que pasa una
//! actualización con las transiciones que son legales entre ellas.
//!
//! Para qué existe: la sustitución de `bin/engram` son dos o tres renombrados, y un corte de luz
//! entre ellos deja la carpeta en un estado que, sin memoria, nadie sabe interpretar (en Windows,
//! entre apartar y colocar, `bin/engram.exe` NO existe; ver el sondeo P0). Quien va a mutar `bin/`
//! anota antes en el diario QUÉ va a hacer; tras un corte, la recuperación
//! ([`super::intercambio::recuperar`]) lee esa intención, mira el disco y deshace o completa.
//!
//! Formato (JSON; este módulo y su hijo [`base`] son los ÚNICOS que conocen los nombres de los
//! campos):
//!
//! ```json
//! {
//!   "formato": 1,
//!   "fase": "colocando",
//!   "operacion": { "anterior": "5.0.0", "sha256_anterior": "<64 hex>",
//!                  "nueva": "5.1.0",    "sha256_nueva": "<64 hex>" },
//!   "restauracion": null,
//!   "base": { "esquema_max": 2, "copia": null },
//!   "mayor_vista": "5.1.0",
//!   "conservados": [ { "version": "4.9.0", "sha256": "<64 hex>", "esquema_max": null,
//!                      "copia": null } ]
//! }
//! ```
//!
//! - `fase` es `reposo`, `preparando`, `colocando`, `colocado`, `restaurando` o `volviendo`
//!   ([`Fase`]); `operacion` es `null` en `reposo` y obligatoria en las demás.
//! - `restauracion`: el paso de una restauración de la base en curso ([`Restauracion`]); no nulo
//!   solo en `restaurando`.
//! - `base`: lo anotado de la base para la operación en curso ([`BaseDelAnterior`]: esquema que
//!   abre el ejecutable que se deja y su copia previa); solo en `preparando` y `colocando`, y al
//!   conservar el anterior pasa a su entrada de `conservados`.
//! - `mayor_vista`: la mayor versión que el actualizador ha visto publicada (o `null`). La usa el
//!   flujo para rechazar un retroceso aunque venga firmado ([`Diario::es_retroceso`]).
//! - `conservados`: los ejecutables guardados para volver (`bin/engram-anterior-<versión>`), con
//!   su huella, el esquema máximo de base que abren (`esquema_max`; `null` si no se anotó) y la
//!   copia previa de la base hecha al dejarlos (`copia`, o `null`).
//!
//! `formato` sigue en 1 con los campos de P6: ningún diario se ha publicado aún con la forma de P5.
//!
//! El lector es estricto como el del manifiesto (mismas reglas en [`super::campos`]): exactamente
//! esos campos, versiones canónicas, huellas canónicas, tope de tamaño y de entradas. Un diario
//! ilegible o de otro `formato` NO se adivina: se devuelve como [`Lectura::Ilegible`] y quien lo
//! recibe se abstiene de tocar nada (regla de «no sé» de la recuperación).
//!
//! Concurrencia: el diario NO es un cerrojo. Dos pasadas a la vez sobre la misma instalación se
//! pisarían; la exclusión es de quien llama (ver [`super::intercambio`]).
//!
//! Puerta pública: [`Diario`], [`Fase`], [`Operacion`], [`Conservado`], [`Lectura`],
//! [`ErrorDiario`], [`ruta_en`], [`FICHERO`], [`TOPE_DIARIO`], [`MAX_CONSERVADOS`]; de la base,
//! [`CopiaBase`], [`BaseDelAnterior`], [`Restauracion`], [`Origen`] y [`PasoRestauracion`]; de la
//! guarda de apertura de la base, [`Apertura`], [`Consulta`] y [`Motivo`] (`guarda`); y de apartar un
//! diario ilegible sin borrarlo, [`apartar_ilegible`] (`apartado`).

pub mod apartado;
pub mod base;
pub mod guarda;

pub use apartado::apartar_ilegible;
pub use base::{BaseDelAnterior, CopiaBase, Origen, PasoRestauracion, Restauracion};
pub use guarda::{Apertura, Consulta, Motivo};

use super::campos::{self, ErrorCampo};
use super::version::Version;
use crate::cifra::{ErrorHuella, Huella};
use crate::error::ErrorJson;
use crate::escritura_atomica;
use crate::json::{self, Objeto, Valor};
use crate::lectura_acotada::leer_acotado;
use std::fmt;
use std::path::{Path, PathBuf};

/// Nombre del fichero del diario dentro de la carpeta `data/` de la instalación.
pub const FICHERO: &str = "actualizador.json";

/// Tamaño máximo del diario. Uno real ocupa unos pocos KiB; el tope impide que un fichero
/// manipulado o corrupto agote la memoria al leerlo. Holgado para [`MAX_CONSERVADOS`] copias con
/// rutas largas; si aun así no cupiera, [`Diario::a_texto`] se niega a escribirlo (un diario que
/// no se podría volver a leer sería peor que no anotar).
pub const TOPE_DIARIO: usize = 128 * 1024;

/// Máximo de ejecutables conservados que el diario admite. La política por defecto guarda uno;
/// el tope es solo un cortafuegos de forma.
pub const MAX_CONSERVADOS: usize = 16;

/// Versión del formato que escribe y entiende este ejecutable. Otro valor es «no sé».
const FORMATO: u64 = 1;

const CAMPOS_DIARIO: [&str; 7] = [
    "formato",
    "fase",
    "operacion",
    "restauracion",
    "base",
    "mayor_vista",
    "conservados",
];
const CAMPOS_OPERACION: [&str; 4] = ["anterior", "sha256_anterior", "nueva", "sha256_nueva"];
const CAMPOS_CONSERVADO: [&str; 4] = ["version", "sha256", "esquema_max", "copia"];

/// Ruta del diario dentro de la carpeta de datos de la instalación.
pub fn ruta_en(datos: &Path) -> PathBuf {
    datos.join(FICHERO)
}

/// Por qué el diario no se pudo leer, escribir o cambiar de fase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorDiario {
    /// Más bytes que [`TOPE_DIARIO`].
    DemasiadoGrande,
    /// No es UTF-8.
    NoEsTexto,
    /// No es JSON.
    Json(ErrorJson),
    /// Un campo no cumple su forma.
    Campo(ErrorCampo),
    /// Una huella no es válida.
    Huella {
        /// Ruta del campo.
        campo: String,
        /// Causa.
        causa: ErrorHuella,
    },
    /// `formato` no es el que entiende este ejecutable.
    FormatoDesconocido {
        /// El valor leído.
        formato: u64,
    },
    /// `fase` no es una de las conocidas.
    FaseDesconocida {
        /// El texto leído, recortado.
        texto: String,
    },
    /// `operacion` presente en `reposo` o ausente en otra fase.
    OperacionIncoherente,
    /// Una operación cuyo ejecutable anterior y nuevo tienen la misma huella: no habría nada que
    /// sustituir y la recuperación no podría distinguirlos.
    HuellasIguales,
    /// Dos conservados con la misma versión.
    ConservadoDuplicado {
        /// La versión repetida.
        version: Version,
    },
    /// Más conservados que [`MAX_CONSERVADOS`].
    DemasiadosConservados,
    /// Paso de fase que el protocolo no admite.
    TransicionIlegal {
        /// Fase de partida.
        desde: &'static str,
        /// Fase pedida.
        hacia: &'static str,
    },
    /// Paso de fase con una operación distinta de la anotada.
    OperacionDistinta,
    /// Vuelta a un ejecutable que el diario no tiene conservado (o con otra huella).
    SinConservado {
        /// La versión pedida.
        version: Version,
    },
    /// Cambio de la lista de conservados fuera de `reposo`.
    FueraDeReposo,
    /// Una ruta anotada no es absoluta, no es UTF-8, es demasiado larga o repite la otra.
    RutaInvalida {
        /// Ruta del campo.
        campo: String,
    },
    /// Un campo presente en una fase que no lo admite (`restauracion` fuera de `restaurando`,
    /// `base` fuera de `preparando` y `colocando`), o ausente en la que lo exige.
    CampoFueraDeFase {
        /// El campo.
        campo: &'static str,
    },
    /// Lo de la base solo se anota en `preparando`.
    BaseFueraDePreparando,
    /// El nuevo sube el esquema y no se anotó copia previa: sin ella no habría vuelta.
    FaltaCopiaPrevia,
    /// Se pide restaurar y el conservado no tiene copia previa anotada.
    SinCopia {
        /// Versión del conservado.
        version: Version,
    },
    /// Fallo de E/S al leer o escribir el fichero.
    Io {
        /// Ruta del fichero.
        ruta: String,
        /// Descripción del sistema.
        detalle: String,
    },
}

impl fmt::Display for ErrorDiario {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DemasiadoGrande => {
                write!(f, "el diario supera el tope de {TOPE_DIARIO} bytes")
            }
            Self::NoEsTexto => write!(f, "el diario no es texto UTF-8"),
            Self::Json(e) => write!(f, "el diario no es JSON válido: {e}"),
            Self::Campo(e) => write!(f, "diario: {e}"),
            Self::Huella { campo, causa } => write!(f, "diario, «{campo}»: {causa}"),
            Self::FormatoDesconocido { formato } => write!(
                f,
                "el diario es de formato {formato} y este ejecutable entiende el {FORMATO}"
            ),
            Self::FaseDesconocida { texto } => write!(f, "fase desconocida «{texto}»"),
            Self::OperacionIncoherente => write!(
                f,
                "la operación del diario no casa con su fase (solo «reposo» va sin operación)"
            ),
            Self::HuellasIguales => write!(
                f,
                "el ejecutable anterior y el nuevo tienen la misma huella"
            ),
            Self::ConservadoDuplicado { version } => {
                write!(f, "dos ejecutables conservados de la versión {version}")
            }
            Self::DemasiadosConservados => write!(
                f,
                "el diario lista más de {MAX_CONSERVADOS} ejecutables conservados"
            ),
            Self::TransicionIlegal { desde, hacia } => {
                write!(f, "no se puede pasar de «{desde}» a «{hacia}»")
            }
            Self::OperacionDistinta => {
                write!(f, "la fase pedida lleva otra operación que la anotada")
            }
            Self::SinConservado { version } => write!(
                f,
                "no hay un ejecutable conservado de la versión {version} con esa huella"
            ),
            Self::FueraDeReposo => write!(
                f,
                "la lista de conservados solo cambia con el diario en reposo"
            ),
            Self::RutaInvalida { campo } => write!(
                f,
                "diario, «{campo}»: la ruta debe ser absoluta, UTF-8, distinta de la otra y de \
                 hasta {} bytes",
                base::MAX_RUTA
            ),
            Self::CampoFueraDeFase { campo } => {
                write!(f, "el campo «{campo}» del diario no casa con su fase")
            }
            Self::BaseFueraDePreparando => write!(
                f,
                "lo de la base solo se anota mientras se prepara la operación"
            ),
            Self::FaltaCopiaPrevia => write!(
                f,
                "el nuevo sube el esquema de la base y no hay copia previa: no se puede colocar"
            ),
            Self::SinCopia { version } => write!(
                f,
                "el ejecutable conservado {version} no tiene copia previa de la base anotada"
            ),
            Self::Io { ruta, detalle } => write!(f, "diario {ruta}: {detalle}"),
        }
    }
}

impl std::error::Error for ErrorDiario {}

impl From<ErrorCampo> for ErrorDiario {
    fn from(e: ErrorCampo) -> Self {
        Self::Campo(e)
    }
}

fn error_io(ruta: &Path, e: &std::io::Error) -> ErrorDiario {
    ErrorDiario::Io {
        ruta: ruta.display().to_string(),
        detalle: e.to_string(),
    }
}

/// Una sustitución en curso: de qué ejecutable a cuál, identificados por versión Y por huella.
///
/// Invariante (la fija [`Operacion::nueva`]): las dos huellas son distintas. La recuperación
/// reconoce cada fichero por su huella, no por su nombre (un corte puede dejar cualquier nombre
/// en cualquier sitio); con dos huellas iguales no podría.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Operacion {
    anterior: Version,
    huella_anterior: Huella,
    nueva: Version,
    huella_nueva: Huella,
}

impl Operacion {
    /// Construye la operación.
    ///
    /// # Errors
    /// [`ErrorDiario::HuellasIguales`] si las dos huellas coinciden.
    pub fn nueva(
        anterior: Version,
        huella_anterior: Huella,
        nueva: Version,
        huella_nueva: Huella,
    ) -> Result<Operacion, ErrorDiario> {
        if huella_anterior == huella_nueva {
            return Err(ErrorDiario::HuellasIguales);
        }
        Ok(Operacion {
            anterior,
            huella_anterior,
            nueva,
            huella_nueva,
        })
    }

    /// Versión del ejecutable que estaba (o, en una vuelta, al que se vuelve).
    pub fn anterior(&self) -> Version {
        self.anterior
    }

    /// Huella del ejecutable que estaba.
    pub fn huella_anterior(&self) -> Huella {
        self.huella_anterior
    }

    /// Versión del ejecutable que se coloca (o, en una vuelta, el que se retira).
    pub fn nueva_version(&self) -> Version {
        self.nueva
    }

    /// Huella del ejecutable que se coloca.
    pub fn huella_nueva(&self) -> Huella {
        self.huella_nueva
    }
}

/// Fase de una actualización. Cada mutación de `bin/` se anota ANTES de hacerse, con la fase a
/// la que lleva; la recuperación sabe así qué estaba a medias.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fase {
    /// Nada en curso: `bin/engram` es el bueno.
    Reposo,
    /// Se prepara el nuevo (descarga, verificación, parada, copia de la base) sin tocar
    /// `bin/engram`. El nuevo a medias en `bin/` no es basura mientras dure.
    Preparando(Operacion),
    /// Se va a conservar el anterior y colocar el nuevo; puede estar a medias.
    Colocando(Operacion),
    /// El nuevo está en su sitio y el anterior conservado; falta probarlo (confirmar o volver).
    Colocado(Operacion),
    /// Se restaura la copia previa de la base antes de volver al anterior; puede estar a medias.
    /// `bin/` no se toca en esta fase.
    Restaurando(Restauracion),
    /// Se vuelve al anterior conservado; puede estar a medias.
    Volviendo(Operacion),
}

impl Fase {
    /// Nombre de la fase en el fichero.
    pub fn nombre(&self) -> &'static str {
        match self {
            Fase::Reposo => "reposo",
            Fase::Preparando(_) => "preparando",
            Fase::Colocando(_) => "colocando",
            Fase::Colocado(_) => "colocado",
            Fase::Restaurando(_) => "restaurando",
            Fase::Volviendo(_) => "volviendo",
        }
    }

    /// La operación en curso (`None` en reposo).
    pub fn operacion(&self) -> Option<&Operacion> {
        match self {
            Fase::Reposo => None,
            Fase::Preparando(op)
            | Fase::Colocando(op)
            | Fase::Colocado(op)
            | Fase::Restaurando(Restauracion { op, .. })
            | Fase::Volviendo(op) => Some(op),
        }
    }

    /// La restauración en curso (solo en `restaurando`).
    pub fn restauracion(&self) -> Option<&Restauracion> {
        match self {
            Fase::Restaurando(r) => Some(r),
            Fase::Reposo
            | Fase::Preparando(_)
            | Fase::Colocando(_)
            | Fase::Colocado(_)
            | Fase::Volviendo(_) => None,
        }
    }

    /// `restauracion` es el campo del mismo nombre si no es nulo: solo `restaurando` lo admite (y
    /// lo exige).
    fn desde_texto(
        texto: &str,
        op: Option<Operacion>,
        restauracion: Option<&Valor>,
    ) -> Result<Fase, ErrorDiario> {
        let fuera = ErrorDiario::CampoFueraDeFase {
            campo: "restauracion",
        };
        if texto == "restaurando" {
            let op = op.ok_or(ErrorDiario::OperacionIncoherente)?;
            let r = restauracion.ok_or(fuera)?;
            return Ok(Fase::Restaurando(base::leer_restauracion(r, op)?));
        }
        if restauracion.is_some() {
            return Err(fuera);
        }
        let con =
            |hacer: fn(Operacion) -> Fase| op.map(hacer).ok_or(ErrorDiario::OperacionIncoherente);
        match texto {
            "reposo" => match op {
                None => Ok(Fase::Reposo),
                Some(_) => Err(ErrorDiario::OperacionIncoherente),
            },
            "preparando" => con(Fase::Preparando),
            "colocando" => con(Fase::Colocando),
            "colocado" => con(Fase::Colocado),
            "volviendo" => con(Fase::Volviendo),
            otro => Err(ErrorDiario::FaseDesconocida {
                texto: campos::recortar(otro),
            }),
        }
    }
}

/// Un ejecutable conservado para volver: `bin/engram-anterior-<versión>`. Datos planos; la
/// unicidad por versión y el tope los vigila [`Diario`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conservado {
    /// Versión que declara.
    pub version: Version,
    /// Huella del fichero.
    pub huella: Huella,
    /// Esquema máximo de base que abre (`user_version`); `None` si no se anotó (conservados de
    /// antes de P6, o un flujo que no anotó la base).
    pub esquema_max: Option<u32>,
    /// Copia previa de la base hecha al dejar este ejecutable (si el nuevo subía el esquema).
    pub copia: Option<CopiaBase>,
}

/// Lo que hay en disco donde debería estar el diario.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lectura {
    /// No existe: nunca hubo una actualización por este camino.
    Ausente,
    /// Existe pero no se entiende (corrupto, truncado, de otro formato, ilegible): «no sé».
    Ilegible(ErrorDiario),
    /// Diario válido.
    Valido(Diario),
}

/// Efecto de una transición legal sobre la lista de conservados.
enum Efecto {
    Ninguno,
    /// El anterior de la operación pasa a la lista (se acaba de conservar).
    Conservar,
    /// El anterior de la operación sale de la lista (vuelve a ser el ejecutable).
    Retirar,
}

/// El diario. Invariante (lo fijan el lector y las transiciones, únicas puertas de cambio): a lo
/// sumo [`MAX_CONSERVADOS`] conservados, sin versiones repetidas, la fase coherente con su
/// operación, y `base` solo en `preparando` o `colocando`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diario {
    fase: Fase,
    base: Option<BaseDelAnterior>,
    mayor_vista: Option<Version>,
    conservados: Vec<Conservado>,
}

/// ¿Admite la fase lo anotado de la base? Solo mientras el anterior aún no está conservado.
fn admite_base(fase: &Fase) -> bool {
    matches!(fase, Fase::Preparando(_) | Fase::Colocando(_))
}

impl Default for Diario {
    fn default() -> Self {
        Self::vacio()
    }
}

impl Diario {
    /// Diario de una instalación que nunca se actualizó: en reposo, sin versiones vistas ni
    /// conservados.
    pub fn vacio() -> Diario {
        Diario {
            fase: Fase::Reposo,
            base: None,
            mayor_vista: None,
            conservados: Vec::new(),
        }
    }

    /// Lee el diario de `ruta`. Nunca falla: lo que no sea un diario válido se devuelve como
    /// [`Lectura::Ausente`] (no existe) o [`Lectura::Ilegible`] (todo lo demás, incluido un
    /// error de E/S distinto de «no existe»).
    pub fn abrir(ruta: &Path) -> Lectura {
        let bytes = match leer_acotado(ruta, TOPE_DIARIO as u64) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Lectura::Ausente,
            Err(e) if e.kind() == std::io::ErrorKind::FileTooLarge => {
                return Lectura::Ilegible(ErrorDiario::DemasiadoGrande)
            }
            Err(e) => return Lectura::Ilegible(error_io(ruta, &e)),
        };
        match Diario::leer(&bytes) {
            Ok(d) => Lectura::Valido(d),
            Err(e) => Lectura::Ilegible(e),
        }
    }

    /// Lee un diario de sus bytes.
    ///
    /// # Errors
    /// [`ErrorDiario`] ante cualquier incumplimiento del formato o del invariante.
    pub fn leer(bytes: &[u8]) -> Result<Diario, ErrorDiario> {
        if bytes.len() > TOPE_DIARIO {
            return Err(ErrorDiario::DemasiadoGrande);
        }
        let texto = std::str::from_utf8(bytes).map_err(|_| ErrorDiario::NoEsTexto)?;
        let raiz = json::leer(texto).map_err(ErrorDiario::Json)?;
        let raiz = campos::objeto_exacto(&raiz, "diario", "", &CAMPOS_DIARIO)?;

        // El formato primero: uno de otra versión puede tener otra forma y lo que importa
        // decir es eso, no qué campo no entiende.
        let formato = campos::entero(raiz, "formato", "formato", u64::MAX)?;
        if formato != FORMATO {
            return Err(ErrorDiario::FormatoDesconocido { formato });
        }
        let op = match campos::campo(raiz, "operacion", "operacion")? {
            Valor::Nulo => None,
            v => Some(leer_operacion(v)?),
        };
        let restauracion = match campos::campo(raiz, "restauracion", "restauracion")? {
            Valor::Nulo => None,
            v => Some(v),
        };
        let fase = Fase::desde_texto(campos::texto(raiz, "fase", "fase")?, op, restauracion)?;
        let base = match campos::campo(raiz, "base", "base")? {
            Valor::Nulo => None,
            v => Some(base::leer_base(v)?),
        };
        if base.is_some() && !admite_base(&fase) {
            return Err(ErrorDiario::CampoFueraDeFase { campo: "base" });
        }
        let mayor_vista = match campos::campo(raiz, "mayor_vista", "mayor_vista")? {
            Valor::Nulo => None,
            Valor::Texto(t) => Some(campos::version_canonica(t, "mayor_vista")?),
            _ => return Err(campos::tipo_erroneo("mayor_vista").into()),
        };
        let lista = campos::lista(raiz, "conservados", "conservados")?;
        if lista.len() > MAX_CONSERVADOS {
            return Err(ErrorDiario::DemasiadosConservados);
        }
        let mut conservados: Vec<Conservado> = Vec::with_capacity(lista.len());
        for (i, v) in lista.iter().enumerate() {
            let c = leer_conservado(v, i)?;
            if conservados.iter().any(|previo| previo.version == c.version) {
                return Err(ErrorDiario::ConservadoDuplicado { version: c.version });
            }
            conservados.push(c);
        }
        Ok(Diario {
            fase,
            base,
            mayor_vista,
            conservados,
        })
    }

    /// El diario como texto JSON con sangría de dos espacios y el orden de campos de la
    /// cabecera; [`Diario::leer`] lo devuelve idéntico.
    ///
    /// # Errors
    /// [`ErrorDiario::DemasiadoGrande`] si el texto superaría [`TOPE_DIARIO`] (el lector lo
    /// rechazaría); [`ErrorDiario::Json`] solo si el escritor de JSON rechaza el valor
    /// (profundidad), que con esta forma no ocurre; se propaga en vez de ocultarlo.
    pub fn a_texto(&self) -> Result<String, ErrorDiario> {
        let operacion = match self.fase.operacion() {
            None => Valor::Nulo,
            Some(op) => json::objeto([
                ("anterior", Valor::Texto(op.anterior.to_string())),
                (
                    "sha256_anterior",
                    Valor::Texto(op.huella_anterior.to_string()),
                ),
                ("nueva", Valor::Texto(op.nueva.to_string())),
                ("sha256_nueva", Valor::Texto(op.huella_nueva.to_string())),
            ]),
        };
        let conservados = self
            .conservados
            .iter()
            .map(|c| {
                json::objeto([
                    ("version", Valor::Texto(c.version.to_string())),
                    ("sha256", Valor::Texto(c.huella.to_string())),
                    (
                        "esquema_max",
                        c.esquema_max
                            .map_or(Valor::Nulo, |e| Valor::Numero(f64::from(e))),
                    ),
                    ("copia", base::copia_a_json(c.copia.as_ref())),
                ])
            })
            .collect();
        let raiz = json::objeto([
            ("formato", Valor::Numero(FORMATO as f64)),
            ("fase", Valor::Texto(self.fase.nombre().to_string())),
            ("operacion", operacion),
            (
                "restauracion",
                base::restauracion_a_json(self.fase.restauracion()),
            ),
            ("base", base::base_a_json(self.base.as_ref())),
            (
                "mayor_vista",
                self.mayor_vista
                    .map_or(Valor::Nulo, |v| Valor::Texto(v.to_string())),
            ),
            ("conservados", Valor::Lista(conservados)),
        ]);
        let texto = json::escribir_sangrado(&raiz).map_err(ErrorDiario::Json)?;
        if texto.len() > TOPE_DIARIO {
            return Err(ErrorDiario::DemasiadoGrande);
        }
        Ok(texto)
    }

    /// Escribe el diario en `ruta` de forma atómica (temporal, sincronizado y renombrado: un
    /// corte deja el diario viejo entero o el nuevo entero, nunca a medias).
    ///
    /// # Errors
    /// [`ErrorDiario::Io`] si la escritura falla; el fichero anterior queda intacto.
    pub fn guardar(&self, ruta: &Path) -> Result<(), ErrorDiario> {
        let texto = self.a_texto()?;
        escritura_atomica::escribir(ruta, texto.as_bytes()).map_err(|e| error_io(ruta, &e))
    }

    /// Pasa a la fase `hacia` y lo guarda en `ruta` ANTES de que quien llama ejecute la acción
    /// que esa fase anuncia (si el guardado falla, el diario en memoria vuelve a como estaba y la
    /// acción no debe hacerse). Anotar la fase en la que ya se está no hace nada: la recuperación
    /// puede repetir un paso sin que eso sea un error.
    ///
    /// # Errors
    /// [`ErrorDiario::TransicionIlegal`], [`ErrorDiario::OperacionDistinta`],
    /// [`ErrorDiario::SinConservado`], [`ErrorDiario::SinCopia`],
    /// [`ErrorDiario::DemasiadosConservados`] si el paso no es legal; [`ErrorDiario::Io`] y
    /// [`ErrorDiario::DemasiadoGrande`] si no se pudo guardar.
    pub fn anotar(&mut self, ruta: &Path, hacia: Fase) -> Result<(), ErrorDiario> {
        if self.fase == hacia {
            return Ok(());
        }
        // Sobre una copia: ni un paso ilegal ni un guardado fallido dejan el diario en memoria
        // distinto del que hay en disco.
        let mut siguiente = self.clone();
        siguiente.transitar(hacia)?;
        siguiente.guardar(ruta)?;
        *self = siguiente;
        Ok(())
    }

    /// Aplica en memoria el paso a `hacia` si es legal. Tabla de pasos legales (lo demás es
    /// [`ErrorDiario::TransicionIlegal`]; donde hay dos operaciones deben ser la misma):
    ///
    /// - `reposo` → `preparando` (empieza una actualización) | `volviendo` (vuelta pedida a mano;
    ///   su anterior debe estar conservado con esa huella) | `restaurando` (vuelta a mano que
    ///   antes restaura la base: origen manual, paso `copiar`, conservado con esa huella y con
    ///   copia previa).
    /// - `preparando` → `colocando` | `reposo` (se abandona).
    /// - `colocando` → `colocado` (el anterior pasa a la lista de conservados con lo anotado de la
    ///   base) | `reposo` (se deshizo la colocación).
    /// - `colocado` → `reposo` (confirmada) | `volviendo` | `restaurando` (origen colocada, paso
    ///   `copiar`, conservado con copia previa).
    /// - `restaurando` → `restaurando` en el paso siguiente (mismo origen y apartado) |
    ///   `volviendo` (solo tras `hecha`) | su fase de origen, `colocado` o `reposo` (se deshizo;
    ///   solo antes de `hecha`, cuando la base vuelve a ser la de antes).
    /// - `volviendo` → `reposo` (el anterior sale de la lista: vuelve a ser el ejecutable).
    ///
    /// Lo anotado de la base solo sobrevive en `preparando` y `colocando`.
    fn transitar(&mut self, hacia: Fase) -> Result<(), ErrorDiario> {
        use PasoRestauracion::Hecha;
        let ilegal = ErrorDiario::TransicionIlegal {
            desde: self.fase.nombre(),
            hacia: hacia.nombre(),
        };
        let misma = |a: &Operacion, b: &Operacion| {
            if a == b {
                Ok(())
            } else {
                Err(ErrorDiario::OperacionDistinta)
            }
        };
        // Una restauración solo empieza por su primer paso y desde el origen que declara.
        let empieza = |r: &Restauracion, origen: Origen| {
            r.origen == origen && r.paso == PasoRestauracion::Copiar
        };
        let efecto = match (&self.fase, &hacia) {
            (Fase::Reposo, Fase::Preparando(_)) => Efecto::Ninguno,
            (Fase::Reposo, Fase::Volviendo(op)) => {
                self.exigir_conservado(op)?;
                Efecto::Ninguno
            }
            (Fase::Reposo, Fase::Restaurando(r)) => {
                if !empieza(r, Origen::Manual) {
                    return Err(ilegal);
                }
                self.exigir_copia(&r.op)?;
                Efecto::Ninguno
            }
            (Fase::Reposo, Fase::Reposo | Fase::Colocando(_) | Fase::Colocado(_)) => {
                return Err(ilegal)
            }
            (Fase::Preparando(a), Fase::Colocando(b)) => {
                misma(a, b)?;
                Efecto::Ninguno
            }
            (Fase::Preparando(_), Fase::Reposo) => Efecto::Ninguno,
            (
                Fase::Preparando(_),
                Fase::Preparando(_) | Fase::Colocado(_) | Fase::Restaurando(_) | Fase::Volviendo(_),
            ) => return Err(ilegal),
            (Fase::Colocando(a), Fase::Colocado(b)) => {
                misma(a, b)?;
                Efecto::Conservar
            }
            (Fase::Colocando(_), Fase::Reposo) => Efecto::Ninguno,
            (
                Fase::Colocando(_),
                Fase::Preparando(_)
                | Fase::Colocando(_)
                | Fase::Restaurando(_)
                | Fase::Volviendo(_),
            ) => return Err(ilegal),
            (Fase::Colocado(_), Fase::Reposo) => Efecto::Ninguno,
            (Fase::Colocado(a), Fase::Volviendo(b)) => {
                misma(a, b)?;
                Efecto::Ninguno
            }
            (Fase::Colocado(a), Fase::Restaurando(r)) => {
                misma(a, &r.op)?;
                if !empieza(r, Origen::Colocada) {
                    return Err(ilegal);
                }
                self.exigir_copia(&r.op)?;
                Efecto::Ninguno
            }
            (Fase::Colocado(_), Fase::Preparando(_) | Fase::Colocando(_) | Fase::Colocado(_)) => {
                return Err(ilegal)
            }
            (Fase::Restaurando(a), Fase::Restaurando(b)) => {
                misma(&a.op, &b.op)?;
                if a.siguiente() != Some(*b) {
                    return Err(ilegal);
                }
                Efecto::Ninguno
            }
            (Fase::Restaurando(a), Fase::Volviendo(b)) => {
                misma(&a.op, b)?;
                if a.paso != Hecha {
                    return Err(ilegal);
                }
                Efecto::Ninguno
            }
            (Fase::Restaurando(a), Fase::Colocado(b)) => {
                misma(&a.op, b)?;
                if a.paso == Hecha || a.origen != Origen::Colocada {
                    return Err(ilegal);
                }
                Efecto::Ninguno
            }
            (Fase::Restaurando(a), Fase::Reposo) => {
                if a.paso == Hecha || a.origen != Origen::Manual {
                    return Err(ilegal);
                }
                Efecto::Ninguno
            }
            (Fase::Restaurando(_), Fase::Preparando(_) | Fase::Colocando(_)) => return Err(ilegal),
            (Fase::Volviendo(_), Fase::Reposo) => Efecto::Retirar,
            (
                Fase::Volviendo(_),
                Fase::Preparando(_)
                | Fase::Colocando(_)
                | Fase::Colocado(_)
                | Fase::Restaurando(_)
                | Fase::Volviendo(_),
            ) => return Err(ilegal),
        };
        // La operación de la fase de partida (la de llegada puede ser `reposo`).
        let op = self.fase.operacion().copied();
        match (efecto, op) {
            (Efecto::Ninguno, _) | (Efecto::Conservar | Efecto::Retirar, None) => {}
            (Efecto::Conservar, Some(op)) => {
                self.conservados.retain(|c| c.version != op.anterior);
                if self.conservados.len() >= MAX_CONSERVADOS {
                    return Err(ErrorDiario::DemasiadosConservados);
                }
                // Lo anotado de la base durante la preparación viaja con el ejecutable que se
                // conserva: es lo que la vuelta necesitará saber de él.
                let base = self.base.take();
                self.conservados.push(Conservado {
                    version: op.anterior,
                    huella: op.huella_anterior,
                    esquema_max: base.as_ref().map(|b| b.esquema_max),
                    copia: base.and_then(|b| b.copia),
                });
            }
            (Efecto::Retirar, Some(op)) => {
                self.conservados.retain(|c| c.version != op.anterior);
            }
        }
        self.fase = hacia;
        if !admite_base(&self.fase) {
            self.base = None;
        }
        Ok(())
    }

    /// Exige que el anterior de `op` esté conservado con su huella.
    fn exigir_conservado(&self, op: &Operacion) -> Result<&Conservado, ErrorDiario> {
        self.conservado(op.anterior)
            .filter(|c| c.huella == op.huella_anterior)
            .ok_or(ErrorDiario::SinConservado {
                version: op.anterior,
            })
    }

    /// Exige que el anterior de `op` esté conservado con su huella y con copia previa de la base.
    fn exigir_copia(&self, op: &Operacion) -> Result<(), ErrorDiario> {
        match self.exigir_conservado(op)?.copia {
            Some(_) => Ok(()),
            None => Err(ErrorDiario::SinCopia {
                version: op.anterior,
            }),
        }
    }

    /// Anota lo de la base para la operación en preparación (especificación 3.4, paso 5) y lo
    /// guarda en `ruta` ANTES de colocar: el esquema máximo que abre el ejecutable que se deja y,
    /// si se hizo, la copia previa. La regla «si el nuevo sube el esquema, la copia es
    /// obligatoria» es de [`crate::actualizador::vuelta::copia_obligatoria`]; aquí se hace
    /// cumplir. Anotar otra vez sustituye lo anotado.
    ///
    /// # Errors
    /// [`ErrorDiario::BaseFueraDePreparando`] fuera de `preparando`;
    /// [`ErrorDiario::FaltaCopiaPrevia`] si el esquema sube y no hay copia; [`ErrorDiario::Io`] y
    /// [`ErrorDiario::DemasiadoGrande`] si no se pudo guardar (el diario en memoria no cambia).
    pub fn anotar_base(
        &mut self,
        ruta: &Path,
        esquema_max: u32,
        esquema_nuevo: u32,
        copia: Option<CopiaBase>,
    ) -> Result<(), ErrorDiario> {
        if !matches!(self.fase, Fase::Preparando(_)) {
            return Err(ErrorDiario::BaseFueraDePreparando);
        }
        if copia.is_none()
            && crate::actualizador::vuelta::copia_obligatoria(esquema_nuevo, esquema_max)
        {
            return Err(ErrorDiario::FaltaCopiaPrevia);
        }
        let mut siguiente = self.clone();
        siguiente.base = Some(BaseDelAnterior { esquema_max, copia });
        siguiente.guardar(ruta)?;
        *self = siguiente;
        Ok(())
    }

    /// Anota que NO hay base que copiar (la instalación aún no la ha creado): solo el esquema
    /// máximo del ejecutable que se deja. La regla de la copia obligatoria protege datos que
    /// existen; sin base no hay nada que perder y exigirla impediría actualizar una instalación
    /// recién hecha.
    ///
    /// # Errors
    /// Los de [`Diario::anotar_base`] salvo [`ErrorDiario::FaltaCopiaPrevia`].
    pub fn anotar_base_ausente(
        &mut self,
        ruta: &Path,
        esquema_max: u32,
    ) -> Result<(), ErrorDiario> {
        // Con el esquema nuevo igual al máximo, la regla de la copia no se aplica: es la forma de
        // decir «no hay base» sin duplicar el resto de la anotación.
        self.anotar_base(ruta, esquema_max, esquema_max, None)
    }

    /// Lo anotado de la base para la operación en curso (solo en `preparando` y `colocando`).
    pub fn base(&self) -> Option<&BaseDelAnterior> {
        self.base.as_ref()
    }

    /// Fase actual.
    pub fn fase(&self) -> &Fase {
        &self.fase
    }

    /// La mayor versión vista publicada, si alguna.
    pub fn mayor_vista(&self) -> Option<Version> {
        self.mayor_vista
    }

    /// Anota en memoria que se ha visto publicada `v` (se queda con la mayor). Quien llama
    /// guarda con [`Diario::guardar`].
    pub fn registrar_vista(&mut self, v: Version) {
        self.mayor_vista = Some(self.mayor_vista.map_or(v, |m| m.max(v)));
    }

    /// ¿Es `v` un retroceso respecto a lo ya visto? Estrictamente MENOR que la mayor vista: una
    /// versión igual a la vista es el reintento de la misma actualización, no un retroceso.
    pub fn es_retroceso(&self, v: Version) -> bool {
        self.mayor_vista.is_some_and(|m| v < m)
    }

    /// Los conservados, en el orden en que se guardaron.
    pub fn conservados(&self) -> &[Conservado] {
        &self.conservados
    }

    /// El conservado de la versión `v`, si lo hay.
    pub fn conservado(&self, v: Version) -> Option<&Conservado> {
        self.conservados.iter().find(|c| c.version == v)
    }

    /// Quita `v` de la lista de conservados (su fichero ya se borró o ya no existe). Devuelve si
    /// estaba.
    ///
    /// # Errors
    /// [`ErrorDiario::FueraDeReposo`] si hay una operación en curso: entonces el conservado es
    /// el camino de vuelta y no se toca.
    pub fn retirar_conservado(&mut self, v: Version) -> Result<bool, ErrorDiario> {
        if self.fase != Fase::Reposo {
            return Err(ErrorDiario::FueraDeReposo);
        }
        let antes = self.conservados.len();
        self.conservados.retain(|c| c.version != v);
        Ok(self.conservados.len() != antes)
    }
}

fn leer_operacion(valor: &Valor) -> Result<Operacion, ErrorDiario> {
    let o = campos::objeto_exacto(valor, "operacion", "operacion.", &CAMPOS_OPERACION)?;
    let version = |nombre: &str| -> Result<Version, ErrorDiario> {
        let ruta = format!("operacion.{nombre}");
        Ok(campos::version_canonica(
            campos::texto(o, nombre, &ruta)?,
            &ruta,
        )?)
    };
    Operacion::nueva(
        version("anterior")?,
        huella(o, "sha256_anterior", "operacion.sha256_anterior")?,
        version("nueva")?,
        huella(o, "sha256_nueva", "operacion.sha256_nueva")?,
    )
}

fn leer_conservado(valor: &Valor, indice: usize) -> Result<Conservado, ErrorDiario> {
    let donde = format!("conservados[{indice}]");
    let prefijo = format!("{donde}.");
    let o = campos::objeto_exacto(valor, &donde, &prefijo, &CAMPOS_CONSERVADO)?;
    let ruta = |c: &str| format!("{prefijo}{c}");
    let version = campos::version_canonica(
        campos::texto(o, "version", &ruta("version"))?,
        &ruta("version"),
    )?;
    Ok(Conservado {
        version,
        huella: huella(o, "sha256", &ruta("sha256"))?,
        esquema_max: base::leer_esquema(
            campos::campo(o, "esquema_max", &ruta("esquema_max"))?,
            &ruta("esquema_max"),
        )?,
        copia: base::leer_copia(campos::campo(o, "copia", &ruta("copia"))?, &ruta("copia"))?,
    })
}

fn huella(o: &Objeto, nombre: &str, ruta: &str) -> Result<Huella, ErrorDiario> {
    Huella::leer(campos::texto(o, nombre, ruta)?).map_err(|causa| ErrorDiario::Huella {
        campo: ruta.to_string(),
        causa,
    })
}

#[cfg(test)]
#[path = "pruebas_diario.rs"]
mod pruebas;
#[cfg(test)]
#[path = "pruebas_diario_base.rs"]
mod pruebas_base;
