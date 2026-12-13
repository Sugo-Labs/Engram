//! Manifiesto de una release: dueño de su FORMA (qué campos tiene, con qué tipos y topes), de su
//! lectura estricta y de su escritura. Dice qué versión es, qué esquema de base y qué protocolo
//! del demonio lleva, y para cada plataforma el artefacto con su tamaño y su huella.
//!
//! Formato (JSON; este módulo es el ÚNICO que conoce los nombres de los campos):
//!
//! ```json
//! {
//!   "version": "5.0.0",
//!   "esquema": 2,
//!   "proto": 1,
//!   "emitido": "2026-12-06T10:00:00.000Z",
//!   "activos": [
//!     { "objetivo": "x86_64-pc-windows-msvc",
//!       "nombre": "engram-5.0.0-x86_64-pc-windows-msvc.exe",
//!       "bytes": 12345678,
//!       "sha256": "<64 dígitos hexadecimales en minúscula>" }
//!   ]
//! }
//! ```
//!
//! Qué exige el lector ([`Manifiesto::leer`]), todo con error y nunca con pánico:
//! - Entrada de hasta [`TOPE_MANIFIESTO`] bytes, UTF-8, un objeto JSON con EXACTAMENTE esos cinco
//!   campos (ni uno más ni uno menos) y los tipos indicados; lo mismo en cada activo.
//! - `version` en forma canónica `X.Y.Z` (sin `v`), `esquema` y `proto` enteros que caben en
//!   `u32`, `emitido` en la forma canónica de [`iso_desde_ms`] (UTC, con milisegundos y `Z`).
//! - Cada activo: `objetivo` es una tripleta; `nombre` es un [`NombreArtefacto`]; `bytes` va de 1
//!   a [`TOPE_ACTIVO`]; `sha256` es una [`Huella`] canónica.
//! - Para un objetivo conocido, `nombre` es EXACTAMENTE `Objetivo::artefacto(version)`: el
//!   manifiesto no puede mandar a un fichero con otro nombre (otra versión, otra plataforma) bajo
//!   su firma. Una release no repite objetivo.
//! - Un activo de un objetivo que esta versión del ejecutable no conoce (una plataforma añadida
//!   después) se VALIDA igual en forma pero no se guarda: se cuenta en [`Manifiesto::ignorados`].
//!   Rechazar el manifiesto entero impediría a todos los clientes viejos actualizarse el día que
//!   se publique un objetivo nuevo.
//! - La VSIX de la extensión de VS Code figura como un activo MÁS, con `objetivo` =
//!   `vsix-<destino>` (la tabla objetivo ↔ destino ↔ nombre es de [`Objetivo`]). Sin campo nuevo ni
//!   cambio de la forma canónica: un cliente anterior a la extensión no reconoce esa cadena como
//!   tripleta y la cuenta entre los ignorados, así que sigue aceptando el manifiesto. Aquí se
//!   guardan APARTE de los activos del ejecutable ([`Manifiesto::extensiones`],
//!   [`Manifiesto::extension_para`]) y se les exige lo mismo que a un ejecutable de objetivo
//!   conocido: `nombre` EXACTAMENTE `Objetivo::vsix(version)` (misma versión que el motor: una sola
//!   para todo) y una por objetivo. Un `vsix-*` de destino desconocido se ignora como una tripleta
//!   desconocida. Las VSIX no cuentan para «al menos un activo»: una release sin ejecutable no
//!   sirve a nadie aunque traiga extensiones.
//!
//! Lectura de la red: SOLO por [`Manifiesto::verificar`], que es la única puerta de confianza y
//! devuelve un [`ManifiestoVerificado`], el único tipo que aceptarán el canal y el flujo del
//! actualizador. Su orden es fijo:
//!
//! 1. El tope de tamaño (antes de calcular nada sobre bytes que pueden ser hostiles).
//! 2. La FIRMA ([`super::firma`]) sobre los bytes EXACTOS recibidos, con la clave que el
//!    [`Llavero`] dé para el identificador de la firma. Nada se interpreta antes.
//! 3. El lector estricto (las reglas de arriba).
//! 4. La FORMA CANÓNICA: los bytes recibidos tienen que ser, byte a byte, los que escribe
//!    [`Manifiesto::a_texto`] (JSON con sangría de dos espacios, campos en el orden de la
//!    cabecera, sin salto final). El lector de JSON del motor fusiona las claves repetidas (gana la
//!    última, como `JSON.parse`) y tolera espacios y otras formas de escribir el mismo número o
//!    texto; sin esta regla, un manifiesto firmado podría decir dos cosas según quién lo leyera. Con
//!    ella, quien firma solo puede publicar lo que este lector entiende. Los activos de objetivos
//!    desconocidos se conservan en esa comparación (se reescribe el árbol leído, no el
//!    [`Manifiesto`], que los descarta): un manifiesto con plataformas nuevas sigue valiendo.
//!
//! [`Manifiesto::leer`] sigue siendo público para el lado del publicador (validar lo que va a
//! firmar) y para las pruebas: lo que devuelve es un [`Manifiesto`], que nada del flujo acepta.
//!
//! Nombres publicados: el manifiesto es [`NOMBRE_MANIFIESTO`] y su firma, [`NOMBRE_FIRMA`], los dos
//! en la misma release.
//!
//! Puerta pública: [`Manifiesto`], [`ManifiestoVerificado`], [`Activo`], [`ErrorManifiesto`],
//! [`ErrorVerificacion`], [`TOPE_MANIFIESTO`], [`TOPE_ACTIVO`], [`MAX_ACTIVOS`],
//! [`NOMBRE_MANIFIESTO`], [`NOMBRE_FIRMA`].

