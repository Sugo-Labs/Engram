//! Ajustes del reranker en el recall: si actúa y con qué parámetros (porte de la parte de
//! configuración de `src/reranker.js`).
//!
//! Todo es PURO: las funciones reciben los valores de las variables de entorno como
//! `Option<&str>` y no tocan el entorno del proceso; solo [`Ajustes::desde_config`] los
//! lee de una [`Config`]. Así la prueba diferencial contra Node inyecta cualquier valor
//! (incluidos los absurdos) sin mutar el entorno compartido por los hilos de pruebas.
//!
//! Variables (todas opcionales; el valor seguro, sin ellas, es APAGADO):
//! - `ENGRAM_RERANKER`: `1` o `true` activa (el instalador la siembra a `1`).
//! - `ENGRAM_RERANK_POOL`: tamaño del tramo de precisión (30 por defecto).
//! - `ENGRAM_RERANK_WORDS`: candidatos por palabras que se añaden al tramo (10 por defecto; 0, ninguno).
//! - `ENGRAM_RERANK_TRUNC`: caracteres de lesson que se puntúan (900 por defecto).
//! - `ENGRAM_RERANK_MODE`: `replace` (por defecto) o `rrf`.
//! - `ENGRAM_RERANK_CPU_MS`: presupuesto en milisegundos del reranker en el procesador (600
//!   por defecto; 0 = no reordenar nunca en el procesador). Es la política G-1, cuya regla
//!   vive en `inferencia::dispositivo`; aquí solo se lee.

use crate::config::Config;
use crate::inferencia::dispositivo::PresupuestoProcesador;

/// Variable que activa el reranker.
pub const VAR_ACTIVO: &str = "ENGRAM_RERANKER";
/// Variable del tamaño del tramo de precisión.
pub const VAR_POOL: &str = "ENGRAM_RERANK_POOL";
/// Variable de los candidatos por palabras que se añaden al tramo.
pub const VAR_PALABRAS: &str = "ENGRAM_RERANK_WORDS";
/// Variable del recorte de la lesson.
pub const VAR_TRUNC: &str = "ENGRAM_RERANK_TRUNC";
/// Variable del modo de reordenación.
pub const VAR_MODO: &str = "ENGRAM_RERANK_MODE";
/// Variable del presupuesto en el procesador (G-1).
pub const VAR_CPU_MS: &str = "ENGRAM_RERANK_CPU_MS";

/// Tramo de precisión por defecto: la configuración ganadora de la medición de Node.
pub const POOL_POR_DEFECTO: usize = 30;
/// Candidatos por palabras por defecto: cubren lo que el significado no trae (un fichero, un número, un
/// producto) sin que el reranker lea mucho más.
pub const PALABRAS_POR_DEFECTO: usize = 10;
/// Lesson puntuada por defecto: 900 es el tope duro del corpus, o sea la lesson COMPLETA
/// (el reranker rinde justo leyendo el texto que el denso no embebe).
pub const TRUNC_POR_DEFECTO: usize = 900;
/// Constante `k` de la fusión por rango (RRF).
pub const RRF_K_POR_DEFECTO: u32 = 60;
/// Presupuesto por defecto en el procesador (G-1, fijado por el dueño): unos tres documentos
/// con la lesson entera en un procesador de escritorio.
pub const CPU_MS_POR_DEFECTO: u64 = 600;

/// Cómo se aplica la puntuación del reranker al tramo de precisión.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modo {
    /// Orden puro del reranker en el tramo (por defecto: con la cola serendípica intacta
    /// ya queda protegida la serendipia, y fue el mejor en todas las celdas medidas).
    Replace,
    /// Fusión por rango del orden denso y el del reranker: conserva señal del denso.
    Rrf,
}

/// Parámetros efectivos de una llamada de reranker al recall.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ajustes {
    /// Candidatos del principio de la lista que se reordenan; el resto (la cola) no se toca.
    pub pool: usize,
    /// Candidatos por palabras que se añaden al tramo (`recall::palabras`); 0, ninguno.
    pub palabras: usize,
    /// Caracteres (unidades UTF-16, como `String.length`) de lesson que se puntúan.
    pub trunc: usize,
    /// Modo de reordenación.
    pub modo: Modo,
    /// Constante `k` de RRF; debe ser al menos 1.
    pub rrf_k: u32,
    /// Tiempo que puede gastar el reranker si calcula en el procesador (G-1). Lo aplica quien
    /// guarda la medida del coste (`ProveedorReranker`).
    pub presupuesto_cpu: PresupuestoProcesador,
}

