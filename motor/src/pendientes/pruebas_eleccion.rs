//! Pruebas de la elección: cada regla del orden, por separado.

use super::*;
use crate::almacen::id::idm;
use crate::almacen::pendientes::cierre::Cierre;

const AHORA: i64 = 1_780_000_000_000;

/// Un pendiente de este proyecto, apuntado hace `id` minutos: a menor id, más reciente.
pub(crate) fn candidato(id: i64) -> Candidato {
    Candidato {
        fila: Pendiente::de_prueba(
            id,
            Some("web"),
            AHORA - id * 60_000,
            &format!("Encargo {id}"),
        ),
        nivel: Nivel::Propio,
        relevo: None,
        parecido: None,
        sin_decir: false,
    }
}

fn con(id: i64, cambio: impl FnOnce(&mut Candidato)) -> Candidato {
    let mut c = candidato(id);
    cambio(&mut c);
    c
}

fn dichos(cs: &[Candidato]) -> Vec<i64> {
    ids(elegir(cs, AHORA, None).dichos.iter().map(|d| d.candidato))
}

fn ids<'a>(cs: impl IntoIterator<Item = &'a Candidato>) -> Vec<i64> {
    cs.into_iter().map(|c| c.id().valor()).collect()
}

#[test]
fn se_dicen_cinco_y_los_demas_van_al_resto() {
    let cs: Vec<_> = (1..=8).map(candidato).collect();
    let e = elegir(&cs, AHORA, None);
    assert_eq!(ids(e.dichos.iter().map(|d| d.candidato)), [1, 2, 3, 4, 5]);
    assert_eq!(ids(e.resto.iter().copied()), [6, 7, 8]);
    assert_eq!(e.total, 8);
}

