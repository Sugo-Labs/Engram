//! Pruebas del arnés diferencial (paso 6): el guion vacío sobre la base recién migrada, que las
//! operaciones sin implementar fallen en voz alta, y las del COMPARADOR: debe detectar una fila
//! cambiada, un vector distinto en un bit, un orden distinto y una divergencia no catalogada, y
//! aceptar SOLO las catalogadas diciendo cuál. No necesitan Node: leen `almacen_dif_node.json`.

use std::collections::BTreeSet;

use super::catalogo::{Divergencia, Observable};
use super::comparador::{comparar_esquema, Comparador, Contexto, InformePaso};
use super::da1::{Arista, EvidenciaDa1};
use super::da2::EmulacionDa2;
use super::estado::{indice, Diferencia, Estado};
use super::guion::Guion;
use super::jugador::{comparar_base_migrada, montar, reproducir};
use super::operaciones::{registro_del_almacen, ErrorOperacion, Registro};
use super::referencia::{Caso, PasoReferencia, Referencia};
use super::resultados::contradicciones_con_pares_de_mas;
use super::ErrorArnes;
use crate::almacen::ciclo::MENSAJE_SIN_VECTOR;
use crate::almacen::id::idm;
use crate::almacen::pruebas_comunes::bytes_de_semilla;
use crate::almacen::{Almacen, Espacio};
use crate::json::{leer, Valor as Json};

fn j(texto: &str) -> Json {
    leer(texto).unwrap()
}

// ── Catálogo ──────────────────────────────────────────────────────────────────────────────

#[test]
fn el_catalogo_tiene_las_once_da_del_9_2_y_lo_previsto_por_la_migracion() {
    let ids: Vec<&str> = Divergencia::TODAS.iter().map(|d| d.id()).collect();
    assert_eq!(
        ids,
        [
            "DA-1", "DA-2", "DA-3", "DA-4", "DA-5", "DA-6", "DA-7", "DA-8", "DA-8a", "DA-9",
            "DA-10", "DA-11", "DA-12", "DA-13", "DA-14", "MIG-2", "MIG-3", "MIG-4", "MIG-5"
        ]
    );
    for d in Divergencia::TODAS {
        assert!(!d.resumen().is_empty(), "{} sin resumen", d.id());
        match d.observable() {
            Observable::NoComparable(porque) | Observable::Pendiente(porque) => {
                assert!(
                    porque.len() > 20,
                    "{} debe explicar por qué no se compara",
                    d.id()
                );
            }
            Observable::Reconocible => {}
        }
    }
}

#[test]
fn da8_no_se_reconoce_hasta_que_se_active() {
    // Mientras Rust reproduzca los topes de Node, una diferencia de vecinos NO está amparada.
    assert!(matches!(
        Divergencia::Da8.observable(),
        Observable::Pendiente(_)
    ));
    let mut c = comparador_en_marcha();
    let n = lista_vecinos("[[1,100],[2,200]]");
    let r = lista_vecinos("[[1,100],[3,300]]");
    let inf = paso(&mut c, "vecinos", &j("{}"), &n, &r, &estado(), &estado());
    assert!(!inf.cuadra());
}

// ── Piezas de comparación ─────────────────────────────────────────────────────────────────

fn estado() -> Estado {
    let mut e = Estado::default();
    e.tablas.insert("memories".into(), (3, "aa".into()));
    e.tablas.insert("memory_entities".into(), (2, "bb".into()));
    e.tablas
        .insert("memory_sibling_edges".into(), (1, "cc".into()));
    e.secuencias.insert("memories".into(), 3);
    for id in 1..=3 {
        e.vectores[0].insert(id, format!("t{id}"));
        e.vectores[1].insert(id, format!("l{id}"));
    }
    e
}

fn lista_vecinos(t: &str) -> Json {
    j(t)
}

/// Comparador que ya ha visto la base inicial idéntica en los dos lados.
fn comparador_en_marcha() -> Comparador {
    let mut c = Comparador::nuevo();
    assert!(c.inicial(&estado(), &estado()).es_exacto());
    c
}

fn paso(
    c: &mut Comparador,
    op: &str,
    args: &Json,
    res_node: &Json,
    res_rust: &Json,
    node: &Estado,
    rust: &Estado,
) -> InformePaso {
    let ctx = Contexto {
        numero: 1,
        op,
        args,
        activas_sin_vector: false,
        da2: None,
        da1: None,
    };
    c.paso(&ctx, res_node, res_rust, node, rust)
}

fn divergencias(inf: &InformePaso) -> BTreeSet<Divergencia> {
    inf.amparos.iter().map(|a| a.divergencia).collect()
}

