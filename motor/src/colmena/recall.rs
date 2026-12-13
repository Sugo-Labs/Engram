//! El recall FEDERADO visto desde quien lo pide (porte de `hive-recall.js` y de `appendHiveSection`
//! de `engram-app.js`): los diales de la pregunta y cómo se resume cómo acabó.
//!
//! Es dueño de dos cosas y de nada más:
//!
//! - [`DialesDelRecall`]: si el recall federado está encendido y cuánto puede tardar (presupuesto
//!   total, ventana de ofertas y su recorte). Lee las variables `ENGRAM_HIVE_RECALL*` UNA vez;
//!   los valores por defecto y el techo salen del catálogo de variables, que es su dueño.
//! - [`componer`]: de lo que contestó la Colmena (o de por qué no lo hizo) al texto que se anexa al
//!   recall y a la telemetría contenido-cero (`hiveMeta`). La regla de oro vive aquí: un percance
//!   remoto es una LÍNEA de estado, jamás un error del recall local.
//!
//! No toca red, almacén ni reloj: el puente del demonio le da la respuesta ya recogida y el
//! predicado «¿ya es mío?». Por eso se prueba sin ninguna pieza viva.
//!
//! Puerta pública: [`DialesDelRecall`], [`DesenlaceDeLaPregunta`], [`componer`], [`MARGEN`] y
//! [`TOP_N`].

use std::fmt::Display;
use std::time::Duration;

use super::colmena_activada;
use super::enlace::PeticionDePregunta;
use super::seccion::{construir_seccion, ResultadoDelAsker, TOP_N_DE_LA_SECCION};
use crate::catalogo::buscar_entrada;
use crate::config::Config;
use crate::formato::{render_colmena, render_resumen_colmena, ResumenColmena};
use crate::json::{Objeto, Valor};

/// Margen que se resta al presupuesto que viaja al asker (`HIVE_RECALL_MARGEN_MS`). Por qué: el
/// asker recorta cada entrega a lo que le queda, pero una oferta tardía puede acabar justo en el
/// techo y perder por décimas contra quien espera, que descartaría TODO el resultado (las entregas
/// buenas incluidas). Con el margen el asker termina siempre antes que quien espera.
pub const MARGEN: Duration = Duration::from_millis(150);

/// Fracción máxima del presupuesto que puede dedicarse a la ventana de ofertas: con un presupuesto
/// pequeño la ventana no puede comerse el tiempo de negociar y recibir la entrega.
const FRACCION_DE_LA_VENTANA: f64 = 0.6;

/// Cuántos Sparks remotos pide el recall al asker (cap por similitud): los mismos que luego se
/// surfean, pocos por diseño porque la adopción es manual.
pub const TOP_N: usize = TOP_N_DE_LA_SECCION as usize;

/// Variables del recall federado.
const SUBGATE: &str = "ENGRAM_HIVE_RECALL";
const PRESUPUESTO: &str = "ENGRAM_HIVE_RECALL_TIMEOUT_MS";
const VENTANA: &str = "ENGRAM_HIVE_RECALL_OFFERS_MS";
/// Ventana de la pregunta explícita de la consola (`engram colmena preguntar`), la que Node llamaba
/// `ENGRAM_HIVE_ASK_TIMEOUT_MS`.
const VENTANA_DE_CONSOLA: &str = "ENGRAM_HIVE_ASK_TIMEOUT_MS";

/// Los diales del recall federado, leídos una vez al arrancar el demonio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DialesDelRecall {
    /// ¿Pregunta cada recall a la Colmena? Colmena encendida Y subgate distinto de `0`: apagar el
    /// subgate deja de PEDIR pero el nodo sigue respondiendo a los demás.
    pub activo: bool,
    /// Techo duro de espera de la parte remota dentro de un recall.
    pub presupuesto: Duration,
    /// Ventana de ofertas configurada (antes de recortarla a la fracción del presupuesto).
    pub ventana: Duration,
    /// Ventana de la pregunta explícita de la consola. Aparte de `ventana` porque la regla es otra:
    /// el recall corre dentro de un turno del agente y se acota a un presupuesto corto; la consola
    /// la lanza una persona que prefiere esperar a las ofertas lentas.
    pub ventana_de_consola: Duration,
}

