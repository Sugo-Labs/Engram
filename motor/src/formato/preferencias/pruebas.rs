//! Pruebas del render de preferencias: la capa y su forma histórica, el índice de capas, la medida
//! que ata el render al tope y el «antes y después» de un plan simulado. Aquí viven también los
//! ayudantes con los que otras pruebas del motor arman un [`Conjunto`] sin base de datos.

use super::*;
use crate::almacen::capas::{Capa, CuandoDeCapa, PatronesDeCapa};
use crate::almacen::id::idm;
use crate::almacen::preferencias::{
    comparar_entradas, medida_de_capa, simular, Plan, Revision, SOBRECOSTE_POR_ENTRADA,
    TOPE_DE_CAPA,
};
use crate::json;

/// Conjunto de solo base con las entradas `(id, trigger, lesson)`, en el orden dado (sin `orden`,
/// el canónico sería por id: los ayudantes lo pasan ya ordenado).
pub(crate) fn conjunto_con(entradas: &[(i64, &str, &str)]) -> Conjunto {
    Conjunto {
        revision: Revision::CERO,
        capas: Vec::new(),
        entradas: entradas
            .iter()
            .map(|(id, t, l)| Entrada {
                id: idm(*id),
                capa: None,
                orden: None,
                trigger: (*t).into(),
                lesson: (*l).into(),
            })
            .collect(),
    }
}

/// Capa del registro `(nombre, cuándo, patrones)`.
pub(crate) fn capa_de(nombre: &str, cuando: &str, ficheros: &[&str]) -> Capa {
    Capa {
        nombre: NombreDeCapa::nuevo(nombre).unwrap(),
        cuando: CuandoDeCapa::nuevo(cuando).unwrap(),
        ficheros: PatronesDeCapa::nuevos(ficheros).unwrap(),
        creada_en: 1,
        actualizada_en: 1,
    }
}

/// Entrada de prueba `(id, capa, orden, trigger, lesson)`.
pub(crate) type FilaDePrueba<'a> = (i64, Option<&'a str>, Option<i64>, &'a str, &'a str);

