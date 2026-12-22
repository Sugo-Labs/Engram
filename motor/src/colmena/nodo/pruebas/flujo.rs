//! El flujo normal de una pregunta: A pregunta, B responde y entrega, el aval, y todo lo que
//! decide el que pregunta (ventana, audiencia, sin conexión, azar).

use super::*;

/// Una red A, B (con los tres Sparks) honesta y saludada.
fn ab() -> Red {
    Red::conectada(&[&A, &B], Modo::Honesto, &[1])
}

fn triggers(r: &ResultadoDelAsker) -> Vec<String> {
    r.resultados
        .iter()
        .flatten()
        .flat_map(|e| &e.sparks)
        .map(|s| s.visible.trigger.clone())
        .collect()
}

#[test]
fn a_pregunta_b_entrega_y_se_registra_y_se_cobra() {
    let mut r = ab();
    r.preguntar(0, 1, 2_000, 3_000);

    // A recibe la entrega de B, atribuida al dueño del CARNET de B.
    let resp = r.respuestas_de(0);
    assert_eq!(resp.len(), 1);
    let entregas = resp[0].resultados.as_ref().unwrap();
    assert_eq!(entregas.len(), 1);
    assert_eq!(entregas[0].dueno.as_deref(), Some(B.owner));
    assert_eq!(entregas[0].par.as_deref(), Some(B.peer));
    assert_eq!(triggers(resp[0]), ["primero", "segundo", "tercero"]);
    // La evidencia larga viajó en dos TROZO y se acota al admitirla.
    let segundo = &entregas[0].sparks[1].visible;
    assert_eq!(
        segundo.evidencia.as_deref().map(|e| e.chars().count()),
        Some(EVIDENCIA_MAXIMA)
    );
    assert_eq!(entregas[0].nodo, B.sub);

    // B registra la entrega SOLO tras verificar el mensaje 3, con el dueño del carnet de A.
    assert_eq!(r.registros.len(), 1);
    let (quien, orden) = &r.registros[0];
    assert_eq!(*quien, 1);
    assert_eq!(orden.to_owner, A.owner);
    assert_eq!(orden.to_peer, A.peer);
    assert_eq!(orden.servido_en_ms, INICIO.pared_ms);
    let esperados: Vec<IdMemoria> = [11, 22, 33].map(|n| IdMemoria::nuevo(n).unwrap()).to_vec();
    assert_eq!(orden.spark_ids, esperados);

    // El bróker recibió el `usage` sin aval: from = el dueño verificado, n = 3.
    assert_eq!(r.usos.len(), 1);
    let (_, uso) = &r.usos[0];
    assert_eq!(texto_de(&uso.payload, "from"), B.owner);
    assert_eq!(texto_de(&uso.payload, "to"), A.owner);
    assert_eq!(
        uso.payload.campo("n").and_then(Valor::como_numero),
        Some(3.0)
    );
    assert_eq!(
        uso.payload.campo("endorsed").and_then(Valor::como_booleano),
        Some(false)
    );

    // El `match` de B es cero-contenido: ni una palabra de un Spark.
    let (_, m) = &r.matches[0];
    assert_eq!(
        m.payload.campo("tengo").and_then(Valor::como_booleano),
        Some(true)
    );
    assert_eq!(m.payload.campo("n").and_then(Valor::como_numero), Some(3.0));
    assert!(!m.codificar().unwrap().contains("primero"));

    // Contadores, acuse y mesas limpias en los dos lados.
    assert_eq!(r.cuenta(0, Cuenta::EntregasRecibidas), 1);
    assert_eq!(r.cuenta(1, Cuenta::EntregasServidas), 1);
    assert_eq!(r.cuenta(1, Cuenta::EntregasAcusadas), 1);
    for i in 0..2 {
        let s = r.bancos[i].nucleo.instantanea();
        assert_eq!((s.sesiones_iniciadoras, s.sesiones_respondedoras), (0, 0));
        assert_eq!(s.preguntas, 0);
    }
    assert_eq!(r.eventos(0, "ask"), 1);
    assert_eq!(r.eventos(1, "delivered"), 1);
}