#[test]
fn el_titular_es_el_proyecto_y_no_la_carpeta_que_lo_agrupa() {
    let de = |id, nivel, proyecto: Option<&str>| {
        con(id, |c| {
            c.nivel = nivel;
            c.fila.project_scope = proyecto.map(str::to_owned);
        })
    };
    let titular = |cs: &[Candidato]| format!("{:?}", elegir(cs, AHORA, None).titular);
    let dentro = |id, p| de(id, Nivel::Dentro, Some(p));

    // Una carpeta que solo agrupa: el único proyecto que hay en ella, se escriba como se escriba.
    let uno = [dentro(1, "Tienda Web"), dentro(2, "tienda  web")];
    assert_eq!(titular(&uno), r#"Proyecto("Tienda Web")"#);
    assert_eq!(
        titular(&[dentro(1, "Tienda"), dentro(2, "Motor")]),
        "Varios"
    );
    // Lo de otra parte no cuenta, aunque salga por parecerse.
    let ajeno = de(3, Nivel::Lejano, Some("Motor"));
    assert_eq!(
        titular(&[dentro(1, "Tienda"), ajeno]),
        r#"Proyecto("Tienda")"#
    );
    // Con algo suyo, manda el proyecto de la carpeta sobre los de dentro.
    let suyo = de(2, Nivel::Propio, Some("web"));
    assert_eq!(titular(&[dentro(1, "Motor"), suyo]), r#"Proyecto("web")"#);
    let sin_proyecto = de(2, Nivel::Propio, None);
    assert_eq!(titular(&[dentro(1, "Motor"), sin_proyecto]), "Carpeta");
    assert_eq!(titular(&[]), "Carpeta");
}

#[test]
fn lo_que_no_tiene_prioridad_rota() {
    // Los nunca dichos primero (el más reciente delante) y luego los que hace más que no se dicen.
    let cs = [
        con(1, |c| c.fila.dicha_en = Some(AHORA - 1_000)),
        con(2, |c| c.fila.dicha_en = Some(AHORA - 9_000)),
        candidato(3),
        candidato(4),
    ];
    assert_eq!(dichos(&cs), [3, 4, 2, 1]);
}

#[test]
fn el_orden_de_las_prioridades() {
    let relevo = Relevo {
        id: idm(9),
        anterior: idm(1),
        cierre: Cierre::Hecho,
    };
    let cs = [
        candidato(1),
        con(2, |c| c.fila.espera = Espera::Usuario),
        con(3, |c| c.parecido = Some(0.6)),
        con(4, |c| c.parecido = Some(0.7)),
        con(5, |c| c.fila.due_at = Some(AHORA - 5)),
        con(9, |c| c.relevo = Some(relevo.clone())),
    ];
    assert_eq!(dichos(&cs), [9, 5, 4, 3, 2]);
}

#[test]
fn un_vencido_o_un_pospuesto_solo_pasa_delante_hasta_que_se_dice() {
    let dicho_despues = |c: &mut Candidato| c.fila.dicha_en = Some(AHORA - 1);
    let vencido = |c: &mut Candidato| c.fila.due_at = Some(AHORA - 100);
    let de_vuelta = |c: &mut Candidato| c.fila.pospuesta_hasta = Some(AHORA - 100);
    for llega in [vencido, de_vuelta] {
        let antes = [candidato(1), con(2, llega)];
        assert_eq!(dichos(&antes), [2, 1]);
        let despues = [
            candidato(1),
            con(2, |c| {
                llega(c);
                dicho_despues(c);
            }),
        ];
        assert_eq!(dichos(&despues), [1, 2]);
    }
}

#[test]
fn no_se_dicen_los_pospuestos_los_de_hora_lejana_ni_los_que_esperan_a_otro() {
    let cs = [
        con(1, |c| c.fila.pospuesta_hasta = Some(AHORA + 1)),
        con(2, |c| c.fila.due_at = Some(AHORA + ANTELACION_MS + 1)),
        con(3, |c| c.fila.esperando_a = Some(idm(1))),
        con(4, |c| c.fila.due_at = Some(AHORA + ANTELACION_MS)),
    ];
    let e = elegir(&cs, AHORA, None);
    assert_eq!(ids(e.dichos.iter().map(|d| d.candidato)), [4]);
    // Pero el modelo sí los tiene delante, y cuentan.
    assert_eq!(e.resto.len(), 3);
    assert_eq!(e.total, 4);
}

#[test]
fn lo_que_no_es_de_aqui_solo_sale_si_se_parece() {
    let nacido = |c: &mut Candidato| c.nivel = Nivel::NacioAqui;
    let lejano = |c: &mut Candidato| c.nivel = Nivel::Lejano;
    let mut cs = [con(1, nacido), con(2, lejano), con(3, lejano)];
    let e = elegir(&cs, AHORA, None);
    assert!(e.dichos.is_empty() && e.resto.is_empty());
    assert_eq!(e.total, 0);

    let parecidos = HashMap::from([(idm(1), 0.6), (idm(2), 0.6), (idm(3), 0.7)]);
    let exigencia = Exigencia {
        cerca: 0.55,
        lejos: Some(0.68),
    };
    anotar_parecidos(&mut cs, &parecidos, &exigencia);
    assert_eq!(dichos(&cs), [3, 1]);

    let solo_de_aqui = Exigencia {
        cerca: 0.55,
        lejos: None,
    };
    anotar_parecidos(&mut cs, &parecidos, &solo_de_aqui);
    assert_eq!(dichos(&cs), [1]);
}

#[test]
fn las_notas_con_condicion_van_aparte_y_no_ocupan_hueco() {
    let condicion = |c: &mut Candidato| c.fila.condicion = Some("se publique".into());
    let mut cs: Vec<_> = (1..=5).map(candidato).collect();
    cs.extend((6..=11).map(|i| con(i, condicion)));
    // Un rescate de otra carpeta no es una nota de aquí.
    cs.push(con(12, |c| {
        condicion(c);
        c.nivel = Nivel::Lejano;
        c.parecido = Some(0.9);
    }));
    let e = elegir(&cs, AHORA, None);
    assert_eq!(e.dichos.len(), 5);
    assert_eq!(ids(e.para_ti.iter().copied()), [6, 7, 8, 9, 10]);
    assert_eq!(ids(e.resto.iter().copied()), [11]);

    let solo_notas = [con(1, condicion)];
    let e = elegir(&solo_notas, AHORA, None);
    assert!(e.dichos.is_empty());
    assert_eq!(e.para_ti.len(), 1);
}

#[test]
fn se_pregunta_por_un_ignorado_cada_vez_y_rotan() {
    let ignorado = |hace: i64| {
        move |c: &mut Candidato| {
            c.fila.veces_dicha = 3;
            c.fila.dicha_en = Some(AHORA - hace);
        }
    };
    // Con los huecos llenos, el que hace más que no se dice ocupa el último.
    let mut cs: Vec<_> = (1..=6).map(candidato).collect();
    cs.push(con(7, ignorado(1_000)));
    cs.push(con(8, ignorado(9_000)));
    let e = elegir(&cs, AHORA, None);
    assert_eq!(ids(e.dichos.iter().map(|d| d.candidato)), [1, 2, 3, 4, 8]);
    let preguntados: Vec<bool> = e.dichos.iter().map(|d| d.preguntar).collect();
    assert_eq!(preguntados, [false, false, false, false, true]);

    // Si ya entran por su orden, se pregunta solo por uno.
    let cs = [con(7, ignorado(1_000)), con(8, ignorado(9_000))];
    let e = elegir(&cs, AHORA, None);
    assert_eq!(e.dichos.iter().filter(|d| d.preguntar).count(), 1);

    // Dos veces no son tres, y una condición sin cumplir no es ignorarlo.
    let cs = [
        con(1, |c| c.fila.veces_dicha = 2),
        con(2, |c| {
            c.fila.veces_dicha = 5;
            c.fila.condicion = Some("llueva".into());
        }),
    ];
    assert!(elegir(&cs, AHORA, None).dichos.iter().all(|d| !d.preguntar));
}

#[test]
fn el_que_espera_respuesta_pasa_delante_solo_hasta_que_se_dice() {
    let de_usuario = |c: &mut Candidato| c.fila.espera = Espera::Usuario;
    assert_eq!(dichos(&[candidato(1), con(2, de_usuario)]), [2, 1]);
    let ya_dicho = con(2, |c| {
        de_usuario(c);
        c.fila.dicha_en = Some(AHORA - 1);
    });
    let otro_dicho_antes = con(3, |c| c.fila.dicha_en = Some(AHORA - 9));
    assert_eq!(
        dichos(&[candidato(1), ya_dicho, otro_dicho_antes]),
        [1, 3, 2]
    );
}

#[test]
fn con_una_fecha_pasada_y_otra_futura_manda_la_que_ya_ha_llegado() {
    let cs = [
        candidato(1),
        con(2, |c| {
            c.fila.due_at = Some(AHORA + 12 * HORA_MS);
            c.fila.pospuesta_hasta = Some(AHORA - HORA_MS);
        }),
    ];
    assert_eq!(dichos(&cs), [2, 1]);
}

#[test]
fn un_ignorado_no_echa_a_uno_con_prioridad() {
    let ignorado = con(9, |c| {
        c.fila.veces_dicha = 3;
        c.fila.dicha_en = Some(AHORA - 9_000);
    });
    let relevo = |c: &mut Candidato| {
        c.relevo = Some(Relevo {
            id: c.id(),
            anterior: idm(90),
            cierre: Cierre::Hecho,
        });
    };
    let vencido = |c: &mut Candidato| c.fila.due_at = Some(AHORA - 5);
    let parecido = |c: &mut Candidato| c.parecido = Some(0.7);
    let fijas: [fn(&mut Candidato); 3] = [relevo, vencido, parecido];
    for fija in fijas {
        let mut cs: Vec<_> = (1..=5).map(|i| con(i, fija)).collect();
        cs.push(ignorado.clone());
        let e = elegir(&cs, AHORA, None);
        assert!(!ids(e.dichos.iter().map(|d| d.candidato)).contains(&9));
        assert!(e.dichos.iter().all(|d| !d.preguntar));
    }
    // Al que espera respuesta sí le quita el sitio.
    let mut cs: Vec<_> = (1..=5)
        .map(|i| con(i, |c| c.fila.espera = Espera::Usuario))
        .collect();
    cs.push(ignorado);
    assert_eq!(dichos(&cs), [1, 2, 3, 4, 9]);
}

#[test]
fn lo_que_hoy_no_toca_no_cuenta_como_atrasado() {
    let atrasado = |i: i64| con(i, |c| c.fila.created_at = AHORA - 15 * DIA_MS);
    let no_tocan: [fn(&mut Candidato); 3] = [
        |c| c.fila.esperando_a = Some(idm(1)),
        |c| c.fila.pospuesta_hasta = Some(AHORA + 1),
        |c| c.fila.due_at = Some(AHORA + 1),
    ];
    for no_toca in no_tocan {
        let mut cs: Vec<_> = (1..=10).map(atrasado).collect();
        no_toca(&mut cs[9]);
        assert_eq!(elegir(&cs, AHORA, None).repaso, None);
    }
}

#[test]
fn el_repaso_se_ofrece_con_diez_atrasados_y_una_vez_al_mes() {
    let atrasado = |i: i64| con(i, |c| c.fila.created_at = AHORA - 15 * DIA_MS);
    let mut cs: Vec<_> = (1..=10).map(atrasado).collect();
    assert_eq!(elegir(&cs, AHORA, None).repaso, Some(10));
    let ayer = Some(AHORA - DIA_MS);
    let hace_mucho = Some(AHORA - 31 * DIA_MS);
    assert_eq!(elegir(&cs, AHORA, ayer).repaso, None);
    assert_eq!(elegir(&cs, AHORA, hace_mucho).repaso, Some(10));

    // Con el repaso delante no se pregunta además por un ignorado.
    cs[0].fila.veces_dicha = 9;
    assert!(elegir(&cs, AHORA, None).dichos.iter().all(|d| !d.preguntar));
    assert!(elegir(&cs, AHORA, ayer).dichos.iter().any(|d| d.preguntar));

    // Los revisados hace poco no son atrasados.
    cs[0].fila.revisada_en = ayer;
    assert_eq!(elegir(&cs, AHORA, None).repaso, None);
}

#[test]
fn solo_se_mide_el_parecido_si_puede_cambiar_algo() {
    let cinco: Vec<_> = (1..=5).map(candidato).collect();
    assert!(!conviene_medir_parecido(&cinco, AHORA));
    let seis: Vec<_> = (1..=6).map(candidato).collect();
    assert!(conviene_medir_parecido(&seis, AHORA));
    let con_lejano = [con(1, |c| c.nivel = Nivel::Lejano)];
    assert!(conviene_medir_parecido(&con_lejano, AHORA));
    let lejano_pospuesto = [con(1, |c| {
        c.nivel = Nivel::Lejano;
        c.fila.pospuesta_hasta = Some(AHORA + 1);
    })];
    assert!(!conviene_medir_parecido(&lejano_pospuesto, AHORA));
}

#[test]
fn los_mas_parecidos_incluyen_un_pospuesto_y_no_el_que_espera_a_otro() {
    let cs = [
        con(1, |c| c.parecido = Some(0.6)),
        con(2, |c| {
            c.parecido = Some(0.9);
            c.fila.pospuesta_hasta = Some(AHORA + 1);
        }),
        con(3, |c| {
            c.parecido = Some(0.95);
            c.fila.esperando_a = Some(idm(1));
        }),
        candidato(4),
    ];
    assert_eq!(ids(mas_parecidos(&cs, 3)), [2, 1]);
    assert_eq!(ids(mas_parecidos(&cs, 1)), [2]);
}

#[test]
fn una_nota_con_condicion_de_otra_carpeta_no_es_de_las_mas_parecidas() {
    let nota = |nivel| {
        move |c: &mut Candidato| {
            c.nivel = nivel;
            c.parecido = Some(0.9);
            c.fila.condicion = Some("llegue el correo".into());
        }
    };
    let cs = [
        con(1, nota(Nivel::Lejano)),
        con(2, nota(Nivel::NacioAqui)),
        con(3, |c| {
            c.nivel = Nivel::Lejano;
            c.parecido = Some(0.8);
        }),
    ];
    assert_eq!(ids(mas_parecidos(&cs, 5)), [2, 3]);
}

#[test]
fn una_senal_de_limite_no_es_candidata() {
    let senal = Pendiente {
        wake_origin: Some("limite".into()),
        ..Pendiente::de_prueba(1, None, AHORA, "límite")
    };
    let normal = Pendiente::de_prueba(2, None, AHORA, "encargo");
    let cs = reunir(vec![senal, normal], &Lugar::default(), Vec::new());
    assert_eq!(ids(&cs), [2]);
}
