//! Sección «Colmena» del recall (porte de `buildHiveSection`, `src/hive-recall.js`): de lo que
//! contestaron los nodos a lo que se enseña al agente.
//!
//! Dueño de dos reglas: qué cuenta como «ya mío» (se lo pregunta al llamador, que es quien tiene el
//! corpus: aquí no hay almacén) y cuántos se surfean. Qué se admite de otro nodo y cómo se reparten
//! los huecos es de [`ajeno`](super::ajeno). La adopción de la experiencia remota es MANUAL (cero-LLM
//! en el hot path): esto solo la surfea.
//!
//! La salida es la [`SeccionColmena`] que ya pinta `formato::render_colmena`; este módulo no
//! renderiza.
//!
//! Puerta pública: [`ResultadoDelAsker`], [`TOP_N_DE_LA_SECCION`] y [`construir_seccion`].

use std::collections::HashSet;

use super::ajeno::{repartir, EntregaDePar};
use crate::formato::{SeccionColmena, SparkDeColmena};

/// Cuántos Sparks remotos se surfean como máximo: son pocos por diseño (adopción manual).
pub const TOP_N_DE_LA_SECCION: f64 = 3.0;

/// Resultado de la pregunta federada (`launchHiveAsk`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ResultadoDelAsker {
    /// Una entrada por nodo que contestó; `None` si la pregunta no llegó a resolverse.
    pub resultados: Option<Vec<EntregaDePar>>,
    /// Duración de la pregunta en ms.
    pub ms: Option<f64>,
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
    let recibidos: usize = entregas.iter().map(|e| e.sparks.len()).sum();
    if recibidos == 0 {
        return Ok(None);
    }
    let nodos: HashSet<&str> = entregas
        .iter()
        .filter(|e| !e.sparks.is_empty())
        .map(|e| e.nodo.as_str())
        .collect();
    let mut ya_locales = 0;
    let mut nuevos = Vec::new();
    for (i, e) in entregas.iter().enumerate() {
        for s in &e.sparks {
            if s.es_mio(&mut ya_local)? {
                ya_locales += 1;
            } else {
                nuevos.push((i, s.clone()));
            }
        }
    }
    let tope = if top_n.is_finite() && top_n > 0.0 {
        top_n
    } else {
        TOP_N_DE_LA_SECCION
    };
    let sparks: Vec<SparkDeColmena> = repartir(entregas, nuevos, tope as usize)
        .into_iter()
        .filter_map(|(i, s)| {
            let e = entregas.get(i)?;
            Some(SparkDeColmena {
                dueno: e.dueno.clone(),
                par: e.par.clone(),
                trigger: s.visible.trigger,
                leccion: s.visible.leccion,
                evidencia: s.visible.evidencia,
                sim: s.visible.sim,
            })
        })
        .collect();
    if sparks.is_empty() {
        return Ok(None);
    }
    Ok(Some(SeccionColmena {
        sparks,
        nodos: Some(nodos.len() as i64),
        recibidos: Some(recibidos as i64),
        ya_locales: Some(ya_locales),
        ms: crudo.ms,
    }))
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::captura::lint::{EVIDENCIA_MAXIMA, LECCION_DURA, TRIGGER_MAXIMO};
    use crate::json::{leer, Valor};
    use std::convert::Infallible;

    fn par(dueno: &str, sparks: &str) -> EntregaDePar {
        let sparks = leer(sparks).unwrap();
        let sparks = sparks.como_lista().unwrap_or_default();
        EntregaDePar::del_cable(dueno, Some(dueno), None, None, sparks)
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
        EntregaDePar::del_cable("a", Some("a"), None, None, &sparks)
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

    /// Un `sim` fuera de rango llega como ausente y no se cuela arriba.
    #[test]
    fn una_similitud_mentirosa_no_adelanta() {
        let con = |t: &str, n: f64| spark(t, "l", vec![("sim", Valor::Numero(n))]);
        let s = sparks_de(vec![con("a", 999.0), con("b", 0.8)]);
        assert_eq!((s[0].sim, s[1].sim), (Some(0.8), None));
    }
}