/// Un nodo con carnet válido y un nombre hostil: ni quien le sirve lo guarda sucio (va al Panel) ni
/// quien recibe de él lo enseña así, y el aval le llega con su nombre de verdad.
#[test]
fn un_dueno_con_nombre_hostil_se_guarda_y_se_ensena_limpio_y_se_puede_avalar() {
    static H: Nodo = Nodo {
        semilla: 0xe5,
        sub: "nodo-h",
        owner: "eva\u{202e}\u{1b}[2J\n@ejemplo.test",
        tenant: "7",
        peer: "peer-h",
    };
    const LIMPIO: &str = "eva [2J @ejemplo.test";
    let mut r = Red::conectada(&[&H, &B], Modo::Honesto, &[1]);
    r.preguntar(0, 1, 2_000, 3_000);
    assert_eq!(r.registros[0].1.to_owner, LIMPIO);

    let mut r = Red::conectada(&[&A, &H], Modo::Honesto, &[1]);
    r.preguntar(0, 1, 2_000, 3_000);
    let e = r.respuestas_de(0)[0].resultados.clone().unwrap().remove(0);
    assert_eq!(e.dueno.as_deref(), Some(LIMPIO));
    r.dar(
        0,
        Entrada::Avalar {
            respuesta: IdDeRespuesta(9),
            ask_id: e.ask_id.unwrap(),
            owner: LIMPIO.to_owned(),
        },
    );
    assert_eq!(r.avales[0].2, ResultadoDelAval::Avalado { n: 3 });
    assert_eq!(texto_de(&r.usos.last().unwrap().1.payload, "from"), H.owner);
}

#[test]
fn la_pregunta_se_cierra_completa_sin_esperar_a_la_ventana() {
    let mut r = ab();
    r.preguntar(0, 1, 60_000, 90_000);
    // La audiencia era uno y ya contestó: no hay motivo para esperar la ventana.
    assert_eq!(r.respuestas.len(), 1);
    let linea = r
        .registro
        .iter()
        .find_map(|(i, l)| (*i == 0 && l.contains("\"ask\"")).then(|| leer(l).unwrap()))
        .unwrap();
    assert_eq!(texto_de(&linea, "cierre"), "completo");
    assert_eq!(
        linea.campo("audiencia").and_then(Valor::como_numero),
        Some(1.0)
    );
}

#[test]
fn con_audiencia_cero_se_responde_en_el_acto_y_vacio() {
    let mut r = Red::conectada(&[&A], Modo::Honesto, &[]);
    r.preguntar(0, 1, 2_000, 3_000);
    assert_eq!(r.respuestas.len(), 1);
    assert_eq!(r.respuestas[0].2.resultados, Some(Vec::new()));
}

#[test]
fn si_nadie_contesta_la_ventana_cierra_por_tiempo() {
    let mut r = ab();
    r.mudos.insert(1);
    r.preguntar(0, 1, 2_000, 3_000);
    assert!(r.respuestas.is_empty());
    // El núcleo dice cuándo despertar: al cierre de la ventana.
    assert_eq!(
        r.bancos[0].nucleo.proximo_vencimiento(),
        Some(INICIO.monotono_ms + 2_000)
    );
    r.avanzar(1_999);
    assert!(r.respuestas.is_empty());
    r.avanzar(1);
    assert_eq!(r.respuestas.len(), 1);
    assert_eq!(r.respuestas[0].2.resultados, Some(Vec::new()));
    assert_eq!(r.respuestas[0].2.ms, Some(2_000.0));
    let linea = r
        .registro
        .iter()
        .find_map(|(i, l)| (*i == 0 && l.contains("\"ask\"")).then(|| leer(l).unwrap()))
        .unwrap();
    assert_eq!(texto_de(&linea, "cierre"), "ventana");
}

