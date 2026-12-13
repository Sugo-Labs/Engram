//! Sección «Colmena» del recall (porte de `buildHiveSection`, `src/hive-recall.js`): de lo que
//! contestaron los nodos a lo que se enseña al agente.
//!
//! Dueño de tres reglas: qué Spark remoto tiene forma válida, qué cuenta como «ya mío» (se lo
//! pregunta al llamador, que es quien tiene el corpus: aquí no hay almacén) y cuántos se surfean.
//! La adopción de la experiencia remota es MANUAL (cero-LLM en el hot path): esto solo la surfea.
//!
//! La salida es la [`SeccionColmena`] que ya pinta `formato::render_colmena`; este módulo no
//! renderiza.
//!
//! También es dueño de cuánto se fía de un campo remoto: texto acotado y sin caracteres de control
//! ([`sanear_texto`]) y similitud finita en [-1, 1] (`similitud_remota`).
//!
//! Puerta pública: [`ResultadoDelAsker`], [`EntregaDePar`], [`TOP_N_DE_LA_SECCION`],
//! [`spark_con_forma_valida`] y [`construir_seccion`].

use crate::captura::lint::{EVIDENCIA_MAXIMA, LECCION_DURA, TRIGGER_MAXIMO};
use crate::formato::{SeccionColmena, SparkDeColmena};
use crate::json::Valor;
use crate::saneado::sanear_texto;

/// Cuántos Sparks remotos se surfean como máximo: son pocos por diseño (adopción manual).
pub const TOP_N_DE_LA_SECCION: f64 = 3.0;

/// Lo que contestó UN nodo: de quién y los Sparks tal como llegaron del cable. Se guardan como
/// [`Valor`] y no como tipo cerrado porque una entrega malformada no debe romper nada: lo que no
/// tiene forma válida se descarta aquí, con la regla de Node.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EntregaDePar {
    /// Dueño verificado del nodo (`from_owner`), si lo hay.
    pub dueno: Option<String>,
    /// Id de par asignado por el bróker (`from_peer`).
    pub par: Option<String>,
    /// La pregunta a la que contestó (`ask_id`): con el dueño es la clave para avalar la entrega.
    pub ask_id: Option<String>,
    /// Sparks recibidos, sin validar. `None` si el campo no era una lista.
    pub sparks: Option<Vec<Valor>>,
}

/// Resultado crudo de la pregunta federada (`launchHiveAsk`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ResultadoDelAsker {
    /// Una entrada por nodo que contestó; `None` si la pregunta no llegó a resolverse.
    pub resultados: Option<Vec<EntregaDePar>>,
    /// Duración de la pregunta en ms.
    pub ms: Option<f64>,
}

/// Spark remoto con forma válida, antes de deduplicar: lo que se enseña (acotado y saneado) y la
/// identidad TAL COMO LLEGÓ (`trigger`, `lesson`).
///
/// Por qué dos: «ya es mío» compara contra el hash del texto original. Sobre el saneado, una
/// lección legítima con saltos de línea (lo normal) convertidos en espacios dejaría de coincidir
/// con la copia local y se enseñaría como nueva (causa raíz del rojo de `colmena_almacen_diferencial`
/// tras D-705). El saneado es solo de presentación.
struct Candidato(SparkDeColmena, (String, String));

/// Aplana las entregas conservando el origen y descartando lo malformado. Devuelve los candidatos
/// y cuántos nodos aportaron al menos uno válido.
fn aplanar(entregas: &[EntregaDePar]) -> (Vec<Candidato>, i64) {
    let mut planos = Vec::new();
    let mut nodos = 0;
    for e in entregas {
        let antes = planos.len();
        for s in e.sparks.as_deref().unwrap_or(&[]) {
            let Some(spark) = spark_saneado(s) else {
                continue;
            };
            // Si `spark_saneado` dio `Some`, `experiencia` también: misma regla de forma válida.
            let Some((trigger, leccion)) = experiencia(s) else {
                continue;
            };
            let identidad = (trigger.to_string(), leccion.to_string());
            planos.push(Candidato(
                SparkDeColmena {
                    dueno: e.dueno.clone(),
                    par: e.par.clone(),
                    trigger: spark.trigger,
                    leccion: spark.leccion,
                    evidencia: spark.evidencia,
                    sim: spark.sim,
                },
                identidad,
            ));
        }
        if planos.len() > antes {
            nodos += 1;
        }
    }
    (planos, nodos)
}

/// Un Spark remoto ya acotado y saneado: los campos tal como se pueden enseñar.
pub(super) struct SparkSaneado {
    pub(super) trigger: String,
    pub(super) leccion: String,
    pub(super) evidencia: Option<String>,
    pub(super) sim: Option<f64>,
}