/// Conjunto con capas y entradas `(id, capa, orden, trigger, lesson)`, ordenadas como las lee el
/// dueño del conjunto.
pub(crate) fn conjunto_en_capas(capas: Vec<Capa>, entradas: &[FilaDePrueba<'_>]) -> Conjunto {
    let mut entradas: Vec<Entrada> = entradas
        .iter()
        .map(|(id, c, o, t, l)| Entrada {
            id: idm(*id),
            capa: c.map(|n| NombreDeCapa::nuevo(n).unwrap()),
            orden: *o,
            trigger: (*t).into(),
            lesson: (*l).into(),
        })
        .collect();
    entradas.sort_by(comparar_entradas);
    Conjunto {
        revision: Revision::CERO,
        capas,
        entradas,
    }
}

/// Un conjunto con base y dos capas, una con freno y otra sin él.
fn conjunto_de_ejemplo() -> Conjunto {
    conjunto_en_capas(
        vec![
            capa_de(
                "rust",
                "vas a escribir código Rust",
                &["*.rs", "Cargo.toml"],
            ),
            capa_de("publicar", "vas a publicar una versión", &[]),
        ],
        &[
            (1, None, None, "siempre", "Responde en español."),
            (2, Some("rust"), None, "al escribir Rust", "Sin unwrap."),
            (
                3,
                Some("rust"),
                Some(1),
                "al revisar Rust",
                "Un dueño por regla.",
            ),
            (
                4,
                Some("publicar"),
                None,
                "al etiquetar",
                "Solo con orden expresa.",
            ),
        ],
    )
}

fn plan(texto: &str) -> Plan {
    Plan::desde_json(&json::leer(texto).unwrap()).unwrap()
}

#[test]
fn la_forma_historica_de_la_base_no_cambia() {
    assert_eq!(
        render_capa(&conjunto_con(&[]), None),
        "**🎯 Preferencias del usuario**\n\n(no hay preferencias guardadas)"
    );
    assert_eq!(
        render_capa(&conjunto_con(&[(7, "t", "l")]), None),
        "**🎯 Preferencias del usuario (1)**\n\n**#7 · t**\nl\n"
    );
    assert_eq!(
        render_capa(&conjunto_con(&[(1, "a", "x"), (2, "b", "y")]), None),
        "**🎯 Preferencias del usuario (2)**\n\n**#1 · a**\nx\n\n**#2 · b**\ny\n"
    );
}

#[test]
fn sin_capas_la_base_con_indice_es_exactamente_la_base() {
    let c = conjunto_con(&[(1, "a", "x"), (2, "b", "y")]);
    assert_eq!(render_base_e_indice(&c), render_capa(&c, None));
    assert_eq!(render_indice_de_capas(&c), "");
    // Ni el título del índice aparece.
    assert!(!render_base_e_indice(&c).contains("Capas bajo demanda"));
}

#[test]
fn una_capa_nombrada_lleva_su_titulo_y_el_orden_del_conjunto() {
    let c = conjunto_de_ejemplo();
    let texto = render_capa(&c, Some(&NombreDeCapa::nuevo("rust").unwrap()));
    assert_eq!(
        texto,
        "**🎯 Preferencias del usuario · capa «rust» (2)**\n\n**#3 · al revisar Rust**\nUn dueño por regla.\n\n**#2 · al escribir Rust**\nSin unwrap.\n"
    );
    // La base no arrastra las entradas de otras capas.
    let base = render_capa(&c, None);
    assert!(base.contains("#1 · siempre") && !base.contains("Sin unwrap"));
    // Una capa vacía lo dice con claridad.
    let vacia = conjunto_en_capas(vec![capa_de("php", "c", &[])], &[]);
    assert_eq!(
        render_capa(&vacia, Some(&NombreDeCapa::nuevo("php").unwrap())),
        "**🎯 Preferencias del usuario · capa «php»**\n\n(la capa no tiene entradas)"
    );
}

#[test]
fn el_indice_enumera_las_capas_por_nombre_con_su_llamada_y_su_freno() {
    let texto = render_indice_de_capas(&conjunto_de_ejemplo());
    assert!(texto.starts_with("**📚 Capas bajo demanda**\n\n"));
    let lineas: Vec<&str> = texto.lines().filter(|l| l.starts_with("- ")).collect();
    assert_eq!(lineas.len(), 2);
    // `publicar` antes que `rust` aunque el registro las traiga al revés; sin patrones, sin freno.
    assert_eq!(
        lineas[0],
        "- **publicar** (1 entrada): vas a publicar una versión. Cárgala con `get_preferences(capa: \"publicar\")`."
    );
    assert_eq!(
        lineas[1],
        "- **rust** (2 entradas): vas a escribir código Rust. Cárgala con `get_preferences(capa: \"rust\")`. Tiene freno: escribir un fichero que case con `*.rs`, `Cargo.toml` sin haberla cargado se deniega."
    );
    assert!(!lineas[0].contains("freno"));
    assert!(texto.ends_with("se deniega.\n"));
}

#[test]
fn la_base_mas_el_indice_va_separada_por_una_linea_en_blanco() {
    let c = conjunto_de_ejemplo();
    let texto = render_base_e_indice(&c);
    assert!(texto.starts_with("**🎯 Preferencias del usuario (1)**\n\n**#1 · siempre**\nResponde en español.\n\n**📚 Capas bajo demanda**"));
    // También con la base vacía (su mensaje no acaba en salto de línea).
    let sin_base = conjunto_en_capas(vec![capa_de("rust", "c", &[])], &[]);
    assert!(render_base_e_indice(&sin_base)
        .starts_with("**🎯 Preferencias del usuario**\n\n(no hay preferencias guardadas)\n\n**📚"));
}

#[test]
fn dos_renders_seguidos_son_identicos() {
    let c = conjunto_de_ejemplo();
    assert_eq!(render_base_e_indice(&c), render_base_e_indice(&c.clone()));
}

#[test]
fn la_decoracion_de_cada_entrada_cabe_en_el_sobrecoste_de_la_medida() {
    // Ids de todos los tamaños, hasta el mayor posible, y textos con acentos y saltos de línea:
    // la medida cuenta caracteres, no bytes, y el render no puede pasarse de ella.
    let ids = [1_i64, 99, 123_456, i64::MAX];
    let entradas: Vec<FilaDePrueba<'_>> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| {
            (
                *id,
                if i % 2 == 0 { None } else { Some("rust") },
                Some(i as i64),
                "cuándo aplica ñandú",
                "regla\ncon\nsaltos y acentos áéíóú",
            )
        })
        .collect();
    let c = conjunto_en_capas(vec![capa_de("rust", "c", &[])], &entradas);
    for capa in [None, Some(NombreDeCapa::nuevo("rust").unwrap())] {
        let cuerpo = cuerpo_de_capa(&c, capa.as_ref());
        let medida = medida_de_capa(&c.entradas, capa.as_ref());
        assert!(
            cuerpo.chars().count() <= medida,
            "el cuerpo de {capa:?} ({}) pasa de su medida ({medida})",
            cuerpo.chars().count()
        );
    }
    // Por entrada, con el peor id: la decoración es la cabecera `**#id · `, el cierre `**`, y
    // tres saltos de línea; cabe de sobra en el sobrecoste.
    let peor = conjunto_en_capas(vec![], &[(i64::MAX, None, None, "", "")]);
    let decoracion = cuerpo_de_capa(&peor, None).chars().count();
    assert!(
        decoracion <= SOBRECOSTE_POR_ENTRADA,
        "decoración real de {decoracion} caracteres frente a {SOBRECOSTE_POR_ENTRADA}"
    );
    // Y el título de una capa es fijo y pequeño: no se mide porque no crece con las entradas.
    let titulo = titulo_de_capa(Some(&NombreDeCapa::nuevo(&"x".repeat(32)).unwrap()));
    assert!(titulo.chars().count() < 100);
}

