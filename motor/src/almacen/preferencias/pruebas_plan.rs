//! Pruebas del plan (JSON de ida y vuelta, entrada no fiable, validación de forma) y de las reglas
//! de la simulación sobre conjuntos en memoria, sin base de datos.

use super::pruebas::{capa, motivo, plan, plan_err};
use super::*;
use crate::almacen::capas::{Capa, CuandoDeCapa, PatronesDeCapa};
use crate::almacen::id::idm;
use crate::error::{MotivoCapas, MotivoPreferencias};
use crate::json;

/// Conjunto en memoria: capas sin patrones y entradas `(id, capa, trigger, lesson)`.
fn conjunto(capas: &[&str], entradas: &[(i64, Option<&str>, &str, &str)]) -> Conjunto {
    let mut entradas: Vec<Entrada> = entradas
        .iter()
        .map(|(id, c, t, l)| Entrada {
            id: idm(*id),
            capa: c.map(capa),
            orden: None,
            trigger: (*t).into(),
            lesson: (*l).into(),
        })
        .collect();
    entradas.sort_by(comparar_entradas);
    Conjunto {
        revision: Revision::CERO,
        capas: capas
            .iter()
            .map(|n| Capa {
                nombre: capa(n),
                cuando: CuandoDeCapa::nuevo("cuando toque").unwrap(),
                ficheros: PatronesDeCapa::default(),
                creada_en: 1,
                actualizada_en: 1,
            })
            .collect(),
        entradas,
    }
}

fn simula(c: &Conjunto, texto: &str) -> Result<Simulacion, MotivoPreferencias> {
    simular(c, &plan(texto), None).map_err(motivo)
}

// ── JSON ──────────────────────────────────────────────────────────────────────────────────────

const TODAS: &str = r#"[
    {"op":"crear","capa":"base","trigger":"t","lesson":"l","orden":3},
    {"op":"crear","capa":"rust","trigger":"t2","lesson":"l2"},
    {"op":"retocar","id":1,"trigger":"nuevo","motivo":"m"},
    {"op":"retocar","id":2,"lesson":"nueva","motivo":"m"},
    {"op":"mover","id":3,"capa":"rust"},
    {"op":"fundir","ids":[4,5],"en":{"capa":"base","trigger":"f","lesson":"fl"},"motivo":"m"},
    {"op":"partir","id":6,"en":[{"capa":"base","trigger":"p1","lesson":"a"},{"capa":"rust","trigger":"p2","lesson":"b"}],"motivo":"m"},
    {"op":"retirar","id":7,"motivo":"m"},
    {"op":"ordenar","capa":"base","ids":[8,9]},
    {"op":"crear_capa","nombre":"php","cuando":"vas a tocar PHP","ficheros":["*.php"]},
    {"op":"retocar_capa","nombre":"php","cuando":"otra vez"},
    {"op":"retocar_capa","nombre":"rust","ficheros":[]},
    {"op":"retirar_capa","nombre":"vieja"}
]"#;

