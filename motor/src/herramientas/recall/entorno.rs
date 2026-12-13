//! Configuración de la herramienta `recall`, leída UNA vez por quien la invoca.
//!
//! Por qué aparte de [`crate::recall::EntornoRecall`]: aquel es el entorno del MOTOR (umbral, pesos,
//! palancas del ranking); esto es lo que solo mira el handler de Node (`createApp` y
//! `handleRecall`): el cupo de Sparks completos, el render adaptativo y su banda, el interruptor
//! de los puentes, la compuerta y los ajustes del reranker, la tabla de presets del `effort` y los
//! parámetros del formato. Cada variable tiene aquí su única lectura y su regla de basura, la de
//! Node.
//!
//! Puerta pública: [`EntornoDelRecall`].

use crate::config::Config;
use crate::formato::spark::{Banda, ParametrosFormato};
use crate::recall::umbrales_organicos::Umbrales;
use crate::recall::{presets_organicos, presets_predeterminados, EntornoRecall, TablaDeEsfuerzo};
use crate::reranker::{reranker_activo, Ajustes};

/// Cupo de completos sin `ENGRAM_FULL_LIMIT` válido.
const LIMITE_COMPLETOS_POR_DEFECTO: f64 = 5.0;
/// Umbral que el recall pone por su cuenta sin orgánicos (el de los mensajes y del canario).
const UMBRAL_BASE_E5: f64 = 0.55;
/// Dial del corte relativo al mejor resultado del `recall`: número en (0, 1] que sustituye al de
/// fábrica ([`crate::recall::CORTE_RELATIVO`]). Existe para afinarlo sin recompilar con el mismo
/// cauce que los demás diales del recall (el entorno, leído aquí y solo aquí). Cero, negativo,
/// mayor que 1 o ilegible = se ignora y rige el de fábrica: un corte de 0 no recortaría nada y uno
/// fuera de rango no significa nada, así que un valor roto nunca apaga ni endurece el recall en
/// silencio. Solo actúa cuando hay corte de fábrica (anclajes cortos orgánicos): sin ellos el
/// suelo absoluto es el e5 de siempre y el corte relativo no está calibrado.
pub const VAR_CORTE_RELATIVO: &str = "ENGRAM_RECALL_RELATIVE_CUT";

/// Nota mínima del reordenador (cross-encoder, 0..1) para que un resultado llegue ENTERO en el
/// render escalonado; el primero llega entero siempre y lo demás va como índice. El reordenador no
/// descarta nada: solo decide la forma. De fábrica 0,01, medido en un banco de 60 consultas: la
/// nota mediana de una respuesta real fue 0,43 y la del ruido 0,0024, así que 0,01 separa ambos
/// con holgura; descartar por nota, en cambio, perdía la cuarta parte de lo bueno (casi todo
/// pistas), de ahí que solo gobierne la forma. Dial: [`VAR_NOTA_COMPLETO`].
const NOTA_MINIMA_DE_COMPLETO: f64 = 0.01;
/// Dial de [`NOTA_MINIMA_DE_COMPLETO`]: número en [0, 1] (0 y 1 valen); ausente, ilegible o fuera de
/// rango = rige el de fábrica, para que un valor roto no apague ni endurezca el reparto en silencio.
pub const VAR_NOTA_COMPLETO: &str = "ENGRAM_RERANK_FULL_MIN";

/// Banda del render adaptativo en escala e5 (`BAND_DELTA_E5`, `BAND_FLOOR_E5`).
const DELTA_BANDA_E5: f64 = 0.02;
const SUELO_BANDA_E5: f64 = 0.80;