use super::campos::{self, ErrorCampo, MAX_ENTERO_EXACTO};
use super::firma::{ErrorFirmaPublicada, FirmaPublicada};
use super::llavero::{Hueco, IdClave, Llavero};
use super::objetivo::{ErrorNombreArtefacto, NombreArtefacto, Objetivo};
use super::version::{ErrorVersion, Version};
use crate::cifra::{ErrorHuella, Huella};
use crate::compat_js::fecha::{iso_desde_ms, ms_desde_iso};
use crate::error::ErrorJson;
use crate::json::{self, Objeto, Valor};
use std::fmt;

/// Nombre del fichero del manifiesto en una release.
pub const NOMBRE_MANIFIESTO: &str = "manifiesto.json";

/// Nombre del fichero de firma del manifiesto, junto a él en la misma release.
pub const NOMBRE_FIRMA: &str = "manifiesto.sig";

/// Tamaño máximo de un manifiesto. El real mide menos de 2 KiB; el tope es un cortafuegos contra
/// una respuesta hostil, independiente del tope general de la red.
pub const TOPE_MANIFIESTO: usize = 64 * 1024;

/// Tamaño máximo declarable de un artefacto: 1 GiB. Un ejecutable de Engram pesa decenas de MiB;
/// el tope existe para que un manifiesto no pueda pedir llenar el disco, y para que el espacio
/// libre que exigirá el flujo (varias veces el activo) sea un número sensato.
pub const TOPE_ACTIVO: u64 = 1 << 30;

/// Máximo de entradas en `activos` (conocidas o no). Con cinco objetivos, 32 deja holgura.
pub const MAX_ACTIVOS: usize = 32;

const CAMPOS_MANIFIESTO: [&str; 5] = ["version", "esquema", "proto", "emitido", "activos"];
const CAMPOS_ACTIVO: [&str; 4] = ["objetivo", "nombre", "bytes", "sha256"];