// ── Antes y después ───────────────────────────────────────────────────────────────────────────

/// Conjunto sobre el que se simulan los planes de las pruebas de «antes y después».
fn conjunto_para_planes(regla_larga: &str) -> Conjunto {
    conjunto_en_capas(
        vec![
            capa_de("rust", "vas a escribir Rust", &["*.rs"]),
            capa_de("vieja", "ya no se usa", &[]),
        ],
        &[
            (1, None, None, "cuando A", regla_larga),
            (2, None, None, "cuando B", "regla B"),
            (3, None, None, "cuando C", "regla C"),
            (4, None, None, "cuando D", "regla D"),
            (5, Some("rust"), None, "cuando E", "regla E"),
            (6, None, None, "cuando F", "regla F"),
        ],
    )
}

const PLAN_COMPLETO: &str = r#"[
    {"op":"retocar","id":1,"lesson":"regla A reescrita","motivo":"más clara"},
    {"op":"mover","id":2,"capa":"rust"},
    {"op":"fundir","ids":[3,4],"en":{"capa":"base","trigger":"cuando C o D","lesson":"regla C y D"},"motivo":"son la misma"},
    {"op":"partir","id":5,"en":[{"capa":"rust","trigger":"E uno","lesson":"e1"},{"capa":"base","trigger":"E dos","lesson":"e2"}],"motivo":"eran dos"},
    {"op":"retirar","id":6,"motivo":"obsoleta"},
    {"op":"crear","capa":"base","trigger":"cuando G","lesson":"regla G"},
    {"op":"crear_capa","nombre":"php","cuando":"vas a tocar PHP","ficheros":["*.php"]},
    {"op":"retocar_capa","nombre":"rust","cuando":"vas a escribir o revisar Rust"},
    {"op":"retirar_capa","nombre":"vieja"}
]"#;

