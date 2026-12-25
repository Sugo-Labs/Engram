//! Almacén de Engram: SQLite adoptada (`adoptadas/sqlite/`) con FFI propio y vectores propios.
//!
//! Piezas: el envoltorio de SQLite ([`sqlite`]), el esquema con sus migraciones ([`esquema`]), el
//! índice de vectores en memoria con la búsqueda de vecinos ([`vectores`]), la lectura y la
//! transacción que lo mantienen coherente con SQLite ([`transaccion`]) y la puerta [`Almacen`] que
//! lo une todo. Las operaciones por dominio son funciones libres que reciben [`Lectura`] o
//! [`Transaccion`]: [`memorias`], [`pendientes`] (con el handoff), [`meta`], el tipo de fila
//! [`modelo`], [`uso`], [`estadisticas`], [`sesiones`], [`experimentos`] y [`colmena`]; [`grafo`]
//! (entidades, co-recall, aristas semánticas y PMI); [`ciclo`] (supersesión, cadenas, hermanas,
//! reflexión y contradicciones); y [`recuperacion`] (candidatos del `recall`, duplicados, hermanas
//! obsoletas, rango léxico, topics y puentes del grafo); [`capas`] (registro de capas de
//! preferencias y su pregunta «¿qué capas delata esta ruta?»), [`marcas`] (marcas de los hooks) y
//! [`preferencias`] (el conjunto de preferencias: plan, revisiones y restauración; único que las
//! escribe).
//!
//! Por qué una sola conexión dentro de [`Almacen`] y no varias (especificación §7.2): las
//! operaciones duran fracciones de milisegundo y con varias conexiones un lector en mitad de su
//! instantánea podría ver la copia en memoria ya actualizada por otro hilo (ids cuya fila aún no
//! ve). El demonio lo guarda tras un `Mutex`; `Conexion` es `Send` y no `Sync`.
//!
//! El arnés diferencial contra Node (`diferencial/`) solo existe con `cargo test`: es la mitad de
//! Rust de la prueba operación a operación de las operaciones de dominio.
//!
//! Puerta pública: [`Almacen`], [`Opciones`], [`ModoAlmacen`], [`InformeApertura`],
//! [`AvisoAlmacen`], [`Lectura`], [`Transaccion`], [`Vecino`], [`Espacio`], y los módulos
//! [`esquema`], [`sqlite`] y [`vectores`].

#[forbid(unsafe_code)]
pub mod capas;
#[forbid(unsafe_code)]
pub mod ciclo;
#[forbid(unsafe_code)]
pub mod colmena;
#[forbid(unsafe_code)]
pub mod consola;
#[forbid(unsafe_code)]
pub mod cosecha;
#[forbid(unsafe_code)]
pub mod esquema;
#[forbid(unsafe_code)]
pub mod estadisticas;
#[forbid(unsafe_code)]
pub mod experimentos;
#[forbid(unsafe_code)]
pub mod fusion_topics;
#[forbid(unsafe_code)]
pub mod grafo;
#[forbid(unsafe_code)]
pub mod id;
#[forbid(unsafe_code)]
pub mod mantenimiento;
#[forbid(unsafe_code)]
pub mod marcas;
#[forbid(unsafe_code)]
pub mod memorias;
#[forbid(unsafe_code)]
pub mod meta;
#[forbid(unsafe_code)]
pub mod modelo;
#[forbid(unsafe_code)]
pub mod muestreo;
#[forbid(unsafe_code)]
/// Nombres de proyecto unidos (`nombres_proyecto.rs`).
pub mod nombres_proyecto;
#[forbid(unsafe_code)]
pub mod pendientes;
#[forbid(unsafe_code)]
pub(crate) mod poda;
#[forbid(unsafe_code)]
pub mod preferencias;
#[forbid(unsafe_code)]
pub mod recuperacion;
#[forbid(unsafe_code)]
pub mod sesiones;
pub mod sqlite;
#[forbid(unsafe_code)]
pub mod telemetria;
#[forbid(unsafe_code)]
pub mod trafico;
#[forbid(unsafe_code)]
pub mod transaccion;
#[forbid(unsafe_code)]
pub mod uso;
#[forbid(unsafe_code)]
pub mod vectores;
#[forbid(unsafe_code)]
pub mod vivas;

/// Reconstrucción de bases desde volcados congelados de Node (solo pruebas).
#[cfg(any(test, feature = "volcados-de-pruebas"))]
#[doc(hidden)]
pub mod volcado;