/// Por qué un manifiesto no es válido.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorManifiesto {
    /// Más bytes que [`TOPE_MANIFIESTO`].
    DemasiadoGrande {
        /// Bytes recibidos.
        bytes: usize,
    },
    /// No es UTF-8.
    NoEsTexto,
    /// No es JSON.
    Json(ErrorJson),
    /// La raíz (o un activo) no es un objeto.
    NoEsObjeto {
        /// Qué elemento: `manifiesto` o `activos[i]`.
        donde: String,
    },
    /// Falta un campo obligatorio.
    CampoAusente {
        /// Ruta del campo.
        campo: String,
    },
    /// Hay un campo que el formato no define.
    CampoDesconocido {
        /// Nombre del campo, recortado.
        campo: String,
    },
    /// El campo existe pero no tiene el tipo JSON esperado.
    TipoErroneo {
        /// Ruta del campo.
        campo: String,
    },
    /// Un número que no es entero, es negativo o no cabe en su rango.
    NumeroFueraDeRango {
        /// Ruta del campo.
        campo: String,
    },
    /// `version` no es una versión válida.
    Version(ErrorVersion),
    /// `version` es válida pero no está en forma canónica (lleva `v`).
    VersionNoCanonica {
        /// El texto recibido, recortado.
        texto: String,
    },
    /// `emitido` no es una fecha en forma canónica.
    FechaInvalida,
    /// `activos` está vacío.
    SinActivos,
    /// `activos` tiene más de [`MAX_ACTIVOS`] entradas.
    DemasiadosActivos {
        /// Entradas recibidas.
        entradas: usize,
    },
    /// `objetivo` no tiene forma de tripleta (minúsculas, cifras, `_`, `.` y `-`; 1 a 64).
    ObjetivoMalFormado {
        /// Índice del activo.
        indice: usize,
    },
    /// `nombre` no es un nombre de artefacto válido.
    Nombre {
        /// Índice del activo.
        indice: usize,
        /// Causa.
        causa: ErrorNombreArtefacto,
    },
    /// El `nombre` de un objetivo conocido no es el que corresponde a su versión y plataforma.
    NombreNoCanonico {
        /// Tripleta del activo.
        objetivo: &'static str,
    },
    /// `sha256` no es una huella válida.
    Huella {
        /// Índice del activo.
        indice: usize,
        /// Causa.
        causa: ErrorHuella,
    },
    /// `bytes` fuera de `1..=`[`TOPE_ACTIVO`].
    TamanoFueraDeTope {
        /// Índice del activo.
        indice: usize,
        /// Valor declarado.
        bytes: u64,
    },
    /// Dos activos del mismo objetivo.
    ActivoDuplicado {
        /// Tripleta repetida.
        objetivo: &'static str,
    },
    /// El manifiesto no trae artefacto para este objetivo.
    SinActivoParaObjetivo {
        /// Tripleta buscada.
        objetivo: &'static str,
    },
    /// El `nombre` de una VSIX de destino conocido no es el que corresponde a su versión y destino.
    ExtensionNoCanonica {
        /// Destino de VS Code de la VSIX.
        destino: &'static str,
    },
    /// Dos VSIX del mismo destino.
    ExtensionDuplicada {
        /// Destino repetido.
        destino: &'static str,
    },
    /// El manifiesto no trae VSIX para este objetivo.
    SinExtensionParaObjetivo {
        /// Destino de VS Code buscado.
        destino: &'static str,
    },
    /// Válido para el lector pero no escrito en la forma canónica (espacios, orden de campos,
    /// claves repetidas, otra escritura de un número o un texto).
    NoCanonico,
}

impl fmt::Display for ErrorManifiesto {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DemasiadoGrande { bytes } => write!(
                f,
                "el manifiesto ocupa {bytes} bytes y el tope es {TOPE_MANIFIESTO}"
            ),
            Self::NoEsTexto => write!(f, "el manifiesto no es texto UTF-8"),
            Self::Json(e) => write!(f, "el manifiesto no es JSON válido: {e}"),
            Self::NoEsObjeto { donde } => write!(f, "{donde} no es un objeto JSON"),
            Self::CampoAusente { campo } => write!(f, "falta el campo «{campo}»"),
            Self::CampoDesconocido { campo } => write!(f, "campo desconocido «{campo}»"),
            Self::TipoErroneo { campo } => write!(f, "el campo «{campo}» tiene un tipo erróneo"),
            Self::NumeroFueraDeRango { campo } => {
                write!(f, "el campo «{campo}» no es un entero en su rango")
            }
            Self::Version(e) => write!(f, "versión del manifiesto: {e}"),
            Self::VersionNoCanonica { texto } => {
                write!(f, "la versión «{texto}» debe escribirse sin «v» (X.Y.Z)")
            }
            Self::FechaInvalida => write!(
                f,
                "«emitido» debe ser una fecha UTC AAAA-MM-DDTHH:MM:SS.mmmZ"
            ),
            Self::SinActivos => write!(f, "el manifiesto no trae ningún activo"),
            Self::DemasiadosActivos { entradas } => write!(
                f,
                "el manifiesto trae {entradas} activos y el tope es {MAX_ACTIVOS}"
            ),
            Self::ObjetivoMalFormado { indice } => {
                write!(
                    f,
                    "el objetivo del activo {indice} no tiene forma de tripleta"
                )
            }
            Self::Nombre { indice, causa } => write!(f, "nombre del activo {indice}: {causa}"),
            Self::NombreNoCanonico { objetivo } => write!(
                f,
                "el nombre del activo de {objetivo} no es el que corresponde a esta versión"
            ),
            Self::Huella { indice, causa } => write!(f, "huella del activo {indice}: {causa}"),
            Self::TamanoFueraDeTope { indice, bytes } => write!(
                f,
                "el activo {indice} declara {bytes} bytes (debe estar entre 1 y {TOPE_ACTIVO})"
            ),
            Self::ActivoDuplicado { objetivo } => {
                write!(f, "dos activos para el mismo objetivo {objetivo}")
            }
            Self::SinActivoParaObjetivo { objetivo } => {
                write!(f, "esta release no trae ejecutable para {objetivo}")
            }
            Self::ExtensionNoCanonica { destino } => write!(
                f,
                "el nombre de la VSIX de {destino} no es el que corresponde a esta versión"
            ),
            Self::ExtensionDuplicada { destino } => {
                write!(f, "dos VSIX para el mismo destino {destino}")
            }
            Self::SinExtensionParaObjetivo { destino } => {
                write!(
                    f,
                    "esta release no trae extensión de VS Code para {destino}"
                )
            }
            Self::NoCanonico => write!(f, "el manifiesto no está escrito en su forma canónica"),
        }
    }
}

