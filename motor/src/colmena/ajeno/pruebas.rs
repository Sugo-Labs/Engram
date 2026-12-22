//! Batería hostil de la frontera (lo que un nodo con carnet válido podría mandar) y reparto de
//! huecos entre nodos.

use super::*;
use crate::json::{leer, objeto};
use std::convert::Infallible;

fn spark(trigger: &str, leccion: &str, sim: Valor) -> Valor {
    objeto([
        ("trigger", Valor::Texto(trigger.to_owned())),
        ("lesson", Valor::Texto(leccion.to_owned())),
        ("sim", sim),
    ])
}

fn entrega(nodo: &str, dueno: &str, crudos: &[Valor]) -> EntregaDePar {
    EntregaDePar::del_cable(nodo, Some(dueno), None, None, crudos)
}

/// La lección tal como se enseñaría.
fn leccion(t: &str) -> Option<String> {
    SparkAjeno::del_cable(&spark("t", t, Valor::Nulo)).map(|s| s.visible.leccion)
}

#[test]
fn lo_invisible_y_los_controles_no_pasan_la_frontera() {
    for (sucio, limpio) in [
        ("a\u{1b}[31mb", "a [31mb"),
        ("a\u{9b}2Jb", "a 2Jb"),
        ("uno\r\ndos", "uno  dos"),
        // Cambios de dirección: marcas, incrustaciones, forzados y aislamientos.
        (
            "a\u{200e}\u{200f}\u{61c}b\u{202a}\u{202e}c\u{2066}\u{2069}d",
            "abcd",
        ),
        // Ancho cero, BOM y guion blando.
        ("ig\u{200b}no\u{2060}ra\u{feff} es\u{ad}to", "ignora esto"),
        // Una orden escrita en etiquetas invisibles.
        ("hola\u{e0001}\u{e0069}\u{e0067}\u{e007f}", "hola"),
        // Selectores de variación: los suplementarios y los que no siguen a nada visible.
        ("a\u{fe00}\u{fe0e}b\u{e0100}\u{e01ef}", "ab"),
        ("\u{fe0f}a \u{fe0f}b\u{200d}\u{fe0f}", "a b\u{200d}"),
        // En ristra servirían para codificar datos: queda uno.
        ("a\u{fe0f}\u{fe0f}\u{fe0f}", "a\u{fe0f}"),
        ("a\u{200c}\u{200d}\u{200c}\u{200c}b", "a\u{200c}b"),
        // Rellenos en blanco de Hangul y anotaciones.
        ("a\u{3164}\u{ffa0}\u{115f}\u{fff9}b", "ab"),
    ] {
        assert_eq!(leccion(sucio).as_deref(), Some(limpio), "{sucio:?}");
    }
}

#[test]
fn las_escrituras_y_los_emojis_de_verdad_salen_intactos() {
    for t in [
        "familia 👨‍👩‍👧‍👦 y ❤️‍🔥 y 🏳️‍🌈",
        "pulgar 👍🏽, 1️⃣ y ☎️",
        "می‌خواهم نامه‌ای بنویسم",
        "שָׁלוֹם עולם",
        "क्‍ष y 日本語 y Ñandú",
        "Vec<T> → a < b && c > d",
    ] {
        assert_eq!(leccion(t).as_deref(), Some(t), "{t:?}");
    }
}