#[cfg(test)]
pub(crate) mod diferencial;
#[cfg(test)]
mod pruebas;
#[cfg(test)]
pub(crate) mod pruebas_comunes;
#[cfg(test)]
mod pruebas_dominio;
#[cfg(test)]
mod pruebas_mantenimiento;
#[cfg(test)]
mod pruebas_marcas;
#[cfg(test)]
mod pruebas_perfil;
#[cfg(test)]
mod pruebas_privacidad;
#[cfg(test)]
pub(crate) mod pruebas_sin_lesson;
#[cfg(test)]
mod pruebas_uso_y_salud;

use std::cell::Cell;
use std::path::PathBuf;

pub use esquema::{Espacio, InformeEsquema, PerfilEmbebedor, PERFIL_POR_DEFECTO};
pub use id::{IdJs, IdMemoria};
pub use sqlite::Sincronizacion;
pub use transaccion::{Lectura, Transaccion};
pub use vectores::{InformeIndice, OrigenCarga, Vecino};

use esquema::{
    absorber, clasificar_vec0, comprobar_fichero_propio, existe_tabla, leer_version, VERSION_MAXIMA,
};
use sqlite::{Conexion, GuardaDeTransaccion, ModoApertura, TipoTransaccion};
use vectores::IndiceVectorial;

use crate::compat_js::ahora_ms;
use crate::error::ErrorAlmacen;

/// Quién abre el fichero (decisión 2 del dueño). La única diferencia hoy es qué hacen con las
/// `vec0` que un Engram 4.x recree sobre un fichero ya migrado (§2.7): el demonio las absorbe SIN
/// retirarlas (hay otro proceso escribiendo; quitárselas dejaría a ese Node sin tablas), el
/// mantenimiento las absorbe y las retira, y el solo lectura no toca nada y solo avisa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModoAlmacen {
    /// Demonio de Rust, el único abridor habitual.
    Demonio,
    /// Órdenes de mantenimiento (`engram almacen ...`), normalmente con el demonio parado.
    Mantenimiento,
    /// Solo lectura: no migra ni escribe; sobre un fichero de Node sin migrar carga los vectores
    /// desde sus `vec0` (decisión 1 a del dueño).
    SoloLectura,
}

impl ModoAlmacen {
    /// Si este modo BORRA las `vec0` que absorbe: solo el mantenimiento (único escritor). El
    /// demonio las absorbe sin retirarlas porque otro proceso (un Node vivo) puede seguir
    /// escribiendo en ellas. Dueño único de la regla: la usan la apertura y la recarga.
    #[must_use]
    pub fn retira_vec0(self) -> bool {
        self == ModoAlmacen::Mantenimiento
    }
}

/// Opciones de apertura.
#[derive(Debug, Clone)]
pub struct Opciones {
    /// Ruta del fichero `memories.db`.
    pub ruta: PathBuf,
    /// Perfil del embebedor: se compara con el sellado en el fichero y da la dimensión del índice.
    pub perfil: PerfilEmbebedor,
    /// Durabilidad (decisión 6 del dueño: `Completa`).
    pub sincronizacion: Sincronizacion,
    /// Quién abre.
    pub modo: ModoAlmacen,
    /// Reloj en milisegundos; las pruebas lo congelan.
    pub reloj: fn() -> i64,
    /// `ENGRAM_EMBEDDER_STRICT=1`: un perfil sellado distinto del activo es un error al abrir en
    /// vez de un aviso ([`Opciones::segun_config`]).
    pub estricto: bool,
}

impl Opciones {
    /// Opciones de producción para `ruta`: perfil por defecto, durabilidad completa, modo demonio
    /// y reloj del sistema.
    pub fn nuevas(ruta: impl Into<PathBuf>) -> Opciones {
        Opciones {
            ruta: ruta.into(),
            perfil: PERFIL_POR_DEFECTO,
            sincronizacion: Sincronizacion::Completa,
            modo: ModoAlmacen::Demonio,
            reloj: ahora_ms,
            estricto: false,
        }
    }

    /// Fija el perfil activo y la severidad desde la configuración: quien abre el almacén para
    /// servir lo pide aquí, en vez de leer las variables por su cuenta. `ENGRAM_EMBEDDER_STRICT`
    /// solo vale con el texto exacto `1`, como en Node (`=== '1'`).
    pub fn segun_config(mut self, config: &crate::config::Config) -> Opciones {
        self.perfil = PerfilEmbebedor::desde_config(config);
        self.estricto = config.texto("ENGRAM_EMBEDDER_STRICT") == Some("1");
        self
    }
}

