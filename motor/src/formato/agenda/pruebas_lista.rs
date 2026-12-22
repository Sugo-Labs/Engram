//! Pruebas de las listas de pendientes.

use super::*;
use crate::almacen::id::idm;

/// Un pendiente sin nada especial, como los de antes de tener estado.
pub(in crate::formato::agenda) fn pendiente(
    id: i64,
    ambito: Option<&str>,
    actualizada: i64,
    trigger: &str,
) -> Pendiente {
    Pendiente {
        id: idm(id),
        trigger: trigger.to_string(),
        lesson: trigger.to_string(),
        cue_kind: Some("event".into()),
        due_at: None,
        project_scope: ambito.map(str::to_string),
        created_at: actualizada,
        updated_at: actualizada,
        wake_origin: None,
        wake_session: None,
        generated_by_client: None,
        generated_by_model: None,
        carpeta_origen: None,
        espera: Espera::Asistente,
        revisada_en: None,
        revisada_por: None,
        veces_dicha: 0,
        dicha_en: None,
        pospuesta_hasta: None,
        condicion: None,
        despues_de: None,
        esperando_a: None,
    }
}

const UTC: ZonaHoraria = ZonaHoraria::Fija { minutos: 0 };
const DIA: i64 = 86_400_000;

#[test]
fn un_pendiente_sin_nada_especial_es_una_linea() {
    let f = pendiente(3, Some("Web"), 1, "Firmar el contrato");
    assert_eq!(
        render_pendientes(&[f], 10, UTC),
        "📋 #3 · (event) · Firmar el contrato"
    );
}

#[test]
fn cada_dato_que_tiene_se_ve_y_en_su_orden() {
    let f = Pendiente {
        lesson: "con el anexo".into(),
        generated_by_client: Some("claude-code".into()),
        generated_by_model: Some("modelo-x".into()),
        espera: Espera::Usuario,
        pospuesta_hasta: Some(DIA),
        condicion: Some("lo devuelva el notario".into()),
        despues_de: Some(idm(2)),
        esperando_a: Some(idm(2)),
        ..pendiente(3, Some("Web"), 1, "Firmar")
    };
    let texto = render_cercanas(&[(Nivel::Dentro, f.clone())], 4, 10, UTC);
    assert_eq!(
        texto,
        "📋 #3 · (event) · ⏸ pospuesta hasta 1970-01-02 00:00 · ⏭ después de #2 · 👤 espera al usuario · «Web» · apuntado por claude-code · Firmar\n↳ cuando: lo devuelva el notario\n↳ con el anexo\n\n*(+4 en otros proyectos: `pending list` con `all: true`)*"
    );
    // Del propio proyecto no se repite el nombre; ni un aplazamiento que ya pasó, ni un «después de»
    // cuyo pendiente ya se cerró.
    let f = Pendiente {
        esperando_a: None,
        ..f
    };
    let texto = render_cercanas(&[(Nivel::Propio, f)], 0, DIA, UTC);
    for no in ["«Web»", "pospuesta", "después de", "otros proyectos"] {
        assert!(!texto.contains(no), "{no}: {texto}");
    }
}

#[test]
fn todas_van_agrupadas_en_breve_y_sin_proyecto_al_final() {
    let filas = [
        pendiente(1, None, 1, "suelta"),
        pendiente(2, None, 1, "otra suelta"),
        pendiente(3, Some("Beta"), 5, "b1"),
        pendiente(4, Some("alfa"), 5, "a1"),
        pendiente(5, Some("BETA"), 9, "b2"),
    ];
    assert_eq!(
        render_todas(&filas),
        "📋 Pendientes en total: 5\n\n🗂 BETA (2)\n#3 · b1\n#5 · b2\n\n🗂 alfa (1)\n#4 · a1\n\n🗂 Sin proyecto (2)\n#1 · suelta\n#2 · otra suelta"
    );
}

#[test]
fn el_repaso_dice_la_historia_y_que_hacer() {
    let visto = Pendiente {
        revisada_en: Some(DIA),
        revisada_por: Some("antigravity".into()),
        ..pendiente(2, None, 0, "b")
    };
    let texto = render_repaso(&[pendiente(1, None, 0, "a"), visto], 14, DIA, UTC);
    assert!(texto.starts_with("🔎 REPASO DE PENDIENTES (2 de 14)\n"));
    assert!(texto.contains("↳ apuntado el 1970-01-01 00:00 · sin revisar"));
    assert!(texto.contains("· revisado el 1970-01-02 00:00 por antigravity"));
    for orden in [
        "`done` con `proof`",
        "`cancel` con el motivo",
        "`waits_for: \"user\"`",
        "Hazlo tú, en esta conversación; no lo encargues a un subagente.",
    ] {
        assert!(texto.contains(orden), "{orden}");
    }
}

#[test]
fn los_siguientes_caben_en_una_linea_acotada() {
    let d = |id: i64, c: Option<&str>| Dependiente {
        id: idm(id),
        trigger: format!("t{id}"),
        condicion: c.map(str::to_string),
    };
    assert_eq!(linea_de_siguientes(&[]), None);
    assert_eq!(
        linea_de_siguientes(&[d(1, None), d(2, Some("x"))]).unwrap(),
        "#1 · t1; #2 · t2 (cuando: x)"
    );
    let muchos: Vec<_> = (1..=7).map(|i| d(i, None)).collect();
    assert!(linea_de_siguientes(&muchos).unwrap().ends_with("; y 2 más"));
}