impl Default for Ajustes {
    fn default() -> Self {
        Ajustes {
            pool: POOL_POR_DEFECTO,
            palabras: PALABRAS_POR_DEFECTO,
            trunc: TRUNC_POR_DEFECTO,
            modo: Modo::Replace,
            rrf_k: RRF_K_POR_DEFECTO,
            presupuesto_cpu: PresupuestoProcesador::Ms(CPU_MS_POR_DEFECTO),
        }
    }
}

impl Ajustes {
    /// Ajustes a partir de los valores crudos de las tres variables que comparte con Node
    /// (`None` = sin definir) con la MISMA lectura que la configuración ([`Ajustes::desde_config`]);
    /// el presupuesto del procesador queda en su valor por defecto.
    pub fn desde_valores(pool: Option<&str>, trunc: Option<&str>, modo: Option<&str>) -> Ajustes {
        let pares = [(VAR_POOL, pool), (VAR_TRUNC, trunc), (VAR_MODO, modo)];
        Ajustes {
            presupuesto_cpu: PresupuestoProcesador::Ms(CPU_MS_POR_DEFECTO),
            ..Ajustes::desde_config(&Config::desde_pares(
                pares.into_iter().filter_map(|(k, v)| v.map(|v| (k, v))),
            ))
        }
    }

    /// Ajustes leídos de la configuración del proceso (entorno más `.env`). Los números van por el
    /// lector único ([`Config::numero`]): un valor que el catálogo no admite (tipo o rango)
    /// vale el de por defecto, con aviso. En el presupuesto del procesador el 0 SIGNIFICA algo (no
    /// reordenar nunca en el procesador) y el catálogo lo admite; en el tramo y el recorte no.
    /// Un modo desconocido vale `replace`.
    pub fn desde_config(config: &Config) -> Ajustes {
        let entero =
            |clave: &str, defecto: usize| config.numero(clave).map_or(defecto, |n| n as usize);
        Ajustes {
            pool: entero(VAR_POOL, POOL_POR_DEFECTO),
            palabras: entero(VAR_PALABRAS, PALABRAS_POR_DEFECTO),
            trunc: entero(VAR_TRUNC, TRUNC_POR_DEFECTO),
            modo: match config.texto(VAR_MODO) {
                Some("rrf") => Modo::Rrf,
                _ => Modo::Replace,
            },
            rrf_k: RRF_K_POR_DEFECTO,
            presupuesto_cpu: PresupuestoProcesador::Ms(
                config
                    .numero(VAR_CPU_MS)
                    .map_or(CPU_MS_POR_DEFECTO, |n| n as u64),
            ),
        }
    }
}

/// ¿Está activado el reranker por entorno? Solo `1` y `true`, exactos: sin mayúsculas ni
/// espacios, igual que Node, donde `ENGRAM_RERANKER=TRUE` o `=on` NO lo activan. Sin la
/// variable queda apagado (valor seguro).
pub fn activo_por_entorno(valor: Option<&str>) -> bool {
    matches!(valor, Some("1") | Some("true"))
}

/// ¿Está activado el reranker según la configuración? Único lector de [`VAR_ACTIVO`]: el demonio
/// (precarga), el recall y la preparación piden aquí en vez de leer la variable cada uno, para que
/// la compuerta no pueda divergir entre quien precarga el modelo y quien lo usa.
pub fn reranker_activo(config: &Config) -> bool {
    activo_por_entorno(config.texto(VAR_ACTIVO))
}

