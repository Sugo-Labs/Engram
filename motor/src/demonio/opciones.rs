//! Opciones de arranque del demonio y sus límites.
//!
//! Todo lo que el demonio lee del exterior entra por aquí y por la [`Config`] que lleva: ningún
//! módulo del demonio consulta el entorno del proceso por su cuenta. Así las
//! pruebas arrancan demonios con rutas y límites propios sin tocar el entorno global, que es
//! compartido por todos los hilos de la prueba.
//!
//! Los modelos entran por cuatro enchufes ([`Documentos`], [`Consultas`], [`Reordenador`] y la
//! acción de [`ConfigDescarga::descargar`]), que por defecto son dobles «no disponible»: así las
//! pruebas arrancan demonios sin cargar 1,3 GB de modelos o inyectan los suyos. El proceso real
//! (`engram demonio`) los rellena con [`super::modelos::Modelos::enchufar`].
//!
//! Puerta pública: [`Opciones`], [`Limites`], [`ConfigDescarga`], [`Documentos`], [`Consultas`],
//! [`Reordenador`].

use super::modelos::Modelos;
use crate::actualizador::Version;
use crate::config::Config;
use crate::herramientas::{FuenteDeDocumento, SinEmbebedor};
use crate::recall::FuenteDeConsulta;
use crate::reranker::proveedor::{Puntuador, SinReranker};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// Límites defensivos del demonio. Los valores por defecto son los del contrato y los de Node,
/// salvo los que se dicen nuevos.
#[derive(Debug, Clone)]
pub struct Limites {
    /// Conexiones simultáneas (64): un cliente legítimo mantiene UNA por proceso (MCP, hook,
    /// consola), así que 64 sobra para cualquier uso real; la siguiente se cierra en el acto, sin
    /// saludo, para que nadie agote descriptores abriendo sockets sin fin.
    pub max_conexiones: usize,
    /// Bytes que puede acumular una conexión SIN autenticar (64 KiB): el saludo cabe en unos
    /// cientos de bytes, así que más solo puede ser una inundación.
    pub limite_pre_auth: usize,
    /// Bytes de una línea autenticada (32 MiB, el máximo del contrato).
    pub limite_linea: usize,
    /// Tiempo para completar el saludo (5 s); pasado, se contesta `unauthorized` y se cierra.
    pub tiempo_saludo: Duration,
    /// Tope de una escritura hacia un cliente (30 s). NUEVO respecto a Node: allí un cliente que
    /// conecta y no lee acumulaba respuestas en la memoria del demonio; aquí el hilo que escribe
    /// se bloquearía para siempre. Pasado el tope se descarta esa conexión.
    pub tiempo_escritura: Duration,
    /// Máximo que el apagado espera a las peticiones en curso (5 s). NUEVO (R-4): Node no tenía tope.
    pub espera_en_vuelo: Duration,
    /// Ventana, tras dejar de aceptar y con las peticiones en curso ya terminadas, durante la que
    /// las conexiones siguen contestando `shutting_down` a lo que les llegue antes de cerrarse
    /// (250 ms). NUEVO (R-5): es lo que cumple la promesa del contrato; el cliente de Rust
    /// reintenta contra un demonio nuevo lo que recibe `shutting_down`.
    pub gracia_clientes: Duration,
    /// Máximo que el apagado espera a que terminen los hilos de las conexiones (2 s).
    pub espera_hilos: Duration,
    /// Cada cuánto se mira si el grafo necesita retejerse (2 min): ver [`super::retejido`].
    pub revision_del_grafo: Duration,
}

impl Default for Limites {
    fn default() -> Self {
        Self {
            max_conexiones: 64,
            limite_pre_auth: 64 * 1024,
            limite_linea: crate::tuberia::marco::LIMITE_LINEA,
            tiempo_saludo: Duration::from_millis(5_000),
            tiempo_escritura: Duration::from_secs(30),
            espera_en_vuelo: Duration::from_secs(5),
            gracia_clientes: Duration::from_millis(250),
            espera_hilos: Duration::from_secs(2),
            revision_del_grafo: Duration::from_secs(120),
        }
    }
}

