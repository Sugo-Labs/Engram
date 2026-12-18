//! Pruebas de la segunda mitad del paso 7 que NO tienen oráculo en el arnés diferencial: o son
//! propiedades internas (la función SQL de riqueza da los mismos bits que el espejo SQL de Node;
//! la columna de riqueza siempre sigue a su fuente), o cubren sentencias que Node tiene fuera de
//! las clases del arnés (el aviso de veredictos, `pulse`, los recuentos de `health`) o piezas
//! defensivas que el arnés no puede provocar (el anillo de supersesión, el co-recall ya existente).

use super::ciclo::cabeza_activa;
use super::estadisticas::{
    contar_aristas, contar_preferencias_activas, contar_topics, memorias_sin_vector,
    preferencias_con_vector,
};
use super::experimentos::{
    abortar, activo, crear, por_id, sellar_resultado, todos, veredictos_recientes,
    NuevoExperimento, Resultado,
};
use super::grafo::registrar_corecall;
use super::memorias::alta;
use super::preferencias::guardar_preferencia;
use super::pruebas_comunes::Carpeta;
use super::pruebas_dominio::{abrir, memoria, v, T0};
use super::sesiones::clave_de_sesion;
use super::sqlite::NumeroJs;
use super::uso::{marcar_util, refrescar_por_exposicion, riqueza_interaccion};
use super::Espacio;
use crate::almacen::id::{idm, IdMemoria};
use crate::json::{leer, Valor as Json};

/// Espejo SQL de Node (`richnessSql`, `embedding-helpers.js:141`), TAL CUAL estaba escrito: es lo
/// que la función `engram_riqueza` sustituye, y por eso esta prueba lo mantiene como oráculo.
const ESPEJO_SQL_DE_NODE: &str = "SELECT engram_riqueza(?1, ?2), (0.5 + 0.5 * MAX(-1.0, MIN(1.0, CAST(COALESCE(?1, 0) AS REAL) / (MAX(COALESCE(?2, 0), 0) + 5))))";

#[test]
fn la_funcion_sql_de_riqueza_da_los_mismos_bits_que_el_espejo_sql_de_node() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let utiles = [
        -50.0, -3.0, -1.0, -0.5, -0.1, 0.0, 0.1, 0.3, 1.0, 1.5, 2.5, 7.0, 50.0,
    ];
    let exposiciones = [-5.0, 0.0, 1.0, 2.0, 3.0, 10.0, 47.0, 1000.0];
    a.leer(|l| {
        for u in utiles {
            for r in exposiciones {
                let (funcion, espejo) = l
                    .conexion()
                    .preparar(ESPEJO_SQL_DE_NODE)?
                    .una(&[&NumeroJs(u), &NumeroJs(r)], |f| {
                        Ok((f.numero(0)?, f.numero(1)?))
                    })?
                    .unwrap_or_default();
                assert_eq!(funcion.to_bits(), espejo.to_bits(), "u={u} r={r}");
                assert_eq!(
                    riqueza_interaccion(u, r).to_bits(),
                    espejo.to_bits(),
                    "Rust u={u} r={r}"
                );
            }
        }
        // NULL cuenta como 0 en los dos.
        let (funcion, espejo) = l
            .conexion()
            .preparar(ESPEJO_SQL_DE_NODE)?
            .una(&[&None::<NumeroJs>, &None::<NumeroJs>], |f| {
                Ok((f.numero(0)?, f.numero(1)?))
            })?
            .unwrap_or_default();
        assert_eq!((funcion, espejo), (0.5, 0.5));
        Ok(())
    })
    .unwrap();
}

#[test]
fn la_riqueza_guardada_sigue_siempre_a_su_fuente() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let id = a.escribir(|t| alta(t, &memoria("uno", 1))).unwrap().id;
    // Marcas y exposiciones intercaladas: la columna se recalcula en cada una con el valor NUEVO.
    a.escribir(|t| marcar_util(t, id.valor() as f64, 1.0))
        .unwrap();
    a.escribir(|t| refrescar_por_exposicion(t, &[id], T0, true))
        .unwrap();
    a.escribir(|t| marcar_util(t, id.valor() as f64, 0.5))
        .unwrap();
    a.escribir(|t| refrescar_por_exposicion(t, &[id], T0, false))
        .unwrap();
    a.escribir(|t| refrescar_por_exposicion(t, &[id], T0, true))
        .unwrap();
    let (riqueza, util, recall) = a
        .leer(|l| {
            Ok(l.conexion()
                .preparar(
                    "SELECT interaction_richness, useful_sum, recall_count FROM memories WHERE id = ?1",
                )?
                .una(&[&NumeroJs::from(id)], |f| {
                    Ok((f.numero(0)?, f.numero(1)?, f.numero(2)?))
                })?
                .unwrap_or_default())
        })
        .unwrap();
    assert_eq!((util, recall), (1.5, 3.0));
    assert_eq!(
        riqueza.to_bits(),
        riqueza_interaccion(util, recall).to_bits()
    );
}

