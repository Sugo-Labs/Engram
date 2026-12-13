//! El canal de publicación: único dueño de DÓNDE está la release y único módulo del actualizador
//! que toca la red. Quien lo usa pide «el manifiesto verificado» y «el activo de este objetivo»;
//! no compone URLs ni ve bytes sin verificar.
//!
//! Dónde está la release: las Releases de GitHub del repositorio del producto, por la descarga
//! directa (`<base>/latest/download/<fichero>`), que no tiene límite de ritmo ni exige token ni
//! pasa por la API. La URL base ([`BASE_PRODUCCION`]) es un dato en este único sitio.
//!
//! Dos peticiones, ambas `GET` sin cuerpo, sin cookies y sin identificador de instalación (lo único
//! que viaja es la cabecera de agente que ya pone [`crate::red::http`]):
//! 1. `manifiesto.json` y `manifiesto.sig` de la ÚLTIMA release, cada uno con un tope de bytes (el
//!    del manifiesto, [`TOPE_MANIFIESTO`]; el de la firma, su longitud exacta). Los dos se
//!    verifican juntos con [`Manifiesto::verificar`] antes de salir de [`Canal::consultar`]: fuera
//!    de este módulo no existe una forma de ver un manifiesto sin firma comprobada.
//! 2. El activo (el ejecutable o la VSIX de la extensión), de la release CONCRETA del manifiesto (`<base>/download/v<versión>/<nombre>`) y no
//!    de «la última»: si entre la consulta y la descarga se publica otra release, «la última» ya no
//!    tendría ese nombre y la descarga daría un 404 (o, peor, bajaría otra cosa). El nombre lo da
//!    el manifiesto firmado y es un [`NombreArtefacto`](super::objetivo::NombreArtefacto) ya
//!    validado: no puede llevar separadores ni salirse de la carpeta.
//!
//! Seguridad de la base: en producto SOLO se admite `https` ([`Canal::produccion`] y el único
//! constructor que hay sin la característica de pruebas). Quien controla la red no puede degradar
//! el canal a `http`: ni la base lo admite ni el cliente sigue una redirección de `https` a
//! `http`. Aun así la confianza no descansa en el transporte sino en la firma: un servidor que
//! sirva otra cosa solo consigue un fallo de verificación.
//!
//! La base se puede cambiar SOLO para pruebas (`Canal::de_prueba`, que existe en las pruebas de
//! este crate y con la característica `canal-de-pruebas`, que el producto no activa) y solo hacia
//! el bucle local: ninguna variable de entorno de un ejecutable de producto mueve el canal.
//!
//! Puerta pública: [`Canal`], [`ErrorCanal`], [`BASE_PRODUCCION`].

use super::firma::{ErrorFirmaPublicada, LONGITUD_FICHERO_FIRMA};
use super::llavero::{ErrorLlavero, Llavero};
use super::manifiesto::{
    Activo, ErrorManifiesto, ErrorVerificacion, Manifiesto, ManifiestoVerificado, NOMBRE_FIRMA,
    NOMBRE_MANIFIESTO, TOPE_MANIFIESTO,
};
use super::objetivo::Objetivo;
use super::version::Version;
use crate::red::descarga::{asegurar_fichero, verificar_huella, ErrorDescarga, Resultado};
use crate::red::http::{pedir, ErrorHttp, Opciones, Peticion, Progreso};
use crate::red::url::{ErrorUrl, Url};
use std::fmt;
use std::path::Path;

/// Las Releases del repositorio del producto en GitHub. Único sitio donde está escrito.
pub const BASE_PRODUCCION: &str = "https://github.com/Sugo-Labs/Engram/releases";