/// Entorno resuelto de la herramienta `recall`.
#[derive(Debug, Clone)]
pub struct EntornoDelRecall {
    /// Entorno del motor.
    pub motor: EntornoRecall,
    /// Presets del `effort`: los orgánicos si están encendidos, si no los de escala e5.
    pub presets: TablaDeEsfuerzo,
    /// `baseThreshold`: el umbral que el recall pone cuando ni el agente ni el preset lo fijan,
    /// tal como lo dicen el mensaje del MISS y el canario (orgánico o 0,55; NO
    /// `MCP_MEMORY_DEFAULT_THRESHOLD`, que Node tampoco miraba aquí).
    pub umbral_base: f64,
    /// `RECALL_FULL_LIMIT`: `ENGRAM_FULL_LIMIT` con `parseInt` si es finito y no negativo; si no, 5.
    /// Con el reordenador puntuando es TECHO de enteros, no cuota (0 = todos enteros, como siempre).
    pub limite_completos: f64,
    /// `ADAPTIVE_RENDER`: `ENGRAM_ADAPTIVE_RENDER` exactamente `1` o `true`.
    pub render_adaptativo: bool,
    /// Corte relativo al mejor resultado que la herramienta aplica cuando el llamante no fija su
    /// propio `threshold` (`None` sin anclajes cortos).
    pub corte_relativo: Option<f64>,
    /// Nota mínima del reordenador para llegar entero (`VAR_NOTA_COMPLETO`), en [0, 1].
    pub nota_minima_completo: f64,
    /// La banda del render adaptativo: override manual > orgánica > e5.
    pub banda: Banda,
    /// Puentes del grafo: todo salvo `ENGRAM_BRIDGES` exactamente `0`.
    pub puentes: bool,
    /// `ENGRAM_RERANKER` (la compuerta por entorno).
    pub reranker_activo: bool,
    /// Tramo, recorte y modo del reranker.
    pub ajustes_rerank: Ajustes,
    /// Parámetros del render de Sparks.
    pub formato: ParametrosFormato,
}