#[test]
fn la_ventana_no_pasa_del_presupuesto() {
    let mut r = ab();
    r.mudos.insert(1);
    r.preguntar(0, 1, 10_000, 500);
    assert_eq!(
        r.bancos[0].nucleo.proximo_vencimiento(),
        Some(INICIO.monotono_ms + 500)
    );
}

#[test]
fn preguntar_sin_conexion_resuelve_sin_resultado() {
    let mut r = Red::nueva(&[&A], Modo::Honesto);
    r.preguntar(0, 7, 2_000, 3_000);
    assert_eq!(r.respuestas.len(), 1);
    assert_eq!(r.respuestas[0].1, IdDeRespuesta(7));
    assert_eq!(r.respuestas[0].2.resultados, None);
    assert_eq!(r.cuenta(0, Cuenta::PreguntasSinConexion), 1);
    assert!(r.enviadas.is_empty());
}

#[test]
fn un_vector_invalido_se_rechaza_y_se_cuenta() {
    let mut r = Red::conectada(&[&A], Modo::Honesto, &[]);
    for v in [
        vec![],
        vec![f32::NAN],
        vec![f32::INFINITY, 1.0],
        vec![0.0; 4097],
    ] {
        r.dar(0, entrada_preguntar(1, v, 2_000, 3_000));
    }
    assert_eq!(r.cuenta(0, Cuenta::PreguntasRechazadas), 4);
    assert!(r
        .respuestas
        .iter()
        .all(|(_, _, res)| res.resultados.is_none()));
    assert_eq!(r.relays_de_fase("apreton"), 0);
    assert!(!r.enviadas.iter().any(|(_, s)| s.tipo == TipoMensaje::Ask));
}

#[test]
fn hay_un_tope_de_preguntas_vivas() {
    let mut r = Red::conectada(&[&A, &B], Modo::Honesto, &[]);
    r.mudos.insert(1);
    for k in 0..33 {
        r.preguntar(0, k, 60_000, 90_000);
    }
    assert_eq!(r.bancos[0].nucleo.instantanea().preguntas, 32);
    assert_eq!(r.cuenta(0, Cuenta::PreguntasRechazadas), 1);
    // La rechazada se resolvió sin resultado; las 32 vivas siguen esperando.
    assert_eq!(r.respuestas.len(), 1);
    assert_eq!(r.respuestas[0].1, IdDeRespuesta(32));
}

#[test]
fn sin_azar_no_se_pregunta() {
    let mut r = Red::conectada(&[&A], Modo::Honesto, &[]);
    r.bancos[0].azar.agotado = true;
    r.preguntar(0, 1, 2_000, 3_000);
    // El secreto de la pregunta necesita azar de verdad: jamás se sustituye por otra cosa.
    assert_eq!(r.eventos(0, "ask_sin_azar"), 1);
    assert_eq!(r.cuenta(0, Cuenta::PreguntasRechazadas), 1);
    assert_eq!(r.respuestas[0].2.resultados, None);
    assert!(!r.enviadas.iter().any(|(_, s)| s.tipo == TipoMensaje::Ask));
}

#[test]
fn la_desconexion_resuelve_las_preguntas_vivas_sin_resultado() {
    let mut r = ab();
    r.mudos.insert(1);
    r.preguntar(0, 5, 2_000, 3_000);
    r.avanzar(700);
    r.dar(0, Entrada::Desconectado);
    assert_eq!(r.respuestas.len(), 1);
    assert_eq!(r.respuestas[0].1, IdDeRespuesta(5));
    assert_eq!(r.respuestas[0].2.resultados, None);
    assert_eq!(r.respuestas[0].2.ms, Some(700.0));
    assert_eq!(r.bancos[0].nucleo.instantanea().preguntas, 0);
}