impl std::error::Error for ErrorManifiesto {}

/// Por qué un manifiesto recibido no es de confianza.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorVerificacion {
    /// La firma no se acepta (formato, llavero o firma).
    Firma(ErrorFirmaPublicada),
    /// La firma vale, pero el manifiesto no cumple el formato o su forma canónica.
    Manifiesto(ErrorManifiesto),
}

impl fmt::Display for ErrorVerificacion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Firma(e) => write!(f, "{e}"),
            Self::Manifiesto(e) => write!(f, "manifiesto firmado pero no válido: {e}"),
        }
    }
}

impl std::error::Error for ErrorVerificacion {}

/// Las reglas de forma comunes viven en [`campos`]; el manifiesto las publica con sus nombres de
/// error de siempre.
impl From<ErrorCampo> for ErrorManifiesto {
    fn from(e: ErrorCampo) -> Self {
        match e {
            ErrorCampo::NoEsObjeto { donde } => Self::NoEsObjeto { donde },
            ErrorCampo::Ausente { campo } => Self::CampoAusente { campo },
            ErrorCampo::Desconocido { campo } => Self::CampoDesconocido { campo },
            ErrorCampo::TipoErroneo { campo } => Self::TipoErroneo { campo },
            ErrorCampo::FueraDeRango { campo } => Self::NumeroFueraDeRango { campo },
            ErrorCampo::Version { causa, .. } => Self::Version(causa),
            ErrorCampo::VersionNoCanonica { texto, .. } => Self::VersionNoCanonica { texto },
        }
    }
}

/// Un artefacto de la release para un objetivo conocido. Datos planos: lo que liga un activo con
/// su versión (el nombre canónico) lo comprueba [`Manifiesto::nuevo`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activo {
    /// Plataforma a la que sirve.
    pub objetivo: Objetivo,
    /// Nombre del fichero publicado.
    pub nombre: NombreArtefacto,
    /// Tamaño exacto en bytes.
    pub bytes: u64,
    /// SHA-256 del fichero.
    pub sha256: Huella,
}

/// Manifiesto válido de una release. Invariante (la fija [`Manifiesto::con_extensiones`], única
/// puerta de construcción): al menos un activo de ejecutable, a lo sumo [`MAX_ACTIVOS`] entradas
/// entre ejecutables y VSIX, un activo y una VSIX como mucho por objetivo, nombre canónico y
/// tamaño en `1..=`[`TOPE_ACTIVO`], fecha representable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifiesto {
    version: Version,
    esquema: u32,
    proto: u32,
    emitido_ms: i64,
    activos: Vec<Activo>,
    extensiones: Vec<Activo>,
    ignorados: usize,
}

impl Manifiesto {
    /// Construye un manifiesto SIN extensiones (una release solo de ejecutables). Es
    /// [`Manifiesto::con_extensiones`] con la lista vacía: una sola definición de qué es válido.
    ///
    /// # Errors
    /// Los de [`Manifiesto::con_extensiones`].
    pub fn nuevo(
        version: Version,
        esquema: u32,
        proto: u32,
        emitido_ms: i64,
        activos: Vec<Activo>,
    ) -> Result<Manifiesto, ErrorManifiesto> {
        Manifiesto::con_extensiones(version, esquema, proto, emitido_ms, activos, Vec::new())
    }