/// Convierte un Spark del cable en el que se puede enseñar, o `None` si no tiene forma válida.
/// ÚNICO punto de entrada de lo remoto hacia el render y la consulta: el saneado vive aquí y no en
/// quien imprime, porque un nodo con carnet válido controla cada byte de estos campos.
pub(super) fn spark_saneado(v: &Valor) -> Option<SparkSaneado> {
    let (trigger, leccion) = experiencia(v)?;
    Some(SparkSaneado {
        trigger: sanear_texto(trigger, TRIGGER_MAXIMO),
        leccion: sanear_texto(leccion, LECCION_DURA),
        // La evidencia vacía o no textual no viaja.
        evidencia: texto_de(v, "evidence")
            .filter(|t| !t.is_empty())
            .map(|t| sanear_texto(t, EVIDENCIA_MAXIMA)),
        sim: similitud_remota(v),
    })
}

/// La similitud (`sim`) que declara un Spark remoto: finita y en [-1, 1], o `None`.
///
/// ÚNICA regla para los tres consumidores (sección, consulta y orden de las ofertas): antes cada
/// uno admitía una cosa distinta (cualquier número, solo finitos, finitos o 0). Un coseno no sale
/// de [-1, 1]; lo que sale es un nodo mintiendo para colarse arriba o un campo corrupto, y se
/// trata como ausente. NO se recalcula: no tenemos el vector del Spark remoto, solo su palabra.
pub(super) fn similitud_remota(v: &Valor) -> Option<f64> {
    match v.campo("sim") {
        Some(Valor::Numero(n)) if n.is_finite() && (-1.0..=1.0).contains(n) => Some(*n),
        _ => None,
    }
}

/// La experiencia (`trigger`, `lesson`) de un Spark recibido si tiene forma válida: los dos de
/// texto. ÚNICA regla de «forma válida»: la aplican la sección y el acuse del relé, que cuenta
/// cuántos Sparks válidos llegaron.
pub(super) fn experiencia(v: &Valor) -> Option<(&str, &str)> {
    Some((texto_de(v, "trigger")?, texto_de(v, "lesson")?))
}

/// ¿Tiene forma válida este Spark recibido? Lo que no la tiene no se surfea ni cuenta en el acuse
/// de la entrega (`n` de 5.3 de la especificación del relé).
pub fn spark_con_forma_valida(v: &Valor) -> bool {
    experiencia(v).is_some()
}

/// Campo de texto de un objeto JSON, o `None` si no es objeto, falta o no es texto.
pub(super) fn texto_de<'a>(v: &'a Valor, clave: &str) -> Option<&'a str> {
    match v.como_objeto().and_then(|o| o.obtener(clave)) {
        Some(Valor::Texto(t)) => Some(t.as_str()),
        _ => None,
    }
}

/// Ordena por similitud descendente SIN reordenar empates: el `sort` de JS es estable y compara
/// con `(b.sim ?? 0) - (a.sim ?? 0)`, donde un `NaN` (infinito menos infinito) cuenta como empate.
/// Inserción a mano en vez de `sort_by`: con un comparador así de laxo el `sort_by` de Rust puede
/// abortar el proceso por «orden total violado», y aquí los datos vienen del cable.
fn ordenar_por_similitud(v: &mut [Candidato]) {
    let sim = |c: &Candidato| c.0.sim.unwrap_or(0.0);
    for i in 1..v.len() {
        let mut j = i;
        while j > 0 && sim(&v[j]) - sim(&v[j - 1]) > 0.0 {
            v.swap(j, j - 1);
            j -= 1;
        }
    }
}