#[test]
fn el_json_del_plan_va_y_vuelve() {
    let p = plan(TODAS);
    assert_eq!(p.operaciones().len(), 13);
    let vuelta = Plan::desde_json(&p.a_json()).unwrap();
    assert_eq!(vuelta, p);
    // Y la forma escrita es la de la spec, con `op` primero.
    let texto = json::escribir(&p.a_json()).unwrap();
    assert!(
        texto.starts_with(r#"[{"op":"crear","capa":"base","trigger":"t","lesson":"l","orden":3}"#)
    );
    let restaurar = plan(r#"[{"op":"restaurar","revision":4}]"#);
    assert_eq!(Plan::desde_json(&restaurar.a_json()).unwrap(), restaurar);
    // Un opcional a `null` cuenta como ausente.
    let con_nulo =
        plan(r#"[{"op":"crear","capa":"base","trigger":"t","lesson":"l","orden":null}]"#);
    assert!(matches!(
        con_nulo.operaciones()[0],
        Operacion::Crear { orden: None, .. }
    ));
}

#[test]
fn la_entrada_no_fiable_da_errores_con_operacion_y_campo() {
    assert_eq!(
        plan_err(r#"{"op":"crear"}"#),
        MotivoPreferencias::PlanNoEsLista
    );
    assert_eq!(plan_err("[]"), MotivoPreferencias::PlanVacio);
    assert_eq!(
        plan_err(r#"[{"op":"retirar","id":1,"motivo":"m"}, 7]"#),
        MotivoPreferencias::OperacionNoEsObjeto { operacion: 2 }
    );
    assert_eq!(
        plan_err(r#"[{"op":"borrar","id":1}]"#),
        MotivoPreferencias::OperacionDesconocida {
            operacion: 1,
            op: "borrar".into()
        }
    );
    assert_eq!(
        plan_err(r#"[{"id":1}]"#),
        MotivoPreferencias::FaltaCampo {
            operacion: 1,
            campo: "op".into()
        }
    );
    assert_eq!(
        plan_err(r#"[{"op":"retirar","id":1,"motivo":"m","prisa":true}]"#),
        MotivoPreferencias::CampoDesconocido {
            operacion: 1,
            campo: "prisa".into()
        }
    );
    assert_eq!(
        plan_err(
            r#"[{"op":"fundir","ids":[1,2],"en":{"capa":"base","trigger":"t","lesson":"l","x":1},"motivo":"m"}]"#
        ),
        MotivoPreferencias::CampoDesconocido {
            operacion: 1,
            campo: "en.x".into()
        }
    );
    assert_eq!(
        plan_err(r#"[{"op":"retirar","id":"1","motivo":"m"}]"#),
        MotivoPreferencias::TipoEquivocado {
            operacion: 1,
            campo: "id".into(),
            esperado: "un id de preferencia (entero mayor que 0)"
        }
    );
    for malo in ["0", "1.5", "-3", "null"] {
        assert!(matches!(
            plan_err(&format!(r#"[{{"op":"retirar","id":{malo},"motivo":"m"}}]"#)),
            MotivoPreferencias::TipoEquivocado { operacion: 1, .. }
        ));
    }
    assert_eq!(
        plan_err(r#"[{"op":"crear","capa":"base","trigger":"t","lesson":"l","orden":"1"}]"#),
        MotivoPreferencias::TipoEquivocado {
            operacion: 1,
            campo: "orden".into(),
            esperado: "un entero"
        }
    );
    assert_eq!(
        plan_err(r#"[{"op":"retirar","id":1}]"#),
        MotivoPreferencias::FaltaCampo {
            operacion: 1,
            campo: "motivo".into()
        }
    );
    assert!(matches!(
        plan_err(r#"[{"op":"crear","capa":"Rust","trigger":"t","lesson":"l"}]"#),
        MotivoPreferencias::Capa {
            operacion: 1,
            motivo: MotivoCapas::NombreInvalido { .. }
        }
    ));
    assert!(matches!(
        plan_err(r#"[{"op":"crear_capa","nombre":"base","cuando":"c","ficheros":[]}]"#),
        MotivoPreferencias::Capa {
            operacion: 1,
            motivo: MotivoCapas::NombreInvalido { .. }
        }
    ));
    assert!(matches!(
        plan_err(r#"[{"op":"restaurar","revision":-1}]"#),
        MotivoPreferencias::TipoEquivocado { operacion: 1, .. }
    ));
}

#[test]
fn las_cotas_de_los_textos() {
    let crear = |t: &str, l: &str| {
        format!(r#"[{{"op":"crear","capa":"base","trigger":"{t}","lesson":"{l}"}}]"#)
    };
    let invalido = |m: MotivoPreferencias| match m {
        MotivoPreferencias::TextoInvalido { campo, .. } => campo,
        otro => panic!("{otro:?}"),
    };
    assert_eq!(invalido(plan_err(&crear("   ", "l"))), "trigger");
    assert_eq!(invalido(plan_err(&crear(&"ñ".repeat(301), "l"))), "trigger");
    plan(&crear(&"ñ".repeat(300), "l"));
    assert_eq!(invalido(plan_err(&crear("t", " \\t "))), "lesson");
    assert_eq!(
        invalido(plan_err(&crear("t", &"x".repeat(TOPE_DE_CAPA + 1)))),
        "lesson"
    );
    let motivo_largo = format!(
        r#"[{{"op":"retirar","id":1,"motivo":"{}"}}]"#,
        "m".repeat(501)
    );
    assert_eq!(invalido(plan_err(&motivo_largo)), "motivo");
    // Sin recortar: el texto se guarda tal cual.
    let p = plan(&crear(" t ", "l"));
    let Operacion::Crear { trigger, .. } = &p.operaciones()[0] else {
        panic!()
    };
    assert_eq!(trigger.como_texto(), " t ");
    assert!(Resumen::nuevo("  ").is_err());
    assert!(Resumen::nuevo(&"r".repeat(501)).is_err());
}

#[test]
fn la_forma_del_plan() {
    let muchas = format!(
        "[{}]",
        vec![r#"{"op":"crear","capa":"base","trigger":"t","lesson":"l"}"#; 201].join(",")
    );
    assert_eq!(
        plan_err(&muchas),
        MotivoPreferencias::DemasiadasOperaciones {
            maximo: 200,
            recibidas: 201
        }
    );
    assert_eq!(
        plan_err(r#"[{"op":"retirar","id":1,"motivo":"m"},{"op":"restaurar","revision":2}]"#),
        MotivoPreferencias::RestaurarNoVaSola { operacion: 2 }
    );
    assert_eq!(
        plan_err(
            r#"[{"op":"fundir","ids":[1],"en":{"capa":"base","trigger":"t","lesson":"l"},"motivo":"m"}]"#
        ),
        MotivoPreferencias::FundirExigeDos { operacion: 1 }
    );
    assert_eq!(
        plan_err(
            r#"[{"op":"fundir","ids":[1,1],"en":{"capa":"base","trigger":"t","lesson":"l"},"motivo":"m"}]"#
        ),
        MotivoPreferencias::IdRepetido {
            operacion: 1,
            id: 1,
            primera: 1
        }
    );
    assert_eq!(
        plan_err(
            r#"[{"op":"partir","id":1,"en":[{"capa":"base","trigger":"t","lesson":"l"}],"motivo":"m"}]"#
        ),
        MotivoPreferencias::PartirExigeDos { operacion: 1 }
    );
    assert_eq!(
        plan_err(r#"[{"op":"retocar","id":1,"motivo":"m"}]"#),
        MotivoPreferencias::SinCambios { operacion: 1 }
    );
    assert_eq!(
        plan_err(r#"[{"op":"mover","id":1,"capa":"base"},{"op":"retirar","id":1,"motivo":"m"}]"#),
        MotivoPreferencias::IdRepetido {
            operacion: 2,
            id: 1,
            primera: 1
        }
    );
    // `ordenar` no cuenta como operación de contenido.
    plan(r#"[{"op":"mover","id":1,"capa":"base"},{"op":"ordenar","capa":"base","ids":[1]}]"#);
    assert!(matches!(
        plan_err(r#"[{"op":"retocar_capa","nombre":"rust"}]"#),
        MotivoPreferencias::Capa {
            operacion: 1,
            motivo: MotivoCapas::SinCambios
        }
    ));
}

// ── Reglas de la simulación ───────────────────────────────────────────────────────────────────

#[test]
fn ids_y_capas_tienen_que_existir_en_su_punto_del_plan() {
    let c = conjunto(&["rust"], &[(1, None, "a", "la a")]);
    assert_eq!(
        simula(&c, r#"[{"op":"retirar","id":9,"motivo":"m"}]"#).unwrap_err(),
        MotivoPreferencias::NoEsPreferencia {
            operacion: 1,
            id: 9
        }
    );
    // Una capa creada antes en el mismo plan vale; usada antes de crearla, no.
    simula(
        &c,
        r#"[{"op":"crear_capa","nombre":"php","cuando":"c","ficheros":[]},{"op":"mover","id":1,"capa":"php"}]"#,
    )
    .unwrap();
    assert!(matches!(
        simula(
            &c,
            r#"[{"op":"mover","id":1,"capa":"php"},{"op":"crear_capa","nombre":"php","cuando":"c","ficheros":[]}]"#
        )
        .unwrap_err(),
        MotivoPreferencias::Capa { operacion: 1, motivo: MotivoCapas::NoExiste { .. } }
    ));
    assert!(matches!(
        simula(
            &c,
            r#"[{"op":"crear_capa","nombre":"rust","cuando":"c","ficheros":[]}]"#
        )
        .unwrap_err(),
        MotivoPreferencias::Capa {
            operacion: 1,
            motivo: MotivoCapas::Existe { .. }
        }
    ));
    assert_eq!(
        simula(&c, r#"[{"op":"mover","id":1,"capa":"base"}]"#).unwrap_err(),
        MotivoPreferencias::SinCambios { operacion: 1 }
    );
    assert_eq!(
        simula(
            &c,
            r#"[{"op":"retocar","id":1,"lesson":"la a","motivo":"m"}]"#
        )
        .unwrap_err(),
        MotivoPreferencias::SinCambios { operacion: 1 }
    );
}

#[test]
fn ordenar_exige_una_permutacion_exacta_y_uno_por_capa() {
    let c = conjunto(
        &["rust"],
        &[
            (1, None, "a", "x"),
            (2, None, "b", "x"),
            (3, None, "c", "x"),
        ],
    );
    let e = simula(&c, r#"[{"op":"ordenar","capa":"base","ids":[3,1]}]"#).unwrap_err();
    assert_eq!(
        e,
        MotivoPreferencias::OrdenarNoEsPermutacion {
            operacion: 1,
            capa: "base".into(),
            detalle: "faltan #2".into()
        }
    );
    assert!(matches!(
        simula(&c, r#"[{"op":"ordenar","capa":"base","ids":[3,1,2,2]}]"#).unwrap_err(),
        MotivoPreferencias::OrdenarNoEsPermutacion { .. }
    ));
    // La permutación es de lo que QUEDA tras el resto del plan.
    let s = simula(
        &c,
        r#"[{"op":"ordenar","capa":"base","ids":[3,1]},{"op":"mover","id":2,"capa":"rust"}]"#,
    )
    .unwrap();
    let base: Vec<_> = s
        .entradas
        .iter()
        .filter(|e| e.capa.is_none())
        .map(|e| (e.id, e.orden))
        .collect();
    assert_eq!(
        base,
        [
            (IdEntrada::Real(idm(3)), Some(1)),
            (IdEntrada::Real(idm(1)), Some(2))
        ]
    );
    assert_eq!(
        simula(
            &c,
            r#"[{"op":"ordenar","capa":"base","ids":[1,2,3]},{"op":"ordenar","capa":"base","ids":[3,2,1]}]"#
        )
        .unwrap_err(),
        MotivoPreferencias::OrdenarRepetido {
            operacion: 2,
            capa: "base".into()
        }
    );
}

#[test]
fn retirar_capa_solo_vacia_en_ese_punto_del_plan() {
    let c = conjunto(&["rust"], &[(1, Some("rust"), "a", "x")]);
    assert_eq!(
        simula(&c, r#"[{"op":"retirar_capa","nombre":"rust"}]"#).unwrap_err(),
        MotivoPreferencias::CapaNoVacia {
            operacion: 1,
            capa: "rust".into(),
            entradas: 1
        }
    );
    let s = simula(
        &c,
        r#"[{"op":"mover","id":1,"capa":"base"},{"op":"retirar_capa","nombre":"rust"}]"#,
    )
    .unwrap();
    assert!(s.capas.is_empty());
}

#[test]
fn un_duplicado_exacto_se_rechaza() {
    let c = conjunto(&[], &[(1, None, "a", "x"), (2, None, "b", "y")]);
    let e = simula(
        &c,
        r#"[{"op":"crear","capa":"base","trigger":"a","lesson":"x"}]"#,
    )
    .unwrap_err();
    assert_eq!(
        e,
        MotivoPreferencias::Duplicado {
            operacion: 1,
            entradas: ("#1".into(), "nueva 1".into())
        }
    );
    assert!(matches!(
        simula(
            &c,
            r#"[{"op":"retocar","id":2,"trigger":"a","lesson":"x","motivo":"m"}]"#
        )
        .unwrap_err(),
        MotivoPreferencias::Duplicado { operacion: 1, .. }
    ));
    // Intercambiar textos no es duplicar.
    simula(
        &c,
        r#"[{"op":"retocar","id":1,"trigger":"b","lesson":"y","motivo":"m"},{"op":"retocar","id":2,"trigger":"a","lesson":"x","motivo":"m"}]"#,
    )
    .unwrap();
}

#[test]
fn el_tope_rechaza_la_capa_que_crece_por_encima_y_deja_arreglar_la_que_ya_estaba() {
    let mitad = "x".repeat(TOPE_DE_CAPA / 2);
    let c = conjunto(&["rust"], &[(1, Some("rust"), "a", &mitad)]);
    let e = simula(
        &c,
        &format!(
            r#"[{{"op":"crear","capa":"base","trigger":"b","lesson":"y"}},{{"op":"crear","capa":"rust","trigger":"c","lesson":"{mitad}"}}]"#
        ),
    )
    .unwrap_err();
    assert_eq!(
        e,
        MotivoPreferencias::TopeDeCapa {
            operacion: 2,
            capa: "rust".into(),
            medida: 2 * (1 + TOPE_DE_CAPA / 2 + SOBRECOSTE_POR_ENTRADA),
            tope: TOPE_DE_CAPA
        }
    );
    // Una capa que YA estaba por encima: un plan que no la hace crecer pasa, aunque siga por
    // encima; uno que la hace crecer, no.
    let pasada = conjunto(
        &["rust"],
        &[
            (1, Some("rust"), "a", &mitad),
            (2, Some("rust"), "b", &mitad),
        ],
    );
    simula(
        &pasada,
        r#"[{"op":"retocar","id":1,"lesson":"corta","motivo":"recortar"}]"#,
    )
    .unwrap();
    simula(
        &pasada,
        r#"[{"op":"crear","capa":"base","trigger":"z","lesson":"z"}]"#,
    )
    .unwrap();
    assert!(matches!(
        simula(
            &pasada,
            r#"[{"op":"retocar","id":1,"trigger":"aa","motivo":"m"}]"#
        )
        .unwrap_err(),
        MotivoPreferencias::TopeDeCapa { operacion: 1, .. }
    ));
}

#[test]
fn simular_no_cambia_nada_y_da_cuentas_y_tocadas() {
    let c = conjunto(
        &[],
        &[
            (1, None, "a", "x"),
            (2, None, "b", "y"),
            (3, None, "c", "z"),
        ],
    );
    let copia = c.clone();
    let s = simula(
        &c,
        r#"[{"op":"fundir","ids":[1,2],"en":{"capa":"base","trigger":"ab","lesson":"xy"},"motivo":"una"},{"op":"retocar","id":3,"lesson":"zz","motivo":"mejor"}]"#,
    )
    .unwrap();
    assert_eq!(c, copia);
    assert_eq!(s.cuentas.len(), 2);
    assert_eq!(
        s.cuentas[0].destino,
        Destino::Fundida {
            en: IdEntrada::Provisional(1)
        }
    );
    let tocadas: Vec<(IdEntrada, bool, bool, Option<&str>)> = s
        .tocadas
        .iter()
        .map(|t| {
            (
                t.id,
                t.antes.is_some(),
                t.despues.is_some(),
                t.motivo.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        tocadas,
        [
            (IdEntrada::Real(idm(1)), true, false, Some("una")),
            (IdEntrada::Real(idm(2)), true, false, Some("una")),
            (IdEntrada::Real(idm(3)), true, true, Some("mejor")),
            (IdEntrada::Provisional(1), false, true, Some("una")),
        ]
    );
    let retocada = &s.tocadas[2];
    assert_eq!(retocada.antes.as_ref().unwrap().lesson, "z");
    assert_eq!(retocada.despues.as_ref().unwrap().lesson, "zz");
    assert_eq!(s.autor(&IdEntrada::Real(idm(3))), Some(2));
}

#[test]
fn un_plan_sin_efecto_y_restaurar_sin_instantanea_se_rechazan() {
    let c = conjunto(&["rust"], &[(1, None, "a", "x")]);
    assert_eq!(
        simula(
            &c,
            r#"[{"op":"crear_capa","nombre":"php","cuando":"c","ficheros":[]},{"op":"retirar_capa","nombre":"php"}]"#
        )
        .unwrap_err(),
        MotivoPreferencias::SinEfecto
    );
    assert_eq!(
        simula(
            &c,
            r#"[{"op":"retocar_capa","nombre":"rust","cuando":"cuando toque"}]"#
        )
        .unwrap_err(),
        MotivoPreferencias::SinEfecto
    );
    assert_eq!(
        simula(&c, r#"[{"op":"restaurar","revision":3}]"#).unwrap_err(),
        MotivoPreferencias::RevisionNoExiste {
            operacion: 1,
            revision: 3
        }
    );
    // La instantánea de otra revisión no vale.
    let inst = c.instantanea();
    assert!(simular(
        &c,
        &plan(r#"[{"op":"restaurar","revision":3}]"#),
        Some((Revision::nueva(2).unwrap(), &inst))
    )
    .is_err());
    // Restaurar a un estado igual al actual no tiene efecto.
    assert_eq!(
        motivo(
            simular(
                &c,
                &plan(r#"[{"op":"restaurar","revision":3}]"#),
                Some((Revision::nueva(3).unwrap(), &inst))
            )
            .unwrap_err()
        ),
        MotivoPreferencias::SinEfecto
    );
}