#[test]
fn el_antes_y_despues_ensena_todo_lo_que_toca_el_plan() {
    let antes = conjunto_para_planes("regla A original");
    let s = simular(&antes, &plan(PLAN_COMPLETO), None).unwrap();
    let texto = render_antes_y_despues(&antes, &s);

    assert!(texto.starts_with("**Cambio propuesto sobre la revisión 0**"));
    // Retocar: solo las frases que cambian, con su motivo.
    assert!(texto.contains(
        "**#1 · cuando A**\nMotivo: más clara\nRegla, cambia:\n- Se quita: regla A original\n- Se añade: regla A reescrita\nEl resto no cambia."
    ), "{texto}");
    // Mover: pasa de base a rust y el texto no se repite.
    assert!(
        texto.contains("**#2 · cuando B**\nCambia de capa: «base» → «rust»\nEl texto no cambia.")
    );
    // Fundida y partida: destino, motivo y solo las frases que no pasan literales; la retirada,
    // entera.
    assert!(texto.contains("capa «base» · fundida en nueva"));
    assert!(texto.contains(
        "Motivo: son la misma\nFrases que no pasan literales a ningún destino:\n- cuando C\n- regla C"
    ), "{texto}");
    assert!(texto.contains("partida en "));
    assert!(texto.contains("Motivo: eran dos"));
    assert!(texto.contains("· retirada\nMotivo: obsoleta\nCuándo aplica: cuando F\nRegla: regla F"));
    assert!(texto.ends_with(
        "Para leer entero el texto vigente: `get_preferences(capa: \"base\")`, `get_preferences(capa: \"rust\")`.\n"
    ), "{texto}");
    // Entradas nuevas: la de `crear`, la de `fundir` y las dos de `partir`.
    assert!(texto.contains("**Entradas nuevas**"));
    assert!(texto.contains("Después · capa «base»\nCuándo aplica: cuando G\nRegla: regla G"));
    assert!(texto.contains("Cuándo aplica: cuando C o D\nRegla: regla C y D"));
    assert!(texto.contains("Cuándo aplica: E uno\nRegla: e1"));
    // Capas creadas, retocadas y retiradas.
    assert!(texto.contains("Capa creada «php»\nCuándo cargarla: vas a tocar PHP\nFicheros: *.php"));
    assert!(texto.contains("Capa retocada «rust»"));
    assert!(texto.contains("Cuándo cargarla: vas a escribir o revisar Rust"));
    assert!(texto.contains("Capa retirada «vieja»"));
    // Tamaño de las capas afectadas frente al tope.
    assert!(texto.contains("**Tamaño de las capas afectadas**"));
    assert!(texto.contains(&format!("de {TOPE_DE_CAPA} caracteres")));
    assert!(texto.contains("- capa «base»: "));
    assert!(texto.contains("- capa «rust»: "));
    assert!(!texto.contains("- capa «vieja»"));
    // Estable: la misma simulación da siempre el mismo texto.
    assert_eq!(texto, render_antes_y_despues(&antes, &s));
}