#[test]
fn lo_que_cuadra_exactamente_no_necesita_amparo() {
    let mut c = comparador_en_marcha();
    let r = j(r#"{"id":4,"duplicate":false}"#);
    let inf = paso(&mut c, "alta", &j("{}"), &r, &r, &estado(), &estado());
    assert!(inf.es_exacto(), "{inf:?}");
}

#[test]
fn una_fila_cambiada_es_un_fallo() {
    let mut c = comparador_en_marcha();
    let mut rust = estado();
    rust.tablas.insert("memories".into(), (3, "zz".into()));
    let inf = paso(
        &mut c,
        "cambio",
        &j("{}"),
        &j("{}"),
        &j("{}"),
        &estado(),
        &rust,
    );
    assert_eq!(inf.fallos.len(), 1);
    assert!(inf.fallos[0].detalle.contains("tabla memories"), "{inf:?}");
}

#[test]
fn un_vector_distinto_en_un_bit_es_un_fallo() {
    let mut c = comparador_en_marcha();
    let mut rust = estado();
    rust.vectores[0].insert(2, "t2-un-bit".into());
    let inf = paso(
        &mut c,
        "cambio",
        &j("{}"),
        &j("{}"),
        &j("{}"),
        &estado(),
        &rust,
    );
    assert_eq!(inf.fallos.len(), 1);
    assert!(
        inf.fallos[0].detalle.contains("vector trigger del id 2"),
        "{inf:?}"
    );
}

#[test]
fn un_orden_distinto_de_resultado_es_un_fallo() {
    let mut c = comparador_en_marcha();
    let n = j(r#"[{"id":1},{"id":2},{"id":3}]"#);
    let r = j(r#"[{"id":2},{"id":1},{"id":3}]"#);
    let inf = paso(
        &mut c,
        "listar_memorias",
        &j("{}"),
        &n,
        &r,
        &estado(),
        &estado(),
    );
    assert_eq!(inf.fallos.len(), 1, "{inf:?}");
    assert!(inf.fallos[0].detalle.contains("$[0].id"), "{inf:?}");
}

#[test]
fn el_orden_de_las_claves_de_un_objeto_no_es_una_diferencia() {
    let mut c = comparador_en_marcha();
    let inf = paso(
        &mut c,
        "por_id",
        &j("{}"),
        &j(r#"{"a":1,"b":[1,2]}"#),
        &j(r#"{"b":[1,2],"a":1}"#),
        &estado(),
        &estado(),
    );
    assert!(inf.es_exacto(), "{inf:?}");
}

#[test]
fn una_divergencia_no_catalogada_es_un_fallo() {
    // Un resultado distinto en una operación sin divergencia...
    let mut c = comparador_en_marcha();
    let inf = paso(
        &mut c,
        "baja",
        &j("{}"),
        &j(r#"{"deleted":true}"#),
        &j(r#"{"deleted":false}"#),
        &estado(),
        &estado(),
    );
    assert!(!inf.cuadra() && inf.amparos.is_empty(), "{inf:?}");

    // ...un vector que falta en Rust y NO es un huérfano de Node (DA-3 solo ampara los suyos)...
    let mut c = comparador_en_marcha();
    let mut rust = estado();
    rust.vectores[1].remove(&2);
    let inf = paso(
        &mut c,
        "baja",
        &j("{}"),
        &j("{}"),
        &j("{}"),
        &estado(),
        &rust,
    );
    assert!(!inf.cuadra() && inf.amparos.is_empty(), "{inf:?}");

    // ...y un contador de AUTOINCREMENT distinto.
    let mut c = comparador_en_marcha();
    let mut rust = estado();
    rust.secuencias.insert("memories".into(), 9);
    let inf = paso(
        &mut c,
        "alta",
        &j("{}"),
        &j("{}"),
        &j("{}"),
        &estado(),
        &rust,
    );
    assert!(
        inf.fallos[0].detalle.contains("contador de memories"),
        "{inf:?}"
    );
}

#[test]
fn da1_ampara_solo_un_cambio_de_orden_entre_empates_exactos_y_solo_en_vecinos() {
    // Mismos bits de distancia (200): Node los saca por hueco, Rust por id ascendente.
    let node = j("[[7,100],[9,200],[5,200],[8,300]]");
    let rust = j("[[7,100],[5,200],[9,200],[8,300]]");
    let mut c = comparador_en_marcha();
    let inf = paso(
        &mut c,
        "vecinos",
        &j("{}"),
        &node,
        &rust,
        &estado(),
        &estado(),
    );
    assert!(inf.cuadra(), "{inf:?}");
    assert_eq!(divergencias(&inf), BTreeSet::from([Divergencia::Da1]));

    // Distancias distintas intercambiadas: no es un empate, es otro orden.
    let mut c = comparador_en_marcha();
    let inf = paso(
        &mut c,
        "vecinos",
        &j("{}"),
        &j("[[7,100],[9,200]]"),
        &j("[[9,200],[7,100]]"),
        &estado(),
        &estado(),
    );
    assert!(!inf.cuadra(), "{inf:?}");

    // Rust debe ordenar los empates por id: si no lo hace, también falla.
    let mut c = comparador_en_marcha();
    let inf = paso(
        &mut c,
        "vecinos",
        &j("{}"),
        &node,
        &node,
        &estado(),
        &estado(),
    );
    assert!(inf.es_exacto(), "idénticos no son una divergencia");
    let mut c = comparador_en_marcha();
    let mal = j("[[7,100],[9,200],[5,200],[8,300]]");
    let otro = j("[[7,100],[5,200],[9,200],[8,300]]");
    let inf = paso(
        &mut c,
        "vecinos",
        &j("{}"),
        &otro,
        &mal,
        &estado(),
        &estado(),
    );
    assert!(
        !inf.cuadra(),
        "Rust con empates por hueco no está amparado: {inf:?}"
    );

    // Otra operación con la misma forma de resultado: no hay amparo.
    let mut c = comparador_en_marcha();
    let inf = paso(
        &mut c,
        "listar_memorias",
        &j("{}"),
        &node,
        &rust,
        &estado(),
        &estado(),
    );
    assert!(!inf.cuadra(), "{inf:?}");
}

#[test]
fn sin_emulacion_ninguna_diferencia_de_similitud_se_tolera_ni_una_millonesima() {
    // DA-2 ya no tiene cota: `recall` y compañía no tienen aún su emulación de `vec_to_json`, así
    // que hasta 5e-7 de diferencia es un fallo (con la cota antigua de 1e-6 pasaba).
    let rust = j(r#"[{"id":1,"similarity":0.5}]"#);
    for sim in ["0.5000004", "0.5000001", "0.501"] {
        let mut c = comparador_en_marcha();
        let node = j(&format!(r#"[{{"id":1,"similarity":{sim}}}]"#));
        let inf = paso(
            &mut c,
            "recall",
            &j("{}"),
            &node,
            &rust,
            &estado(),
            &estado(),
        );
        assert!(!inf.cuadra(), "{sim}: {inf:?}");
        assert!(inf.amparos.is_empty(), "{sim}: {inf:?}");
    }
}

#[test]
fn da3_ampara_el_huerfano_que_node_tiene_registrado_y_no_otro() {
    let mut node = estado();
    node.vectores[1].insert(40, "l40".into());
    node.huerfanos[1].insert(40);
    let mut c = Comparador::nuevo();
    let inf = c.inicial(&node, &estado());
    assert!(inf.cuadra(), "{inf:?}");
    assert_eq!(divergencias(&inf), BTreeSet::from([Divergencia::Da3]));

    // El mismo vector ausente en Rust SIN ser huérfano en Node: fallo.
    let mut node = estado();
    node.vectores[1].insert(40, "l40".into());
    let mut c = Comparador::nuevo();
    assert!(!c.inicial(&node, &estado()).cuadra());

    // Que Rust TENGA un vector que Node no tiene (el sentido contrario) no es DA-3.
    let mut rust = estado();
    rust.vectores[1].insert(40, "l40".into());
    let mut c = Comparador::nuevo();
    assert!(!c.inicial(&estado(), &rust).cuadra());
}

fn cobertura(total: i64, con: i64, porcentaje: i64) -> Json {
    j(&format!(
        r#"{{"total_memories":{total},"has_lesson_vectors":{con},"coverage_percent":{porcentaje}}}"#
    ))
}

/// Estado de Node con `n` vectores de lesson huérfanos.
fn node_con_huerfanos(n: i64) -> Estado {
    let mut e = estado();
    for id in 0..n {
        e.vectores[1].insert(100 + id, format!("h{id}"));
        e.huerfanos[1].insert(100 + id);
    }
    e
}

/// Paso de `cobertura_leccion` con el estado de Rust sin huérfanos y el de Node con `n`.
fn paso_cobertura(res_node: &Json, res_rust: &Json, n: i64) -> InformePaso {
    let node = node_con_huerfanos(n);
    let mut c = Comparador::nuevo();
    c.inicial(&node, &estado());
    paso(
        &mut c,
        "cobertura_leccion",
        &j("{}"),
        res_node,
        res_rust,
        &node,
        &estado(),
    )
}

#[test]
fn da3_ampara_el_recuento_de_cobertura_solo_si_la_diferencia_son_los_huerfanos_de_node() {
    // Node cuenta 33 de 40 (83 %); sin los 3 huérfanos son 30 (75 %).
    let inf = paso_cobertura(&cobertura(40, 33, 83), &cobertura(40, 30, 75), 3);
    // El estado en arrastre del paso 0 (los huérfanos) está amparado; lo que importa es el resultado.
    assert!(inf.fallos.is_empty(), "{inf:?}");
    assert!(
        inf.amparos
            .iter()
            .any(|a| a.divergencia == Divergencia::Da3 && a.donde == "resultado"),
        "{inf:?}"
    );
    // Sin diferencia en el resultado no hay amparo de resultado.
    let inf = paso_cobertura(&cobertura(40, 30, 75), &cobertura(40, 30, 75), 3);
    assert!(
        inf.amparos.iter().all(|a| a.donde != "resultado"),
        "{inf:?}"
    );
}

#[test]
fn da3_no_ampara_la_cobertura_con_un_huerfano_de_mas_ni_de_menos() {
    for rust_con in [29, 31] {
        let inf = paso_cobertura(&cobertura(40, 33, 83), &cobertura(40, rust_con, 0), 3);
        assert!(!inf.cuadra(), "Rust {rust_con}: {inf:?}");
    }
    // Sin huérfanos registrados en Node no hay nada que amparar.
    let inf = paso_cobertura(&cobertura(40, 33, 83), &cobertura(40, 30, 75), 0);
    assert!(!inf.cuadra(), "{inf:?}");
}

#[test]
fn da3_no_ampara_la_cobertura_si_difiere_otro_campo_ni_otra_operacion() {
    // Correcto en has_lesson_vectors pero el total difiere: fallo.
    let inf = paso_cobertura(&cobertura(40, 33, 83), &cobertura(41, 30, 73), 3);
    assert!(!inf.cuadra(), "{inf:?}");
    // Porcentaje que no sale del recuento corregido: fallo.
    let inf = paso_cobertura(&cobertura(40, 33, 83), &cobertura(40, 30, 99), 3);
    assert!(!inf.cuadra(), "{inf:?}");
    // La misma diferencia en otra operación no está amparada.
    let node = node_con_huerfanos(3);
    let mut c = Comparador::nuevo();
    c.inicial(&node, &estado());
    let inf = paso(
        &mut c,
        "por_id",
        &j("{}"),
        &cobertura(40, 33, 83),
        &cobertura(40, 30, 75),
        &node,
        &estado(),
    );
    assert!(!inf.cuadra(), "{inf:?}");
}

fn error(texto: &str) -> Json {
    // Por objeto y no por texto: el mensaje real de sqlite-vec lleva comillas.
    crate::json::objeto([(
        "error",
        crate::json::objeto([("mensaje", Json::Texto(texto.to_owned()))]),
    )])
}

#[test]
fn da4_ampara_la_operacion_que_en_node_queda_a_medias_y_en_rust_no_deja_nada() {
    let mut node = estado();
    node.tablas
        .insert("memory_semantic_edges".into(), (0, "vacia".into()));
    let mut c = comparador_en_marcha();
    let inf = paso(
        &mut c,
        "aristas_semanticas",
        &j("{}"),
        &error("corte"),
        &error("corte"),
        &node,
        &estado(),
    );
    assert!(inf.cuadra(), "{inf:?}");
    assert_eq!(divergencias(&inf), BTreeSet::from([Divergencia::Da4]));

    // Si Rust también cambió el estado, no es «no dejar nada»: fallo.
    let mut rust = estado();
    rust.tablas.insert("memories".into(), (3, "otra".into()));
    let mut c = comparador_en_marcha();
    let inf = paso(
        &mut c,
        "aristas_semanticas",
        &j("{}"),
        &error("corte"),
        &error("corte"),
        &node,
        &rust,
    );
    assert!(!inf.cuadra(), "{inf:?}");

    // Si Rust no falló, tampoco.
    let mut c = comparador_en_marcha();
    let inf = paso(
        &mut c,
        "aristas_semanticas",
        &j("{}"),
        &error("corte"),
        &j(r#"{"edges":0}"#),
        &node,
        &estado(),
    );
    assert!(!inf.cuadra(), "{inf:?}");

    // Una operación que no está en la lista de las no atómicas de Node: fallo.
    let mut c = comparador_en_marcha();
    let inf = paso(
        &mut c,
        "marcar_util",
        &j("{}"),
        &error("corte"),
        &error("corte"),
        &node,
        &estado(),
    );
    assert!(!inf.cuadra(), "{inf:?}");
}

#[test]
fn da5_ampara_el_vector_que_rust_rechaza_sin_tocar_nada() {
    let rechazo = j(r#"{"error":{"mensaje":"vector de norma cero","tipo":"vector_invalido"}}"#);
    let mut node = estado();
    node.tablas.insert("memories".into(), (4, "nueva".into()));
    node.vectores[0].insert(4, "t4".into());
    let mut c = comparador_en_marcha();
    let inf = paso(
        &mut c,
        "alta",
        &j("{}"),
        &j(r#"{"id":4,"duplicate":false}"#),
        &rechazo,
        &node,
        &estado(),
    );
    assert!(inf.cuadra(), "{inf:?}");
    assert_eq!(divergencias(&inf), BTreeSet::from([Divergencia::Da5]));

    // Si el rechazo de Rust dejó cosas escritas, no hay amparo.
    let mut rust = estado();
    rust.tablas.insert("memories".into(), (4, "nueva".into()));
    let mut c = comparador_en_marcha();
    let inf = paso(&mut c, "alta", &j("{}"), &j("{}"), &rechazo, &node, &rust);
    assert!(!inf.cuadra(), "{inf:?}");

    // Un error de Rust SIN el tipo del catálogo, aunque no toque nada, no se ampara.
    let mut c = comparador_en_marcha();
    let inf = paso(
        &mut c,
        "alta",
        &j("{}"),
        &j("{}"),
        &error("otro"),
        &node,
        &estado(),
    );
    assert!(!inf.cuadra(), "{inf:?}");
}

#[test]
fn da6_ampara_el_vector_de_trigger_que_rust_crea_para_el_id_del_cambio() {
    let mut rust = estado();
    rust.vectores[0].insert(9, "t9".into());
    let ok = j(r#"{"updated":true}"#);
    let mut c = comparador_en_marcha();
    let inf = paso(
        &mut c,
        "cambio",
        &j(r#"{"id":9}"#),
        &ok,
        &ok,
        &estado(),
        &rust,
    );
    assert!(inf.cuadra(), "{inf:?}");
    assert_eq!(divergencias(&inf), BTreeSet::from([Divergencia::Da6]));

    // Otro id: fallo. Otro espacio: fallo. Otra operación: fallo.
    let mut c = comparador_en_marcha();
    assert!(!paso(
        &mut c,
        "cambio",
        &j(r#"{"id":4}"#),
        &ok,
        &ok,
        &estado(),
        &rust
    )
    .cuadra());
    let mut lesson = estado();
    lesson.vectores[1].insert(9, "l9".into());
    let mut c = comparador_en_marcha();
    assert!(!paso(
        &mut c,
        "cambio",
        &j(r#"{"id":9}"#),
        &ok,
        &ok,
        &estado(),
        &lesson
    )
    .cuadra());
    let mut c = comparador_en_marcha();
    assert!(!paso(
        &mut c,
        "vector_faltante",
        &j(r#"{"id":9}"#),
        &ok,
        &ok,
        &estado(),
        &rust
    )
    .cuadra());
}

#[test]
fn lo_amparado_queda_en_arrastre_y_no_oculta_diferencias_en_otro_sitio() {
    // DA-4: Node dejó una fila de más en `memories`.
    let mut node = estado();
    node.tablas
        .insert("memories".into(), (4, "a-medias".into()));
    let mut c = comparador_en_marcha();
    let inf = paso(
        &mut c,
        "aristas_semanticas",
        &j("{}"),
        &error("x"),
        &error("x"),
        &node,
        &estado(),
    );
    assert_eq!(divergencias(&inf), BTreeSet::from([Divergencia::Da4]));

    // Paso siguiente: la tabla sigue distinta -> arrastrada, sin amparo nuevo ni fallo.
    let inf = paso(
        &mut c,
        "marcar_util",
        &j("{}"),
        &j("{}"),
        &j("{}"),
        &node,
        &estado(),
    );
    assert!(inf.cuadra() && inf.amparos.is_empty(), "{inf:?}");
    assert_eq!(inf.arrastradas, 1);

    // Una diferencia en OTRA tabla sí es un fallo.
    let mut node2 = node.clone();
    node2
        .tablas
        .insert("memory_entities".into(), (2, "cambiada".into()));
    let inf = paso(
        &mut c,
        "marcar_util",
        &j("{}"),
        &j("{}"),
        &j("{}"),
        &node2,
        &estado(),
    );
    assert_eq!(inf.fallos.len(), 1, "{inf:?}");

    // Cuando vuelven a coincidir, sale del arrastre: una diferencia nueva pide su amparo.
    let inf = paso(
        &mut c,
        "marcar_util",
        &j("{}"),
        &j("{}"),
        &j("{}"),
        &estado(),
        &estado(),
    );
    assert!(inf.es_exacto(), "{inf:?}");
    let inf = paso(
        &mut c,
        "marcar_util",
        &j("{}"),
        &j("{}"),
        &j("{}"),
        &node,
        &estado(),
    );
    assert!(!inf.cuadra(), "{inf:?}");
}

#[test]
fn el_esquema_acepta_solo_las_migraciones_2_a_4_y_ningun_otro_cambio() {
    let comun = vec!["table|memories|memories|CREATE TABLE memories(id)".to_owned()];
    let mut con_vectores = comun.clone();
    con_vectores
        .push("table|memory_vectors_trigger|memory_vectors_trigger|CREATE TABLE x".to_owned());
    con_vectores.push(
        "index|sqlite_autoindex_memory_vectors_lesson_1|memory_vectors_lesson|<NULL>".to_owned(),
    );

    let mut inf = InformePaso::default();
    comparar_esquema(1, &comun, 5, &con_vectores, &mut inf);
    assert!(inf.cuadra(), "{inf:?}");
    assert_eq!(
        divergencias(&inf),
        BTreeSet::from([
            Divergencia::Mig2,
            Divergencia::Mig3,
            Divergencia::Mig4,
            Divergencia::Mig5
        ])
    );

    // Una versión inesperada.
    let mut inf = InformePaso::default();
    comparar_esquema(1, &comun, 1, &comun, &mut inf);
    assert!(!inf.cuadra());

    // El mismo conjunto en otro orden: lo reescribe el VACUUM de la migración (MIG-2).
    let dos = vec![
        "table|a|a|CREATE TABLE a(x)".to_owned(),
        "index|i|a|CREATE INDEX i ON a(x)".to_owned(),
    ];
    let invertido: Vec<String> = dos.iter().rev().cloned().collect();
    let mut inf = InformePaso::default();
    comparar_esquema(1, &dos, 5, &invertido, &mut inf);
    assert!(inf.cuadra(), "{inf:?}");
    assert_eq!(
        inf.amparos.len(),
        5,
        "user_version (MIG-2 a MIG-5) y orden: {inf:?}"
    );

    // Un objeto de más o de menos o cambiado.
    let mut cambiada = comun.clone();
    cambiada[0] = "table|memories|memories|CREATE TABLE memories(id, otra)".to_owned();
    let mut inf = InformePaso::default();
    comparar_esquema(1, &comun, 5, &cambiada, &mut inf);
    assert!(!inf.cuadra());
    let mut inf = InformePaso::default();
    comparar_esquema(1, &comun, 5, &[], &mut inf);
    assert!(!inf.cuadra());
}

#[test]
fn estado_aplica_deltas_y_diferencias_los_ve() {
    let mut e = Estado::de_json(&j(
        r#"{"tablas":{"memories":{"filas":2,"huella":"aa"}},"secuencias":{"memories":2},"vectores":{"trigger":[[1,"x1"],[2,"x2"]],"lesson":[]},"huerfanos":{"trigger":[],"lesson":[]}}"#,
    ))
    .unwrap();
    e.aplicar_delta(&j(
        r#"{"tablas":{"memories":{"filas":3,"huella":"bb"}},"vectores":{"lesson":[[3,"y3"]]}}"#,
    ))
    .unwrap();
    assert_eq!(e.tablas["memories"], (3, "bb".to_owned()));
    assert_eq!(
        e.vectores[0].len(),
        2,
        "lo que el delta no trae queda como estaba"
    );
    assert_eq!(e.vectores[1].len(), 1);
    // Un delta mal formado es un error, no un «sin cambios».
    assert!(matches!(
        e.aplicar_delta(&j(r#"{"tablas":[]}"#)),
        Err(ErrorArnes::Formato(_))
    ));
    assert!(matches!(
        e.aplicar_delta(&j(r#"{"vectores":{"otro":[]}}"#)),
        Err(ErrorArnes::Formato(_))
    ));
    let d = super::estado::diferencias(&e, &Estado::default());
    assert!(d
        .iter()
        .any(|x| matches!(x, Diferencia::Tabla { tabla, .. } if tabla == "memories")));
}

// ── Sobre la base migrada de verdad ───────────────────────────────────────────────────────

fn referencia() -> Referencia {
    Referencia::cargar()
}

#[test]
fn el_guion_vacio_sobre_la_base_recien_migrada_cuadra_salvo_lo_catalogado() {
    let r = referencia();
    for nombre in ["vacio_a", "vacio_b"] {
        let caso = r.caso(nombre).unwrap();
        assert!(caso.guion.pasos.is_empty());
        let informe = reproducir(&caso, &registro_del_almacen()).unwrap();
        assert!(informe.cuadra(), "{nombre}: {:#?}", informe.fallos());
        // Lo único que separa a las dos bases: la migración 2 y los vectores de lesson
        // huérfanos que dejaron las bajas de Node (F-1).
        assert_eq!(
            informe.divergencias(),
            BTreeSet::from([
                Divergencia::Da3,
                Divergencia::Mig2,
                Divergencia::Mig3,
                Divergencia::Mig4,
                Divergencia::Mig5
            ]),
            "{nombre}: {:#?}",
            informe.inicial
        );
        let da3: Vec<_> = informe
            .inicial
            .amparos
            .iter()
            .filter(|a| a.divergencia == Divergencia::Da3)
            .collect();
        assert!(
            da3.len() >= 2,
            "{nombre}: las dos bajas del sembrado dejan huérfano su vector de lesson"
        );
    }
}

#[test]
fn las_tablas_de_datos_de_la_base_migrada_son_identicas_a_las_de_node() {
    // Lo que el guion vacío promete, dicho sin el catálogo: ninguna tabla de datos ni contador
    // difiere, solo los vectores huérfanos de lesson.
    let r = referencia();
    let caso = r.caso("vacio_a").unwrap();
    let m = montar(&caso.base).unwrap();
    let rust = Estado::capturar(&m.almacen.conexion).unwrap();
    let node = caso.estado_inicial().unwrap();
    assert_eq!(rust.tablas, node.tablas);
    assert_eq!(rust.secuencias, node.secuencias);
    assert_eq!(rust.vectores[0], node.vectores[0]);
    let solo_node: Vec<_> = node.vectores[1]
        .keys()
        .filter(|k| !rust.vectores[1].contains_key(k))
        .collect();
    assert_eq!(solo_node.len(), node.huerfanos[1].len());
    assert!(
        rust.huerfanos.iter().all(BTreeSet::is_empty),
        "la cascada del esquema impide los huérfanos"
    );
}

#[test]
fn el_almacen_montado_usa_el_reloj_del_arnes() {
    let r = referencia();
    let caso = r.caso("vacio_a").unwrap();
    let mut m = montar(&caso.base).unwrap();
    let ahora = m.almacen.leer(|l| Ok(l.ahora())).unwrap();
    assert_eq!(ahora, super::guion::RELOJ_INICIAL);
}

/// Monta la base A, aplica `manipular` sobre el almacén de Rust y la compara con Node.
fn comparar_tras(manipular: impl FnOnce(&Almacen)) -> InformePaso {
    let r = referencia();
    let caso = r.caso("vacio_a").unwrap();
    let m = montar(&caso.base).unwrap();
    manipular(&m.almacen);
    comparar_base_migrada(&caso.base, &m.almacen, &mut Comparador::nuevo()).unwrap()
}

fn sql(a: &Almacen, sentencia: &'static str, p: &[&dyn crate::almacen::sqlite::Ligable]) {
    a.conexion.preparar(sentencia).unwrap().ejecutar(p).unwrap();
}

#[test]
fn detecta_en_la_base_real_una_fila_cambiada() {
    let inf = comparar_tras(|a| {
        sql(
            a,
            "UPDATE memories SET importance = importance + 0.01 WHERE id = 3",
            &[],
        )
    });
    assert!(
        inf.fallos
            .iter()
            .any(|f| f.detalle.contains("tabla memories")),
        "{inf:?}"
    );
}

#[test]
fn detecta_en_la_base_real_un_vector_distinto_en_un_bit() {
    let inf = comparar_tras(|a| {
        let mut v = a
            .conexion
            .preparar("SELECT embedding FROM memory_vectors_trigger WHERE memory_id = 5")
            .unwrap()
            .una(&[], |f| f.bytes(0).map(<[u8]>::to_vec))
            .unwrap()
            .unwrap();
        v[0] ^= 1;
        sql(
            a,
            "UPDATE memory_vectors_trigger SET embedding = ?1 WHERE memory_id = 5",
            &[&v.as_slice()],
        );
    });
    assert!(
        inf.fallos
            .iter()
            .any(|f| f.detalle.contains("vector trigger del id 5")),
        "{inf:?}"
    );
    assert_eq!(inf.fallos.len(), 1, "solo ese vector: {inf:?}");
}

#[test]
fn detecta_en_la_base_real_un_orden_distinto_de_filas() {
    // Dos filas de `memory_entities` intercambian su rowid: mismo contenido, otro orden.
    let inf = comparar_tras(|a| {
        sql(
            a,
            "UPDATE memory_entities SET rowid = -1 WHERE rowid = 1",
            &[],
        );
        sql(
            a,
            "UPDATE memory_entities SET rowid = 1 WHERE rowid = 2",
            &[],
        );
        sql(
            a,
            "UPDATE memory_entities SET rowid = 2 WHERE rowid = -1",
            &[],
        );
    });
    assert!(
        inf.fallos
            .iter()
            .any(|f| f.detalle.contains("tabla memory_entities")),
        "{inf:?}"
    );
}

#[test]
fn detecta_en_la_base_real_un_vector_que_falta_y_no_es_un_huerfano_de_node() {
    let inf = comparar_tras(|a| {
        sql(
            a,
            "DELETE FROM memory_vectors_trigger WHERE memory_id = 5",
            &[],
        )
    });
    assert!(
        inf.fallos
            .iter()
            .any(|f| f.detalle.contains("vector trigger del id 5")),
        "{inf:?}"
    );
    // Los huérfanos que SÍ registró Node (12 y 13 en lesson) siguen amparados por DA-3.
    assert!(
        inf.amparos
            .iter()
            .any(|a| a.divergencia == Divergencia::Da3),
        "{inf:?}"
    );
    let inf = comparar_tras(|a| {
        sql(
            a,
            "DELETE FROM memory_vectors_lesson WHERE memory_id = 4",
            &[],
        )
    });
    assert!(
        inf.fallos
            .iter()
            .any(|f| f.detalle.contains("vector lesson del id 4")),
        "{inf:?}"
    );
}

#[test]
fn detecta_en_la_base_real_un_cambio_de_esquema() {
    let inf = comparar_tras(|a| sql(a, "CREATE INDEX idx_arnes_extra ON memories(topic)", &[]));
    assert!(inf.fallos.iter().any(|f| f.donde == "esquema"), "{inf:?}");
}

// ── Operaciones sin implementar y enchufe ─────────────────────────────────────────────────

#[test]
fn un_guion_con_operaciones_sin_implementar_falla_en_voz_alta() {
    let r = referencia();
    let mut con_guion = 0;
    for caso in r.casos().unwrap() {
        if caso.guion.pasos.is_empty() {
            continue;
        }
        con_guion += 1;
        match reproducir(&caso, &Registro::vacio()) {
            Err(ErrorArnes::SinImplementar {
                paso, op, todas, ..
            }) => {
                assert_eq!(
                    paso, 1,
                    "{}: la primera operación es la que falta",
                    caso.nombre
                );
                assert_eq!(op, caso.guion.pasos[0].op);
                assert_eq!(
                    todas.iter().map(String::as_str).collect::<Vec<_>>(),
                    caso.guion.operaciones(),
                    "{}: con el registro vacío faltan todas",
                    caso.nombre
                );
                let texto = ErrorArnes::SinImplementar {
                    caso: caso.nombre.clone(),
                    paso,
                    op,
                    todas,
                }
                .to_string();
                assert!(
                    texto.contains("operación sin implementar en Rust"),
                    "{texto}"
                );
            }
            otro => panic!(
                "{}: debía fallar por operación sin implementar y dio {otro:?}",
                caso.nombre
            ),
        }
    }
    assert!(
        con_guion >= 6,
        "el fichero de referencia trae guiones con operaciones"
    );
}

#[test]
fn toda_operacion_de_los_guiones_esta_en_el_vocabulario_de_node() {
    let r = referencia();
    let vocabulario: BTreeSet<String> = r.operaciones().unwrap().into_iter().collect();
    for caso in r.casos().unwrap() {
        for op in caso.guion.operaciones() {
            assert!(
                vocabulario.contains(op),
                "{}: «{op}» no está en el vocabulario de Node",
                caso.nombre
            );
        }
    }
}

#[test]
fn las_referencias_de_node_son_coherentes_con_su_guion() {
    // Cada guion trae su reloj explícito y estrictamente creciente, y las bases referenciadas existen.
    let r = referencia();
    for caso in r.casos().unwrap() {
        let mut anterior = i64::MIN;
        for p in &caso.guion.pasos {
            let reloj = p
                .reloj
                .unwrap_or_else(|| panic!("{}: paso sin reloj", caso.nombre));
            assert!(reloj > anterior, "{}: reloj no creciente", caso.nombre);
            anterior = reloj;
        }
        caso.estado_inicial().unwrap();
    }
}

/// Operación de prueba (NO está en el registro del almacén): lee una memoria por id con las
/// columnas de `getMemoryById` de Node. Prueba que enchufar una operación basta para que el
/// jugador la ejecute y el comparador la compare con lo que guardó Node.
fn por_id_ligera(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    const SQL: &str = "SELECT id, project_scope, sector, topic, trigger, lesson, evidence, source_path, content_hash, type, created_at, updated_at, superseded_by, superseded_at, supersede_reason FROM memories WHERE id = ?1";
    let id = args
        .campo("id")
        .and_then(Json::como_numero)
        .ok_or_else(|| ErrorOperacion::con_mensaje("falta id"))? as i64;
    let fila = a
        .conexion
        .preparar(SQL)
        .and_then(|mut s| {
            s.una(&[&id], |f| {
                let mut o = crate::json::Objeto::new();
                for i in 0..f.columnas() {
                    let v = match f.valor(i)? {
                        crate::almacen::sqlite::Valor::Nulo => Json::Nulo,
                        crate::almacen::sqlite::Valor::Entero(n) => Json::Numero(n as f64),
                        crate::almacen::sqlite::Valor::Real(x) => Json::Numero(x),
                        crate::almacen::sqlite::Valor::Texto(t) => Json::Texto(t),
                        crate::almacen::sqlite::Valor::Bytes(_) => Json::Nulo,
                    };
                    o.insertar(f.nombre(i)?, v);
                }
                Ok(Json::Objeto(o))
            })
        })
        .map_err(|e| ErrorOperacion::con_mensaje(e.to_string()))?;
    Ok(fila.unwrap_or(Json::Nulo))
}

/// Un caso de UN paso (`por_id_ligera` del id 2) construido con lo REAL que dejó Node en el caso
/// `memorias`: el mismo resultado, la misma base.
fn caso_de_un_paso(r: &Referencia) -> Caso {
    let memorias = r.caso("memorias").unwrap();
    let idx = memorias
        .guion
        .pasos
        .iter()
        .position(|p| p.op == "por_id_ligera")
        .unwrap();
    let mut paso = memorias.guion.pasos[idx].clone();
    paso.reloj = Some(super::guion::RELOJ_INICIAL + 1000);
    let guion = Guion {
        nombre: "un_paso".into(),
        pasos: vec![paso],
    };
    Caso {
        nombre: "un_paso".into(),
        base: memorias.base.clone(),
        guion,
        pasos: vec![PasoReferencia {
            resultado: memorias.pasos[idx].resultado.clone(),
            delta: j("{}"),
            filas: None,
        }],
    }
}

#[test]
fn una_operacion_registrada_se_ejecuta_y_su_resultado_se_compara_con_el_de_node() {
    let r = referencia();
    let registro = Registro::vacio().con("por_id_ligera", por_id_ligera);
    let caso = caso_de_un_paso(&r);
    assert_eq!(
        caso.pasos[0]
            .resultado
            .campo("id")
            .and_then(Json::como_numero),
        Some(2.0)
    );
    let informe = reproducir(&caso, &registro).unwrap();
    assert!(informe.cuadra(), "{:#?}", informe.fallos());
    assert_eq!(informe.pasos.len(), 1);
    assert!(informe.pasos[0].fallos.is_empty() && informe.pasos[0].amparos.is_empty());
    // Los huérfanos del sembrado siguen en arrastre desde la base, sin repetirse como amparo nuevo.
    assert!(informe.pasos[0].arrastradas >= 2);

    // Si lo guardado por Node difiere en un solo campo, es un fallo del paso 1.
    let mut mal = caso.clone();
    if let Json::Objeto(o) = &mut mal.pasos[0].resultado {
        o.insertar("topic", Json::Texto("otro".into()));
    }
    let informe = reproducir(&mal, &registro).unwrap();
    assert!(!informe.cuadra());
    assert!(
        informe.fallos()[0].contains("paso 1 (por_id_ligera) resultado"),
        "{:?}",
        informe.fallos()
    );

    // Y un error de la operación se registra como lo hace Node.
    fn rota(_: &mut Almacen, _: &Json, _: i64) -> Result<Json, ErrorOperacion> {
        Err(ErrorOperacion::con_mensaje("no puedo"))
    }
    let registro_roto = Registro::vacio().con("por_id_ligera", rota);
    let informe = reproducir(&caso, &registro_roto).unwrap();
    assert!(!informe.cuadra() && informe.fallos()[0].contains("resultado"));
}

#[test]
fn el_vector_de_un_argumento_es_el_de_su_semilla() {
    let v = super::operaciones::vector_de_arg(&j(r#"{"vs":[7,1024]}"#)).unwrap();
    assert_eq!(v.len(), 1024);
    let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
    assert_eq!(bytes, bytes_de_semilla(7, 1024));
    assert!(super::operaciones::vector_de_arg(&j(r#"[1,2]"#)).is_err());
}

// ── Guiones de paridad con operaciones reales (primera mitad del paso 7) ──────────────────

/// Reproduce un caso de la referencia con el registro REAL del almacén.
fn reproducir_real(nombre: &str) -> super::jugador::Informe {
    let caso = referencia().caso(nombre).unwrap();
    reproducir(&caso, &registro_del_almacen()).unwrap()
}

#[test]
fn el_guion_memorias_se_reproduce_sin_diferencias_no_catalogadas() {
    // `cobertura_leccion` cuenta las filas de `memories_lesson_vec`: Node incluye los vectores de
    // lesson huérfanos que deja su `deleteMemory` (F-1: las memorias 12, 13 y 41 del guion) y Rust
    // no tiene ninguno. Es DA-3 vista en el resultado de una operación que cuenta (alcance
    // ampliado por el dueño el 29/11/2026): debe quedar amparada y NADA más.
    let informe = reproducir_real("memorias");
    assert!(informe.cuadra(), "{:#?}", informe.fallos());
    let amparo = informe
        .pasos
        .iter()
        .find(|p| p.op == "cobertura_leccion")
        .map(|p| {
            p.amparos
                .iter()
                .any(|a| a.divergencia == Divergencia::Da3 && a.donde == "resultado")
        });
    assert_eq!(
        amparo,
        Some(true),
        "el recuento de cobertura debe estar amparado por DA-3"
    );
}

#[test]
fn el_guion_pendientes_handoff_se_reproduce_sin_diferencias_no_catalogadas() {
    let informe = reproducir_real("pendientes_handoff");
    assert!(informe.cuadra(), "{:#?}", informe.fallos());
}

/// Divergencias del catálogo que amparan algo en un caso.
fn amparos_de(nombre: &str) -> BTreeSet<Divergencia> {
    let informe = reproducir_real(nombre);
    assert!(informe.cuadra(), "{nombre}: {:#?}", informe.fallos());
    informe.divergencias()
}

#[test]
fn da5_los_vectores_invalidos_se_rechazan_con_error_tipado_y_sin_tocar_nada() {
    let amparos = amparos_de("vector_invalido");
    assert!(amparos.contains(&Divergencia::Da5), "{amparos:?}");
}

#[test]
fn da6_cambiar_el_vector_de_una_memoria_sin_vector_lo_crea() {
    let amparos = amparos_de("cambio_sin_vector");
    assert!(amparos.contains(&Divergencia::Da6), "{amparos:?}");
}

#[test]
fn da3_la_baja_borra_el_vector_de_lesson_que_node_deja_huerfano() {
    let amparos = amparos_de("baja_con_cascada");
    assert!(amparos.contains(&Divergencia::Da3), "{amparos:?}");
}

#[test]
fn el_guion_despertares_se_reproduce_sin_diferencias_no_catalogadas() {
    amparos_de("despertares");
}

// ── Guiones de paridad con operaciones reales (segunda mitad del paso 7) ─────────────────

#[test]
fn el_guion_uso_se_reproduce_sin_diferencias_no_catalogadas() {
    amparos_de("uso");
}

#[test]
fn el_guion_estadisticas_se_reproduce_sin_diferencias_no_catalogadas() {
    amparos_de("estadisticas");
}

#[test]
fn el_guion_sesiones_experimentos_se_reproduce_sin_diferencias_no_catalogadas() {
    amparos_de("sesiones_experimentos");
}

#[test]
fn el_guion_sesiones_reparar_se_reproduce_sin_diferencias_no_catalogadas() {
    amparos_de("sesiones_reparar");
}

#[test]
fn el_guion_colmena_se_reproduce_sin_diferencias_no_catalogadas() {
    amparos_de("colmena");
}

// ── Guiones de paridad del grafo y del ciclo de vida (primera mitad del paso 8) ──────────

/// Los amparos que llevan TODOS los guiones sobre estas bases, sin que sean de la operación que se
/// prueba: MIG-2 (la base inicial pasa del esquema 1 al 2) y DA-3 (las dos bajas del sembrado dejan
/// vectores de lesson huérfanos en Node).
fn amparos_de_base() -> BTreeSet<Divergencia> {
    BTreeSet::from([
        Divergencia::Mig2,
        Divergencia::Mig3,
        Divergencia::Mig4,
        Divergencia::Mig5,
        Divergencia::Da3,
    ])
}

/// Divergencias que amparan algo en un caso, SIN las de la base (ver [`amparos_de_base`]).
fn amparos_propios(nombre: &str) -> BTreeSet<Divergencia> {
    let base = amparos_de_base();
    amparos_de(nombre)
        .into_iter()
        .filter(|d| !base.contains(d))
        .collect()
}

#[test]
fn el_guion_grafo_se_reproduce_sin_diferencias_no_catalogadas() {
    assert!(amparos_propios("grafo").is_empty());
}

#[test]
fn el_guion_grafo_semantico_se_reproduce_sin_diferencias_no_catalogadas() {
    assert!(amparos_propios("grafo_semantico").is_empty());
}

// El PMI usa el logaritmo de fdlibm adoptado (`ln_como_js`, decisión del dueño del 29/11/2026): da los
// mismos bits que `Math.log` de V8, y este guion compara el PMI de `memory_edges` al bit.
#[test]
fn el_guion_grafo_pmi_se_reproduce_sin_diferencias_no_catalogadas() {
    // Es el que compara el logaritmo del PMI de `memory_edges` y la rama PMI de los vecinos.
    assert!(amparos_propios("grafo_pmi").is_empty());
}

// DA-2 (29/11/2026): la diferencia de las similitudes de las hermanas no se tolera con una cota; se
// DEMUESTRA emulando el redondeo de `vec_to_json` (da2.rs), también con vectores sin normalizar.
#[test]
fn el_guion_ciclo_vida_se_reproduce_sin_diferencias_no_catalogadas() {
    let amparos = amparos_propios("ciclo_vida");
    assert!(
        amparos.is_subset(&BTreeSet::from([Divergencia::Da2])),
        "{amparos:?}"
    );
}

#[test]
fn el_guion_ciclo_cadenas_se_reproduce_sin_diferencias_no_catalogadas() {
    let amparos = amparos_propios("ciclo_cadenas");
    // DA-8a: las contradicciones con supersedidas por medio traen pares vivos que Node perdía.
    assert!(
        amparos.is_subset(&BTreeSet::from([Divergencia::Da2, Divergencia::Da8a])),
        "{amparos:?}"
    );
    let informe = reproducir_real("ciclo_cadenas");
    for paso in &informe.pasos {
        if paso
            .amparos
            .iter()
            .any(|a| a.divergencia == Divergencia::Da8a)
        {
            assert_eq!(paso.op, "contradicciones", "paso {}", paso.numero);
        }
    }
}

#[test]
fn da8a_en_las_contradicciones_exige_subsecuencia_exacta_y_total_coherente() {
    let par = |id: i64, s: f64| {
        j(&format!(
            r#"{{"topic":"t","similarity":{s},"older":{{"id":{id}}},"newer":{{"id":{}}}}}"#,
            id + 100
        ))
    };
    let res = |pares: &[Json], total: u32| {
        let mut o = crate::json::Objeto::new();
        o.insertar("pairs", Json::Lista(pares.to_vec()));
        let mut s = crate::json::Objeto::new();
        s.insertar("total_scanned", Json::Numero(9.0));
        s.insertar("topics_with_multiple", Json::Numero(2.0));
        s.insertar("similarity_threshold", Json::Numero(0.85));
        s.insertar("total_pairs_detected", Json::Numero(f64::from(total)));
        o.insertar("stats", Json::Objeto(s));
        Json::Objeto(o)
    };
    let (a, b, c) = (par(1, 0.99), par(2, 0.95), par(3, 0.9));
    let node = res(&[a.clone(), c.clone()], 2);
    assert!(contradicciones_con_pares_de_mas(
        &node,
        &res(&[a.clone(), b.clone(), c.clone()], 3)
    ));
    // Sin crecimiento, con más pares de los que crece el total, con un par de Node ausente que no es
    // un desplazado por el recorte, o con otro orden: no.
    assert!(!contradicciones_con_pares_de_mas(&node, &node));
    assert!(!contradicciones_con_pares_de_mas(
        &node,
        &res(&[a.clone(), b.clone(), c.clone()], 2)
    ));
    assert!(!contradicciones_con_pares_de_mas(
        &node,
        &res(&[b.clone(), c.clone()], 3)
    ));
    // Las listas iguales y el total mayor sí: los nuevos quedaron más abajo del recorte.
    assert!(contradicciones_con_pares_de_mas(
        &node,
        &res(&[a.clone(), c.clone()], 5)
    ));
    assert!(!contradicciones_con_pares_de_mas(
        &node,
        &res(&[c.clone(), a.clone(), b.clone()], 3)
    ));
    // Un extra por debajo del umbral de las estadísticas: no.
    let bajo = par(4, 0.5);
    assert!(!contradicciones_con_pares_de_mas(
        &node,
        &res(&[a, bajo, c], 3)
    ));
}

#[test]
fn la_reflexion_con_todas_las_candidatas_con_vector_es_identica_a_node_sin_amparo() {
    let informe = reproducir_real("reflexion_con_vectores");
    assert!(informe.cuadra(), "{:#?}", informe.fallos());
    // Lo que debe quedar sin amparo ni fallo son los pasos de la reflexión (los amparos de la base
    // inicial y de las bajas, MIG-2 y DA-3, son de otras cosas).
    let reflexiones: Vec<_> = informe
        .pasos
        .iter()
        .filter(|p| p.op == "reflexion")
        .collect();
    assert_eq!(reflexiones.len(), 6);
    for paso in reflexiones {
        assert!(
            paso.amparos.is_empty() && paso.fallos.is_empty(),
            "la reflexión sin memorias sin vector debe ser idéntica a Node: {paso:?}"
        );
    }
}

#[test]
fn la_reflexion_con_memorias_sin_vector_solo_la_ampara_da12() {
    let informe = reproducir_real("reflexion_sin_vector");
    assert!(informe.cuadra(), "{:#?}", informe.fallos());
    let propios: BTreeSet<Divergencia> = informe
        .divergencias()
        .difference(&amparos_de_base())
        .copied()
        .collect();
    assert_eq!(propios, BTreeSet::from([Divergencia::Da12]));
    // Los dos pasos del guion (Node falla en los dos) están amparados.
    let amparados = informe
        .pasos
        .iter()
        .filter(|p| p.amparos.iter().any(|a| a.divergencia == Divergencia::Da12))
        .count();
    assert_eq!(amparados, 2);
}

#[test]
fn da1_los_empates_de_distancia_salen_por_id_ascendente() {
    let amparos = amparos_de("da1_empates");
    assert!(amparos.contains(&Divergencia::Da1), "{amparos:?}");
}

// DA-1 aguas abajo (29/11/2026), hoy visto a través de DA-8a (5.1.0). Con `max_per_node = 1`
// (`k = 2`) el nodo 19 ve a sí mismo y UNO de los dos vectores idénticos 10 y 11 (10 supersedida por
// 11). Antes Rust se quedaba con el menor id (10, que el filtrado posterior descartaba) y escribía 23
// aristas frente a las 24 de Node (el empate de DA-1). Ahora las supersedidas se descartan ANTES del
// corte (DA-8a): el nodo 19 ve a 11 y las dos tablas tienen las mismas 24 parejas, pero la pareja
// (11, 19) se escribe al recorrer el nodo 11 y no el 19, así que cambia el orden de inserción. La
// regla de `da1.rs` lo ampara solo si algún nodo escribe de verdad una lista distinta a la del corte
// de Node y las filas son las mismas.
#[test]
fn da8a_en_el_guion_da1_corte_de_k_solo_cambia_el_orden_de_insercion() {
    let informe = reproducir_real("da1_corte_de_k");
    assert!(informe.cuadra(), "{:#?}", informe.fallos());
    let propios: BTreeSet<Divergencia> = informe
        .divergencias()
        .difference(&amparos_de_base())
        .copied()
        .collect();
    assert_eq!(propios, BTreeSet::from([Divergencia::Da8a]));
    // El resultado ya coincide (24 y 24); solo el estado (la tabla) está amparado.
    let paso = &informe.pasos[0];
    assert_eq!(
        paso.amparos
            .iter()
            .filter(|a| a.divergencia == Divergencia::Da8a)
            .map(|a| a.donde)
            .collect::<Vec<_>>(),
        ["estado"]
    );
}

#[test]
fn da2_las_similitudes_escritas_en_las_hermanas_usan_el_f32_exacto() {
    let amparos = amparos_de("da2_similitudes");
    assert!(amparos.contains(&Divergencia::Da2), "{amparos:?}");
}

#[test]
fn da4_el_forget_en_cascada_es_atomico() {
    let amparos = amparos_de("da4_cascada");
    assert!(amparos.contains(&Divergencia::Da4), "{amparos:?}");
}

#[test]
fn da4_el_retejido_de_las_aristas_semanticas_es_atomico() {
    let amparos = amparos_de("da4_retejido");
    assert!(amparos.contains(&Divergencia::Da4), "{amparos:?}");
}

// ── Recuperación (paso 8b) ────────────────────────────────────────────────────────────────

/// Operaciones de recuperación de un caso: ninguna puede llevar amparo. Las únicas divergencias que
/// afectan a la recuperación son DA-1 (orden de empates, solo en `vecinos`) y DA-3 (los huérfanos de
/// lesson, solo en lo que cuenta lesson); `recall`, duplicados, obsoletas, léxico, topics y puentes
/// deben coincidir EXACTAMENTE con Node, bit a bit en distancias y similitudes (`1 - distancia`, sin
/// pasar por `vec_to_json`: no hay DA-2).
const OPS_DE_RECUPERACION: [&str; 6] = [
    "recall",
    "topics_distintos",
    "candidatos_similares",
    "hermanas_obsoletas",
    "rango_lexico",
    "puentes",
];

fn comprobar_recuperacion_exacta(nombre: &str) {
    let informe = reproducir_real(nombre);
    assert!(informe.cuadra(), "{:#?}", informe.fallos());
    let mut comprobados = 0;
    for paso in &informe.pasos {
        if OPS_DE_RECUPERACION.contains(&paso.op.as_str()) {
            assert!(
                paso.amparos.is_empty(),
                "paso {} ({}) no debe necesitar amparo: {:?}",
                paso.numero,
                paso.op,
                paso.amparos
            );
            comprobados += 1;
        }
    }
    assert!(comprobados > 0, "el caso {nombre} no compara recuperación");
}

#[test]
fn el_guion_consultas_se_reproduce_sin_diferencias_no_catalogadas() {
    comprobar_recuperacion_exacta("consultas");
    // Los `vecinos` del guion (con empates 21/22 y 32/33) solo pueden estar amparados por DA-1.
    let amparos = amparos_propios("consultas");
    assert!(
        amparos.is_subset(&BTreeSet::from([Divergencia::Da1])),
        "{amparos:?}"
    );
}

// Las tres fuentes de los puentes (hermana, PMI y entidad), su precedencia sobre un mismo par y los
// puentes hacia fuera, con aristas PMI reales: idénticos a Node, con el logaritmo de fdlibm del IDF.
#[test]
fn el_guion_consultas_puentes_se_reproduce_sin_diferencias_no_catalogadas() {
    comprobar_recuperacion_exacta("consultas_puentes");
    let amparos = amparos_propios("consultas_puentes");
    assert!(
        amparos.is_subset(&BTreeSet::from([Divergencia::Da2])),
        "{amparos:?}"
    );
}

// F-9 reproducido a propósito: con 60 vectores y un pool de 50 (recall con filtros), los más lejanos
// no llegan a los filtros aunque los cumplan. Rust pide el mismo `k` y filtra después, como Node; las
// pruebas de `recuperacion` demuestran la pérdida con una base propia y el guion la compara con Node.
#[test]
fn el_guion_consultas_pool_reproduce_la_perdida_del_pool_de_node() {
    comprobar_recuperacion_exacta("consultas_pool");
}

// DA-3 en los vecinos de lesson: Node no une con `memories` y cuenta entre sus `k` los vectores
// huérfanos que deja su `deleteMemory` (F-1); Rust no los tiene. La prueba DEMUESTRA que esa es la
// única diferencia: quitando de la lista de Node los ids que Node tiene registrados como huérfanos,
// lo que queda es EXACTAMENTE el principio de la lista de Rust (mismos ids, mismos bits), y Rust
// completa los `k` con los siguientes vecinos que Node dejó fuera.
#[test]
fn da3_los_vecinos_de_leccion_solo_difieren_en_los_huerfanos_de_node() {
    let caso = referencia().caso("da3_vecinos_leccion").unwrap();
    let huerfanos = &caso.estado_inicial().unwrap().huerfanos[indice(Espacio::Lesson)];
    assert!(
        !huerfanos.is_empty(),
        "la base de partida debe traer huérfanos de lesson"
    );
    let node = caso.pasos[0].resultado.como_lista().unwrap().to_vec();
    let mut montaje = montar(&caso.base).unwrap();
    let op = registro_del_almacen().obtener("vecinos").unwrap();
    let rust = op(&mut montaje.almacen, &caso.guion.pasos[0].args, 0).unwrap();
    let rust = rust.como_lista().unwrap().to_vec();
    let id_de = |v: &Json| v.como_lista().unwrap()[0].como_numero().unwrap() as i64;
    let node_sin_huerfanos: Vec<Json> = node
        .iter()
        .filter(|v| !huerfanos.contains(&id_de(v)))
        .cloned()
        .collect();
    assert!(
        node_sin_huerfanos.len() < node.len(),
        "el guion debe dejar entrar un huérfano entre los k de Node"
    );
    assert_eq!(rust.len(), node.len(), "Rust completa los k");
    assert_eq!(node_sin_huerfanos, rust[..node_sin_huerfanos.len()]);
}

// La misma diferencia vista por el comparador estricto: DA-3 ampara (alcance ampliado por el dueño
// el 29/11/2026) los vecinos de lesson solo si la lista de Node sin sus huérfanos registrados es
// prefijo exacto de la de Rust.
#[test]
fn da3_los_vecinos_de_leccion_cuadran_con_el_comparador_estricto() {
    let informe = reproducir_real("da3_vecinos_leccion");
    assert!(informe.cuadra(), "{:#?}", informe.fallos());
}

/// Paso de `vecinos` sobre `espacio` con huérfanos de lesson `100` y `101` registrados en Node.
fn paso_vecinos(espacio: &str, node: &str, rust: &str) -> InformePaso {
    let nodo = node_con_huerfanos(2);
    let mut c = Comparador::nuevo();
    c.inicial(&nodo, &estado());
    paso(
        &mut c,
        "vecinos",
        &j(&format!(r#"{{"espacio":"{espacio}"}}"#)),
        &j(node),
        &j(rust),
        &nodo,
        &estado(),
    )
}

fn amparo_de_resultado(inf: &InformePaso) -> bool {
    inf.amparos
        .iter()
        .any(|a| a.divergencia == Divergencia::Da3 && a.donde == "resultado")
}

#[test]
fn da3_ampara_los_vecinos_de_leccion_con_el_huerfano_fuera_y_prefijo_exacto() {
    // Node: 1, huérfano 100, 2; Rust: 1, 2 y el siguiente vecino que Node dejó fuera (3).
    let inf = paso_vecinos(
        "lesson",
        "[[1,10],[100,11],[2,12]]",
        "[[1,10],[2,12],[3,13]]",
    );
    assert!(amparo_de_resultado(&inf), "{inf:?}");
    assert!(inf.fallos.is_empty(), "{inf:?}");
}

#[test]
fn da3_no_ampara_vecinos_de_leccion_con_un_id_no_huerfano_un_bit_o_un_orden_distintos() {
    for (caso, rust) in [
        ("id que sobra (no huérfano)", "[[1,10],[7,11],[2,12]]"),
        ("bit distinto", "[[1,10],[2,13],[3,14]]"),
        ("orden distinto", "[[2,12],[1,10],[3,13]]"),
        ("falta un no huérfano", "[[1,10],[3,13]]"),
        (
            "Rust devuelve más que Node",
            "[[1,10],[2,12],[3,13],[4,14]]",
        ),
    ] {
        let inf = paso_vecinos("lesson", "[[1,10],[100,11],[2,12]]", rust);
        assert!(!amparo_de_resultado(&inf), "{caso}: {inf:?}");
        assert!(!inf.cuadra(), "{caso}: {inf:?}");
    }
}

#[test]
fn da3_no_ampara_vecinos_sin_huerfano_en_la_lista_ni_en_el_espacio_trigger() {
    // Sin ningún huérfano en la lista de Node, la diferencia no es de DA-3.
    let inf = paso_vecinos("lesson", "[[1,10],[2,12]]", "[[1,10],[3,13]]");
    assert!(!inf.cuadra(), "{inf:?}");
    // El mismo patrón en el espacio trigger no está amparado.
    let inf = paso_vecinos(
        "trigger",
        "[[1,10],[100,11],[2,12]]",
        "[[1,10],[2,12],[3,13]]",
    );
    assert!(!amparo_de_resultado(&inf), "{inf:?}");
}

#[test]
fn las_operaciones_de_recuperacion_estan_registradas() {
    let registro = registro_del_almacen();
    for op in OPS_DE_RECUPERACION {
        assert!(registro.obtener(op).is_some(), "falta {op}");
    }
}

// ── DA-12 (reflexión solo con vector): solo bajo sus condiciones exactas ─────────

/// Un paso de `reflexion` con el contexto que da el jugador.
fn paso_de_reflexion(res_node: &Json, res_rust: &Json, activas_sin_vector: bool) -> InformePaso {
    let mut c = comparador_en_marcha();
    let args = j("{}");
    let ctx = Contexto {
        numero: 1,
        op: "reflexion",
        args: &args,
        activas_sin_vector,
        da2: None,
        da1: None,
    };
    c.paso(&ctx, res_node, res_rust, &estado(), &estado())
}

#[test]
fn da12_solo_se_acepta_con_el_error_exacto_y_una_activa_sin_vector() {
    let fallo_de_node = error(MENSAJE_SIN_VECTOR);
    let resultado = j(r#"{"clusters":[],"stats":{"total_candidates":0}}"#);

    // Todas las condiciones: amparo.
    let inf = paso_de_reflexion(&fallo_de_node, &resultado, true);
    assert!(inf.cuadra(), "{inf:?}");
    assert_eq!(divergencias(&inf), BTreeSet::from([Divergencia::Da12]));

    // Sin ninguna memoria activa sin vector, el fallo de Node no tiene explicación: fallo.
    assert!(!paso_de_reflexion(&fallo_de_node, &resultado, false).cuadra());
    // Otro error de Node: fallo.
    let otro = error("no such table: memories");
    assert!(!paso_de_reflexion(&otro, &resultado, true).cuadra());
    // Una variante del mensaje que no es el exacto: fallo.
    let casi = error("Query vector on the embedding column is invalid");
    assert!(!paso_de_reflexion(&casi, &resultado, true).cuadra());
    // Rust también falla, pero con otro error: no es lo que propone la divergencia.
    assert!(!paso_de_reflexion(&fallo_de_node, &otro, true).cuadra());
    // Si fallan los dos con EL MISMO error no hay diferencia que amparar: cuadra sin amparo.
    let inf = paso_de_reflexion(&fallo_de_node, &fallo_de_node, true);
    assert!(inf.es_exacto(), "{inf:?}");
}

#[test]
fn da12_no_ampara_otra_operacion_ni_una_diferencia_de_resultado() {
    let fallo_de_node = error(MENSAJE_SIN_VECTOR);
    let resultado = j(r#"{"clusters":[]}"#);
    let mut c = comparador_en_marcha();
    let args = j("{}");
    let ctx = Contexto {
        numero: 1,
        op: "contradicciones",
        args: &args,
        activas_sin_vector: true,
        da2: None,
        da1: None,
    };
    let inf = c.paso(&ctx, &fallo_de_node, &resultado, &estado(), &estado());
    assert!(!inf.cuadra(), "otra operación no puede ampararse: {inf:?}");

    // Si Node NO falla y los resultados difieren, DA-12 no entra.
    let inf = paso_de_reflexion(&j(r#"{"clusters":[1]}"#), &resultado, true);
    assert!(!inf.cuadra(), "{inf:?}");
}

// ── DA-2 demostrada por emulación, sin cota ───────────────────────────────────────────────

fn hermanas(sim: f64) -> Json {
    let mut o = crate::json::Objeto::new();
    o.insertar("memory_id_a", Json::Numero(3.0));
    o.insertar("similarity", Json::Numero(sim));
    Json::Objeto(o)
}

/// Un paso de `hermanas_enlazar` con la emulación que daría el jugador.
fn paso_de_hermanas(
    c: &mut Comparador,
    node: (&Json, &Estado),
    rust: (&Json, &Estado),
    da2: &EmulacionDa2,
) -> InformePaso {
    let args = j("{}");
    let ctx = Contexto {
        numero: 1,
        op: "hermanas_enlazar",
        args: &args,
        activas_sin_vector: false,
        da2: Some(da2),
        da1: None,
    };
    c.paso(&ctx, node.0, rust.0, node.1, rust.1)
}

fn estado_con_hermanas(huella: &str) -> Estado {
    let mut e = estado();
    e.tablas
        .insert("memory_sibling_edges".into(), (1, huella.into()));
    e
}

#[test]
fn da2_ampara_la_similitud_que_es_exactamente_la_emulada_y_nada_mas() {
    let emulada = 11.409_487_503_870_022_f64;
    let rust_json = hermanas(11.409_484_349_866_503);
    let em = EmulacionDa2 {
        similitud: Some(emulada),
        hermanas: Some((1, "nueva".into())),
    };
    let mut c = comparador_en_marcha();
    let inf = paso_de_hermanas(
        &mut c,
        (&hermanas(emulada), &estado_con_hermanas("nueva")),
        (&rust_json, &estado_con_hermanas("vieja")),
        &em,
    );
    assert!(inf.cuadra(), "{inf:?}");
    assert_eq!(divergencias(&inf), BTreeSet::from([Divergencia::Da2]));
    assert_eq!(inf.amparos.len(), 2, "resultado y estado: {inf:?}");

    // Una similitud alterada en 1e-7 respecto a la emulada FALLA (con la cota de 1e-6 pasaba).
    let mut c = comparador_en_marcha();
    let inf = paso_de_hermanas(
        &mut c,
        (&hermanas(emulada + 1e-7), &estado_con_hermanas("nueva")),
        (&rust_json, &estado_con_hermanas("vieja")),
        &em,
    );
    assert!(!inf.cuadra(), "{inf:?}");
    assert!(inf.fallos.iter().any(|f| f.donde == "resultado"));

    // Un bit de diferencia (el siguiente `f64`) también falla.
    let mut c = comparador_en_marcha();
    let un_bit = f64::from_bits(emulada.to_bits() + 1);
    let inf = paso_de_hermanas(
        &mut c,
        (&hermanas(un_bit), &estado_con_hermanas("nueva")),
        (&rust_json, &estado_con_hermanas("vieja")),
        &em,
    );
    assert!(!inf.cuadra(), "{inf:?}");
}

#[test]
fn da2_falla_si_la_huella_de_node_no_es_la_emulada_o_no_hay_emulacion() {
    let emulada = 1.25_f64;
    let rust_json = hermanas(1.250_000_1);
    // La similitud cuadra con la emulación pero la TABLA de Node no es la emulada: fallo de estado.
    let em = EmulacionDa2 {
        similitud: Some(emulada),
        hermanas: Some((1, "emulada".into())),
    };
    let mut c = comparador_en_marcha();
    let inf = paso_de_hermanas(
        &mut c,
        (&hermanas(emulada), &estado_con_hermanas("otra")),
        (&rust_json, &estado_con_hermanas("vieja")),
        &em,
    );
    assert!(inf.fallos.iter().any(|f| f.donde == "estado"), "{inf:?}");
    assert!(inf.fallos.iter().all(|f| f.donde == "estado"), "{inf:?}");

    // Sin emulación (el jugador no la calculó) no hay amparo de ningún tipo.
    let mut c = comparador_en_marcha();
    let inf = paso_de_hermanas(
        &mut c,
        (&hermanas(emulada), &estado_con_hermanas("nueva")),
        (&rust_json, &estado_con_hermanas("vieja")),
        &EmulacionDa2::default(),
    );
    assert_eq!(inf.fallos.len(), 2, "{inf:?}");
}

#[test]
fn da2_vuelve_a_exigir_la_demostracion_aunque_la_tabla_siga_en_arrastre() {
    let emulada = 1.25_f64;
    let rust_json = hermanas(1.250_000_1);
    let em = EmulacionDa2 {
        similitud: Some(emulada),
        hermanas: Some((1, "nueva".into())),
    };
    let mut c = comparador_en_marcha();
    let inf = paso_de_hermanas(
        &mut c,
        (&hermanas(emulada), &estado_con_hermanas("nueva")),
        (&rust_json, &estado_con_hermanas("vieja")),
        &em,
    );
    assert!(inf.cuadra(), "{inf:?}");
    // Mismo estado en el paso siguiente (otra operación): sigue amparada, en arrastre.
    let args = j("{}");
    let ctx = Contexto {
        numero: 2,
        op: "alta",
        args: &args,
        activas_sin_vector: false,
        da2: Some(&em),
        da1: None,
    };
    let r = j("{}");
    let inf = c.paso(
        &ctx,
        &r,
        &r,
        &estado_con_hermanas("nueva"),
        &estado_con_hermanas("vieja"),
    );
    assert!(inf.cuadra() && inf.arrastradas == 1, "{inf:?}");
    // Node cambia la tabla por otra cosa (un segundo error en la misma tabla): ya no cuadra.
    let ctx3 = Contexto { numero: 3, ..ctx };
    let inf = c.paso(
        &ctx3,
        &r,
        &r,
        &estado_con_hermanas("distinta"),
        &estado_con_hermanas("vieja"),
    );
    assert!(!inf.cuadra(), "{inf:?}");
}

#[test]
fn las_aristas_semanticas_ya_no_amparan_ninguna_diferencia_de_similitud_como_da2() {
    // Sus similitudes salen de `1 - distancia` del KNN (sin vec_to_json): cualquier diferencia es
    // un fallo, en el resultado y en la huella de la tabla (antes se amparaba como DA-2).
    let mut c = comparador_en_marcha();
    let mut node = estado();
    node.tablas
        .insert("memory_semantic_edges".into(), (3, "n".into()));
    let mut rust = estado();
    rust.tablas
        .insert("memory_semantic_edges".into(), (3, "r".into()));
    let inf = paso(
        &mut c,
        "aristas_semanticas",
        &j("{}"),
        &j(r#"{"edges":3,"sim_range":{"min":0.5,"max":0.6}}"#),
        &j(r#"{"edges":3,"sim_range":{"min":0.5,"max":0.600001}}"#),
        &node,
        &rust,
    );
    assert!(inf.amparos.is_empty(), "{inf:?}");
    assert_eq!(inf.fallos.len(), 2, "{inf:?}");
}

// ── DA-1 aguas abajo: la regla estricta de las filas ─────────────────────────────────────

fn arista(rowid: i64, a: i64, b: i64, sim: f64) -> Arista {
    Arista {
        rowid,
        a: idm(a),
        b: idm(b),
        similitud: sim,
        calculada: 7,
    }
}

/// Evidencia donde (11, 19) es vecino de un empate del corte con similitud 0.5.
fn evidencia(node: Vec<Arista>, rust: Vec<Arista>) -> EvidenciaDa1 {
    EvidenciaDa1 {
        node,
        rust,
        permitidas: [
            ((idm(11), idm(19)), 0.5_f64.to_bits()),
            ((idm(10), idm(19)), 0.5_f64.to_bits()),
        ]
        .into(),
        vivas: [((idm(5), idm(6)), 0.7_f64.to_bits())].into(),
        reordena: false,
    }
}

/// DA-8a: una fila que SOBRA en Rust y es una vecina viva del corte filtrado se ampara y se
/// atribuye a DA-8a; la misma fila en Node no (filtrar antes nunca quita una vecina viva), ni con
/// otra similitud, ni una fila cualquiera.
#[test]
fn da8a_ampara_solo_la_fila_de_mas_de_rust_que_es_vecina_viva() {
    let comunes = vec![arista(1, 1, 2, 0.9)];
    let mut rust = comunes.clone();
    rust.push(arista(2, 5, 6, 0.7));
    let e = evidencia(comunes.clone(), rust.clone());
    assert_eq!(e.filas_equivalentes(), Ok(()));
    assert_eq!(e.divergencia_de_las_filas(), Some(Divergencia::Da8a));
    // Un empate (DA-1) sigue atribuyéndose a DA-1.
    let e = evidencia(
        vec![arista(1, 1, 2, 0.9), arista(2, 11, 19, 0.5)],
        comunes.clone(),
    );
    assert_eq!(e.divergencia_de_las_filas(), Some(Divergencia::Da1));
    // La fila de más en NODE no la explica DA-8a.
    assert!(evidencia(rust.clone(), comunes.clone())
        .filas_equivalentes()
        .is_err());
    // Otra similitud, o una pareja que no es vecina viva de nadie: fallo.
    let mut mala = rust.clone();
    mala[1].similitud = f64::from_bits(0.7_f64.to_bits() + 1);
    assert!(evidencia(comunes.clone(), mala)
        .filas_equivalentes()
        .is_err());
    let mut mala = rust;
    mala[1] = arista(2, 7, 8, 0.7);
    assert!(evidencia(comunes, mala).filas_equivalentes().is_err());
}

/// DA-8a: el orden de inserción de las filas comunes solo puede cambiar si algún nodo escribe una
/// lista distinta a la del corte de Node (`reordena`); sin esa evidencia sigue siendo un fallo.
#[test]
fn da8a_solo_admite_otro_orden_de_las_comunes_con_evidencia_de_reordenado() {
    let dos = vec![arista(1, 1, 2, 0.9), arista(2, 3, 4, 0.8)];
    let invertidas = vec![arista(1, 3, 4, 0.8), arista(2, 1, 2, 0.9)];
    assert!(evidencia(dos.clone(), invertidas.clone())
        .filas_equivalentes()
        .is_err());
    let mut e = evidencia(dos, invertidas);
    e.reordena = true;
    assert_eq!(e.filas_equivalentes(), Ok(()));
    assert_eq!(e.divergencia_de_las_filas(), Some(Divergencia::Da8a));
}

#[test]
fn da1_ampara_la_fila_que_falta_si_es_del_empate_y_el_orden_comun_se_conserva() {
    let comunes = [arista(1, 1, 2, 0.9), arista(2, 3, 4, 0.8)];
    let node = vec![
        comunes[0].clone(),
        arista(2, 11, 19, 0.5),
        arista(3, 3, 4, 0.8),
    ];
    let rust = comunes.to_vec();
    assert_eq!(
        evidencia(node.clone(), rust.clone()).filas_equivalentes(),
        Ok(())
    );
    // Al revés (sobra una en Rust y falta en Node): la misma regla.
    assert_eq!(evidencia(rust, node).filas_equivalentes(), Ok(()));
}

#[test]
fn da1_rechaza_toda_fila_que_no_sea_del_empate_o_cambie_algo_mas() {
    let base = vec![arista(1, 1, 2, 0.9)];
    // Fila de más que no pertenece a ningún empate del corte.
    let mut node = base.clone();
    node.push(arista(2, 5, 6, 0.5));
    assert!(evidencia(node, base.clone()).filas_equivalentes().is_err());
    // Del empate, pero con otra similitud (no es 1 - distancia del grupo): un bit de diferencia.
    let mut node = base.clone();
    node.push(arista(2, 11, 19, f64::from_bits(0.5_f64.to_bits() + 1)));
    assert!(evidencia(node, base.clone()).filas_equivalentes().is_err());
    // Fila común con otra similitud.
    let mut node = base.clone();
    node[0].similitud = 0.900_000_1;
    assert!(evidencia(node, base.clone()).filas_equivalentes().is_err());
    // Fila común con otro last_computed, o dos marcas distintas en la tabla.
    let mut node = base.clone();
    node[0].calculada = 8;
    assert!(evidencia(node, base.clone()).filas_equivalentes().is_err());
    // Las filas comunes en otro orden de inserción no son «solo faltan filas».
    let dos = vec![arista(1, 1, 2, 0.9), arista(2, 3, 4, 0.8)];
    let invertidas = vec![arista(1, 3, 4, 0.8), arista(2, 1, 2, 0.9)];
    assert!(evidencia(dos, invertidas).filas_equivalentes().is_err());
}

#[test]
fn da1_exige_que_el_resultado_sea_consecuencia_exacta_de_las_filas() {
    let rust_filas = vec![arista(1, 1, 2, 0.9)];
    let node_filas = vec![arista(1, 1, 2, 0.9), arista(2, 11, 19, 0.5)];
    let e = evidencia(node_filas, rust_filas);
    let rust = j(r#"{"edges":1,"nodes":34,"sim_range":{"min":0.9,"max":0.9}}"#);
    let node = j(r#"{"edges":2,"nodes":34,"sim_range":{"min":0.5,"max":0.9}}"#);
    assert!(e.resultado_coincide(&node, &rust));
    // Un `edges` que no es el recuento de sus filas, o un rango alterado: no.
    let mal = j(r#"{"edges":3,"nodes":34,"sim_range":{"min":0.5,"max":0.9}}"#);
    assert!(!e.resultado_coincide(&mal, &rust));
    let mal = j(r#"{"edges":2,"nodes":34,"sim_range":{"min":0.5,"max":0.9000001}}"#);
    assert!(!e.resultado_coincide(&mal, &rust));
    // Distinto número de nodos: no.
    let mal = j(r#"{"edges":2,"nodes":35,"sim_range":{"min":0.5,"max":0.9}}"#);
    assert!(!e.resultado_coincide(&mal, &rust));
}

#[test]
fn da1_en_el_comparador_solo_actua_en_aristas_semanticas_y_con_evidencia() {
    let e = evidencia(
        vec![arista(1, 1, 2, 0.9), arista(2, 11, 19, 0.5)],
        vec![arista(1, 1, 2, 0.9)],
    );
    let node_res = j(r#"{"edges":2,"nodes":34,"sim_range":{"min":0.5,"max":0.9}}"#);
    let rust_res = j(r#"{"edges":1,"nodes":34,"sim_range":{"min":0.9,"max":0.9}}"#);
    let mut node = estado();
    node.tablas
        .insert("memory_semantic_edges".into(), (2, "n".into()));
    let mut rust = estado();
    rust.tablas
        .insert("memory_semantic_edges".into(), (1, "r".into()));
    let args = j("{}");
    let paso_con = |op: &'static str, da1: Option<&EvidenciaDa1>| {
        let mut c = comparador_en_marcha();
        let ctx = Contexto {
            numero: 1,
            op,
            args: &args,
            activas_sin_vector: false,
            da2: None,
            da1,
        };
        c.paso(&ctx, &node_res, &rust_res, &node, &rust)
    };
    let inf = paso_con("aristas_semanticas", Some(&e));
    assert!(inf.cuadra(), "{inf:?}");
    assert_eq!(divergencias(&inf), BTreeSet::from([Divergencia::Da1]));
    // Sin evidencia, o en otra operación con la misma evidencia, es un fallo.
    assert!(!paso_con("aristas_semanticas", None).cuadra());
    // En otra operación el resultado distinto no es de DA-1 (la evidencia no manda: sigue siendo
    // de `aristas_semanticas`) aunque la tabla coincida con lo que explicaría la regla.
    let inf = paso_con("vecinos_semanticos", None);
    assert!(!inf.cuadra());
}