    /// Construye un manifiesto validando su invariante. Lo usan el lector y quien emite
    /// manifiestos (la herramienta de emisión, las pruebas): ambos lados comparten una sola
    /// definición de qué es válido. `extensiones` son las VSIX, con el mismo tipo de dato que un
    /// ejecutable; su `objetivo` es el del que las lleva dentro y su `nombre` es el de
    /// [`Objetivo::vsix`].
    ///
    /// # Errors
    /// [`ErrorManifiesto`]: sin activos de ejecutable, demasiadas entradas, duplicado, nombre no
    /// canónico, tamaño fuera de tope o fecha no representable.
    pub fn con_extensiones(
        version: Version,
        esquema: u32,
        proto: u32,
        emitido_ms: i64,
        activos: Vec<Activo>,
        extensiones: Vec<Activo>,
    ) -> Result<Manifiesto, ErrorManifiesto> {
        if activos.is_empty() {
            return Err(ErrorManifiesto::SinActivos);
        }
        let entradas = activos.len() + extensiones.len();
        if entradas > MAX_ACTIVOS {
            return Err(ErrorManifiesto::DemasiadosActivos { entradas });
        }
        if ms_desde_iso(&iso_desde_ms(emitido_ms)) != Some(emitido_ms) {
            return Err(ErrorManifiesto::FechaInvalida);
        }
        for (indice, a) in activos.iter().enumerate() {
            if a.nombre != a.objetivo.artefacto(&version) {
                return Err(ErrorManifiesto::NombreNoCanonico {
                    objetivo: a.objetivo.tripleta(),
                });
            }
            if !tamano_valido(a.bytes) {
                return Err(ErrorManifiesto::TamanoFueraDeTope {
                    indice,
                    bytes: a.bytes,
                });
            }
            if activos
                .iter()
                .take(indice)
                .any(|previo| previo.objetivo == a.objetivo)
            {
                return Err(ErrorManifiesto::ActivoDuplicado {
                    objetivo: a.objetivo.tripleta(),
                });
            }
        }
        for (i, a) in extensiones.iter().enumerate() {
            let destino = a.objetivo.destino_vsix();
            if a.nombre != a.objetivo.vsix(&version) {
                return Err(ErrorManifiesto::ExtensionNoCanonica { destino });
            }
            // El índice es la posición en `activos` del manifiesto escrito: los ejecutables
            // primero y las VSIX detrás, como las escribe `a_texto`.
            if !tamano_valido(a.bytes) {
                return Err(ErrorManifiesto::TamanoFueraDeTope {
                    indice: activos.len() + i,
                    bytes: a.bytes,
                });
            }
            if extensiones
                .iter()
                .take(i)
                .any(|previa| previa.objetivo == a.objetivo)
            {
                return Err(ErrorManifiesto::ExtensionDuplicada { destino });
            }
        }
        Ok(Manifiesto {
            version,
            esquema,
            proto,
            emitido_ms,
            activos,
            extensiones,
            ignorados: 0,
        })
    }

    /// La ÚNICA puerta de confianza para un manifiesto que viene de fuera: comprueba la firma de
    /// `bytes_firma` sobre los bytes exactos de `bytes_manifiesto` con `llavero`, y solo entonces
    /// lo lee y exige su forma canónica (orden y porqué en la cabecera del módulo).
    ///
    /// # Errors
    /// [`ErrorVerificacion::Firma`] si la firma no se acepta (también con el llavero vacío);
    /// [`ErrorVerificacion::Manifiesto`] si excede el tope, si el lector lo rechaza (con el error
    /// del lector) o si no está en forma canónica.
    pub fn verificar(
        bytes_manifiesto: &[u8],
        bytes_firma: &[u8],
        llavero: &Llavero,
    ) -> Result<ManifiestoVerificado, ErrorVerificacion> {
        comprobar_tope(bytes_manifiesto).map_err(ErrorVerificacion::Manifiesto)?;
        let firma = FirmaPublicada::leer(bytes_firma).map_err(ErrorVerificacion::Firma)?;
        let hueco = firma
            .comprobar(bytes_manifiesto, llavero)
            .map_err(ErrorVerificacion::Firma)?;
        let raiz = analizar(bytes_manifiesto).map_err(ErrorVerificacion::Manifiesto)?;
        let manifiesto = desde_arbol(&raiz).map_err(ErrorVerificacion::Manifiesto)?;
        // Un error del escritor solo puede venir de la profundidad, que este árbol ya validado no
        // alcanza; si ocurriera, tampoco habría forma canónica con la que coincidir.
        let no_canonico = ErrorVerificacion::Manifiesto(ErrorManifiesto::NoCanonico);
        let canonica = forma_canonica(&raiz).map_err(|_| no_canonico.clone())?;
        if canonica.as_bytes() != bytes_manifiesto {
            return Err(no_canonico);
        }
        Ok(ManifiestoVerificado {
            manifiesto,
            clave: firma.id(),
            hueco,
        })
    }

