//! El flujo normal de una sesión de extremo a extremo, los plazos y lo que no debe salir en
//! `Debug`.

use super::*;
use crate::colmena::rele::registro::RegistroInterno;

#[test]
fn apreton_y_entrega_de_extremo_a_extremo() {
    let mut e = Escena::nueva();
    let (mut sa, m1) = Escena::abrir(datos_del_iniciador());
    // Mensaje 1: la lista completa de suites y 32 bytes (la efímera, carga vacía sin cifrar).
    let CuerpoRele::Apreton {
        suites: Some(s),
        datos,
    } = &m1.cuerpo
    else {
        panic!("{:?}", m1.cuerpo)
    };
    assert_eq!(s, &ListaDeSuites::admitidas());
    assert_eq!(
        datos.bytes(),
        ClavePrivadaX25519::desde_bytes([0x10; 32])
            .publica()
            .bytes()
    );
    assert_eq!(m1.sesion, sesion_id());
    assert_eq!(m1.ask_id, ask_id());

    let (mut sb, s2) = e.responder(m1, datos_del_respondedor());
    let m2 = la_enviada(&s2);
    assert!(matches!(
        m2.cuerpo,
        CuerpoRele::Apreton { suites: None, .. }
    ));
    assert_eq!(m2.par, A.id(), "B contesta a quien le escribió");

    let s3 = e.a_recibe(&mut sa, m2, INICIO);
    let m3 = la_enviada(&s3);
    assert!(fin(&s3).is_none());

    // Solo tras verificar el mensaje 3 sale la entrega: dos trozos y después `Servida`.
    let s4 = e.b_recibe(&mut sb, m3, INICIO);
    let trozos = enviadas(&s4);
    assert_eq!(trozos.len(), 2, "la evidencia larga obliga a dos trozos");
    assert!(matches!(s4.last(), Some(SalidaDeSesion::Servida { .. })));
    match s4.last() {
        Some(SalidaDeSesion::Servida { dueno, spark_ids }) => {
            assert_eq!(dueno, A.owner, "el dueño es el del carnet verificado");
            let ids: Vec<IdMemoria> = sparks().iter().map(|s| s.id).collect();
            assert_eq!(spark_ids, &ids);
        }
        otro => panic!("{otro:?}"),
    }

    assert!(e.a_recibe(&mut sa, trozos[0].clone(), INICIO).is_empty());
    let s6 = e.a_recibe(&mut sa, trozos[1].clone(), INICIO);
    let acuse = la_enviada(&s6);
    match fin(&s6) {
        Some(FinDeSesion::Entregada(entrega)) => {
            assert_eq!(entrega.dueno, B.owner);
            assert_eq!(entrega.par, B.id());
            assert_eq!(entrega.sparks_validos, 3);
            let esperados: Vec<Valor> = sparks().iter().map(SparkCompartido::a_json).collect();
            assert_eq!(entrega.sparks, esperados);
        }
        otro => panic!("{otro:?}"),
    }
    assert!(
        sa.terminada(),
        "tras el acuse el iniciador olvida la sesión"
    );

    let s7 = e.b_recibe(&mut sb, acuse, INICIO);
    assert_eq!(fin(&s7), Some(FinDeSesion::Acusada { sparks_validos: 3 }));
    assert!(sb.terminada());
    // Cada extremo pidió su carnet UNA vez, justo para el mensaje que lo lleva.
    assert_eq!(e.a.credencial.pedidos, 1);
    assert_eq!(e.b.credencial.pedidos, 1);
}

#[test]
fn una_entrega_vacia_tambien_se_acusa() {
    let mut e = Escena::nueva();
    let (mut sa, m1) = Escena::abrir(datos_del_iniciador());
    let mut datos = datos_del_respondedor();
    datos.sparks.clear();
    let (mut sb, s2) = e.responder(m1, datos);
    let m3 = la_enviada(&e.a_recibe(&mut sa, la_enviada(&s2), INICIO));
    let s4 = e.b_recibe(&mut sb, m3, INICIO);
    let trozo = la_enviada(&s4);
    let s5 = e.a_recibe(&mut sa, trozo, INICIO);
    match fin(&s5) {
        Some(FinDeSesion::Entregada(entrega)) => {
            assert!(entrega.sparks.is_empty());
            assert_eq!(entrega.sparks_validos, 0);
        }
        otro => panic!("{otro:?}"),
    }
    let s6 = e.b_recibe(&mut sb, la_enviada(&s5), INICIO);
    assert_eq!(fin(&s6), Some(FinDeSesion::Acusada { sparks_validos: 0 }));
}