/// Un diál numérico en milisegundos por el lector único ([`Config::numero`], D-731): lo que el
/// catálogo no admite (no es un entero, o queda fuera de su rango) vale el de por defecto del
/// catálogo, con aviso. Un plazo de 0 o negativo no puede acabar en un plazo mínimo; y el techo
/// importa: un valor disparatado acabaría en una suma de `Instant` con desbordamiento (pánico)
/// dentro del hilo de la Colmena.
fn dial_en_ms(config: &Config, clave: &str, reserva_ms: f64) -> Duration {
    let ms = config.numero(clave).unwrap_or_else(|| {
        buscar_entrada(clave)
            .and_then(|e| e.por_defecto.como_numero())
            .unwrap_or(reserva_ms)
    });
    // `ms` es finito y no negativo (rango del catálogo): la conversión satura, no falla.
    Duration::from_millis(ms as u64)
}

impl DialesDelRecall {
    /// Lee los diales del entorno.
    pub fn desde_config(config: &Config) -> DialesDelRecall {
        DialesDelRecall {
            activo: colmena_activada(config) && config.texto(SUBGATE) != Some("0"),
            presupuesto: dial_en_ms(config, PRESUPUESTO, 3_000.0),
            ventana: dial_en_ms(config, VENTANA, 600.0),
            ventana_de_consola: dial_en_ms(config, VENTANA_DE_CONSOLA, 10_000.0),
        }
    }

    /// La ventana de ofertas efectiva: la configurada, acotada al 60 % del presupuesto y nunca
    /// menos de 1 ms (una ventana a cero cerraría cada pregunta sin escuchar a nadie).
    pub fn ventana_efectiva(&self) -> Duration {
        let tope = crate::plazos::escalar(self.presupuesto, FRACCION_DE_LA_VENTANA);
        self.ventana.min(tope).max(Duration::from_millis(1))
    }

    /// El presupuesto que viaja al asker: el total menos el [`MARGEN`], pero nunca menos que la
    /// ventana efectiva (el margen no puede dejar la ventana sin tiempo).
    pub fn presupuesto_del_asker(&self) -> Duration {
        self.presupuesto
            .saturating_sub(MARGEN)
            .max(self.ventana_efectiva())
    }

    /// La pregunta para el enlace, con el vector de la consulta.
    pub fn peticion(&self, vector: Vec<f32>) -> PeticionDePregunta {
        PeticionDePregunta {
            vector,
            presupuesto: self.presupuesto_del_asker(),
            ventana: self.ventana_efectiva(),
            top_n: Some(TOP_N),
        }
    }
}

impl DialesDelRecall {
    /// La pregunta explícita de la consola: la ventana dada (o la del dial) y un presupuesto del
    /// doble, sin tope de Sparks. Por qué el doble: en Node la ventana recogía ofertas y cada entrega
    /// tenía OTRA ventana entera desde su oferta, así que lo peor era dos ventanas; con un solo
    /// presupuesto igual a la ventana una oferta tardía perdería su entrega. Sin `top_n`: la consola
    /// enseña todo lo recibido.
    pub fn peticion_de_consola(
        &self,
        vector: Vec<f32>,
        ventana: Option<Duration>,
    ) -> PeticionDePregunta {
        let ventana = ventana
            .unwrap_or(self.ventana_de_consola)
            .max(Duration::from_millis(1));
        PeticionDePregunta {
            vector,
            presupuesto: ventana.saturating_mul(2),
            ventana,
            top_n: None,
        }
    }
}

/// Cómo acabó la pregunta, visto desde quien la espera. Los cuatro `estado` de Node (`ok`,
/// `sin_conexion`, `error`, `timeout`) como un `enum` cerrado: añadir uno no compila hasta que
/// [`componer`] lo atiende.
#[derive(Debug, Clone, PartialEq)]
pub enum DesenlaceDeLaPregunta {
    /// El asker respondió, con cero o más entregas.
    Respondida(ResultadoDelAsker),
    /// La pregunta no llegó a resolverse: sin conexión con el bróker, o rechazada o perdida por
    /// el camino. `ms` es lo que se esperó.
    SinConexion {
        /// Milisegundos esperados.
        ms: f64,
    },
    /// Venció el presupuesto antes de que el asker terminara. `ms` es el presupuesto entero.
    Vencida {
        /// Milisegundos del presupuesto.
        ms: f64,
    },
    /// La pregunta falló (cola llena, hilo caído...). `ms` es lo que se esperó.
    Fallida {
        /// Qué falló, en texto para la línea de estado.
        motivo: String,
        /// Milisegundos esperados.
        ms: f64,
    },
}