#[test]
fn una_regla_de_tres_mil_caracteres_no_se_recorta() {
    let larga = "Regla muy larga. ".repeat(180);
    assert!(larga.chars().count() > 3_000);
    let antes = conjunto_para_planes(&larga);
    let p = plan(
        r#"[{"op":"retocar","id":1,"lesson":"corta","motivo":"recorte pedido"},{"op":"retirar","id":2,"motivo":"m"}]"#,
    );
    let texto = render_antes_y_despues(&antes, &simular(&antes, &p, None).unwrap());
    let primera = larga.split_inclusive(". ").next().unwrap().trim();
    assert_eq!(
        texto.matches(&format!("- Se quita: {primera}")).count(),
        180
    );
    assert!(texto.contains("- Se añade: corta"));
    // Y al revés: una regla larga que desaparece también sale entera, con su cuenta.
    let p = plan(r#"[{"op":"retirar","id":1,"motivo":"fuera"}]"#);
    let texto = render_antes_y_despues(&antes, &simular(&antes, &p, None).unwrap());
    assert!(texto.contains(&format!("Regla: {larga}")));
    assert!(texto.contains("· retirada\nMotivo: fuera"));
}

#[test]
fn ordenar_solo_ensena_las_posiciones_y_no_repite_los_textos() {
    let antes = conjunto_para_planes("regla A");
    let p = plan(r#"[{"op":"ordenar","capa":"base","ids":[3,1,2,4,6]}]"#);
    let texto = render_antes_y_despues(&antes, &simular(&antes, &p, None).unwrap());
    assert!(texto.contains("**Entradas que solo cambian de posición** (su texto no cambia)"));
    assert!(texto.contains("- #3 · capa «base» · orden al final → 1 · cuando C"));
    assert!(texto.contains("- #1 · capa «base» · orden al final → 2 · cuando A"));
    assert!(!texto.contains("Regla: regla C"));
}

#[test]
fn restaurar_cita_la_revision_en_lo_que_retira() {
    let antes = conjunto_en_capas(
        vec![],
        &[(1, None, None, "a", "x"), (2, None, None, "b", "y")],
    );
    let objetivo = conjunto_en_capas(vec![], &[(1, None, None, "a", "x")]);
    let instantanea = objetivo.instantanea();
    let revision = Revision::nueva(3).unwrap();
    let s = simular(
        &antes,
        &plan(r#"[{"op":"restaurar","revision":3}]"#),
        Some((revision, &instantanea)),
    )
    .unwrap();
    let texto = render_antes_y_despues(&antes, &s);
    assert!(texto.contains("retirada al restaurar la revisión 3"));
}

#[test]
fn una_respuesta_dentro_del_tope_no_se_toca_y_una_pasada_se_recorta_en_un_salto_de_linea() {
    let corta = "una linea\notra".to_string();
    assert_eq!(super::acotar_respuesta(corta.clone(), 100), (corta, false));
    let larga = "línea de relleno con tildes ñ\n".repeat(200);
    let (recortada, recorto) = super::acotar_respuesta(larga, 1_000);
    assert!(recorto);
    assert!(
        recortada.chars().count() <= 1_000,
        "{}",
        recortada.chars().count()
    );
    assert!(recortada.contains("[Respuesta recortada: supera el tope de 1000 caracteres."));
    // Corta en un salto de línea: ninguna línea de relleno queda a medias.
    let cuerpo = recortada.split("\n\n[Respuesta recortada").next().unwrap();
    assert!(cuerpo.lines().all(|l| l == "línea de relleno con tildes ñ"));
}

#[test]
fn avisa_de_longitudes_solo_en_lo_que_el_plan_escribe() {
    let larga = "x".repeat(950);
    let antes = conjunto_para_planes(&larga);
    // La entrada 1 ya es larga, pero el plan no la toca: ni ella ni las cortas avisan.
    let p = plan(r#"[{"op":"retocar","id":2,"lesson":"corta","motivo":"m"}]"#);
    let texto = render_antes_y_despues(&antes, &simular(&antes, &p, None).unwrap());
    assert!(!texto.contains("Avisos de longitud"), "{texto}");
    // Moverla tampoco: su texto es el de antes.
    let p = plan(r#"[{"op":"mover","id":1,"capa":"rust"}]"#);
    let texto = render_antes_y_despues(&antes, &simular(&antes, &p, None).unwrap());
    assert!(!texto.contains("Avisos de longitud"), "{texto}");
    // Un «Cuándo» nuevo de 26 palabras y un cuerpo de más de 900 sí; uno de 25, no.
    let cuando = ["palabra"; 26].join(" ");
    let justo = ["vale"; 25].join(" ");
    let p = plan(&format!(
        r#"[{{"op":"retocar","id":2,"trigger":"{cuando}","motivo":"m"}},
            {{"op":"retocar","id":3,"trigger":"{justo}","motivo":"m"}},
            {{"op":"retocar","id":1,"lesson":"{larga}y","motivo":"m"}},
            {{"op":"retocar","id":4,"lesson":"Regla.\nEjemplo: {larga}","motivo":"m"}}]"#
    ));
    let texto = render_antes_y_despues(&antes, &simular(&antes, &p, None).unwrap());
    assert!(
        texto.contains("- #2: el «Cuándo» tiene 26 palabras"),
        "{texto}"
    );
    assert!(
        texto.contains("- #1: el cuerpo (Cuándo, regla y Permitido) mide 959 caracteres"),
        "{texto}"
    );
    assert!(
        !texto.contains("- #3:") && !texto.contains("- #4:"),
        "{texto}"
    );
}

/// Con ediciones variadas, lo enseñado de una entrada basta para rehacer su «después»: las frases
/// de antes, menos las que se quitan, más las que se añaden.
#[test]
fn lo_ensenado_de_un_retoque_rehace_el_despues() {
    const FRASES: [&str; 6] = [
        "Uno.",
        "Dos con `a. B`.",
        "Tres p. ej. Así.",
        "¿Cuatro?",
        "Permitido: cinco en src/x.rs 1.5.",
        "Seis.",
    ];
    let componer = |mascara: usize, salto: &str| {
        let elegidas: Vec<&str> = FRASES
            .iter()
            .enumerate()
            .filter(|(i, _)| mascara & (1 << i) != 0)
            .map(|(_, f)| *f)
            .collect();
        elegidas.join(salto)
    };
    for (vieja, nueva) in (1..64).flat_map(|a| (1..64).step_by(5).map(move |b| (a, b))) {
        let texto_viejo = componer(vieja, "\n");
        let texto_nuevo = componer(nueva, if nueva % 2 == 0 { "\n" } else { " " });
        if texto_viejo == texto_nuevo {
            continue;
        }
        let antes = conjunto_con(&[(1, "cuando", &texto_viejo)]);
        let p = plan(&format!(
            r#"[{{"op":"retocar","id":1,"lesson":{},"motivo":"m"}}]"#,
            json::escribir(&json::Valor::Texto(texto_nuevo.clone())).unwrap()
        ));
        let mostrado = render_antes_y_despues(&antes, &simular(&antes, &p, None).unwrap());
        let mut rehechas: Vec<&str> = FRASES
            .iter()
            .enumerate()
            .filter(|(i, _)| vieja & (1 << i) != 0)
            .map(|(_, f)| *f)
            .collect();
        for linea in mostrado.lines() {
            if let Some(f) = linea.strip_prefix("- Se quita: ") {
                let i = rehechas.iter().position(|x| *x == f).expect(&mostrado);
                rehechas.remove(i);
            } else if let Some(f) = linea.strip_prefix("- Se añade: ") {
                rehechas.push(f);
            }
        }
        let mut esperadas: Vec<&str> = FRASES
            .iter()
            .enumerate()
            .filter(|(i, _)| nueva & (1 << i) != 0)
            .map(|(_, f)| *f)
            .collect();
        rehechas.sort_unstable();
        esperadas.sort_unstable();
        assert_eq!(rehechas, esperadas, "{mostrado}");
        if vieja == nueva {
            assert!(mostrado.contains("Regla: solo cambian espacios o saltos de línea."));
        }
    }
}

#[test]
fn el_indice_no_duplica_el_punto_del_cuando() {
    for (cuando, esperado) in [
        ("vas a escribir Rust", "vas a escribir Rust. Cárgala"),
        ("Al escribir Rust.", "Al escribir Rust. Cárgala"),
        ("¿Escribes Rust?", "¿Escribes Rust? Cárgala"),
    ] {
        let c = conjunto_en_capas(vec![capa_de("rust", cuando, &[])], &[]);
        let indice = render_indice_de_capas(&c);
        assert!(indice.contains(esperado), "{indice}");
    }
}