/// Algo que `health` debe contar sobre el almacén (no es un error: el almacén funciona).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AvisoAlmacen {
    /// El diario no quedó en WAL (sistema de ficheros sin soporte, o solo lectura sobre otro modo).
    SinWal,
    /// Vectores dejados fuera del índice por ser de memorias inexistentes o de tipos no embebibles.
    VectoresAjenos {
        /// Espacio de vectores afectado.
        espacio: Espacio,
        /// Vectores dejados fuera.
        cantidad: u64,
    },
    /// Vectores dejados fuera del índice por longitud, valores o norma inválidos.
    VectoresMalformados {
        /// Espacio de vectores afectado.
        espacio: Espacio,
        /// Vectores dejados fuera.
        cantidad: u64,
    },
    /// Un espacio no se pudo cargar entero (forma de `vec0` desconocida, otra dimensión...).
    EspacioOmitido {
        /// Espacio de vectores que no se cargó.
        espacio: Espacio,
        /// Por qué no se pudo cargar.
        motivo: String,
    },
    /// Hay `vec0` declaradas en un fichero ya migrado (un Engram 4.x las recreó): `absorbidas`
    /// dice si el almacén ya copió sus vectores a las tablas nuevas.
    Vec0Reaparecidas {
        /// `true` si el almacén ya copió esos vectores a las tablas nuevas.
        absorbidas: bool,
    },
    /// Una `vec0` de Node de un espacio que no se pudo copiar (otra dimensión, otro perfil del
    /// embebedor, forma desconocida) se conserva intacta en la base: no se absorbe ni se retira,
    /// y sus memorias se reembeben. Es distinta de [`AvisoAlmacen::Vec0Reaparecidas`], que habla
    /// de `vec0` que SÍ se pueden copiar.
    Vec0Conservada {
        /// Espacio de vectores de la `vec0` conservada.
        espacio: Espacio,
        /// Por qué no se pudo copiar.
        motivo: String,
    },
}

/// Una frase por aviso: la ÚNICA redacción, compartida por `engram almacen` y por el registro del
/// demonio, para que un mismo aviso no se lea distinto según quién lo cuente.
impl std::fmt::Display for AvisoAlmacen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AvisoAlmacen::SinWal => write!(f, "el diario no está en modo WAL"),
            AvisoAlmacen::VectoresAjenos { espacio, cantidad } => write!(
                f,
                "{cantidad} vectores de {} sin memoria o de tipo no embebible (`reparar` los retira)",
                espacio.etiqueta()
            ),
            AvisoAlmacen::VectoresMalformados { espacio, cantidad } => write!(
                f,
                "{cantidad} vectores de {} malformados (`reparar` los retira)",
                espacio.etiqueta()
            ),
            AvisoAlmacen::EspacioOmitido { espacio, motivo } => {
                write!(f, "espacio {} sin cargar: {motivo}", espacio.etiqueta())
            }
            AvisoAlmacen::Vec0Reaparecidas { absorbidas: true } => {
                write!(f, "un Engram 4.x recreó las vec0 y sus vectores se absorbieron")
            }
            AvisoAlmacen::Vec0Reaparecidas { absorbidas: false } => write!(
                f,
                "hay vec0 declaradas en un fichero ya migrado (un Engram 4.x las recreó); `migrar` las absorbe"
            ),
            AvisoAlmacen::Vec0Conservada { espacio, motivo } => write!(
                f,
                "la vec0 de {} se conserva intacta en la base porque no se pudo copiar ({motivo}); los vectores de sus memorias los rellena `engram preparar`",
                espacio.etiqueta()
            ),
        }
    }
}

/// Qué hizo [`Almacen::abrir`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InformeApertura {
    /// Lo que hizo la preparación del esquema (`None` en solo lectura, que no escribe).
    pub esquema: Option<InformeEsquema>,
    /// Lo que cargó el índice de vectores.
    pub indice: InformeIndice,
    /// Avisos para `health`.
    pub avisos: Vec<AvisoAlmacen>,
    /// Líneas `clave: corpus=… vs activo=…` del perfil del embebedor sellado que no coincide con
    /// el activo (vacío si coincide o aún no estaba sellado). Aparte de `avisos` porque no es
    /// algo que Node cuente en `health`, sino un aviso al abrir: ver [`InformeApertura::aviso_de_perfil`].
    pub perfil_incompatible: Vec<String>,
}