/// El nombre del estado en la telemetría y en la línea de estado.
fn nombre_del_estado(d: &DesenlaceDeLaPregunta) -> &'static str {
    match d {
        DesenlaceDeLaPregunta::Respondida(_) => "ok",
        DesenlaceDeLaPregunta::SinConexion { .. } => "sin_conexion",
        DesenlaceDeLaPregunta::Vencida { .. } => "timeout",
        DesenlaceDeLaPregunta::Fallida { .. } => "error",
    }
}

/// La duración que cuenta la telemetría: solo si es finita.
fn ms_del_desenlace(d: &DesenlaceDeLaPregunta) -> Option<f64> {
    let ms = match d {
        DesenlaceDeLaPregunta::Respondida(r) => r.ms,
        DesenlaceDeLaPregunta::SinConexion { ms }
        | DesenlaceDeLaPregunta::Vencida { ms }
        | DesenlaceDeLaPregunta::Fallida { ms, .. } => Some(*ms),
    };
    ms.filter(|m| m.is_finite())
}

/// Cifras contenido-cero del recall federado (`hiveMeta`), con las claves y el orden de Node.
struct Cifras {
    estado: &'static str,
    /// `None`: la clave `ofertas` no se escribe (el camino de percance de Node no la lleva).
    ofertas: Option<Valor>,
    peers: usize,
    recibidos: usize,
    ya_locales: usize,
    mostrados: usize,
    ms: Option<f64>,
}

impl Cifras {
    fn a_objeto(&self) -> Objeto {
        let n = |x: usize| Valor::Numero(x as f64);
        let mut o = Objeto::new();
        o.insertar("asked", Valor::Booleano(true));
        o.insertar("estado", Valor::Texto(self.estado.to_owned()));
        if let Some(of) = &self.ofertas {
            o.insertar("ofertas", of.clone());
        }
        o.insertar("peers", n(self.peers));
        o.insertar("received", n(self.recibidos));
        o.insertar("alreadyLocal", n(self.ya_locales));
        o.insertar("shown", n(self.mostrados));
        o.insertar("ms", self.ms.map_or(Valor::Nulo, Valor::Numero));
        o
    }
}

/// Sparks recibidos y nodos que aportaron alguno, tal como llegaron (sin filtrar por forma): lo
/// que Node cuenta en `hiveMeta` antes de deduplicar y recortar.
fn recibido_en_bruto(r: &ResultadoDelAsker) -> (usize, usize) {
    r.resultados
        .iter()
        .flatten()
        .filter_map(|e| e.sparks.as_ref().map(Vec::len))
        .filter(|n| *n > 0)
        .fold((0, 0), |(sparks, nodos), n| (sparks + n, nodos + 1))
}

