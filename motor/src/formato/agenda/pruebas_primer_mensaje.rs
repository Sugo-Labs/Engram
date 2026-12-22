//! Pruebas del bloque del primer mensaje: qué dice de cada pendiente y que siempre cabe.

use super::*;
use crate::almacen::id::idm;
use crate::almacen::pendientes::cadena::Relevo;
use crate::almacen::pendientes::estado::CONDICION_MAX;
use crate::almacen::pendientes::TRIGGER_MAX;
use crate::pendientes::eleccion::elegir;
use crate::pendientes::eleccion::pruebas::candidato;

const AHORA: i64 = 1_780_000_000_000;
const HORA: i64 = 3_600_000;

fn con(id: i64, cambio: impl FnOnce(&mut Candidato)) -> Candidato {
    let mut c = candidato(id);
    cambio(&mut c);
    c
}

fn bloque(cs: &[Candidato]) -> String {
    render_primer_mensaje(&elegir(cs, AHORA, None), Some("web"), AHORA)
}

fn linea(c: Candidato) -> String {
    let id = c.id().to_string();
    let t = bloque(&[c]);
    t.lines()
        .find(|l| l.starts_with(&format!("#{id} ")))
        .unwrap_or_else(|| panic!("no sale: {t}"))
        .to_string()
}

#[test]
fn el_bloque_entero_de_una_lista_corta() {
    let cs = [
        candidato(1),
        con(2, |c| {
            c.fila.condicion = Some("el correo del cliente llegue".into());
        }),
        con(3, |c| c.fila.pospuesta_hasta = Some(AHORA + 100 * HORA)),
    ];
    assert_eq!(
        bloque(&cs),
        "📋 PENDIENTES DE ESTE PROYECTO: la lista es del usuario y de todos los modelos; díselos en esta respuesta\n\
         \n\
         Pendientes de web (1 de 3)\n\
         #1 · Encargo 1\n\
         los demás: pídeme «todos los pendientes»\n\
         \n\
         CÓMO DECIRLOS: en una lista corta con su #id, en el idioma del usuario. Si ya ha pedido algo, atiéndelo en este mismo turno y deja la lista al final. No los comentes (salvo la pregunta que alguna línea pida) ni los empieces por tu cuenta.\n\
         \n\
         PARA TI: notas con condición (no las digas)\n\
         #2 · Encargo 2 · cuando: el correo del cliente llegue\n\
         Comprueba lo que puedas ver sin molestar. Si la condición ya se cumple, díselo al usuario en una línea y hazlo si entra en lo que ha pedido o autorizado; si no, sigue y no las menciones.\n\
         \n\
         EL RESTO DE LA LISTA (para que los reconozcas; no los digas)\n\
         #3 · Encargo 3 · pospuesto\n\
         Mira si lo que te piden, o lo que acabes haciendo, es alguno de la lista."
    );
}

#[test]
fn sin_nada_que_decir_ni_comprobar_no_hay_bloque() {
    assert_eq!(bloque(&[]), "");
    // Solo pospuestos: no se abre un bloque para no decir nada.
    let pospuesto = con(1, |c| c.fila.pospuesta_hasta = Some(AHORA + 100 * HORA));
    assert_eq!(bloque(&[pospuesto]), "");
}

#[test]
fn cada_linea_dice_lo_que_hay_que_saber_de_el() {
    let relevo = |cierre| {
        move |c: &mut Candidato| {
            c.relevo = Some(Relevo {
                id: c.id(),
                anterior: idm(90),
                cierre,
            });
        }
    };
    assert_eq!(
        linea(con(1, relevo(Cierre::Hecho))),
        "#1 · Encargo 1 · ya toca: se cerró #90"
    );
    assert_eq!(
        linea(con(1, relevo(Cierre::Descartado))),
        "#1 · Encargo 1 · #90 se descartó: decide si sigue teniendo sentido"
    );
    assert_eq!(
        linea(con(1, |c| c.fila.due_at = Some(AHORA - 3 * HORA))),
        "#1 · Encargo 1 · ⏰ vencida hace 3h"
    );
    assert_eq!(
        linea(con(1, |c| c.fila.espera = Espera::Usuario)),
        "#1 · Encargo 1 · espera respuesta suya"
    );
    assert_eq!(
        linea(con(1, |c| {
            c.fila.veces_dicha = 4;
            c.fila.dicha_en = Some(AHORA - HORA);
        })),
        "#1 · Encargo 1 · van 4 veces: pregúntale si lo pospone (y hasta cuándo) o lo descarta"
    );
    // El de otro proyecto dice de cuál es; el propio, no.
    assert_eq!(
        linea(con(1, |c| {
            c.nivel = Nivel::Dentro;
            c.fila.project_scope = Some("tienda".into());
        })),
        "#1 · Encargo 1 · «tienda»"
    );
}