/// Descarga de modelos por inactividad (`ENGRAM_UNLOAD_IDLE`).
#[derive(Clone)]
pub struct ConfigDescarga {
    /// ¿Activa? Por defecto NO (el código es fail-safe apagado; el instalador siembra la variable).
    pub activa: bool,
    /// Gracia sin clientes antes de descargar.
    pub gracia: Duration,
    /// Reintento corto si al vencer hay despachos en vuelo (30 s): disponer un modelo debajo de
    /// un cálculo en curso casca en nativo.
    pub reintento: Duration,
    /// Qué hacer al descargar. Por defecto nada (sin modelos no hay qué soltar); con los modelos
    /// reales, [`super::modelos::Modelos::liberar`]. Inyectable para las pruebas.
    pub descargar: Arc<dyn Fn() + Send + Sync>,
}

impl std::fmt::Debug for ConfigDescarga {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfigDescarga")
            .field("activa", &self.activa)
            .field("gracia", &self.gracia)
            .field("reintento", &self.reintento)
            .finish_non_exhaustive()
    }
}

/// Quien embebe los textos que escriben las herramientas (`remember`, `correct`).
///
/// Por defecto [`SinEmbebedor`]: esas herramientas responden con el error «embebedor no
/// disponible» en vez de escribir a medias. El proceso real enchufa el embebedor de
/// [`super::modelos::Modelos`]; las pruebas, el suyo.
#[derive(Clone)]
pub struct Documentos(pub Arc<dyn FuenteDeDocumento + Send + Sync>);

impl Default for Documentos {
    fn default() -> Self {
        Documentos(Arc::new(SinEmbebedor))
    }
}

impl std::fmt::Debug for Documentos {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Documentos").finish_non_exhaustive()
    }
}

/// Quien embebe la consulta del recall. Por defecto [`SinEmbebedor`] (el recall responde el error
/// del embebedor, como `remember`); el proceso real enchufa aquí el mismo embebedor que en
/// [`Documentos`].
#[derive(Clone)]
pub struct Consultas(pub Arc<dyn FuenteDeConsulta + Send + Sync>);

impl Default for Consultas {
    fn default() -> Self {
        Consultas(Arc::new(SinEmbebedor))
    }
}

impl std::fmt::Debug for Consultas {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Consultas").finish_non_exhaustive()
    }
}

/// Quien reordena el recall. Por defecto [`SinReranker`]: con la compuerta abierta el recall
/// degrada al orden denso con el aviso de Node.
#[derive(Clone)]
pub struct Reordenador(pub Arc<dyn Puntuador + Send + Sync>);

impl Default for Reordenador {
    fn default() -> Self {
        Reordenador(Arc::new(SinReranker))
    }
}

impl std::fmt::Debug for Reordenador {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reordenador").finish_non_exhaustive()
    }
}

impl ConfigDescarga {
    /// De las variables `ENGRAM_UNLOAD_IDLE` (estricto a propósito: solo `1` o `true` EXACTOS, como
    /// en Node; unificarlo con `Config::booleano` queda pendiente de la decisión 28 de la auditoría
    /// 09/12) y
    /// `ENGRAM_UNLOAD_GRACE_MIN` (por el lector único, [`Config::numero`]: un entero del rango del
    /// catálogo, 1 a 1440; ausente o no válido, 5 minutos con aviso).
    pub fn desde_config(config: &Config) -> Self {
        let activa = matches!(config.texto("ENGRAM_UNLOAD_IDLE"), Some("1" | "true"));
        let minutos = config.numero("ENGRAM_UNLOAD_GRACE_MIN").unwrap_or(5.0);
        Self {
            activa,
            // `from_secs_f64` entra en pánico si el valor no cabe en un `Duration`: un `.env` con
            // `1e300` tumbaba el arranque del demonio. El rango del catálogo ya lo impide; el
            // `try_` se conserva como red por si el catálogo perdiera el techo.
            gracia: Duration::try_from_secs_f64(minutos * 60.0)
                .unwrap_or(Duration::from_secs(5 * 60)),
            reintento: Duration::from_secs(30),
            descargar: Arc::new(|| {}),
        }
    }
}