    /// Lee un manifiesto de sus bytes SIN comprobar firma: para el lado del publicador y las
    /// pruebas. Lo que viene de la red entra por [`Manifiesto::verificar`].
    ///
    /// # Errors
    /// [`ErrorManifiesto`] ante cualquier incumplimiento del formato.
    pub fn leer(bytes: &[u8]) -> Result<Manifiesto, ErrorManifiesto> {
        desde_arbol(&analizar(bytes)?)
    }

    /// El manifiesto como texto JSON en su FORMA CANÓNICA (ver `forma_canonica`). Es lo que se
    /// firma y publica: el lector lo devuelve idéntico (`leer(a_texto())`) y
    /// [`Manifiesto::verificar`] solo acepta estos bytes.
    ///
    /// # Errors
    /// [`ErrorJson`] solo si el escritor de JSON rechaza el valor (profundidad), que con esta
    /// forma plana no ocurre; se propaga en vez de ocultarlo.
    pub fn a_texto(&self) -> Result<String, ErrorJson> {
        let escrito = |objetivo: String, a: &Activo| {
            json::objeto([
                ("objetivo", Valor::Texto(objetivo)),
                ("nombre", Valor::Texto(a.nombre.como_texto().to_string())),
                ("bytes", Valor::Numero(a.bytes as f64)),
                ("sha256", Valor::Texto(a.sha256.to_string())),
            ])
        };
        // Primero los ejecutables y detrás las VSIX: el orden que `con_extensiones` da por hecho
        // al numerar los activos en sus errores.
        let activos = self
            .activos
            .iter()
            .map(|a| escrito(a.objetivo.tripleta().to_string(), a))
            .chain(
                self.extensiones
                    .iter()
                    .map(|a| escrito(a.objetivo.id_vsix(), a)),
            )
            .collect();
        let raiz = json::objeto([
            ("version", Valor::Texto(self.version.to_string())),
            ("esquema", Valor::Numero(f64::from(self.esquema))),
            ("proto", Valor::Numero(f64::from(self.proto))),
            ("emitido", Valor::Texto(iso_desde_ms(self.emitido_ms))),
            ("activos", Valor::Lista(activos)),
        ]);
        forma_canonica(&raiz)
    }

    /// El activo de `objetivo`.
    ///
    /// # Errors
    /// [`ErrorManifiesto::SinActivoParaObjetivo`] si la release no lo trae.
    pub fn activo_para(&self, objetivo: Objetivo) -> Result<&Activo, ErrorManifiesto> {
        self.activos.iter().find(|a| a.objetivo == objetivo).ok_or(
            ErrorManifiesto::SinActivoParaObjetivo {
                objetivo: objetivo.tripleta(),
            },
        )
    }

    /// La VSIX de `objetivo`.
    ///
    /// # Errors
    /// [`ErrorManifiesto::SinExtensionParaObjetivo`] si la release no la trae.
    pub fn extension_para(&self, objetivo: Objetivo) -> Result<&Activo, ErrorManifiesto> {
        self.extensiones
            .iter()
            .find(|a| a.objetivo == objetivo)
            .ok_or(ErrorManifiesto::SinExtensionParaObjetivo {
                destino: objetivo.destino_vsix(),
            })
    }

    /// Versión de la release.
    pub fn version(&self) -> Version {
        self.version
    }

    /// `user_version` de la base con la que trabaja esta release: si sube respecto al ejecutable
    /// instalado hay migración y hace falta copia previa.
    pub fn esquema(&self) -> u32 {
        self.esquema
    }

    /// Número de protocolo del demonio de esta release: si cambia, los relés abiertos fallarán
    /// hasta reiniciar el cliente.
    pub fn proto(&self) -> u32 {
        self.proto
    }

    /// Instante de emisión, en milisegundos de época UTC.
    pub fn emitido_ms(&self) -> i64 {
        self.emitido_ms
    }