#[test]
fn una_sesion_terminada_no_produce_nada() {
    let mut e = Escena::nueva();
    let (mut sa, mut sb, entrega) = e.apreton_completo();
    let trozos = enviadas(&entrega);
    e.a_recibe(&mut sa, trozos[0].clone(), INICIO);
    let s = e.a_recibe(&mut sa, trozos[1].clone(), INICIO);
    assert!(sa.terminada());
    assert_eq!(sa.proximo_vencimiento(), None);
    // Ni tramas, ni plazos, ni errores del bróker: nada.
    assert!(e.a_recibe(&mut sa, trozos[1].clone(), INICIO).is_empty());
    assert!(sa
        .entrada(EntradaDeSesion::Vencimiento, &mut e.a.ctx(tras(600_000)))
        .is_empty());
    let acuse = la_enviada(&s);
    e.b_recibe(&mut sb, acuse.clone(), INICIO);
    assert!(sb.terminada());
    assert!(e.b_recibe(&mut sb, acuse, INICIO).is_empty());
}

#[test]
fn el_relay_error_de_esta_sesion_la_termina_y_el_de_otra_se_ignora() {
    let mut e = Escena::nueva();
    let (mut sa, _m1) = Escena::abrir(datos_del_iniciador());
    let ajeno = RelayError {
        sesion: SesionId::desde_bytes([9; 16]),
        codigo: CodigoErrorRelay::NoPeer,
        mensaje: None,
    };
    assert!(sa
        .entrada(EntradaDeSesion::ErrorDelBroker(ajeno), &mut e.a.ctx(INICIO))
        .is_empty());
    assert!(!sa.terminada());
    let propio = RelayError {
        sesion: sesion_id(),
        codigo: CodigoErrorRelay::ParDesconectado,
        mensaje: None,
    };
    let s = sa.entrada(
        EntradaDeSesion::ErrorDelBroker(propio),
        &mut e.a.ctx(INICIO),
    );
    assert_eq!(
        s,
        vec![SalidaDeSesion::Fin(FinDeSesion::Fallida(
            FalloDeSesion::Broker(CodigoErrorRelay::ParDesconectado)
        ))]
    );
    assert!(sa.terminada());
}

#[test]
fn el_respondedor_tiene_10_s_para_el_mensaje_3() {
    let mut e = Escena::nueva();
    let (mut sa, m1) = Escena::abrir(datos_del_iniciador());
    let (mut sb, s2) = e.responder(m1, datos_del_respondedor());
    assert_eq!(sb.proximo_vencimiento(), Some(INICIO.monotono_ms + 10_000));
    let m3 = la_enviada(&e.a_recibe(&mut sa, la_enviada(&s2), INICIO));
    // Un milisegundo antes aún vale; justo en el plazo, no.
    let mut sb2 = {
        let (mut sa, m1) = Escena::abrir(datos_del_iniciador());
        let (sb, s2) = e.responder(m1, datos_del_respondedor());
        e.a_recibe(&mut sa, la_enviada(&s2), INICIO);
        sb
    };
    let s = e.b_recibe(&mut sb2, m3.clone(), tras(9_999));
    assert!(servida(&s));
    let s = e.b_recibe(&mut sb, m3, tras(10_000));
    assert!(!servida(&s), "un mensaje 3 tardío no sirve nada");
    assert_eq!(codigo_del_aborto(&la_enviada(&s)), CodigoDeAborto::Abortado);
    assert_eq!(fallo_local(&s), ErrorRele::Plazo);
}