#[test]
fn el_aval_dentro_de_la_ventana_manda_el_usage_con_endorsed_y_solo_una_vez() {
    let mut r = ab();
    r.preguntar(0, 1, 2_000, 3_000);
    let ask_id = texto_de(
        &r.enviadas
            .iter()
            .find(|(_, s)| s.tipo == TipoMensaje::Ask)
            .unwrap()
            .1
            .payload,
        "ask_id",
    );
    r.dar(
        0,
        Entrada::Avalar {
            respuesta: IdDeRespuesta(9),
            ask_id: ask_id.clone(),
            owner: B.owner.to_owned(),
        },
    );
    assert_eq!(
        r.avales,
        vec![(0, IdDeRespuesta(9), ResultadoDelAval::Avalado { n: 3 })]
    );
    let (_, uso) = r.usos.last().unwrap();
    assert_eq!(
        uso.payload.campo("endorsed").and_then(Valor::como_booleano),
        Some(true)
    );
    assert_eq!(texto_de(&uso.payload, "from"), B.owner);
    // El bróker acepta como mucho un aval por trato: el segundo no se manda.
    let usos = r.usos.len();
    r.dar(
        0,
        Entrada::Avalar {
            respuesta: IdDeRespuesta(10),
            ask_id,
            owner: B.owner.to_owned(),
        },
    );
    assert_eq!(r.avales[1].2, ResultadoDelAval::YaAvalado);
    assert_eq!(r.usos.len(), usos);
}

#[test]
fn el_aval_fuera_de_la_ventana_no_se_manda() {
    let mut r = ab();
    r.preguntar(0, 1, 2_000, 3_000);
    let ask_id = texto_de(
        &r.enviadas
            .iter()
            .find(|(_, s)| s.tipo == TipoMensaje::Ask)
            .unwrap()
            .1
            .payload,
        "ask_id",
    );
    r.avanzar(5 * 60_000);
    let usos = r.usos.len();
    r.dar(
        0,
        Entrada::Avalar {
            respuesta: IdDeRespuesta(9),
            ask_id,
            owner: B.owner.to_owned(),
        },
    );
    assert_eq!(r.avales[0].2, ResultadoDelAval::FueraDeVentana);
    assert_eq!(r.eventos(0, "endorse_fuera_de_ventana"), 1);
    assert_eq!(r.usos.len(), usos);
}

#[test]
fn el_aval_de_un_dueno_que_no_entrego_no_existe() {
    let mut r = ab();
    r.preguntar(0, 1, 2_000, 3_000);
    let ask_id = texto_de(
        &r.enviadas
            .iter()
            .find(|(_, s)| s.tipo == TipoMensaje::Ask)
            .unwrap()
            .1
            .payload,
        "ask_id",
    );
    r.dar(
        0,
        Entrada::Avalar {
            respuesta: IdDeRespuesta(9),
            ask_id,
            owner: "otro@ejemplo.test".to_owned(),
        },
    );
    assert_eq!(r.avales[0].2, ResultadoDelAval::FueraDeVentana);
}

#[test]
fn los_tratos_sobreviven_a_una_reconexion_y_sin_conexion_no_se_avala() {
    let mut r = ab();
    r.preguntar(0, 1, 2_000, 3_000);
    let ask_id = texto_de(
        &r.enviadas
            .iter()
            .find(|(_, s)| s.tipo == TipoMensaje::Ask)
            .unwrap()
            .1
            .payload,
        "ask_id",
    );
    r.dar(0, Entrada::Desconectado);
    r.dar(
        0,
        Entrada::Avalar {
            respuesta: IdDeRespuesta(8),
            ask_id: ask_id.clone(),
            owner: B.owner.to_owned(),
        },
    );
    assert_eq!(r.avales[0].2, ResultadoDelAval::SinConexion);
    r.conectar(0);
    r.dar(
        0,
        Entrada::Avalar {
            respuesta: IdDeRespuesta(9),
            ask_id,
            owner: B.owner.to_owned(),
        },
    );
    assert_eq!(r.avales[1].2, ResultadoDelAval::Avalado { n: 3 });
}