/// Todo lo que necesita [`super::Demonio::arrancar`].
#[derive(Debug, Clone)]
pub struct Opciones {
    /// Ruta de la base de datos: de ella salen el extremo, el testigo y el registro. El esqueleto
    /// no la abre.
    pub ruta_bd: PathBuf,
    /// Raíz de instalación (genoma, `package.json`).
    pub raiz: PathBuf,
    /// `.env` que sirven `admin.env` y `admin.envSet`.
    pub ruta_env: PathBuf,
    /// Entorno ya resuelto (proceso más `.env`).
    pub config: Config,
    /// Versión que se anuncia en el saludo y en `admin.status`.
    pub version: String,
    /// Límites.
    pub limites: Limites,
    /// Descarga por inactividad.
    pub descarga: ConfigDescarga,
    /// ¿Replicar el registro por stderr? Quien lo supervise puede redirigirlo a su propio
    /// fichero; las pruebas lo apagan.
    pub registro_a_stderr: bool,
    /// Quien embebe para las herramientas que escriben.
    pub documentos: Documentos,
    /// Quien embebe la consulta del recall.
    pub consultas: Consultas,
    /// Quien reordena el recall.
    pub reordenador: Reordenador,
    /// El dueño de los modelos reales, si se enchufaron ([`super::modelos::Modelos::enchufar`]):
    /// el demonio lo usa para su precalentamiento y para `admin.status`. `None` con los dobles.
    pub modelos: Option<Arc<Modelos>>,
}

impl Opciones {
    /// Opciones sobre una base de datos y una raíz, con el resto por defecto: versión del
    /// ejecutable, `.env` de la raíz, límites del contrato, descarga según `config`.
    pub fn nuevas(ruta_bd: impl Into<PathBuf>, raiz: impl Into<PathBuf>, config: Config) -> Self {
        let raiz = raiz.into();
        Self {
            ruta_bd: ruta_bd.into(),
            ruta_env: raiz.join(".env"),
            descarga: ConfigDescarga::desde_config(&config),
            raiz,
            config,
            version: Version::texto_del_ejecutable().to_string(),
            limites: Limites::default(),
            registro_a_stderr: false,
            documentos: Documentos::default(),
            consultas: Consultas::default(),
            reordenador: Reordenador::default(),
            modelos: None,
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn descarga(pares: &[(&str, &str)]) -> ConfigDescarga {
        ConfigDescarga::desde_config(&Config::desde_pares(pares.iter().copied()))
    }

    #[test]
    fn descarga_apagada_por_defecto_y_solo_uno_o_true_la_enciende() {
        assert!(!descarga(&[]).activa);
        assert!(descarga(&[("ENGRAM_UNLOAD_IDLE", "1")]).activa);
        assert!(descarga(&[("ENGRAM_UNLOAD_IDLE", "true")]).activa);
        // Estricto, a diferencia de otros interruptores: ni mayúsculas ni espacios.
        assert!(!descarga(&[("ENGRAM_UNLOAD_IDLE", "TRUE")]).activa);
        assert!(!descarga(&[("ENGRAM_UNLOAD_IDLE", " 1")]).activa);
    }

    #[test]
    fn gracia_del_catalogo_o_cinco_minutos() {
        let min = |v: &str| descarga(&[("ENGRAM_UNLOAD_GRACE_MIN", v)]).gracia.as_secs();
        assert_eq!(descarga(&[]).gracia.as_secs(), 300);
        assert_eq!(min("2"), 120);
        assert_eq!(min("1440"), 86_400);
        // Fuera del tipo o del rango del catálogo (1 a 1440): el valor por defecto, también para
        // lo que no cabe en un `Duration`.
        for malo in [
            "12abc",
            "0",
            "-3",
            "x",
            "1441",
            "10000000000000000000000000",
        ] {
            assert_eq!(min(malo), 300, "{malo:?}");
        }
    }
}