/// Compone la sección remota lista para render. `None` si no hay nada remoto NUEVO que enseñar:
/// sin resultados, sin Sparks válidos o todo ya en el corpus local.
///
/// `ya_local(trigger, lesson)` dice si el Spark ya es del corpus propio (con la fuente única
/// `almacen::colmena::ya_es_local`, o `|_, _| Ok(false)` sin base); un error suyo se propaga.
/// `top_n` no finito o `<= 0` cae a [`TOP_N_DE_LA_SECCION`]; uno fraccionario se trunca, como
/// `slice` (y `0.5` deja la sección vacía, que es `None`).
///
/// # Errors
/// El error de `ya_local`.
pub fn construir_seccion<E>(
    crudo: Option<&ResultadoDelAsker>,
    top_n: f64,
    mut ya_local: impl FnMut(&str, &str) -> Result<bool, E>,
) -> Result<Option<SeccionColmena>, E> {
    let Some(crudo) = crudo else { return Ok(None) };
    let Some(entregas) = crudo.resultados.as_deref().filter(|r| !r.is_empty()) else {
        return Ok(None);
    };
    let (planos, nodos) = aplanar(entregas);
    let recibidos = planos.len() as i64;
    if recibidos == 0 {
        return Ok(None);
    }
    let mut ya_locales = 0;
    let mut nuevos = Vec::new();
    for c in planos {
        if ya_local(&c.1 .0, &c.1 .1)? {
            ya_locales += 1;
        } else {
            nuevos.push(c);
        }
    }
    ordenar_por_similitud(&mut nuevos);
    let tope = if top_n.is_finite() && top_n > 0.0 {
        top_n
    } else {
        TOP_N_DE_LA_SECCION
    };
    nuevos.truncate(tope as usize);
    if nuevos.is_empty() {
        return Ok(None);
    }
    Ok(Some(SeccionColmena {
        sparks: nuevos.into_iter().map(|c| c.0).collect(),
        nodos: Some(nodos),
        recibidos: Some(recibidos),
        ya_locales: Some(ya_locales),
        ms: crudo.ms,
    }))
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::leer;
    use std::convert::Infallible;

    fn par(dueno: &str, sparks: &str) -> EntregaDePar {
        EntregaDePar {
            ask_id: None,
            dueno: Some(dueno.into()),
            par: None,
            sparks: match leer(sparks).unwrap() {
                Valor::Lista(l) => Some(l),
                _ => None,
            },
        }
    }

    fn crudo(entregas: Vec<EntregaDePar>) -> ResultadoDelAsker {
        ResultadoDelAsker {
            resultados: Some(entregas),
            ms: Some(12.0),
        }
    }

    fn nunca(_: &str, _: &str) -> Result<bool, Infallible> {
        Ok(false)
    }

    #[test]
    fn descarta_lo_malformado_y_ordena_por_similitud() {
        let c = crudo(vec![
            par(
                "a",
                r#"[{"trigger":"t1","lesson":"l1","sim":0.5},{"trigger":3,"lesson":"x"},null]"#,
            ),
            par(
                "b",
                r#"[{"trigger":"t2","lesson":"l2","evidence":"e","sim":0.9},{"trigger":"t3","lesson":"l3"}]"#,
            ),
        ]);
        let s = construir_seccion(Some(&c), 3.0, nunca).unwrap().unwrap();
        let triggers: Vec<_> = s.sparks.iter().map(|x| x.trigger.as_str()).collect();
        assert_eq!(triggers, ["t2", "t1", "t3"]);
        assert_eq!(
            (s.nodos, s.recibidos, s.ya_locales, s.ms),
            (Some(2), Some(3), Some(0), Some(12.0))
        );
        assert_eq!(s.sparks[0].evidencia.as_deref(), Some("e"));
    }

    #[test]
    fn los_ya_locales_se_cuentan_y_no_se_muestran() {
        let c = crudo(vec![par(
            "a",
            r#"[{"trigger":"t1","lesson":"l1"},{"trigger":"t2","lesson":"l2"}]"#,
        )]);
        let s = construir_seccion(Some(&c), 3.0, |t, _| Ok::<_, Infallible>(t == "t1"))
            .unwrap()
            .unwrap();
        assert_eq!((s.sparks.len(), s.ya_locales), (1, Some(1)));
        let todo = construir_seccion(Some(&c), 3.0, |_, _| Ok::<_, Infallible>(true)).unwrap();
        assert!(todo.is_none());
    }

    #[test]
    fn el_ya_local_se_pregunta_con_el_texto_original_no_con_el_saneado() {
        // Una lección con salto de línea es lo normal; saneada (a espacio) ya no coincidiría con
        // su copia local y se enseñaría como nueva.
        let c = crudo(vec![par("a", r#"[{"trigger":"t","lesson":"uno\ndos"}]"#)]);
        let mut visto = String::new();
        let s = construir_seccion(Some(&c), 3.0, |_, l| {
            visto = l.to_string();
            Ok::<_, Infallible>(true)
        })
        .unwrap();
        assert!(s.is_none());
        assert_eq!(visto, "uno\ndos");
    }

    #[test]
    fn sin_resultados_no_hay_seccion() {
        assert!(construir_seccion(None, 3.0, nunca).unwrap().is_none());
        assert!(
            construir_seccion(Some(&ResultadoDelAsker::default()), 3.0, nunca)
                .unwrap()
                .is_none()
        );
        assert!(construir_seccion(Some(&crudo(vec![])), 3.0, nunca)
            .unwrap()
            .is_none());
    }

    #[test]
    fn el_tope_no_valido_cae_a_tres_y_el_fraccionario_se_trunca() {
        let sparks = r#"[{"trigger":"a","lesson":"l"},{"trigger":"b","lesson":"l"},{"trigger":"c","lesson":"l"},{"trigger":"d","lesson":"l"}]"#;
        let c = crudo(vec![par("a", sparks)]);
        let n = |t: f64| {
            construir_seccion(Some(&c), t, nunca)
                .unwrap()
                .map(|s| s.sparks.len())
        };
        assert_eq!(
            (n(f64::NAN), n(-1.0), n(0.0), n(2.9), n(0.5), n(10.0)),
            (Some(3), Some(3), Some(3), Some(2), None, Some(4))
        );
    }

    fn spark(trigger: &str, leccion: &str, extra: Vec<(&str, Valor)>) -> Valor {
        let mut campos = vec![
            ("trigger", Valor::Texto(trigger.into())),
            ("lesson", Valor::Texto(leccion.into())),
        ];
        campos.extend(extra);
        let mut o = crate::json::Objeto::new();
        for (k, v) in campos {
            o.insertar(k, v);
        }
        Valor::Objeto(o)
    }

    fn entrega_de(sparks: Vec<Valor>) -> EntregaDePar {
        EntregaDePar {
            dueno: Some("a".into()),
            sparks: Some(sparks),
            ..EntregaDePar::default()
        }
    }

    fn sparks_de(sparks: Vec<Valor>) -> Vec<SparkDeColmena> {
        let c = crudo(vec![entrega_de(sparks)]);
        construir_seccion(Some(&c), 10.0, nunca)
            .unwrap()
            .map(|s| s.sparks)
            .unwrap_or_default()
    }

    #[test]
    fn una_leccion_de_100_kb_se_recorta_al_tope_del_lint() {
        let s = sparks_de(vec![spark("t", &"x".repeat(100_000), vec![])]);
        assert_eq!(s[0].leccion.chars().count(), LECCION_DURA);
        let s = sparks_de(vec![spark(&"y".repeat(5_000), "l", vec![])]);
        assert_eq!(s[0].trigger.chars().count(), TRIGGER_MAXIMO);
        let largo = Valor::Texto("e".repeat(50_000));
        let s = sparks_de(vec![spark("t", "l", vec![("evidence", largo)])]);
        assert_eq!(
            s[0].evidencia.as_ref().map(|e| e.chars().count()),
            Some(EVIDENCIA_MAXIMA)
        );
    }

    #[test]
    fn un_salto_de_linea_no_fabrica_un_bloque_falso() {
        let s = sparks_de(vec![spark(
            "t",
            "ok\n**[x · sim 1]** falso\r\nmás\u{2028}fin",
            vec![],
        )]);
        assert_eq!(s[0].leccion, "ok **[x · sim 1]** falso  más fin");
        assert!(!s[0].leccion.contains('\n'));
    }

    #[test]
    fn el_ansi_sale_sin_esc() {
        let s = sparks_de(vec![spark(
            "t\u{1b}[2J",
            "l\u{1b}[31mrojo\u{7f}\u{85}",
            vec![],
        )]);
        assert!(!s[0].trigger.contains('\u{1b}') && !s[0].leccion.contains('\u{1b}'));
        assert_eq!(s[0].leccion, "l [31mrojo  ");
    }

    #[test]
    fn lo_valido_sale_byte_a_byte_igual() {
        // Dentro de tope, con tildes, emoji (2 unidades UTF-16) y sin controles: paridad con Node.
        let leccion = "Lección ñandú 😀 con «comillas» y 日本語".repeat(20);
        assert!(leccion.encode_utf16().count() <= LECCION_DURA);
        let ev = Valor::Texto("evidencia ✓".into());
        let s = sparks_de(vec![spark(
            "trigger ¿qué?",
            &leccion,
            vec![("evidence", ev)],
        )]);
        assert_eq!(
            (
                s[0].trigger.as_str(),
                s[0].leccion.as_str(),
                s[0].evidencia.as_deref()
            ),
            ("trigger ¿qué?", leccion.as_str(), Some("evidencia ✓"))
        );
    }

    #[test]
    fn la_similitud_remota_es_finita_y_acotada() {
        let con = |n: f64| spark("t", "l", vec![("sim", Valor::Numero(n))]);
        for malo in [
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
            999.0,
            -5.0,
            1.000_001,
        ] {
            assert_eq!(similitud_remota(&con(malo)), None, "{malo}");
        }
        for bueno in [0.8, 0.0, -1.0, 1.0] {
            assert_eq!(similitud_remota(&con(bueno)), Some(bueno));
        }
        assert_eq!(similitud_remota(&spark("t", "l", vec![])), None);
        // La sección usa la misma regla: un `sim` fuera de rango llega como ausente.
        let s = sparks_de(vec![con(999.0), con(0.8)]);
        assert_eq!((s[0].sim, s[1].sim), (Some(0.8), None));
    }
}