#[test]
fn una_oferta_repetida_del_mismo_par_no_abre_otra_sesion() {
    let mut r = Red::conectada(&[&A, &B], Modo::Retiene, &[1]);
    r.mudos.insert(1);
    r.preguntar(0, 1, 60_000, 90_000);
    let ask_id = texto_de(
        &r.enviadas
            .iter()
            .find(|(_, s)| s.tipo == TipoMensaje::Ask)
            .unwrap()
            .1
            .payload,
        "ask_id",
    );
    let oferta = |o: &str| {
        Sobre::nuevo(
            TipoMensaje::Offers,
            objeto([
                ("ask_id", Valor::Texto(ask_id.clone())),
                ("peer_id", Valor::Texto(B.peer.to_owned())),
                ("owner", Valor::Texto(o.to_owned())),
            ]),
            None,
        )
    };
    r.dar(0, del_broker(oferta(B.owner)));
    r.dar(0, del_broker(oferta(B.owner)));
    assert_eq!(r.relays_de_fase("apreton"), 1);
    assert_eq!(r.cuenta(0, Cuenta::OfertasIgnoradas), 1);
    assert_eq!(r.bancos[0].nucleo.instantanea().sesiones_iniciadoras, 1);
}

#[test]
fn las_ofertas_y_avisos_de_una_pregunta_ajena_o_malformada_se_cuentan() {
    let mut r = Red::conectada(&[&A], Modo::Honesto, &[]);
    let ajena = objeto([
        ("ask_id", Valor::Texto("no-es-mia".to_owned())),
        ("peer_id", Valor::Texto(B.peer.to_owned())),
        ("owner", Valor::Texto(B.owner.to_owned())),
    ]);
    r.dar(
        0,
        del_broker(Sobre::nuevo(TipoMensaje::Offers, ajena.clone(), None)),
    );
    r.dar(
        0,
        del_broker(Sobre::nuevo(TipoMensaje::NoOffer, ajena.clone(), None)),
    );
    r.dar(
        0,
        del_broker(Sobre::nuevo(TipoMensaje::AskAck, ajena, None)),
    );
    assert_eq!(r.cuenta(0, Cuenta::MensajesDePreguntaAjena), 3);
    let mala = objeto([("ask_id", Valor::Texto("x".to_owned()))]);
    r.dar(0, del_broker(Sobre::nuevo(TipoMensaje::Offers, mala, None)));
    assert_eq!(r.cuenta(0, Cuenta::OfertasMalformadas), 1);
}

/// Auditoría 09/12, M2-01: el `peer_id` de un `no_offer` se acota como el de `offers`; uno que no
/// vale no entra en el conjunto de contestados y se cuenta como malformado.
#[test]
fn un_no_offer_con_peer_id_desmedido_se_descarta_y_se_cuenta() {
    let mut r = Red::conectada(&[&A, &B], Modo::Honesto, &[]);
    r.mudos.insert(1);
    r.preguntar(0, 1, 60_000, 90_000);
    let ask_id = texto_de(
        &r.enviadas
            .iter()
            .find(|(_, s)| s.tipo == TipoMensaje::Ask)
            .unwrap()
            .1
            .payload,
        "ask_id",
    );
    let no_offer = |peer: String| {
        Sobre::nuevo(
            TipoMensaje::NoOffer,
            objeto([
                ("ask_id", Valor::Texto(ask_id.clone())),
                ("peer_id", Valor::Texto(peer)),
            ]),
            None,
        )
    };
    r.dar(0, del_broker(no_offer("p".repeat(100_000))));
    assert_eq!(r.cuenta(0, Cuenta::OfertasMalformadas), 1);
    r.dar(0, del_broker(no_offer(B.peer.to_owned())));
    assert_eq!(r.cuenta(0, Cuenta::OfertasMalformadas), 1);
}