/// Por qué falla el canal.
#[derive(Debug)]
pub enum ErrorCanal {
    /// La base de URL no es admisible: no es una URL, lleva consulta o fragmento, o no es `https`
    /// (ni bucle local en una prueba).
    BaseNoAdmisible {
        /// La base rechazada.
        base: String,
        /// Por qué.
        motivo: &'static str,
    },
    /// La URL compuesta para un fichero no es válida.
    Url(ErrorUrl),
    /// Fallo de red al pedir un fichero pequeño (manifiesto o firma): conexión, plazo, cuerpo
    /// mayor que su tope, redirección insegura...
    Red {
        /// Qué fichero se pedía.
        fichero: &'static str,
        /// Causa.
        causa: ErrorHttp,
    },
    /// El servidor contestó, pero no con éxito (por ejemplo, una release sin manifiesto: 404).
    Estado {
        /// Qué fichero se pedía.
        fichero: &'static str,
        /// Estado recibido.
        estado: u16,
    },
    /// Lo recibido no es de confianza: la firma no se acepta o el manifiesto no vale.
    Verificacion(ErrorVerificacion),
    /// El manifiesto firmado no trae el ejecutable (o la VSIX) de este objetivo.
    SinActivo(ErrorManifiesto),
    /// Fallo al bajar el activo: red, disco o huella distinta de la del manifiesto.
    Descarga(ErrorDescarga),
    /// Se pidió la release de una versión concreta y su manifiesto firmado declara otra: no se
    /// instala algo distinto de lo que se pidió, aunque la firma sea buena.
    VersionDistinta {
        /// Versión pedida.
        pedida: Version,
        /// Versión que declara el manifiesto.
        declarada: Version,
    },
    /// El fichero bajado tiene la huella del manifiesto pero no su longitud declarada: el
    /// manifiesto firmado se contradice a sí mismo y el fichero no se usa.
    LongitudDistinta {
        /// Bytes que declara el manifiesto.
        declarada: u64,
        /// Bytes del fichero.
        obtenida: u64,
    },
}

impl fmt::Display for ErrorCanal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BaseNoAdmisible { base, motivo } => {
                write!(f, "la base del canal «{base}» no es admisible: {motivo}")
            }
            Self::Url(e) => write!(f, "URL del canal no válida: {e}"),
            Self::Red { fichero, causa } => write!(f, "no se pudo pedir {fichero}: {causa}"),
            Self::Estado { fichero, estado } => {
                write!(f, "el canal respondió {estado} al pedir {fichero}")
            }
            // Único dueño del texto que ve el usuario (consola y extensión lo muestran tal cual):
            // dice en llano que no se pudo verificar, que no se tocó nada y cómo seguir a mano.
            Self::Verificacion(e) => write!(
                f,
                "la release no es de confianza: {e}. La actualización no se ha podido verificar y \
                 no se ha cambiado nada; puedes descargar la última versión a mano desde {BASE_PRODUCCION}"
            ),
            Self::SinActivo(e) => write!(f, "{e}"),
            Self::Descarga(e) => write!(f, "no se pudo bajar el fichero: {e}"),
            Self::VersionDistinta { pedida, declarada } => write!(
                f,
                "se pidió la versión {pedida} y la release publicada en su sitio declara la {declarada}"
            ),
            Self::LongitudDistinta {
                declarada,
                obtenida,
            } => write!(
                f,
                "el fichero mide {obtenida} bytes y el manifiesto declara {declarada}"
            ),
        }
    }
}

impl std::error::Error for ErrorCanal {}

/// Dónde está la release. Datos planos tras su constructor: la base ya validada, sin barra final.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Canal {
    base: String,
}

impl Canal {
    /// El canal del producto: las Releases de GitHub ([`BASE_PRODUCCION`]).
    pub fn produccion() -> Canal {
        Canal {
            base: BASE_PRODUCCION.to_string(),
        }
    }