impl InformeApertura {
    /// El texto del aviso de perfil incompatible, si lo hay, para que quien abrió lo deje en su
    /// registro o en stderr (Node: `console.error` dentro de `openDatabase`).
    pub fn aviso_de_perfil(&self) -> Option<String> {
        (!self.perfil_incompatible.is_empty())
            .then(|| meta::texto_de_incompatibilidad(&self.perfil_incompatible))
    }

    /// La línea que anuncia que ESTA apertura migró el almacén (esquema, copia previa, vectores
    /// trasladados y huérfanos), para que quien abrió la deje en su registro o en stderr. `None` en
    /// aperturas normales y en bases nuevas. Mismo cauce que [`InformeApertura::aviso_de_perfil`];
    /// el texto lo posee [`InformeEsquema::anuncio`].
    pub fn aviso_de_migracion(&self) -> Option<String> {
        self.esquema.as_ref().and_then(InformeEsquema::anuncio)
    }
}

/// El almacén abierto: conexión de SQLite e índice de vectores coherente con ella.
pub struct Almacen {
    conexion: Conexion,
    indice: IndiceVectorial,
    /// `PRAGMA data_version` visto en la última carga: si cambia, otro proceso escribió.
    version_datos: i64,
    /// De dónde sale el índice (tablas, o `vec0` en un fichero de Node sin migrar).
    origen: OrigenCarga,
    avisos: Vec<AvisoAlmacen>,
    opciones: Opciones,
    /// Un `ROLLBACK` falló y la conexión no es de fiar: la siguiente operación la reabre.
    para_reabrir: Cell<bool>,
    /// Hay que mirar si reaparecieron `vec0` aunque `data_version` no lo diga (la carga ocurrió
    /// dentro de una transacción y no se pudo absorber en ese momento).
    revisar_vec0: bool,
}

/// Modo de apertura de la conexión que corresponde a un modo del almacén.
fn modo_de_conexion(m: ModoAlmacen) -> ModoApertura {
    match m {
        ModoAlmacen::SoloLectura => ModoApertura::SoloLectura,
        ModoAlmacen::Demonio | ModoAlmacen::Mantenimiento => ModoApertura::LecturaEscritura,
    }
}

/// ¿Existe el fichero y tiene contenido? Un fichero inexistente o vacío es una base nueva y no hay
/// nada que proteger.
fn fichero_con_contenido(ruta: &std::path::Path) -> bool {
    std::fs::metadata(ruta).is_ok_and(|m| m.len() > 0)
}

/// Comprobaciones de un fichero que se va a abrir SIN escribir (solo lectura): mismas negativas
/// que `esquema::preparar` (DA-10): sin `memories` no es de Engram, y un esquema futuro no se
/// interpreta. Devuelve el `user_version`.
fn comprobar_fichero(c: &Conexion) -> Result<u32, ErrorAlmacen> {
    if !existe_tabla(c, "memories")? {
        return Err(ErrorAlmacen::NoEsEngram {
            ruta: c.ruta().display().to_string(),
        });
    }
    let version = leer_version(c)?;
    match u32::try_from(version) {
        Ok(v) if v <= VERSION_MAXIMA => Ok(v),
        _ => Err(ErrorAlmacen::EsquemaFuturo {
            version,
            maxima: VERSION_MAXIMA,
        }),
    }
}

/// Ejecuta `f` sobre una instantánea coherente: si ya hay transacción abierta la usa; si no, abre
/// una `DEFERRED` solo para leer y la cierra. La carga del índice lee varias sentencias (`COUNT`,
/// `JOIN`, sombras de `vec0`) que deben ver el mismo estado aunque otro proceso esté escribiendo.
fn en_instantanea<T>(
    c: &Conexion,
    f: impl FnOnce(&Conexion) -> Result<T, ErrorAlmacen>,
) -> Result<T, ErrorAlmacen> {
    if c.en_transaccion() {
        return f(c);
    }
    // Solo se lee: no hay nada que confirmar y el `ROLLBACK` de la guarda (también si `f` entra en
    // pánico, M4-01) es lo más barato. Si falla, el error que importa es el de la lectura.
    let _guarda = GuardaDeTransaccion::abrir(c, TipoTransaccion::Diferida, None)?;
    f(c)
}