#[test]
fn el_iniciador_vive_como_mucho_la_pregunta_o_la_oferta() {
    let mut e = Escena::nueva();
    let (mut sa, _m1) = Escena::abrir(datos_del_iniciador());
    assert_eq!(sa.proximo_vencimiento(), Some(INICIO.monotono_ms + 60_000));
    assert!(sa
        .entrada(EntradaDeSesion::Vencimiento, &mut e.a.ctx(tras(59_999)))
        .is_empty());
    let s = sa.entrada(EntradaDeSesion::Vencimiento, &mut e.a.ctx(tras(60_000)));
    assert_eq!(codigo_del_aborto(&la_enviada(&s)), CodigoDeAborto::Abortado);
    assert_eq!(fallo_local(&s), ErrorRele::Plazo);

    // El plazo de la oferta recorta la vida.
    let mut datos = datos_del_iniciador();
    datos.plazo_de_la_oferta_ms = INICIO.monotono_ms + 50;
    let (mut sa, _m1) = Escena::abrir(datos);
    assert_eq!(sa.proximo_vencimiento(), Some(INICIO.monotono_ms + 50));
    let s = sa.entrada(EntradaDeSesion::Vencimiento, &mut e.a.ctx(tras(50)));
    assert_eq!(fallo_local(&s), ErrorRele::Plazo);
}

#[test]
fn una_trama_que_llega_tarde_no_cuenta() {
    let mut e = Escena::nueva();
    let (mut sa, m1) = Escena::abrir(datos_del_iniciador());
    let (_sb, s2) = e.responder(m1, datos_del_respondedor());
    let s = e.a_recibe(&mut sa, la_enviada(&s2), tras(60_000));
    assert_eq!(fallo_local(&s), ErrorRele::Plazo);
    assert_eq!(e.a.credencial.pedidos, 0, "ni siquiera llegó a firmar");
}

#[test]
fn sin_acuse_en_10_s_el_respondedor_cierra_con_plazo() {
    let mut e = Escena::nueva();
    let (_sa, mut sb, entrega) = e.apreton_completo();
    assert!(servida(&entrega));
    assert_eq!(sb.proximo_vencimiento(), Some(INICIO.monotono_ms + 10_000));
    let s = sb.entrada(EntradaDeSesion::Vencimiento, &mut e.b.ctx(tras(10_000)));
    // Con el canal abierto, el aviso es un `CIERRE` autenticado (en `datos`), no un aborto.
    assert!(matches!(la_enviada(&s).cuerpo, CuerpoRele::Datos { .. }));
    assert_eq!(fallo_local(&s), ErrorRele::Plazo);
}

#[test]
fn el_cierre_autenticado_lo_entiende_el_otro_extremo() {
    // El iniciador recibe un trozo y después vence su plazo: su `CIERRE(plazo)` descifra en el
    // respondedor y termina su sesión como cierre del par.
    let mut e = Escena::nueva();
    let (mut sa, mut sb, entrega) = e.apreton_completo();
    let trozos = enviadas(&entrega);
    e.a_recibe(&mut sa, trozos[0].clone(), INICIO);
    let s = sa.entrada(EntradaDeSesion::Vencimiento, &mut e.a.ctx(tras(60_000)));
    let cierre = la_enviada(&s);
    let s = e.b_recibe(&mut sb, cierre, tras(1));
    assert_eq!(
        fin(&s),
        Some(FinDeSesion::Fallida(FalloDeSesion::CierreDelPar(
            CodigoDeCierreRele::Plazo
        )))
    );
}

#[test]
fn sin_carnet_propio_no_se_firma_y_se_aborta() {
    let mut e = Escena::nueva();
    e.b.credencial.carnet = Err("panel inalcanzable".into());
    let (_sa, m1) = Escena::abrir(datos_del_iniciador());
    let (sb, s) = e.responder(m1, datos_del_respondedor());
    assert!(sb.terminada());
    assert_eq!(codigo_del_aborto(&la_enviada(&s)), CodigoDeAborto::Abortado);
    assert_eq!(
        fallo_local(&s),
        ErrorRele::CarnetPropio("panel inalcanzable".into())
    );
}

#[test]
fn la_entrega_que_no_cabe_se_cierra_con_demasiado_grande() {
    // El documento propio pasa de `MAX_DOCUMENTO`: con el canal ya abierto, `CIERRE`.
    let mut e = Escena::nueva();
    let (mut sa, m1) = Escena::abrir(datos_del_iniciador());
    let mut datos = datos_del_respondedor();
    datos.sparks[1].evidence = Some("x".repeat(crate::colmena::protocolo::MAX_DOCUMENTO));
    let (mut sb, s2) = e.responder(m1, datos);
    let m3 = la_enviada(&e.a_recibe(&mut sa, la_enviada(&s2), INICIO));
    let s = e.b_recibe(&mut sb, m3, INICIO);
    assert!(!servida(&s));
    let cierre = la_enviada(&s);
    assert_eq!(fallo_local(&s), ErrorRele::DemasiadoGrande("documento"));
    let s = e.a_recibe(&mut sa, cierre, INICIO);
    assert_eq!(
        fin(&s),
        Some(FinDeSesion::Fallida(FalloDeSesion::CierreDelPar(
            CodigoDeCierreRele::DemasiadoGrande
        )))
    );
}