    /// El canal del proceso en marcha. En un ejecutable de producto es SIEMPRE
    /// [`Canal::produccion`]; solo con la característica `canal-de-pruebas` (que el producto no
    /// activa) la variable `ENGRAM_CANAL_PRUEBAS` puede apuntarlo a un servidor del bucle local,
    /// para que las pruebas de la orden de consola lancen el ejecutable de verdad contra un
    /// servidor suyo sin salir a Internet.
    ///
    /// # Errors
    /// [`ErrorCanal::BaseNoAdmisible`] si la variable de pruebas trae una base que no es del bucle
    /// local.
    #[cfg_attr(
        not(feature = "canal-de-pruebas"),
        expect(
            unused_variables,
            reason = "la config solo se lee con la puerta de pruebas"
        )
    )]
    pub fn del_proceso(config: &crate::config::Config) -> Result<Canal, ErrorCanal> {
        #[cfg(feature = "canal-de-pruebas")]
        if let Some(base) = config.definida("ENGRAM_CANAL_PRUEBAS") {
            return Canal::con_base(base, true);
        }
        Ok(Canal::produccion())
    }

    /// Un canal de pruebas contra `base` (un servidor del bucle local, normalmente `http://`).
    /// No existe en el ejecutable de producto.
    ///
    /// # Errors
    /// [`ErrorCanal::BaseNoAdmisible`] si no es `https` ni del bucle local.
    #[cfg(any(test, feature = "canal-de-pruebas"))]
    pub fn de_prueba(base: &str) -> Result<Canal, ErrorCanal> {
        Canal::con_base(base, true)
    }

    /// Único validador de bases: en producto la base es la constante [`BASE_PRODUCCION`] y este
    /// validador solo lo usan la base de pruebas y las pruebas de la regla misma.
    /// `local_sin_cifrar` es la excepción de las pruebas: `http` solo si
    /// el destino es la propia máquina.
    #[cfg(any(test, feature = "canal-de-pruebas"))]
    pub(crate) fn con_base(base: &str, local_sin_cifrar: bool) -> Result<Canal, ErrorCanal> {
        let no = |motivo| ErrorCanal::BaseNoAdmisible {
            base: base.to_string(),
            motivo,
        };
        if base.contains(['?', '#']) {
            return Err(no("no puede llevar consulta ni fragmento"));
        }
        let url = Url::leer(base).map_err(|_| no("no es una URL"))?;
        use crate::red::url::Esquema;
        let admitida = match url.esquema() {
            Esquema::Https => true,
            Esquema::Http => local_sin_cifrar && url.es_bucle_local(),
            Esquema::Ws | Esquema::Wss => false,
        };
        if !admitida {
            return Err(no("solo se admite https"));
        }
        Ok(Canal {
            base: base.trim_end_matches('/').to_string(),
        })
    }

    /// Carpeta de descarga de una release: la ÚLTIMA (`None`) o la de una versión concreta. Único
    /// sitio que sabe cómo se llama cada una en las Releases.
    fn carpeta(&self, version: Option<Version>) -> String {
        match version {
            None => format!("{}/latest/download", self.base),
            Some(v) => format!("{}/download/v{v}", self.base),
        }
    }

    /// Pide un fichero pequeño de la release `version` (la última si `None`) con tope de bytes.
    fn pedir(
        &self,
        version: Option<Version>,
        fichero: &'static str,
        tope: usize,
        opciones: &Opciones,
    ) -> Result<Vec<u8>, ErrorCanal> {
        let url = format!("{}/{fichero}", self.carpeta(version));
        let url = Url::leer(&url).map_err(ErrorCanal::Url)?;
        let peticion = Peticion::get(url).map_err(|causa| ErrorCanal::Red { fichero, causa })?;
        let opciones = Opciones {
            tope_respuesta: tope,
            ..opciones.clone()
        };
        let r = pedir(&peticion, &opciones).map_err(|causa| ErrorCanal::Red { fichero, causa })?;
        if !r.es_exito() {
            return Err(ErrorCanal::Estado {
                fichero,
                estado: r.estado,
            });
        }
        Ok(r.cuerpo)
    }

    /// Baja el manifiesto y su firma de la última release y los verifica con `llavero`.
    ///
    /// Es la ÚNICA salida de bytes del canal hacia el actualizador, y siempre verificados: el
    /// manifiesto no puede pasar del tope de [`TOPE_MANIFIESTO`] ni la firma de su longitud exacta
    /// (un byte de más ya la invalida), y el resto de comprobaciones son las de
    /// [`Manifiesto::verificar`].
    ///
    /// # Errors
    /// [`ErrorCanal::Red`] o [`ErrorCanal::Estado`] si no se puede pedir alguno de los dos ficheros
    /// (el manifiesto primero), [`ErrorCanal::Verificacion`] si no son de confianza (con el
    /// llavero vacío, sin abrir la red, y dice por qué).
    pub fn consultar(
        &self,
        llavero: &Llavero,
        opciones: &Opciones,
    ) -> Result<ManifiestoVerificado, ErrorCanal> {
        self.consultar_en(None, llavero, opciones)
    }

    /// Como [`Canal::consultar`], pero de la release de una versión CONCRETA (la que se pide con
    /// `engram actualizar --version`), y exigiendo que su manifiesto firmado declare exactamente
    /// esa versión: la carpeta la decide quien publica y la firma no cubre el nombre de la carpeta.
    ///
    /// # Errors
    /// Los de [`Canal::consultar`] y [`ErrorCanal::VersionDistinta`].
    pub fn consultar_version(
        &self,
        version: Version,
        llavero: &Llavero,
        opciones: &Opciones,
    ) -> Result<ManifiestoVerificado, ErrorCanal> {
        let verificado = self.consultar_en(Some(version), llavero, opciones)?;
        let declarada = verificado.manifiesto().version();
        if declarada != version {
            return Err(ErrorCanal::VersionDistinta {
                pedida: version,
                declarada,
            });
        }
        Ok(verificado)
    }

    /// Lo común de las dos consultas: manifiesto y firma de una carpeta, verificados juntos.
    fn consultar_en(
        &self,
        version: Option<Version>,
        llavero: &Llavero,
        opciones: &Opciones,
    ) -> Result<ManifiestoVerificado, ErrorCanal> {
        // Con el llavero vacío ninguna firma puede valer: no se abre la red para bajar algo que se
        // va a rechazar. Es el error de siempre de la verificación, con su explicación.
        if llavero.esta_vacio() {
            return Err(ErrorCanal::Verificacion(ErrorVerificacion::Firma(
                ErrorFirmaPublicada::Llavero(ErrorLlavero::Vacio),
            )));
        }
        let manifiesto = self.pedir(version, NOMBRE_MANIFIESTO, TOPE_MANIFIESTO, opciones)?;
        let firma = self.pedir(version, NOMBRE_FIRMA, LONGITUD_FICHERO_FIRMA, opciones)?;
        Manifiesto::verificar(&manifiesto, &firma, llavero).map_err(ErrorCanal::Verificacion)
    }

    /// Deja en `destino` el ejecutable de `objetivo` de la release de `manifiesto`, comprobado
    /// contra la huella y la longitud que ese manifiesto firmado declara.
    ///
    /// Solo recibe un [`ManifiestoVerificado`]: lo que se baja y con qué huella se compara lo ha
    /// firmado quien publica. La descarga es la de [`asegurar_fichero`] (reanudable, atómica, con
    /// el parcial junto al destino). Un `destino` que ya estaba NO se da por bueno sin más
    /// (`asegurar_fichero` no lo comprueba): se le exige la misma huella y longitud, y si no las
    /// cumple se devuelve el error sin tocarlo (qué hacer con un fichero ajeno es de quien lo puso).
    ///
    /// # Errors
    /// [`ErrorCanal::SinActivo`] si la release no trae ejecutable para `objetivo`;
    /// [`ErrorCanal::Descarga`] por red, disco o huella distinta (el parcial corrupto ya se ha
    /// borrado); [`ErrorCanal::LongitudDistinta`] si la huella coincide pero la longitud no (un
    /// fichero recién bajado se borra).
    pub fn bajar_activo(
        &self,
        manifiesto: &ManifiestoVerificado,
        objetivo: Objetivo,
        destino: &Path,
        aviso: &mut dyn FnMut(Progreso),
        opciones: &Opciones,
    ) -> Result<Resultado, ErrorCanal> {
        let m = manifiesto.manifiesto();
        let activo = m.activo_para(objetivo).map_err(ErrorCanal::SinActivo)?;
        self.bajar_verificado(
            m.version(),
            activo,
            destino,
            Previo::Respetar,
            aviso,
            opciones,
        )
    }

    /// Deja en `destino` la VSIX de la extensión de `objetivo` de la release de `manifiesto`, con
    /// la MISMA verificación (firma del manifiesto, huella y longitud) y el mismo camino de
    /// descarga que [`Canal::bajar_activo`]: no hay un segundo camino para lo que se instala.
    ///
    /// Una diferencia deliberada con el ejecutable: `destino` es un nombre canónico dentro de una
    /// carpeta de descargas PROPIA (`engram actualizar --extension`), así que una VSIX previa que
    /// no cumpla huella o longitud (un corte, una alteración, una descarga de otra publicación) se
    /// borra y se vuelve a bajar. Con el ejecutable se respeta porque ahí el destino puede ser de
    /// otro; aquí dejarla haría que cada reintento fallara igual hasta que alguien la borrase.
    ///
    /// # Errors
    /// [`ErrorCanal::SinActivo`] si la release no trae VSIX para `objetivo`; el resto, como
    /// [`Canal::bajar_activo`].
    pub fn bajar_extension(
        &self,
        manifiesto: &ManifiestoVerificado,
        objetivo: Objetivo,
        destino: &Path,
        aviso: &mut dyn FnMut(Progreso),
        opciones: &Opciones,
    ) -> Result<Resultado, ErrorCanal> {
        let m = manifiesto.manifiesto();
        let activo = m.extension_para(objetivo).map_err(ErrorCanal::SinActivo)?;
        self.bajar_verificado(
            m.version(),
            activo,
            destino,
            Previo::Reemplazar,
            aviso,
            opciones,
        )
    }

    /// Lo común de bajar un activo: URL de la release concreta, descarga reanudable con huella y
    /// comprobación de longitud. Una sola copia de esta secuencia para el ejecutable y la VSIX.
    fn bajar_verificado(
        &self,
        version: Version,
        activo: &Activo,
        destino: &Path,
        previo: Previo,
        aviso: &mut dyn FnMut(Progreso),
        opciones: &Opciones,
    ) -> Result<Resultado, ErrorCanal> {
        let url = format!("{}/{}", self.carpeta(Some(version)), activo.nombre);
        if previo == Previo::Reemplazar && destino.exists() && !cumple(destino, activo) {
            // Un borrado fallido no se trata aparte: lo que quede se verifica por huella justo
            // después y, si no vale, falla con su propio error (de disco o de huella).
            let _ = std::fs::remove_file(destino);
        }
        let resultado = asegurar_fichero(
            destino,
            &url,
            Some(&activo.sha256),
            aviso,
            opciones,
            // El tamaño lo firma el manifiesto: una descarga mayor es un canal hostil o roto.
            Some(activo.bytes),
        )
        .map_err(ErrorCanal::Descarga)?;
        if resultado == Resultado::YaPresente {
            verificar_huella(destino, Some(&activo.sha256)).map_err(ErrorCanal::Descarga)?;
        }
        // Defensa en profundidad: con la huella igual la longitud no puede diferir salvo que el
        // manifiesto firmado se contradiga. Se comprueba igualmente porque el tamaño es lo que el
        // flujo usa para calcular el espacio que necesita y para acotar lo que espera.
        let obtenida = std::fs::metadata(destino)
            .map_err(|causa| {
                ErrorCanal::Descarga(ErrorDescarga::Disco {
                    ruta: destino.to_path_buf(),
                    causa,
                })
            })?
            .len();
        if obtenida != activo.bytes {
            if matches!(resultado, Resultado::Descargado { .. }) {
                // Mejor esfuerzo: el error que importa es `LongitudDistinta`, y un resto sin
                // borrar lo sustituye la siguiente descarga (`Previo::Reemplazar`).
                let _ = std::fs::remove_file(destino);
            }
            return Err(ErrorCanal::LongitudDistinta {
                declarada: activo.bytes,
                obtenida,
            });
        }
        Ok(resultado)
    }
}

/// Qué hacer con un destino que ya existe y no cumple la huella o la longitud del manifiesto.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Previo {
    /// Dejarlo como está y dar el error: no es nuestro (el ejecutable).
    Respetar,
    /// Borrarlo y volver a bajar: es un nombre canónico en una carpeta nuestra (la VSIX).
    Reemplazar,
}

/// ¿El fichero `ruta` tiene la longitud y la huella del activo? Cualquier error de lectura cuenta
/// como «no cumple»: el siguiente paso lo vuelve a intentar y dice el error de verdad.
fn cumple(ruta: &Path, activo: &Activo) -> bool {
    std::fs::metadata(ruta).is_ok_and(|m| m.len() == activo.bytes)
        && verificar_huella(ruta, Some(&activo.sha256)).is_ok()
}