    /// Los activos de ejecutable de objetivos conocidos.
    pub fn activos(&self) -> &[Activo] {
        &self.activos
    }

    /// Las VSIX de destinos conocidos.
    pub fn extensiones(&self) -> &[Activo] {
        &self.extensiones
    }

    /// Cuántos activos de objetivos que este ejecutable no conoce traía la release y se han
    /// descartado (el contador que impide que se ignoren en silencio).
    pub fn ignorados(&self) -> usize {
        self.ignorados
    }
}

/// El tope de tamaño, lo primero que se mira de unos bytes ajenos.
fn comprobar_tope(bytes: &[u8]) -> Result<(), ErrorManifiesto> {
    if bytes.len() > TOPE_MANIFIESTO {
        return Err(ErrorManifiesto::DemasiadoGrande { bytes: bytes.len() });
    }
    Ok(())
}

/// Bytes → árbol JSON, con el tope y la exigencia de UTF-8.
fn analizar(bytes: &[u8]) -> Result<Valor, ErrorManifiesto> {
    comprobar_tope(bytes)?;
    let texto = std::str::from_utf8(bytes).map_err(|_| ErrorManifiesto::NoEsTexto)?;
    json::leer(texto).map_err(ErrorManifiesto::Json)
}

/// El lector estricto sobre el árbol ya analizado.
fn desde_arbol(raiz: &Valor) -> Result<Manifiesto, ErrorManifiesto> {
    let raiz = campos::objeto_exacto(raiz, "manifiesto", "", &CAMPOS_MANIFIESTO)?;

    let version = campos::version_canonica(campos::texto(raiz, "version", "version")?, "version")?;
    let esquema = entero_u32(raiz, "esquema")?;
    let proto = entero_u32(raiz, "proto")?;
    let emitido = campos::texto(raiz, "emitido", "emitido")?;
    let emitido_ms = ms_desde_iso(emitido)
        .filter(|ms| iso_desde_ms(*ms) == emitido)
        .ok_or(ErrorManifiesto::FechaInvalida)?;

    let lista = campos::lista(raiz, "activos", "activos")?;
    if lista.len() > MAX_ACTIVOS {
        return Err(ErrorManifiesto::DemasiadosActivos {
            entradas: lista.len(),
        });
    }
    let mut conocidos = Vec::with_capacity(lista.len());
    let mut extensiones = Vec::new();
    let mut ignorados = 0usize;
    for (indice, entrada) in lista.iter().enumerate() {
        match leer_activo(entrada, indice)? {
            ActivoLeido::Conocido(a) => conocidos.push(a),
            ActivoLeido::Extension(a) => extensiones.push(a),
            ActivoLeido::Desconocido => ignorados += 1,
        }
    }
    // `con_extensiones` repite el tope de entradas sobre los conocidos y valida el resto del
    // invariante. Que TODOS los activos fuesen de objetivos desconocidos (o solo VSIX) deja
    // `conocidos` vacío: la release es válida pero no sirve a nadie, y eso es `SinActivos` (no hay
    // nada que actualizar con ella), no un manifiesto aceptado.
    let mut m =
        Manifiesto::con_extensiones(version, esquema, proto, emitido_ms, conocidos, extensiones)?;
    m.ignorados = ignorados;
    Ok(m)
}

/// Un manifiesto cuya firma ha comprobado [`Manifiesto::verificar`], su ÚNICO constructor: tener
/// uno es la prueba, por tipos, de que vino firmado por una clave del llavero y en forma canónica.
/// Sin `Default` ni campos públicos a propósito.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifiestoVerificado {
    manifiesto: Manifiesto,
    clave: IdClave,
    hueco: Hueco,
}

impl ManifiestoVerificado {
    /// El contenido.
    pub fn manifiesto(&self) -> &Manifiesto {
        &self.manifiesto
    }

    /// Identificador de la clave que lo firmó.
    pub fn clave(&self) -> IdClave {
        self.clave
    }

    /// Hueco del llavero de esa clave (una release firmada con la siguiente indica rotación).
    pub fn hueco(&self) -> Hueco {
        self.hueco
    }
}

