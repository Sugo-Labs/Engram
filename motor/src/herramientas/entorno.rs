//! Configuración de las herramientas de escritura, leída UNA vez del dueño de la configuración.
//!
//! Por qué aquí y no en cada herramienta: Node leía `process.env` dentro de cada llamada, en
//! cuatro ficheros; una herramienta de Rust no lee el entorno por su cuenta (la llamada tiene que
//! ser reproducible), así que quien la invoca construye este valor y lo pasa en el contexto. Las
//! reglas de cada variable (qué cuenta como apagado, qué pasa con la basura) viven aquí y solo
//! aquí.
//!
//! Basura numérica: se replica Node, que hace `parseFloat` y sigue con `NaN`. Con
//! `MCP_MEMORY_REMEMBER_ALERT_THRESHOLD` o `ENGRAM_TOPIC_SNAP_SIM` no numéricos la detección de
//! casi duplicados queda muerta (ningún vecino supera un umbral `NaN`); es un fallo de Node que se
//! anota y no se arregla en el porte (ver la decisión D-97).
//!
//! Puerta pública: [`EntornoHerramientas`], [`ttl_handoff_ms`].

use super::recall::EntornoDelRecall;
use crate::compat_js::ZonaHoraria;
use crate::config::Config;
use crate::recall::umbrales_organicos::Umbrales;
use crate::rutas::directorio_personal;
use crate::salud::Mundo;
use std::path::PathBuf;

/// Umbral de casi duplicado en cualquier topic sin orgánicos (escala e5 heredada).
const DUPLICADO_POR_DEFECTO: f64 = 0.92;
/// Umbral de casi duplicado dentro del MISMO topic y del olfato de obsolescencia.
const MISMO_TOPIC_POR_DEFECTO: f64 = 0.85;
/// Similitud mínima de un vecino para votar en el reuso de topic.
const AJUSTE_TOPIC_POR_DEFECTO: f64 = 0.80;
/// Fracción de vecinos que debe compartir el topic dominante.
const QUORUM_POR_DEFECTO: f64 = 0.6;
/// Umbral de la reflexión sin orgánicos.
const REFLEXION_POR_DEFECTO: f64 = 0.91;
/// Plazo blando de un handoff, en días, si `ENGRAM_HANDOFF_TTL_DAYS` falta o no es válido.
const TTL_HANDOFF_DIAS_POR_DEFECTO: f64 = 14.0;
/// Milisegundos de un día.
const MS_POR_DIA: f64 = 86_400_000.0;

/// Plazo del handoff en ms (`HANDOFF_TTL_MS`): `ENGRAM_HANDOFF_TTL_DAYS` por el lector único
/// ([`Config::numero`]: decimal de 1 a 3650 días) o, ausente o no válido, 14 días con aviso. En
/// `f64`, como en Node: las comparaciones contra él dan lo mismo que allí con plazos fraccionarios.
pub fn ttl_handoff_ms(config: &Config) -> f64 {
    config
        .numero("ENGRAM_HANDOFF_TTL_DAYS")
        .unwrap_or(TTL_HANDOFF_DIAS_POR_DEFECTO)
        * MS_POR_DIA
}

/// Entorno resuelto de las herramientas.
///
/// Sin `PartialEq`: el del recall arrastra la configuración entera y compararla no significa nada.
#[derive(Debug, Clone)]
pub struct EntornoHerramientas {
    /// Umbral de casi duplicado en cualquier topic (`remember` sin `similarity_threshold`).
    pub umbral_duplicado: f64,
    /// Umbral de casi duplicado del mismo topic; también el del olfato de obsolescencia.
    pub umbral_mismo_topic: f64,
    /// ¿Reuso de topic por consenso de vecinos? (`ENGRAM_TOPIC_SNAP`, encendido salvo `0`/`false`).
    pub ajuste_topic: bool,
    /// Similitud mínima para votar en el reuso.
    pub umbral_ajuste_topic: f64,
    /// Quórum del reuso.
    pub quorum_ajuste_topic: f64,
    /// ¿Olfato de obsolescencia al guardar? (`ENGRAM_STALE_SNIFF`, encendido salvo `0`/`false`).
    pub olfato: bool,
    /// ¿Carril automático del supersede? (`ENGRAM_AUTO_SUPERSEDE` exactamente `1`).
    pub auto_supersede: bool,
    /// Umbral por defecto de `propose_reflection`.
    pub umbral_reflexion: f64,
    /// Proyecto del proceso (`resolveProjectScope({})`): el último recurso del scope de una llamada.
    pub ambito_local: Option<String>,
    /// Plazo blando del handoff en ms ([`ttl_handoff_ms`]).
    pub ttl_handoff_ms: f64,
    /// Zona con la que se pinta la hora local de la agenda (la del sistema salvo que quien llama
    /// fije otra con [`EntornoHerramientas::con_zona`]).
    pub zona: ZonaHoraria,
    /// Directorio personal del usuario: no agrupa proyectos (ver [`crate::pendientes::cercania`]).
    pub directorio_personal: Option<String>,
    /// Lo que lee la herramienta `recall`.
    pub recall: EntornoDelRecall,
    /// Carpeta de los anclajes (`<raíz>/data`) para el corte semántico del backend sellado
    /// (`repair`). Sin ella (fuera del demonio, si quien llama no la fija con
    /// [`EntornoHerramientas::con_anclajes`]) se usa el corte de reserva.
    pub anclajes: Option<PathBuf>,
    /// Lo que mira `health` fuera del almacén. Solo lo arma quien va a ejecutar `health` (cuesta
    /// leer el `package.json` y la carpeta de trabajo): sin él, `health` responde un error.
    pub salud: Option<Mundo>,
}