impl EntornoDelRecall {
    /// Resuelve el entorno de `config` con los umbrales orgánicos ya leídos (si están encendidos).
    pub fn nuevo(config: &Config, organicos: Option<&Umbrales>) -> Self {
        // Por el lector único (D-731): lo que el catálogo no admite (tipo o rango) es `None`. Un
        // delta de banda 0 es «sin banda», como en Node.
        let limite = config.numero("ENGRAM_FULL_LIMIT");
        let delta = config.numero("ENGRAM_BAND_DELTA").filter(|v| *v > 0.0);
        let suelo = config.numero("ENGRAM_BAND_FLOOR");
        EntornoDelRecall {
            motor: EntornoRecall::nuevo(config.clone(), organicos.copied()),
            presets: organicos.map_or_else(presets_predeterminados, presets_organicos),
            umbral_base: organicos.map_or(UMBRAL_BASE_E5, |u| u.recall.base),
            corte_relativo: organicos
                .and_then(|u| u.recall.corte_relativo)
                .map(|de_fabrica| config.numero(VAR_CORTE_RELATIVO).unwrap_or(de_fabrica)),
            limite_completos: limite.unwrap_or(LIMITE_COMPLETOS_POR_DEFECTO),
            render_adaptativo: config.booleano("ENGRAM_ADAPTIVE_RENDER", false),
            banda: Banda {
                delta: delta
                    .or(organicos.map(|u| u.delta_banda))
                    .unwrap_or(DELTA_BANDA_E5),
                suelo: Some(
                    suelo
                        .or(organicos.map(|u| u.suelo_banda))
                        .unwrap_or(SUELO_BANDA_E5),
                ),
            },
            nota_minima_completo: config
                .numero(VAR_NOTA_COMPLETO)
                .unwrap_or(NOTA_MINIMA_DE_COMPLETO),
            puentes: config.texto("ENGRAM_BRIDGES") != Some("0"),
            reranker_activo: reranker_activo(config),
            ajustes_rerank: Ajustes::desde_config(config),
            formato: ParametrosFormato::desde_config(config),
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn valores_por_defecto_y_basura() {
        let e = EntornoDelRecall::nuevo(&Config::desde_pares::<_, &str, &str>([]), None);
        assert_eq!(e.limite_completos, 5.0);
        assert_eq!(e.umbral_base, 0.55);
        assert!(!e.render_adaptativo && e.puentes && !e.reranker_activo);
        assert_eq!(e.banda.delta, 0.02);
        assert_eq!(e.banda.suelo, Some(0.80));
        let c = Config::desde_pares([
            ("ENGRAM_FULL_LIMIT", "3"),
            ("ENGRAM_ADAPTIVE_RENDER", "true"),
            ("ENGRAM_BAND_DELTA", "-1"),
            ("ENGRAM_BAND_FLOOR", "0.5"),
            ("ENGRAM_BRIDGES", "0"),
            ("ENGRAM_RERANKER", "1"),
        ]);
        let e = EntornoDelRecall::nuevo(&c, None);
        assert_eq!(e.limite_completos, 3.0);
        assert!(e.render_adaptativo && !e.puentes && e.reranker_activo);
        // Un delta no positivo cae al siguiente de la cadena; el suelo acepta cualquier finito.
        assert_eq!(e.banda.delta, 0.02);
        assert_eq!(e.banda.suelo, Some(0.5));
        let e = EntornoDelRecall::nuevo(&Config::desde_pares([("ENGRAM_FULL_LIMIT", "-2")]), None);
        assert_eq!(e.limite_completos, 5.0);
    }

    /// Umbrales orgánicos con anclajes cortos: llevan el corte relativo de fábrica.
    fn con_cortos() -> Umbrales {
        let r = |p50: f64| crate::recall::Resumen {
            media: p50,
            p10: p50,
            p50,
            p90: p50 + 0.1,
            p95: p50 + 0.15,
            p99: p50 + 0.2,
        };
        let cortos = crate::recall::AnclajesCortos {
            a1c: r(0.3),
            a2c: r(0.5),
        };
        crate::recall::derivar_umbrales(&r(0.4), &r(0.6), None, Some(&cortos))
    }

    fn corte_con(valor: Option<&str>, u: Option<&Umbrales>) -> Option<f64> {
        let pares: Vec<(&str, &str)> = valor.map(|v| (VAR_CORTE_RELATIVO, v)).into_iter().collect();
        EntornoDelRecall::nuevo(&Config::desde_pares(pares), u).corte_relativo
    }

    #[test]
    fn el_dial_del_corte_relativo_vale_si_es_valido_y_se_ignora_si_no() {
        let u = con_cortos();
        let fabrica = crate::recall::CORTE_RELATIVO;
        // Ausente: el de fábrica.
        assert_eq!(corte_con(None, Some(&u)), Some(fabrica));
        // Válido: manda (incluido el extremo 1).
        assert_eq!(corte_con(Some("0.2"), Some(&u)), Some(0.2));
        assert_eq!(corte_con(Some("1"), Some(&u)), Some(1.0));
        // Cero, negativo, fuera de rango, ilegible o vacío: se ignora.
        for malo in ["0", "-0.1", "1.5", "abc", "", "NaN", "inf"] {
            assert_eq!(corte_con(Some(malo), Some(&u)), Some(fabrica), "{malo}");
        }
    }

    #[test]
    fn el_dial_de_la_nota_minima_vale_si_es_valido_y_se_ignora_si_no() {
        let nota = |v: Option<&str>| {
            let pares: Vec<(&str, &str)> = v.map(|v| (VAR_NOTA_COMPLETO, v)).into_iter().collect();
            EntornoDelRecall::nuevo(&Config::desde_pares(pares), None).nota_minima_completo
        };
        assert_eq!(nota(None), 0.01);
        assert_eq!(nota(Some("0.2")), 0.2);
        assert_eq!(nota(Some("0")), 0.0);
        assert_eq!(nota(Some("1")), 1.0);
        for malo in ["-0.1", "1.5", "abc", "", "NaN", "inf"] {
            assert_eq!(nota(Some(malo)), 0.01, "{malo}");
        }
    }

    #[test]
    fn el_dial_no_enciende_un_corte_que_no_existe() {
        // Sin anclajes cortos (o sin orgánicos) no hay corte de fábrica y el dial no lo inventa.
        assert_eq!(corte_con(Some("0.2"), None), None);
    }
}