/// Carga el índice y lee `data_version` en la MISMA instantánea. Leer la versión antes de cargar
/// (y no después) hace que una escritura ajena que se cuele entre las dos cosas se vea en la
/// siguiente comprobación y provoque otra recarga, en vez de perderse.
fn cargar(
    c: &Conexion,
    origen: OrigenCarga,
    dimension: usize,
) -> Result<(IndiceVectorial, InformeIndice, i64), ErrorAlmacen> {
    en_instantanea(c, |c| {
        let version = c.version_de_datos()?;
        let (indice, informe) = match origen {
            OrigenCarga::Tablas => IndiceVectorial::cargar_de_tablas(c, dimension)?,
            OrigenCarga::Vec0 => IndiceVectorial::cargar_de_vec0(c, dimension)?,
        };
        Ok((indice, informe, version))
    })
}

/// Avisos que se derivan de una carga.
fn avisos_de(
    informe: &InformeIndice,
    wal: bool,
    vec0: Option<bool>,
    conservadas: &[(Espacio, String)],
) -> Vec<AvisoAlmacen> {
    let mut avisos = Vec::new();
    if !wal {
        avisos.push(AvisoAlmacen::SinWal);
    }
    for e in Espacio::TODOS {
        let i = informe.de(e);
        if i.ajenos > 0 {
            avisos.push(AvisoAlmacen::VectoresAjenos {
                espacio: e,
                cantidad: i.ajenos,
            });
        }
        if i.malformados > 0 {
            avisos.push(AvisoAlmacen::VectoresMalformados {
                espacio: e,
                cantidad: i.malformados,
            });
        }
        if let Some(motivo) = &i.omitido {
            avisos.push(AvisoAlmacen::EspacioOmitido {
                espacio: e,
                motivo: motivo.clone(),
            });
        }
    }
    if let Some(absorbidas) = vec0 {
        avisos.push(AvisoAlmacen::Vec0Reaparecidas { absorbidas });
    }
    for (espacio, motivo) in conservadas {
        avisos.push(AvisoAlmacen::Vec0Conservada {
            espacio: *espacio,
            motivo: motivo.clone(),
        });
    }
    avisos
}

impl Almacen {
    /// Abre el almacén.
    ///
    /// En escritura (demonio o mantenimiento): abre la conexión, deja el esquema en la última
    /// versión ([`esquema::preparar_con_perfil`]: migra, absorbe lo que un Engram 4.x escribiera y
    /// hace la copia previa si procede), REABRE la conexión si tocó vectores (tras migrar, la que
    /// migró conserva en memoria la definición vieja de las `vec0` y daría `no such module`) y
    /// carga el índice desde las tablas nuevas.
    ///
    /// En solo lectura: no escribe nada. Con el esquema 2 carga desde las tablas; con un fichero
    /// de Node sin migrar (esquema 0 o 1) carga desde las `vec0` con el decodificador de la
    /// migración (decisión 1 a del dueño).
    ///
    /// # Errors
    ///
    /// [`ErrorAlmacen`] si el fichero no se puede abrir, no es una base de Engram, es de una
    /// versión futura, falla la migración o su copia previa, o no se puede cargar el índice de
    /// vectores.
    pub fn abrir(opciones: Opciones) -> Result<(Almacen, InformeApertura), ErrorAlmacen> {
        let modo = modo_de_conexion(opciones.modo);
        if modo == ModoApertura::LecturaEscritura && fichero_con_contenido(&opciones.ruta) {
            // Un fichero ya existente se comprueba en SOLO LECTURA antes de abrirlo para escribir:
            // la apertura de escritura fija el diario WAL y crea ficheros laterales, o sea, toca el
            // fichero aunque después se niegue a migrarlo (DA-10).
            let sonda = Conexion::abrir(
                &opciones.ruta,
                ModoApertura::SoloLectura,
                opciones.sincronizacion,
            )?;
            comprobar_fichero_propio(&sonda)?;
        }
        let mut conexion = Conexion::abrir(&opciones.ruta, modo, opciones.sincronizacion)?;
        let (esquema, origen) = if modo == ModoApertura::SoloLectura {
            let version = comprobar_fichero(&conexion)?;
            let origen = if version >= 2 {
                OrigenCarga::Tablas
            } else {
                OrigenCarga::Vec0
            };
            (None, origen)
        } else {
            let informe = esquema::preparar_con_perfil(
                &conexion,
                &opciones.perfil,
                opciones.modo.retira_vec0(),
            )?;
            if informe.copia_previa.is_some() || informe.absorcion.is_some() {
                // Solo se migró un fichero con objetos (copia previa) o se absorbieron `vec0`:
                // en ambos casos esta conexión conoce definiciones que ya no existen.
                drop(conexion);
                conexion = Conexion::abrir(&opciones.ruta, modo, opciones.sincronizacion)?;
            }
            (Some(informe), OrigenCarga::Tablas)
        };

        let (indice, informe_indice, version_datos) =
            cargar(&conexion, origen, opciones.perfil.dimension)?;
        let declaradas = if origen == OrigenCarga::Tablas {
            clasificar_vec0(&conexion, &opciones.perfil)?
        } else {
            Default::default()
        };
        let vec0 = match (&esquema, origen) {
            // Absorbidas durante la preparación: constancia para `health`.
            (Some(e), _) if e.absorcion.is_some() => Some(true),
            // Fichero ya migrado con `vec0` COPIABLES y sin poder absorberlas (solo lectura). Las
            // conservadas a propósito no son «reaparecidas»: tienen su propio aviso.
            (None, OrigenCarga::Tablas) if declaradas.copiables => Some(false),
            _ => None,
        };
        let avisos = avisos_de(
            &informe_indice,
            conexion.wal_activo(),
            vec0,
            &declaradas.conservadas,
        );
        let mut almacen = Almacen {
            conexion,
            indice,
            version_datos,
            origen,
            avisos: avisos.clone(),
            opciones,
            para_reabrir: Cell::new(false),
            revisar_vec0: false,
        };
        // Como `ensureEmbedderProfile` de Node, tras migrar: en escritura sella las claves que
        // falten con el perfil activo y devuelve las que chocan; en solo lectura no escribe y solo
        // compara. Con `estricto` el fichero no se entrega (se suelta aquí).
        let perfil_incompatible = if modo == ModoApertura::SoloLectura {
            meta::diferencias_de_perfil(&almacen.conexion, &almacen.opciones.perfil)?
        } else {
            let perfil = almacen.opciones.perfil.clone();
            almacen.escribir(|t| meta::asegurar_perfil(t, &perfil))?
        };
        if almacen.opciones.estricto && !perfil_incompatible.is_empty() {
            return Err(ErrorAlmacen::PerfilIncompatible {
                diferencias: perfil_incompatible,
            });
        }
        let informe = InformeApertura {
            esquema,
            indice: informe_indice,
            avisos,
            perfil_incompatible,
        };
        Ok((almacen, informe))
    }