/// La forma canónica de un árbol de manifiesto: JSON con sangría de dos espacios
/// ([`json::escribir_sangrado`]), los campos de la raíz en el orden de `CAMPOS_MANIFIESTO` y los de
/// cada activo en el de `CAMPOS_ACTIVO`, sin salto final. Un solo dueño del orden: tanto
/// [`Manifiesto::a_texto`] como la comprobación de [`Manifiesto::verificar`] pasan por aquí, así que
/// lo que escribe el uno es exactamente lo que exige la otra. Reescribe el ÁRBOL (no un
/// [`Manifiesto`]): conserva los activos de objetivos desconocidos tal como vinieron.
fn forma_canonica(raiz: &Valor) -> Result<String, ErrorJson> {
    let mut r = ordenado(raiz, &CAMPOS_MANIFIESTO);
    if let Valor::Objeto(o) = &mut r {
        if let Some(Valor::Lista(activos)) = o.obtener_mut("activos") {
            for a in activos.iter_mut() {
                *a = ordenado(a, &CAMPOS_ACTIVO);
            }
        }
    }
    json::escribir_sangrado(&r)
}

/// Copia de un objeto con solo los `campos` dados, en ese orden. Lo que no es objeto se copia
/// tal cual (no pasa el lector, así que la comparación de bytes lo rechaza igual).
fn ordenado(valor: &Valor, campos: &[&str]) -> Valor {
    match valor.como_objeto() {
        Some(o) => {
            let mut nuevo = Objeto::new();
            for c in campos {
                if let Some(v) = o.obtener(c) {
                    nuevo.insertar(*c, v.clone());
                }
            }
            Valor::Objeto(nuevo)
        }
        None => valor.clone(),
    }
}

enum ActivoLeido {
    /// Ejecutable de un objetivo conocido.
    Conocido(Activo),
    /// VSIX de un destino conocido.
    Extension(Activo),
    /// Tripleta o `vsix-*` que este ejecutable no conoce: validado en forma y descartado.
    Desconocido,
}

fn leer_activo(entrada: &Valor, indice: usize) -> Result<ActivoLeido, ErrorManifiesto> {
    let donde = format!("activos[{indice}]");
    let prefijo = format!("{donde}.");
    let o = campos::objeto_exacto(entrada, &donde, &prefijo, &CAMPOS_ACTIVO)?;
    let ruta = |c: &str| format!("{prefijo}{c}");

    let triple = campos::texto(o, "objetivo", &ruta("objetivo"))?;
    if !es_tripleta(triple) {
        return Err(ErrorManifiesto::ObjetivoMalFormado { indice });
    }
    let nombre = NombreArtefacto::leer(campos::texto(o, "nombre", &ruta("nombre"))?)
        .map_err(|causa| ErrorManifiesto::Nombre { indice, causa })?;
    let bytes = campos::entero(o, "bytes", &ruta("bytes"), MAX_ENTERO_EXACTO)?;
    let sha256 = Huella::leer(campos::texto(o, "sha256", &ruta("sha256"))?)
        .map_err(|causa| ErrorManifiesto::Huella { indice, causa })?;
    if !tamano_valido(bytes) {
        return Err(ErrorManifiesto::TamanoFueraDeTope { indice, bytes });
    }
    let activo = |objetivo| Activo {
        objetivo,
        nombre,
        bytes,
        sha256,
    };
    // Una `vsix-<destino>` conocida y una tripleta conocida no se pisan: la tabla de `Objetivo`
    // garantiza (y una prueba fija) que ninguna id de VSIX es una tripleta.
    Ok(match Objetivo::desde_tripleta(triple) {
        Some(objetivo) => ActivoLeido::Conocido(activo(objetivo)),
        None => match Objetivo::desde_id_vsix(triple) {
            Some(objetivo) => ActivoLeido::Extension(activo(objetivo)),
            None => ActivoLeido::Desconocido,
        },
    })
}

/// Un artefacto de 0 bytes no existe y uno por encima de [`TOPE_ACTIVO`] no se acepta. Una sola
/// definición para el lector y para [`Manifiesto::nuevo`].
fn tamano_valido(bytes: u64) -> bool {
    (1..=TOPE_ACTIVO).contains(&bytes)
}

/// Una tripleta bien formada: 1 a 64 caracteres de `[a-z0-9_.-]`.
fn es_tripleta(texto: &str) -> bool {
    !texto.is_empty()
        && texto.len() <= 64
        && texto.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'.' | b'-')
        })
}

fn entero_u32(o: &Objeto, nombre: &str) -> Result<u32, ErrorManifiesto> {
    Ok(campos::entero(o, nombre, nombre, u64::from(u32::MAX))? as u32)
}