#[test]
fn el_que_se_parece_lleva_su_detalle_y_la_orden_de_comprobarlo() {
    let c = con(1, |c| {
        c.parecido = Some(0.7);
        c.fila.lesson = "Falta el pie en la vista móvil".into();
    });
    let t = bloque(&[c, candidato(2)]);
    assert!(
        t.contains(&format!(
            "SE PARECEN A LO QUE PIDE:\n#1 · Falta el pie en la vista móvil\n{COMPRUEBA_SI_ES_ESTE}"
        )),
        "{t}"
    );
    assert!(!bloque(&[candidato(2)]).contains("SE PARECEN"));
}

#[test]
fn el_repaso_se_ofrece_en_una_linea() {
    let viejo = |i| con(i, |c| c.fila.created_at = AHORA - 30 * 24 * HORA);
    let cs: Vec<_> = (1..=12).map(viejo).collect();
    let t = bloque(&cs);
    assert!(
        t.contains("Tienes 12 pendientes de hace más de dos semanas sin repasar. ¿Los repaso?"),
        "{t}"
    );
}

/// El peor caso: todo al máximo largo que admite la herramienta y las tres secciones llenas.
#[test]
fn el_bloque_cabe_aunque_todo_sea_largo() {
    let largo = |i: i64| {
        con(i, |c| {
            c.fila.trigger = "t".repeat(TRIGGER_MAX);
            c.fila.lesson = "d".repeat(500);
            c.fila.project_scope = Some("p".repeat(60));
            c.nivel = Nivel::Dentro;
            c.fila.due_at = Some(AHORA - HORA);
            c.parecido = Some(0.9);
            if i % 2 == 0 {
                c.fila.condicion = Some("c".repeat(CONDICION_MAX));
            }
        })
    };
    let cs: Vec<_> = (1..=80).map(largo).collect();
    let t = bloque(&cs);
    assert!(
        longitud_utf16(&t) <= TOPE_DEL_BLOQUE,
        "{}",
        longitud_utf16(&t)
    );
    let dichos = elegir(&cs, AHORA, None);
    assert_eq!((dichos.dichos.len(), dichos.para_ti.len()), (5, 5));
    for c in dichos
        .dichos
        .iter()
        .map(|d| d.candidato)
        .chain(dichos.para_ti)
    {
        assert!(
            t.contains(&format!("\n#{} · ", c.id())),
            "falta #{}: {t}",
            c.id()
        );
    }
    assert!(
        t.contains(ORDEN_PARA_TI) && t.ends_with(MIRA_SI_ES_ALGUNO),
        "{t}"
    );
    assert!(t.contains("más: `pending list`)"), "{t}");
    let otra_vez = render_tras_compactar(&elegir(&cs, AHORA, None), Some("web"), AHORA);
    assert!(longitud_utf16(&otra_vez) <= TOPE_DEL_BLOQUE);
}

#[test]
fn del_resto_se_ven_cuarenta_y_los_demas_se_cuentan() {
    let cs: Vec<_> = (1..=50).map(candidato).collect();
    let t = bloque(&cs);
    assert!(
        t.contains("\n#45 · Encargo 45\n(y 5 más: `pending list`)"),
        "{t}"
    );
}

#[test]
fn tras_compactar_se_da_como_contexto_sin_orden_de_decirlos() {
    let cs: Vec<_> = (1..=7).map(candidato).collect();
    let t = render_tras_compactar(&elegir(&cs, AHORA, None), Some("web"), AHORA);
    assert!(t.starts_with(CABECERA_TRAS_COMPACTAR), "{t}");
    for i in 1..=7 {
        assert!(t.contains(&format!("#{i} · Encargo {i}")), "{t}");
    }
    assert!(!t.contains("CÓMO DECIRLOS") && !t.contains("pídeme"), "{t}");
    assert_eq!(render_tras_compactar(&Eleccion::default(), None, AHORA), "");
}

#[test]
fn los_parecidos_de_un_mensaje_posterior() {
    let c = con(1, |c| {
        c.fila.lesson = "Detalle".into();
        c.fila.condicion = Some("llegue".into());
    });
    assert_eq!(
        render_parecidos(&[&c]),
        format!("{CABECERA_DE_PARECIDOS}\n#1 · Encargo 1 · cuando: llegue\n↳ Detalle\n{COMPRUEBA_SI_ES_ESTE}")
    );
    assert_eq!(render_parecidos(&[]), "");
}