    /// El índice de vectores confirmado (para informes de memoria y comprobaciones).
    pub fn indice(&self) -> &IndiceVectorial {
        &self.indice
    }

    /// Avisos vigentes para `health`.
    pub fn avisos(&self) -> &[AvisoAlmacen] {
        &self.avisos
    }

    /// El perfil de embebedor con el que se abrió este almacén (el activo según la configuración).
    /// Quien re-embebe el corpus debe sellar ESTE perfil y no el por defecto: la apertura compara
    /// contra él, y con otro GGUF configurado un sello distinto deja la base inabrible en modo
    /// estricto.
    pub fn perfil(&self) -> &PerfilEmbebedor {
        &self.opciones.perfil
    }

    /// De dónde sale el índice.
    pub fn origen(&self) -> OrigenCarga {
        self.origen
    }

    /// Lo que toca hacer ANTES de cada operación y fuera de cualquier transacción: reabrir si un
    /// `ROLLBACK` falló, y recargar el índice si otro proceso escribió (`PRAGMA data_version`,
    /// una sentencia en caché: microsegundos; cambia solo con escrituras AJENAS, las propias no
    /// lo mueven, §4.6).
    ///
    /// Si además reaparecieron tablas `vec0` (un Engram 4.x abrió el fichero migrado, §2.7), se
    /// absorben ANTES de recargar para que el índice las incluya: el demonio sin retirarlas (hay
    /// otro proceso vivo escribiendo en ellas), el mantenimiento retirándolas, y el solo lectura
    /// solo avisa. La absorción abre su propia transacción, por eso va fuera de la de la operación.
    fn antes_de_operar(&mut self) -> Result<(), ErrorAlmacen> {
        if self.para_reabrir.get() {
            // Conexión dudosa: se descarta y se carga todo de nuevo con la nueva.
            self.conexion = Conexion::abrir(
                &self.opciones.ruta,
                modo_de_conexion(self.opciones.modo),
                self.opciones.sincronizacion,
            )?;
            self.para_reabrir.set(false);
            self.revisar_vec0 = true;
            return self.recargar();
        }
        let version = self.conexion.version_de_datos()?;
        if version != self.version_datos || self.revisar_vec0 {
            self.recargar()?;
        }
        Ok(())
    }