#[test]
fn una_memoria_nueva_nace_con_la_riqueza_de_la_formula() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let id = a.escribir(|t| alta(t, &memoria("nueva", 2))).unwrap().id;
    let riqueza = a
        .leer(|l| {
            Ok(l.conexion()
                .preparar("SELECT interaction_richness FROM memories WHERE id = ?1")?
                .una(&[&NumeroJs::from(id)], |f| f.numero(0))?
                .unwrap_or_default())
        })
        .unwrap();
    assert_eq!(riqueza, riqueza_interaccion(0.0, 0.0));
}

#[test]
fn la_cabeza_activa_sube_la_cadena_y_corta_los_anillos() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let ids: Vec<IdMemoria> = (1..=3)
        .map(|i| {
            a.escribir(|t| alta(t, &memoria(&format!("m{i}"), i)))
                .unwrap()
                .id
        })
        .collect();
    let enlazar = |a: &mut super::Almacen, de: IdMemoria, a_: Option<IdMemoria>| {
        a.escribir(|t| {
            t.conexion()
                .preparar("UPDATE memories SET superseded_by = ?2 WHERE id = ?1")?
                .ejecutar(&[&de, &a_])?;
            Ok(())
        })
        .unwrap();
    };
    enlazar(&mut a, ids[0], Some(ids[1]));
    enlazar(&mut a, ids[1], Some(ids[2]));
    let cabeza = a.leer(|l| cabeza_activa(l, ids[0])).unwrap();
    assert_eq!((cabeza.id, cabeza.redirigida), (ids[2], true));
    assert_eq!(cabeza.cadena, ids);
    // Sin supersesión no se redirige; un id inexistente se devuelve tal cual.
    let propia = a.leer(|l| cabeza_activa(l, ids[2])).unwrap();
    assert_eq!((propia.id, propia.redirigida), (ids[2], false));
    let fantasma = a.leer(|l| cabeza_activa(l, idm(999))).unwrap();
    assert_eq!((fantasma.id, fantasma.redirigida), (idm(999), false));
    // Un anillo (que la clave ajena no impide) se corta a los 1.000 saltos en vez de colgarse.
    enlazar(&mut a, ids[2], Some(ids[0]));
    let anillo = a.leer(|l| cabeza_activa(l, ids[0])).unwrap();
    assert!(anillo.redirigida);
    assert_eq!(anillo.cadena.len(), 1001);
}

#[test]
fn el_corecall_deduplica_ordena_y_cuenta_cada_coincidencia() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    for i in 1..=3 {
        a.escribir(|t| alta(t, &memoria(&format!("m{i}"), i)))
            .unwrap();
    }
    // Ids repetidos y desordenados: 3 pares distintos entre {1, 2, 3}. Los no positivos ya no
    // llegan aquí: `IdMemoria` no puede representarlos (antes los filtraba la función).
    let pares = a
        .escribir(|t| registrar_corecall(t, &[idm(3), idm(1), idm(2), idm(2)], T0))
        .unwrap();
    assert_eq!(pares, 3);
    assert_eq!(
        a.escribir(|t| registrar_corecall(t, &[idm(2), idm(3)], T0 + 5))
            .unwrap(),
        1
    );
    // Con menos de dos ids distintos no se escribe nada.
    assert_eq!(
        a.escribir(|t| registrar_corecall(t, &[idm(1), idm(1)], T0))
            .unwrap(),
        0
    );
    let filas: Vec<(i64, i64, i64, i64)> = a
        .leer(|l| {
            Ok(l.conexion()
                .preparar(
                    "SELECT memory_id_a, memory_id_b, cooccurrence_count, last_seen_at FROM memory_corecall ORDER BY memory_id_a, memory_id_b",
                )?
                .filas(&[], |f| {
                    Ok((f.entero(0)?, f.entero(1)?, f.entero(2)?, f.entero(3)?))
                })?)
        })
        .unwrap();
    assert_eq!(filas, vec![(1, 2, 1, T0), (1, 3, 1, T0), (2, 3, 2, T0 + 5)]);
}