#[test]
fn el_registro_del_tope_ha_de_ser_un_cierre() {
    // 63 registros de datos caben; el 64 solo puede ser `CIERRE` y el 65 no existe.
    let (mut i, mut r) = canales();
    let mut emisor = transporte::Transporte::nuevo(i.remove(0));
    let mut receptor = transporte::Transporte::nuevo(r.remove(0));
    let acuse = RegistroInterno::Acuse { sparks_validos: 0 };
    for _ in 0..63 {
        let d = emisor.enviar(&acuse).unwrap();
        receptor.recibir(&d).unwrap();
    }
    assert_eq!(emisor.enviados(), 63);
    assert_eq!(emisor.enviar(&acuse), Err(ErrorRele::Agotado));
    let cierre = emisor.cerrar(CodigoDeCierreRele::Agotado).unwrap();
    assert!(matches!(
        receptor.recibir(&cierre),
        Ok(RegistroInterno::Cierre {
            codigo: CodigoDeCierreRele::Agotado,
            ..
        })
    ));
    assert_eq!(
        emisor.cerrar(CodigoDeCierreRele::Agotado),
        Err(ErrorRele::Agotado)
    );
}

#[test]
fn el_receptor_rechaza_un_registro_64_que_no_es_cierre() {
    // Un emisor tramposo (sin el tope) manda 64 acuses: el 64 es formato en el receptor.
    let (mut i, mut r) = canales();
    let mut canal = i.remove(0);
    let mut receptor = transporte::Transporte::nuevo(r.remove(0));
    let acuse = RegistroInterno::Acuse { sparks_validos: 0 }
        .codificar()
        .unwrap();
    for _ in 0..63 {
        let d = DatosRele::nuevo(canal.cifrar(&acuse).unwrap()).unwrap();
        receptor.recibir(&d).unwrap();
    }
    let d = DatosRele::nuevo(canal.cifrar(&acuse).unwrap()).unwrap();
    assert!(matches!(receptor.recibir(&d), Err(ErrorRele::Formato(_))));
}

/// Dos canales emparejados (iniciador, respondedor) de un apretón crudo.
fn canales() -> (Vec<crate::cifra::CanalNoise>, Vec<crate::cifra::CanalNoise>) {
    let mut i = apreton_crudo(RolNoise::Iniciador, claves_de_a());
    let mut r = apreton_crudo(RolNoise::Respondedor, claves_de_b());
    let m1 = i.escribir(|_| Vec::new()).unwrap();
    r.leer(&m1).unwrap();
    let m2 = r.escribir(|_| Vec::new()).unwrap();
    i.leer(&m2).unwrap();
    let m3 = i.escribir(|_| Vec::new()).unwrap();
    r.leer(&m3).unwrap();
    (vec![i.terminar().unwrap().0], vec![r.terminar().unwrap().0])
}

#[test]
fn el_debug_no_ensena_secretos() {
    let datos = datos_del_iniciador();
    let claves = claves_de_a();
    let t_hex = "5a".repeat(32);
    let t_b64 = base64url_codificar(&T);
    for texto in [format!("{datos:?}"), format!("{claves:?}")] {
        assert!(!texto.contains(&t_hex), "{texto}");
        assert!(!texto.contains(&t_b64), "{texto}");
        assert!(!texto.contains("16, 16, 16"), "{texto}");
        assert!(!texto.contains("17, 17, 17"), "{texto}");
    }
    let mut e = Escena::nueva();
    let (sa, sb, _) = e.apreton_completo();
    for texto in [format!("{sa:?}"), format!("{sb:?}")] {
        assert!(texto.contains("SesionRele"), "{texto}");
        assert!(
            !texto.contains(&t_hex) && !texto.contains(&t_b64),
            "{texto}"
        );
    }
}