    /// Recarga el índice (y absorbe las `vec0` reaparecidas si procede).
    fn recargar(&mut self) -> Result<(), ErrorAlmacen> {
        let escribe = self.opciones.modo != ModoAlmacen::SoloLectura;
        let mut vec0 = None;
        // Las `vec0` conservadas a propósito (espacio omitido) no se reintentan: solo se absorbe
        // si hay alguna copiable, y la decisión no decodifica vectores.
        let declaradas = if self.origen == OrigenCarga::Tablas {
            clasificar_vec0(&self.conexion, &self.opciones.perfil)?
        } else {
            Default::default()
        };
        if declaradas.copiables {
            vec0 = Some(false);
            if escribe {
                let absorcion = absorber(
                    &self.conexion,
                    &self.opciones.perfil,
                    self.opciones.modo.retira_vec0(),
                )?;
                vec0 = Some(absorcion.is_some());
            }
        }
        self.revisar_vec0 = false;
        let (indice, informe, version_datos) =
            cargar(&self.conexion, self.origen, self.opciones.perfil.dimension)?;
        self.avisos = avisos_de(
            &informe,
            self.conexion.wal_activo(),
            vec0,
            &declaradas.conservadas,
        );
        self.indice = indice;
        self.version_datos = version_datos;
        Ok(())
    }

    /// Tras abrir una transacción: ¿escribió alguien entre la comprobación y el `BEGIN`? Si sí, se
    /// recarga dentro de la instantánea ya tomada (sin poder absorber `vec0`: se revisarán en la
    /// siguiente operación) para que la operación vea el índice del estado que va a modificar.
    ///
    /// Si falla o entra en pánico, la transacción queda DESHECHA (la guarda lo hace al soltarse);
    /// si va bien, sigue abierta para quien llama.
    fn sincronizar_dentro(&mut self) -> Result<(), ErrorAlmacen> {
        self.sincronizar_dentro_con(cargar)
    }

    /// [`Almacen::sincronizar_dentro`] con el cargador inyectado: las pruebas lo usan para forzar
    /// un pánico en la recarga, que con el cargador real no hay manera de provocar.
    ///
    /// CAUSA RAÍZ (auditoría 09/12, gemelo de M4-01): `escribir` y `leer_coherente` abrían el
    /// `BEGIN` y recargaban el índice SIN guarda; un pánico en la carga dejaba la transacción
    /// abierta y toda escritura posterior fallaba hasta reiniciar. La guarda se crea ANTES de la
    /// carga y se cede solo cuando ya no queda nada que pueda fallar: la carga es de solo lectura
    /// sobre `&self` (comparte el préstamo con la guarda) y su volcado a los campos, que exige
    /// `&mut self`, son asignaciones sin pánico posible.
    fn sincronizar_dentro_con(
        &mut self,
        cargador: impl FnOnce(
            &Conexion,
            OrigenCarga,
            usize,
        ) -> Result<(IndiceVectorial, InformeIndice, i64), ErrorAlmacen>,
    ) -> Result<(), ErrorAlmacen> {
        let guarda = GuardaDeTransaccion::adoptar(&self.conexion, Some(&self.para_reabrir));
        let version = self.conexion.version_de_datos()?;
        let recarga = if version != self.version_datos {
            Some(cargador(
                &self.conexion,
                self.origen,
                self.opciones.perfil.dimension,
            )?)
        } else {
            None
        };
        guarda.ceder();
        if let Some((indice, informe, version_datos)) = recarga {
            self.avisos = avisos_de(&informe, self.conexion.wal_activo(), None, &[]);
            self.indice = indice;
            self.version_datos = version_datos;
            self.revisar_vec0 = true;
        }
        Ok(())
    }