fn nuevo<'a>(nombre: &'a str, a: &'a Json, b: &'a Json) -> NuevoExperimento<'a> {
    NuevoExperimento {
        name: nombre,
        arm_a: Some(a),
        arm_b: Some(b),
        ..NuevoExperimento::default()
    }
}

#[test]
fn los_experimentos_se_deducen_se_sellan_se_listan_y_se_abortan() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let brazo = leer(r#"{"peso":1}"#).unwrap();

    // El tipo se deduce del nombre (`aa-*` sin distinguir mayúsculas); los defectos son los de Node.
    let aa = a
        .escribir(|t| crear(t, &nuevo("AA-prueba", &brazo, &brazo)))
        .unwrap();
    assert_eq!((aa.id, aa.kind), (1, "aa"));
    let en_marcha = a.leer(activo).unwrap().unwrap();
    assert_eq!(en_marcha.campo("armA"), Some(&brazo));
    assert_eq!(
        en_marcha.campo("n_min").and_then(Json::como_numero),
        Some(100.0)
    );
    assert_eq!(
        a.leer(|l| por_id(l, 1)).unwrap().map(|e| e.name),
        Some("AA-prueba".into())
    );
    assert!(a.leer(|l| por_id(l, 9)).unwrap().is_none());
    // Solo uno `running`, con el texto de Node.
    let error = a
        .escribir(|t| crear(t, &nuevo("otro", &brazo, &brazo)))
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "createExperiment: ya hay un experimento running (#1 AA-prueba); decídelo o abórtalo antes"
    );

    // Un veredicto de A/B sobre un A/A no es el suyo y lo deja `running`; el suyo lo sella.
    let r = |veredicto| Resultado {
        wins_a: 3.0,
        wins_b: 2.0,
        p_b: 0.4,
        veredicto,
    };
    let sin_sellar = a
        .escribir(|t| sellar_resultado(t, 1, &r("desconocido")))
        .unwrap();
    assert_eq!((sin_sellar.decided, sin_sellar.status), (false, "running"));
    let roto = a
        .escribir(|t| sellar_resultado(t, 1, &r("promote_b")))
        .unwrap();
    assert_eq!((roto.decided, roto.status), (true, "judge_broken"));

    // Avisos de arranque: solo los sellados desde la marca pedida.
    let reciente = a.leer(|l| veredictos_recientes(l, T0)).unwrap();
    assert_eq!(reciente.len(), 1);
    assert_eq!(
        (reciente[0].status.as_str(), reciente[0].wins_a),
        ("judge_broken", 3.0)
    );
    assert!(a
        .leer(|l| veredictos_recientes(l, T0 + 1))
        .unwrap()
        .is_empty());

    // Aborto: solo el `running` de ese nombre, una vez.
    a.escribir(|t| crear(t, &nuevo("ab-uno", &brazo, &brazo)))
        .unwrap();
    assert!(!a.escribir(|t| abortar(t, "no-existe")).unwrap());
    assert!(a.escribir(|t| abortar(t, "ab-uno")).unwrap());
    assert!(!a.escribir(|t| abortar(t, "ab-uno")).unwrap());
    let nombres: Vec<(String, String)> = a
        .leer(todos)
        .unwrap()
        .into_iter()
        .map(|e| (e.name, e.status))
        .collect();
    assert_eq!(
        nombres,
        vec![
            ("AA-prueba".into(), "judge_broken".into()),
            ("ab-uno".into(), "aborted".into())
        ]
    );
}