/// Puerta del reranker en el recall manual. Precedencia, la primera que aplica gana:
///
/// 1. `experimento_activo`: SIEMPRE apagado. Con un experimento en marcha los brazos
///    deciden sus propias opciones; reordenar por fuera rompería la equidad de posiciones
///    del interleaving y contaminaría el A/A en curso.
/// 2. `parametro == Some(false)`: apagado (escape por llamada; el preset `low` lo fija así).
/// 3. `parametro == Some(true)`: encendido.
/// 4. sin parámetro: lo que diga `entorno_activo`.
///
/// `parametro` es `Option<bool>` porque el lado MCP ya validó el tipo; en Node cualquier
/// valor que no sea el booleano exacto (una cadena `"true"`, un número) cuenta como
/// ausente, y esa distinción pertenece a quien lee los argumentos de la llamada.
pub fn resolver_compuerta(
    parametro: Option<bool>,
    entorno_activo: bool,
    experimento_activo: bool,
) -> bool {
    if experimento_activo {
        return false;
    }
    parametro.unwrap_or(entorno_activo)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn valores_por_defecto() {
        assert_eq!(Ajustes::desde_valores(None, None, None), Ajustes::default());
        assert_eq!(Ajustes::default().pool, 30);
        assert_eq!(Ajustes::default().trunc, 900);
        assert_eq!(Ajustes::default().palabras, 10);
    }

    #[test]
    fn las_palabras_se_apagan_con_cero() {
        let palabras =
            |v: &str| Ajustes::desde_config(&Config::desde_pares([(VAR_PALABRAS, v)])).palabras;
        assert_eq!(palabras("0"), 0);
        assert_eq!(palabras("5"), 5);
        for malo in ["-1", "", "x", "51"] {
            assert_eq!(palabras(malo), PALABRAS_POR_DEFECTO, "{malo:?}");
        }
    }

    #[test]
    fn enteros_del_catalogo() {
        let pool = |v: &str| Ajustes::desde_valores(Some(v), None, None).pool;
        assert_eq!(pool("12"), 12);
        assert_eq!(pool("4096"), 4096);
        // Lo que el catálogo no admite (tipo o rango 1 a 4096) vale el de por defecto;
        // Node leía `parseInt` (`" 7abc"` era 7, `"1e3"` era 1).
        for malo in [" 7abc", "1e3", "0", "-5", "", "x", "4097"] {
            assert_eq!(pool(malo), 30, "{malo:?}");
        }
    }

    #[test]
    fn modo_solo_exacto() {
        let modo = |v| Ajustes::desde_valores(None, None, Some(v)).modo;
        assert_eq!(modo("rrf"), Modo::Rrf);
        assert_eq!(modo("replace"), Modo::Replace);
        assert_eq!(modo("RRF"), Modo::Replace);
        assert_eq!(modo(" rrf"), Modo::Replace);
    }

    #[test]
    fn activacion_exacta() {
        assert!(activo_por_entorno(Some("1")));
        assert!(activo_por_entorno(Some("true")));
        assert!(!activo_por_entorno(Some("TRUE")));
        assert!(!activo_por_entorno(Some("on")));
        assert!(!activo_por_entorno(Some(" 1")));
        assert!(!activo_por_entorno(None));
    }

    #[test]
    fn compuerta_por_precedencia() {
        assert!(!resolver_compuerta(Some(true), true, true));
        assert!(!resolver_compuerta(Some(false), true, false));
        assert!(resolver_compuerta(Some(true), false, false));
        assert!(resolver_compuerta(None, true, false));
        assert!(!resolver_compuerta(None, false, false));
    }

    #[test]
    fn desde_config_lee_las_cuatro_variables() {
        let c = Config::desde_pares([
            (VAR_POOL, "10"),
            (VAR_TRUNC, "200"),
            (VAR_MODO, "rrf"),
            (VAR_CPU_MS, "250"),
        ]);
        let a = Ajustes::desde_config(&c);
        assert_eq!((a.pool, a.trunc, a.modo), (10, 200, Modo::Rrf));
        assert_eq!(a.presupuesto_cpu, PresupuestoProcesador::Ms(250));
        assert_eq!(
            Ajustes::desde_config(&Config::desde_pares([(VAR_POOL, "10")])).presupuesto_cpu,
            PresupuestoProcesador::Ms(CPU_MS_POR_DEFECTO)
        );
    }

    #[test]
    fn presupuesto_del_procesador() {
        let p = |v: &str| {
            Ajustes::desde_config(&Config::desde_pares([(VAR_CPU_MS, v)])).presupuesto_cpu
        };
        assert_eq!(
            p("0"),
            PresupuestoProcesador::Ms(0),
            "el 0 significa «nunca»"
        );
        assert_eq!(p("1500"), PresupuestoProcesador::Ms(1500));
        for malo in [" 90ms", "-1", "", "nunca", "1e30", "60001"] {
            assert_eq!(p(malo), PresupuestoProcesador::Ms(600), "{malo:?}");
        }
    }
}