    /// Lectura sin transacción: cada sentencia es atómica por sí misma, como hoy en Node. Antes
    /// recarga el índice si otro proceso escribió.
    ///
    /// # Errors
    ///
    /// El de `f`, o [`ErrorAlmacen`] si falla la recarga del índice.
    pub fn leer<T>(
        &mut self,
        f: impl FnOnce(&Lectura<'_>) -> Result<T, ErrorAlmacen>,
    ) -> Result<T, ErrorAlmacen> {
        self.antes_de_operar()?;
        let lectura = Lectura::nueva(&self.conexion, &self.indice, &[], self.opciones.reloj);
        f(&lectura)
    }

    /// Como [`Almacen::leer`] pero sobre una instantánea coherente de varias sentencias
    /// (`BEGIN DEFERRED`, sin escribir nada). Es lo que necesitan las lecturas que cruzan varias
    /// tablas mientras otro proceso escribe.
    ///
    /// # Errors
    ///
    /// El de `f`, o [`ErrorAlmacen`] si falla la recarga del índice o la apertura de la
    /// instantánea.
    pub fn leer_coherente<T>(
        &mut self,
        f: impl FnOnce(&Lectura<'_>) -> Result<T, ErrorAlmacen>,
    ) -> Result<T, ErrorAlmacen> {
        self.antes_de_operar()?;
        // La guarda deshace también si `f` entra en pánico (auditoría 09/12, M4-01): sin ella el
        // `BEGIN` quedaba abierto, toda escritura siguiente fallaba y la instantánea retenida
        // bloqueaba el punto de control del WAL. Si el `ROLLBACK` falla marca la reapertura.
        // `sincronizar_dentro` cubre con su propia guarda la recarga (pánico incluido) y la cede
        // entera al volver bien, así que aquí se readopta sin hueco en que pueda fallar nada.
        self.conexion.iniciar(TipoTransaccion::Diferida)?;
        self.sincronizar_dentro()?;
        let _guarda = GuardaDeTransaccion::adoptar(&self.conexion, Some(&self.para_reabrir));
        let lectura = Lectura::nueva(&self.conexion, &self.indice, &[], self.opciones.reloj);
        f(&lectura)
    }

    /// Transacción de escritura (`BEGIN IMMEDIATE`, DA-7: toma el cerrojo de escritura ya y
    /// evita el `SQLITE_BUSY` a mitad de una transacción que empezó leyendo). Si `f` devuelve
    /// `Ok`, confirma y SOLO entonces entrega al índice los cambios de vectores; si devuelve
    /// error (o entra en pánico) la transacción se deshace y el índice no llega a tocarse.
    ///
    /// Un fichero abierto en solo lectura no escribe: devuelve el error de SQLite
    /// (`attempt to write a readonly database`) en la primera sentencia de escritura.
    ///
    /// # Errors
    ///
    /// El de `f`, o [`ErrorAlmacen`] si no se puede abrir la transacción (base ocupada o de solo
    /// lectura) o confirmarla; en todos los casos se deshace y el índice no cambia.
    pub fn escribir<T>(
        &mut self,
        f: impl FnOnce(&mut Transaccion<'_>) -> Result<T, ErrorAlmacen>,
    ) -> Result<T, ErrorAlmacen> {
        self.antes_de_operar()?;
        self.conexion.iniciar(TipoTransaccion::Inmediata)?;
        // Si la recarga falla o entra en pánico, `sincronizar_dentro` ya deshizo el `BEGIN`
        // (gemelo de M4-01: antes solo se deshacía el error, no el pánico).
        self.sincronizar_dentro()?;
        let mut transaccion = Transaccion::nueva(
            &self.conexion,
            &self.indice,
            self.opciones.reloj,
            &self.para_reabrir,
        );
        let resultado = f(&mut transaccion).and_then(|valor| Ok((valor, transaccion.confirmar()?)));
        // `confirmar` consume la transacción; en el camino de error el `Drop` hace el ROLLBACK.
        let (valor, pendientes) = resultado?;
        self.indice.aplicar(pendientes);
        Ok(valor)
    }

    /// Cierra el almacén consolidando antes el WAL en el fichero principal (punto de control
    /// `TRUNCATE`).
    ///
    /// CAUSA RAÍZ (auditoría 09/12, M4-17): devolvía `Result` pero siempre `Ok(())` y confiaba en
    /// que SQLite consolidase al cerrar la ÚLTIMA conexión; con otro proceso abierto (una orden de
    /// consola, un Node vivo) no lo hace, y quien llama no se enteraba de un WAL sin volcar. El
    /// punto de control explícito devuelve su error (base ocupada por un lector ajeno, disco) para
    /// que el apagado lo registre. En solo lectura no se pide: no puede escribir el fichero.
    ///
    /// # Errors
    ///
    /// El de SQLite al hacer el punto de control; la conexión se cierra igualmente al soltar el
    /// almacén, sin perder nada confirmado (lo no volcado sigue en el WAL).
    pub fn cerrar(self) -> Result<(), ErrorAlmacen> {
        if self.opciones.modo != ModoAlmacen::SoloLectura {
            self.conexion
                .punto_de_control(sqlite::ModoPuntoControl::Truncar)?;
        }
        Ok(())
    }
}