#[test]
fn una_oferta_de_un_par_sin_rele_no_abre_sesion() {
    let mut r = Red::conectada(&[&A, &B], Modo::Honesto, &[]);
    r.mudos.insert(1);
    r.preguntar(0, 1, 60_000, 90_000);
    let ask_id = texto_de(
        &r.enviadas
            .iter()
            .find(|(_, s)| s.tipo == TipoMensaje::Ask)
            .unwrap()
            .1
            .payload,
        "ask_id",
    );
    // Si el bróker anota capacidades y falta `relay/1`, ese par no sabe hablar el relé.
    let oferta = objeto([
        ("ask_id", Valor::Texto(ask_id)),
        ("peer_id", Valor::Texto(B.peer.to_owned())),
        ("owner", Valor::Texto(B.owner.to_owned())),
        (
            "capacidades",
            Valor::Lista(vec![Valor::Texto("solo-v4".to_owned())]),
        ),
    ]);
    r.dar(
        0,
        del_broker(Sobre::nuevo(TipoMensaje::Offers, oferta, None)),
    );
    assert_eq!(r.relays_de_fase("apreton"), 0);
    assert_eq!(r.cuenta(0, Cuenta::OfertasIgnoradas), 1);
}

#[test]
fn una_oferta_con_la_ventana_ya_cerrada_se_ignora() {
    let mut r = Red::conectada(&[&A, &B], Modo::Honesto, &[]);
    r.mudos.insert(1);
    r.preguntar(0, 1, 1_000, 3_000);
    let ask_id = texto_de(
        &r.enviadas
            .iter()
            .find(|(_, s)| s.tipo == TipoMensaje::Ask)
            .unwrap()
            .1
            .payload,
        "ask_id",
    );
    // La pregunta sigue viva mientras haya una ranura en curso: se cierra la ventana con una
    // sesión abierta (oferta tardía de un segundo par que no debe abrir otra).
    let oferta = |peer: &str| {
        Sobre::nuevo(
            TipoMensaje::Offers,
            objeto([
                ("ask_id", Valor::Texto(ask_id.clone())),
                ("peer_id", Valor::Texto(peer.to_owned())),
                ("owner", Valor::Texto(B.owner.to_owned())),
            ]),
            None,
        )
    };
    r.bancos[0].azar.agotado = false;
    r.modo = Modo::Retiene;
    r.dar(0, del_broker(oferta("peer-b")));
    r.avanzar(1_000);
    r.dar(0, del_broker(oferta("peer-tarde")));
    assert_eq!(r.cuenta(0, Cuenta::OfertasIgnoradas), 1);
    assert_eq!(r.relays_de_fase("apreton"), 1);
}

#[test]
fn sin_azar_no_se_abre_la_sesion_de_una_oferta() {
    let mut r = Red::conectada(&[&A, &B], Modo::Honesto, &[1]);
    r.mudos.insert(1);
    r.preguntar(0, 1, 60_000, 90_000);
    let ask_id = texto_de(
        &r.enviadas
            .iter()
            .find(|(_, s)| s.tipo == TipoMensaje::Ask)
            .unwrap()
            .1
            .payload,
        "ask_id",
    );
    r.bancos[0].azar.agotado = true;
    let oferta = objeto([
        ("ask_id", Valor::Texto(ask_id)),
        ("peer_id", Valor::Texto(B.peer.to_owned())),
        ("owner", Valor::Texto(B.owner.to_owned())),
    ]);
    r.dar(
        0,
        del_broker(Sobre::nuevo(TipoMensaje::Offers, oferta, None)),
    );
    assert_eq!(r.eventos(0, "oferta_sin_azar"), 1);
    assert_eq!(r.cuenta(0, Cuenta::SesionesNoAbiertas), 1);
    // La ranura falló y la pregunta (audiencia 1, ya contestada por esa oferta) se resuelve vacía.
    assert_eq!(r.respuestas.len(), 1);
    assert_eq!(r.respuestas[0].2.resultados, Some(Vec::new()));
}
