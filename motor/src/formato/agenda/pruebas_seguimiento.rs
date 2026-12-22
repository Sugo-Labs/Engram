//! Pruebas de los textos que siguen a un pendiente: ninguno lo da por hecho y todos dicen qué hacer.

use super::*;
use crate::pendientes::eleccion::pruebas::candidato;

const AHORA: i64 = 1_780_000_000_000;

#[test]
fn la_nota_del_commit_pregunta_y_da_las_tres_salidas() {
    let (mut a, b) = (candidato(1), candidato(2));
    a.fila.condicion = Some("llegue el correo".into());
    let t = nota_tras_commit(&[&a, &b], false);
    assert!(
        t.starts_with("📋 Acabas de guardar un commit. ¿Cumple alguno de estos?\n#1 · Encargo 1 · cuando: llegue el correo\n#2 · Encargo 2\nCompruébalo: "),
        "{t}"
    );
    for salida in [
        "`pending done` con su `proof`",
        "`pending edit`",
        "sin mencionarlo",
    ] {
        assert!(t.contains(salida), "{salida}: {t}");
    }
}

#[test]
fn a_un_subagente_se_le_pide_que_lo_cuente_si_no_tiene_la_herramienta() {
    let t = nota_tras_commit(&[&candidato(1)], true);
    assert!(t.contains("di en tu informe qué #id queda cumplido"), "{t}");
    assert!(!t.contains("díselo al usuario"), "{t}");
}

#[test]
fn la_orden_de_decirlos_lleva_la_misma_linea_que_el_primer_mensaje() {
    let mut c = candidato(1);
    c.fila.due_at = Some(AHORA - 3_600_000);
    let d = Dicho {
        candidato: &c,
        preguntar: false,
    };
    let t = orden_de_decirlos(&[d], AHORA);
    assert!(t.ends_with(&format!("\n{}", linea_dicha(&d, AHORA))), "{t}");
    assert!(t.contains("⏰ vencida hace 1h"), "{t}");
}

#[test]
fn la_linea_de_paso_nombra_la_herramienta() {
    assert!(DE_PASO.contains("con `pending done` y su `proof`"));
}

#[test]
fn la_pregunta_de_cierre_no_da_nada_por_hecho() {
    let t = pregunta_de_cierre(&[&candidato(1), &candidato(2)]);
    assert!(t.starts_with("📋 Puede que"), "{t}");
    assert!(t.contains("#1 · Encargo 1\n#2 · Encargo 2\n"), "{t}");
    assert!(t.contains("si no, no escribas nada de esto"), "{t}");
}