impl EntornoHerramientas {
    /// Resuelve el entorno. `organicos` son los umbrales orgánicos del backend activo si su
    /// interruptor está encendido (`recall::anclajes::umbrales_organicos`); el ámbito local lo
    /// resuelve quien conoce el proceso. El registro del canario no está aquí: lo escribe el
    /// llamador con los [`super::Efectos`].
    pub fn nuevo(
        config: &Config,
        organicos: Option<&Umbrales>,
        ambito_local: Option<String>,
    ) -> Self {
        // Por el lector único ([`Config::numero`]): vacía cuenta como ausente y un valor fuera del
        // tipo o del rango del catálogo, también (con aviso).
        let flotante = |clave: &str| config.numero(clave);
        // `X !== '0' && X !== 'false'`, sin recortar ni mayúsculas.
        let encendida = |clave: &str| !matches!(config.texto(clave), Some("0" | "false"));
        EntornoHerramientas {
            umbral_duplicado: flotante("MCP_MEMORY_REMEMBER_ALERT_THRESHOLD")
                .or(organicos.map(|u| u.duplicado))
                .unwrap_or(DUPLICADO_POR_DEFECTO),
            umbral_mismo_topic: organicos.map_or(MISMO_TOPIC_POR_DEFECTO, |u| u.contradicciones),
            ajuste_topic: encendida("ENGRAM_TOPIC_SNAP"),
            umbral_ajuste_topic: flotante("ENGRAM_TOPIC_SNAP_SIM")
                .unwrap_or(AJUSTE_TOPIC_POR_DEFECTO),
            quorum_ajuste_topic: flotante("ENGRAM_TOPIC_SNAP_QUORUM").unwrap_or(QUORUM_POR_DEFECTO),
            olfato: encendida("ENGRAM_STALE_SNIFF"),
            auto_supersede: config.texto("ENGRAM_AUTO_SUPERSEDE") == Some("1"),
            umbral_reflexion: organicos.map_or(REFLEXION_POR_DEFECTO, |u| u.proponer_reflexion),
            ambito_local,
            ttl_handoff_ms: ttl_handoff_ms(config),
            zona: ZonaHoraria::Sistema,
            directorio_personal: directorio_personal(config),
            recall: EntornoDelRecall::nuevo(config, organicos),
            anclajes: None,
            salud: None,
        }
    }

    /// El mismo entorno con la carpeta de anclajes.
    pub fn con_anclajes(self, dir: PathBuf) -> Self {
        EntornoHerramientas {
            anclajes: Some(dir),
            ..self
        }
    }

    /// El mismo entorno con el mundo de `health`.
    pub fn con_salud(self, mundo: Mundo) -> Self {
        EntornoHerramientas {
            salud: Some(mundo),
            ..self
        }
    }

    /// El mismo entorno con otra zona horaria.
    pub fn con_zona(self, zona: ZonaHoraria) -> Self {
        EntornoHerramientas { zona, ..self }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn valores_por_defecto_y_variables() {
        let e = EntornoHerramientas::nuevo(&Config::desde_pares::<_, &str, &str>([]), None, None);
        assert_eq!(e.umbral_duplicado, 0.92);
        assert_eq!(e.umbral_mismo_topic, 0.85);
        assert!(e.ajuste_topic && e.olfato && !e.auto_supersede);
        let c = Config::desde_pares([
            ("MCP_MEMORY_REMEMBER_ALERT_THRESHOLD", "0.7"),
            ("ENGRAM_TOPIC_SNAP", "false"),
            ("ENGRAM_STALE_SNIFF", "0"),
            ("ENGRAM_AUTO_SUPERSEDE", "true"),
            ("ENGRAM_TOPIC_SNAP_SIM", "basura"),
        ]);
        let e = EntornoHerramientas::nuevo(&c, None, None);
        assert_eq!(e.umbral_duplicado, 0.7);
        assert!(!e.ajuste_topic && !e.olfato);
        // Solo `1` exacto enciende el carril automático.
        assert!(!e.auto_supersede);
        // Lo que el catálogo no admite cae al defecto (D-731); Node lo dejaba en `NaN`.
        assert_eq!(e.umbral_ajuste_topic, AJUSTE_TOPIC_POR_DEFECTO);
    }
}