/// M4-08: un experimento ya decidido o abortado no se vuelve a sellar (su veredicto y su fecha
/// se conservan), y el alta rechaza rangos con los que el juez no podría decidir.
#[test]
fn un_experimento_decidido_no_se_resella_y_el_alta_valida_rangos() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let brazo = leer(r#"{"peso":1}"#).unwrap();
    let r = |veredicto| Resultado {
        wins_a: 3.0,
        wins_b: 2.0,
        p_b: 0.4,
        veredicto,
    };
    a.escribir(|t| crear(t, &nuevo("ab-uno", &brazo, &brazo)))
        .unwrap();
    assert!(
        a.escribir(|t| sellar_resultado(t, 1, &r("promote_a")))
            .unwrap()
            .decided
    );
    let error = a
        .escribir(|t| sellar_resultado(t, 1, &r("promote_b")))
        .unwrap_err();
    assert!(
        error.to_string().contains("ya no está en marcha"),
        "{error}"
    );
    let sellado = a.leer(|l| por_id(l, 1)).unwrap().unwrap();
    assert_eq!(sellado.status, "promote_a");
    // Abortado: tampoco.
    a.escribir(|t| crear(t, &nuevo("ab-dos", &brazo, &brazo)))
        .unwrap();
    assert!(a.escribir(|t| abortar(t, "ab-dos")).unwrap());
    assert!(a
        .escribir(|t| sellar_resultado(t, 2, &r("no_separa")))
        .is_err());
    assert_eq!(a.leer(|l| por_id(l, 2)).unwrap().unwrap().status, "aborted");

    // Rangos del alta: cada caso falla sin escribir nada.
    for (p_min, n_min, n_max) in [
        (Some(1.5), None, None),
        (Some(f64::NAN), None, None),
        (None, Some(-1.0), None),
        (None, Some(f64::INFINITY), None),
        (None, Some(50.0), Some(10.0)),
        (None, None, Some(f64::NAN)),
    ] {
        let malo = NuevoExperimento {
            p_min,
            n_min,
            n_max,
            ..nuevo("ab-tres", &brazo, &brazo)
        };
        assert!(
            a.escribir(|t| crear(t, &malo)).is_err(),
            "{p_min:?} {n_min:?} {n_max:?}"
        );
    }
    assert_eq!(a.leer(todos).unwrap().len(), 2);
    // Los extremos válidos sí entran.
    let bueno = NuevoExperimento {
        p_min: Some(1.0),
        n_min: Some(0.0),
        n_max: Some(0.0),
        ..nuevo("ab-tres", &brazo, &brazo)
    };
    a.escribir(|t| crear(t, &bueno)).unwrap();
}

#[test]
fn los_recuentos_de_health_miran_las_tablas_de_vectores() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    a.escribir(|t| alta(t, &memoria("con", 1))).unwrap();
    let sin_vector = a.escribir(|t| alta(t, &memoria("sin", 2))).unwrap().id;
    let pref = a
        .escribir(|t| guardar_preferencia(t, "estilo", "frases cortas"))
        .unwrap()
        .id;
    // Las preferencias nacen y viven sin vector: el estado sano.
    assert_eq!(a.leer(memorias_sin_vector).unwrap(), 0);
    assert_eq!(a.leer(preferencias_con_vector).unwrap(), 0);
    assert_eq!(a.leer(contar_preferencias_activas).unwrap(), 1);
    // Sin vector de trigger la memoria es invisible al recall: `health` la cuenta.
    assert!(a
        .escribir(|t| t.quitar_vector(Espacio::Trigger, sin_vector))
        .unwrap());
    assert_eq!(a.leer(memorias_sin_vector).unwrap(), 1);
    // Un vector residual en una preferencia (lo que una herramienta externa podría dejar).
    a.escribir(|t| {
        t.conexion()
            .preparar("INSERT INTO memory_vectors_trigger(memory_id, embedding) VALUES (?1, ?2)")?
            .ejecutar(&[&pref, &super::pruebas_comunes::bytes_de(&v(9))])?;
        Ok(())
    })
    .unwrap();
    assert_eq!(a.leer(preferencias_con_vector).unwrap(), 1);
    // Sin grafo tejido: cero aristas en los dos.
    assert_eq!(a.leer(contar_aristas).unwrap(), (0, 0));
}

#[test]
fn los_topics_se_cuentan_por_numero_y_luego_por_nombre() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    for (i, topic) in ["b", "a", "b", "c"].iter().enumerate() {
        let mut m = memoria(&format!("t{i}"), i as i64 + 1);
        m.topic = Some((*topic).to_owned());
        a.escribir(|t| alta(t, &m)).unwrap();
    }
    let cuenta: Vec<(String, i64)> = a
        .leer(|l| contar_topics(l, false))
        .unwrap()
        .into_iter()
        .map(|r| (r.clave, r.n))
        .collect();
    assert_eq!(
        cuenta,
        vec![("b".into(), 2), ("a".into(), 1), ("c".into(), 1)]
    );
}

#[test]
fn la_clave_de_sesion_es_la_sha1_de_node() {
    // Valor de la referencia de Node (`sesion_tocar` de `cliente-a` y `sesion-1`).
    assert_eq!(
        clave_de_sesion("cliente-a", "sesion-1"),
        "303abfb54601f3879931a5b71905cc441f410047"
    );
    // El separador impide que dos pares distintos choquen.
    assert_ne!(clave_de_sesion("ab", "c"), clave_de_sesion("a", "bc"));
}