/// Compone lo que se anexa al recall (la sección «🐝 De la Colmena» o, sin sección, UNA línea de
/// estado) y la telemetría `hiveMeta`.
///
/// `ya_local(trigger, lesson)` dice si un Spark remoto ya es del corpus propio. Si falla, el
/// recall local sale intacto y el fallo queda DICHO en la línea (incidente 28/09/2026 de Node:
/// tragarlo en silencio dejaba el fallo invisible).
pub fn componer<E: Display>(
    desenlace: &DesenlaceDeLaPregunta,
    ya_local: impl FnMut(&str, &str) -> Result<bool, E>,
) -> (String, Objeto) {
    let estado = nombre_del_estado(desenlace);
    let ms = ms_del_desenlace(desenlace);
    let error = match desenlace {
        DesenlaceDeLaPregunta::Fallida { motivo, .. } => Some(motivo.clone()),
        DesenlaceDeLaPregunta::Respondida(_)
        | DesenlaceDeLaPregunta::SinConexion { .. }
        | DesenlaceDeLaPregunta::Vencida { .. } => None,
    };
    let crudo = match desenlace {
        DesenlaceDeLaPregunta::Respondida(r) => Some(r),
        DesenlaceDeLaPregunta::SinConexion { .. }
        | DesenlaceDeLaPregunta::Vencida { .. }
        | DesenlaceDeLaPregunta::Fallida { .. } => None,
    };
    let seccion = match construir_seccion(crudo, TOP_N_DE_LA_SECCION, ya_local) {
        Ok(s) => s,
        Err(e) => {
            let cifras = Cifras {
                estado: "error",
                ofertas: None,
                peers: 0,
                recibidos: 0,
                ya_locales: 0,
                mostrados: 0,
                ms: None,
            };
            let linea = render_resumen_colmena(&ResumenColmena {
                estado: Some("error".to_owned()),
                recibidos: Some(0),
                ofertas: None,
                ms: None,
                error: Some(e.to_string()),
            });
            return (linea, cifras.a_objeto());
        }
    };
    let (recibidos, nodos) = crudo.map_or((0, 0), recibido_en_bruto);
    let cifras = Cifras {
        estado,
        // El asker de Rust no informa de cuántos nodos ofrecieron: `null`, como cuando Node no lo
        // sabe.
        ofertas: Some(Valor::Nulo),
        peers: seccion.as_ref().map_or(nodos, |s| {
            usize::try_from(s.nodos.unwrap_or(0)).unwrap_or(0)
        }),
        recibidos,
        // Sin sección pero con entregas, todo lo recibido ya estaba en el corpus: la sección solo
        // es `None` si no queda nada NUEVO que enseñar.
        ya_locales: seccion.as_ref().map_or(recibidos, |s| {
            usize::try_from(s.ya_locales.unwrap_or(0)).unwrap_or(0)
        }),
        mostrados: seccion.as_ref().map_or(0, |s| s.sparks.len()),
        ms,
    };
    let texto = seccion.as_ref().map(render_colmena).unwrap_or_default();
    let texto = if texto.is_empty() {
        render_resumen_colmena(&ResumenColmena {
            estado: Some(estado.to_owned()),
            recibidos: i64::try_from(recibidos).ok(),
            ofertas: None,
            ms,
            error,
        })
    } else {
        texto
    };
    (texto, cifras.a_objeto())
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::colmena::seccion::EntregaDePar;
    use crate::json::leer;
    use std::convert::Infallible;

    fn con(pares: &[(&str, &str)]) -> DialesDelRecall {
        DialesDelRecall::desde_config(&Config::desde_pares(pares.iter().copied()))
    }

    fn entrega(sparks: &str) -> EntregaDePar {
        EntregaDePar {
            dueno: Some("b@ejemplo.test".into()),
            par: Some("par-1".into()),
            ask_id: None,
            sparks: match leer(sparks).unwrap() {
                Valor::Lista(l) => Some(l),
                _ => None,
            },
        }
    }

    fn respondida(entregas: Vec<EntregaDePar>) -> DesenlaceDeLaPregunta {
        DesenlaceDeLaPregunta::Respondida(ResultadoDelAsker {
            resultados: Some(entregas),
            ms: Some(12.0),
        })
    }

    fn nunca(_: &str, _: &str) -> Result<bool, Infallible> {
        Ok(false)
    }

    fn numero(o: &Objeto, k: &str) -> Option<f64> {
        o.obtener(k).and_then(Valor::como_numero)
    }

    /// La consulta de consola espera 10 s por defecto (o lo que diga el entorno o la orden), da al
    /// presupuesto el doble de la ventana y no recorta lo recibido.
    #[test]
    fn la_peticion_de_consola_duplica_la_ventana_y_no_recorta() {
        let p = con(&[]).peticion_de_consola(vec![0.5], None);
        assert_eq!(p.ventana, Duration::from_millis(10_000));
        assert_eq!(p.presupuesto, Duration::from_millis(20_000));
        assert_eq!(p.top_n, None);
        let p = con(&[("ENGRAM_HIVE_ASK_TIMEOUT_MS", "4000")]).peticion_de_consola(vec![], None);
        assert_eq!(p.ventana, Duration::from_millis(4_000));
        // El plazo que pide la orden manda sobre el del entorno.
        let p = con(&[]).peticion_de_consola(vec![], Some(Duration::from_millis(1_500)));
        assert_eq!(p.ventana, Duration::from_millis(1_500));
        assert_eq!(p.presupuesto, Duration::from_millis(3_000));
    }

    #[test]
    fn el_recall_federado_exige_la_colmena_y_solo_el_cero_lo_apaga() {
        assert!(!con(&[]).activo);
        assert!(!con(&[("ENGRAM_HIVE_RECALL", "1")]).activo);
        assert!(con(&[("ENGRAM_HIVE", "1")]).activo);
        assert!(con(&[("ENGRAM_HIVE", "1"), ("ENGRAM_HIVE_RECALL", "")]).activo);
        assert!(!con(&[("ENGRAM_HIVE", "1"), ("ENGRAM_HIVE_RECALL", "0")]).activo);
        // Estricto como Node: solo el literal `0`.
        assert!(con(&[("ENGRAM_HIVE", "1"), ("ENGRAM_HIVE_RECALL", "false")]).activo);
    }

    /// Los valores por defecto son los de Node (3 s y 0,6 s) y salen del catálogo, no de copias.
    #[test]
    fn los_diales_por_defecto_son_los_de_node_y_salen_del_catalogo() {
        let d = con(&[("ENGRAM_HIVE", "1")]);
        assert_eq!(d.presupuesto, Duration::from_millis(3_000));
        assert_eq!(d.ventana, Duration::from_millis(600));
    }

    #[test]
    fn un_dial_que_el_catalogo_no_admite_cae_al_defecto() {
        // D-731: lo que no es un entero del rango del catálogo vale el de por defecto, con aviso.
        for malo in [
            "",
            "abc",
            "NaN",
            "2500ms",
            "0",
            "-5",
            "99",
            "99999999999999",
        ] {
            let d = con(&[("ENGRAM_HIVE_RECALL_TIMEOUT_MS", malo)]);
            assert_eq!(d.presupuesto, Duration::from_millis(3_000), "{malo:?}");
        }
        assert_eq!(
            con(&[("ENGRAM_HIVE_RECALL_OFFERS_MS", "99999")]).ventana,
            Duration::from_millis(600)
        );
    }

    /// 5.5: presupuesto menos 150 ms, y ventana acotada al 60 % del presupuesto total.
    #[test]
    fn presupuesto_y_ventana_se_calculan_como_dice_la_especificacion() {
        let d = con(&[("ENGRAM_HIVE", "1")]);
        let p = d.peticion(vec![1.0]);
        assert_eq!(p.presupuesto, Duration::from_millis(2_850));
        assert_eq!(p.ventana, Duration::from_millis(600));
        assert_eq!(p.top_n, Some(3));
        // Ventana configurada mayor que el 60 %: manda el 60 % (3000 * 0,6 = 1800).
        let d = con(&[
            ("ENGRAM_HIVE_RECALL_TIMEOUT_MS", "3000"),
            ("ENGRAM_HIVE_RECALL_OFFERS_MS", "5000"),
        ]);
        assert_eq!(d.ventana_efectiva(), Duration::from_millis(1_800));
        assert_eq!(d.presupuesto_del_asker(), Duration::from_millis(2_850));
    }

    /// El margen no puede dejar al asker con menos tiempo que su propia ventana.
    #[test]
    fn el_margen_nunca_deja_el_presupuesto_por_debajo_de_la_ventana() {
        let d = con(&[
            ("ENGRAM_HIVE_RECALL_TIMEOUT_MS", "200"),
            ("ENGRAM_HIVE_RECALL_OFFERS_MS", "100"),
        ]);
        // 200 - 150 = 50 < ventana (min(100, 120) = 100): sube a la ventana.
        assert_eq!(d.ventana_efectiva(), Duration::from_millis(100));
        assert_eq!(d.presupuesto_del_asker(), Duration::from_millis(100));
        // Un presupuesto por debajo del mínimo del catálogo vale el de por defecto (D-731).
        let d = con(&[("ENGRAM_HIVE_RECALL_TIMEOUT_MS", "1")]);
        assert_eq!(d.ventana_efectiva(), Duration::from_millis(600));
    }

    #[test]
    fn con_entregas_nuevas_se_anexa_la_seccion_y_la_telemetria_cuenta_lo_recibido() {
        let d = respondida(vec![entrega(
            r#"[{"trigger":"t1","lesson":"l1","sim":0.9},{"trigger":"t2","lesson":"l2","sim":0.8}]"#,
        )]);
        let (texto, meta) = componer(&d, |t, _| Ok::<_, Infallible>(t == "t2"));
        assert!(texto.starts_with("🐝 **De la Colmena** — 1 Spark de OTROS nodos"));
        assert!(texto.contains("T: t1"));
        assert!(!texto.contains("T: t2"));
        let claves: Vec<&str> = meta.iter().map(|(k, _)| k).collect();
        assert_eq!(
            claves,
            [
                "asked",
                "estado",
                "ofertas",
                "peers",
                "received",
                "alreadyLocal",
                "shown",
                "ms"
            ]
        );
        assert_eq!(meta.obtener("estado"), Some(&Valor::Texto("ok".into())));
        assert_eq!(numero(&meta, "peers"), Some(1.0));
        assert_eq!(numero(&meta, "received"), Some(2.0));
        assert_eq!(numero(&meta, "alreadyLocal"), Some(1.0));
        assert_eq!(numero(&meta, "shown"), Some(1.0));
        assert_eq!(numero(&meta, "ms"), Some(12.0));
        assert_eq!(meta.obtener("ofertas"), Some(&Valor::Nulo));
    }

    #[test]
    fn sin_nada_nuevo_la_linea_de_estado_lo_dice() {
        let (texto, meta) = componer(&respondida(vec![]), nunca);
        assert!(texto.contains("ningún nodo tenía experiencia"), "{texto}");
        assert_eq!(numero(&meta, "received"), Some(0.0));
        // Todo lo recibido ya estaba en el corpus.
        let d = respondida(vec![entrega(r#"[{"trigger":"t","lesson":"l"}]"#)]);
        let (texto, meta) = componer(&d, |_, _| Ok::<_, Infallible>(true));
        assert!(
            texto.contains("1 Spark recibido, ya en tu corpus"),
            "{texto}"
        );
        assert_eq!(numero(&meta, "alreadyLocal"), Some(1.0));
        assert_eq!(numero(&meta, "shown"), Some(0.0));
    }

    #[test]
    fn cada_percance_es_una_linea_y_nunca_un_error() {
        let (t, m) = componer(&DesenlaceDeLaPregunta::SinConexion { ms: 3.0 }, nunca);
        assert!(t.contains("sin conexión con el bróker"), "{t}");
        assert_eq!(
            m.obtener("estado"),
            Some(&Valor::Texto("sin_conexion".into()))
        );
        let (t, m) = componer(&DesenlaceDeLaPregunta::Vencida { ms: 3000.0 }, nunca);
        assert_eq!(t, "🐝 Colmena: sin respuesta en 3000 ms");
        assert_eq!(numero(&m, "ms"), Some(3000.0));
        let d = DesenlaceDeLaPregunta::Fallida {
            motivo: "cola llena".into(),
            ms: 1.0,
        };
        let (t, m) = componer(&d, nunca);
        assert_eq!(t, "🐝 Colmena: fallo al preguntar (cola llena)");
        assert_eq!(m.obtener("estado"), Some(&Valor::Texto("error".into())));
        assert_eq!(numero(&m, "peers"), Some(0.0));
    }

    /// Percance al deduplicar contra el corpus: el recall local sale intacto y el fallo queda
    /// dicho, con la telemetría del camino de percance de Node (sin `ofertas`, `ms` nulo).
    #[test]
    fn un_fallo_del_corpus_se_dice_y_no_rompe() {
        let d = respondida(vec![entrega(r#"[{"trigger":"t","lesson":"l"}]"#)]);
        let (texto, meta) = componer(&d, |_, _| Err::<bool, _>("base cerrada"));
        assert_eq!(texto, "🐝 Colmena: fallo al preguntar (base cerrada)");
        assert!(meta.obtener("ofertas").is_none());
        assert_eq!(meta.obtener("ms"), Some(&Valor::Nulo));
        assert_eq!(meta.obtener("estado"), Some(&Valor::Texto("error".into())));
    }

    #[test]
    fn una_duracion_no_finita_no_llega_a_la_telemetria() {
        let d = DesenlaceDeLaPregunta::Respondida(ResultadoDelAsker {
            resultados: Some(vec![]),
            ms: Some(f64::NAN),
        });
        let (_, meta) = componer(&d, nunca);
        assert_eq!(meta.obtener("ms"), Some(&Valor::Nulo));
    }
}