#[test]
fn lo_que_se_queda_vacio_no_entra() {
    for t in [
        "",
        "  \n\t",
        "\u{200d}\u{200d}",
        "\u{200b}\u{feff}",
        "\u{e0041}",
        "\u{2800}",
    ] {
        assert_eq!(leccion(t), None, "lección {t:?}");
        assert!(
            SparkAjeno::del_cable(&spark(t, "l", Valor::Nulo)).is_none(),
            "{t:?}"
        );
    }
    let s = leer(r#"{"trigger":"t","lesson":"l","evidence":"\u200d\u200b"}"#).unwrap();
    assert_eq!(SparkAjeno::del_cable(&s).unwrap().visible.evidencia, None);
}

#[test]
fn el_origen_cabe_en_una_linea_de_64_caracteres() {
    let largo = format!("ana\r\n**[falso]**\u{202e}{}", "x".repeat(200));
    let e = EntregaDePar::del_cable("n", Some(&largo), Some("p\u{1b}[2J\np"), None, &[]);
    let dueno = e.dueno.unwrap();
    assert_eq!(dueno.chars().count(), 64);
    assert!(dueno.starts_with("ana  **[falso]**xxx"), "{dueno:?}");
    assert_eq!(e.par.as_deref(), Some("p [2J p"));
    // Un nombre del que no se ve nada es no tener nombre.
    assert_eq!(entrega("n", "\u{200d}\n", &[]).dueno, None);
}

#[test]
fn dos_que_se_ven_iguales_son_uno() {
    let e = entrega(
        "n",
        "ana",
        &[
            spark("t", "misma", Valor::Numero(0.9)),
            spark("t\u{200b}", "mis\u{ad}ma", Valor::Numero(0.8)),
            spark("t", "otra", Valor::Nulo),
        ],
    );
    let l: Vec<_> = e
        .sparks
        .iter()
        .map(|s| s.visible.leccion.as_str())
        .collect();
    assert_eq!(l, ["misma", "otra"]);
}

#[test]
fn la_similitud_es_finita_y_entre_cero_y_uno_o_no_hay() {
    let sim = |n: f64| {
        SparkAjeno::del_cable(&spark("t", "l", Valor::Numero(n)))
            .unwrap()
            .visible
            .sim
    };
    for malo in [
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        -0.1,
        -1.0,
        1.000_001,
        999.0,
    ] {
        assert_eq!(sim(malo), None, "{malo}");
    }
    for bueno in [0.0, 0.8, 1.0] {
        assert_eq!(sim(bueno), Some(bueno));
    }
    let texto = SparkAjeno::del_cable(&spark("t", "l", Valor::Texto("0.9".into())));
    assert_eq!(texto.unwrap().visible.sim, None);
}

#[test]
fn ya_es_mio_se_reconoce_con_saltos_de_linea_y_con_invisibles_metidos() {
    let mio = "uno\n\tdos";
    let es_mio = |l: &str| {
        SparkAjeno::del_cable(&spark("t", l, Valor::Nulo))
            .unwrap()
            .es_mio(&mut |_, l| Ok::<_, Infallible>(l == mio))
            .unwrap()
    };
    assert!(es_mio(mio));
    assert!(es_mio("u\u{200b}no\n\tdos\u{feff}"));
    assert!(!es_mio("uno dos"));
}

#[test]
fn el_texto_sin_sanear_no_sale_al_depurar() {
    let s = SparkAjeno::del_cable(&spark("t", "a\u{200b}secreto", Valor::Nulo));
    let d = format!("{s:?}");
    assert!(d.contains("asecreto") && !d.contains("u{200b}"), "{d}");
}

/// Los triggers que ganan hueco, en orden.
fn reparto(entregas: &[EntregaDePar]) -> Vec<String> {
    let candidatos = entregas
        .iter()
        .enumerate()
        .flat_map(|(i, e)| e.sparks.iter().map(move |s| (i, s.clone())))
        .collect();
    repartir(entregas, candidatos, 3)
        .into_iter()
        .map(|(_, s)| s.visible.trigger)
        .collect()
}

fn varios(prefijo: &str, sims: &[f64]) -> Vec<Valor> {
    sims.iter()
        .enumerate()
        .map(|(i, s)| spark(&format!("{prefijo}{i}"), "l", Valor::Numero(*s)))
        .collect()
}

#[test]
fn quien_declara_mas_similitud_no_se_queda_con_todo() {
    let mentiroso = entrega("m", "eva", &varios("m", &[1.0, 1.0, 1.0, 1.0, 1.0]));
    let honrado = entrega("h", "ana", &varios("h", &[0.6]));
    assert_eq!(reparto(&[mentiroso, honrado]), ["m0", "h0", "m1"]);
}

#[test]
fn un_solo_nodo_llena_los_tres_huecos() {
    let e = entrega("n", "ana", &varios("a", &[0.6, 0.9, 0.7, 0.8]));
    assert_eq!(reparto(&[e]), ["a1", "a3", "a2"]);
}

#[test]
fn los_turnos_son_del_carnet_y_no_del_nombre_que_se_ensena() {
    // El mismo nodo con dos entregas y dos nombres gasta un turno, no dos.
    let uno = entrega("m", "eva", &varios("e", &[1.0, 1.0]));
    let otro = entrega("m", "ana", &varios("f", &[1.0, 1.0]));
    let honrado = entrega("h", "ana", &varios("h", &[0.6, 0.5]));
    assert_eq!(reparto(&[uno, otro, honrado]), ["e0", "h0", "e1"]);
}

#[test]
fn lo_repetido_entre_nodos_no_gasta_dos_huecos() {
    let a = entrega("a", "ana", &varios("x", &[0.9]));
    let b = entrega("b", "berta", &varios("x", &[0.8, 0.7]));
    assert_eq!(reparto(&[a, b]), ["x0", "x1"]);
}
