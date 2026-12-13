//! Los casos adversos de 7.4 que se pueden provocar con un bróker real por medio: cada modo hostil
//! del bróker de prueba, la trama de 98 305 bytes en los dos sentidos y la relación de pregunta
//! que exige el bróker (`no_autorizado`).
//!
//! Regla común: en un caso adverso NADA se adopta ni se cobra, y el fallo deja contador o línea.

use super::*;

/// A (sin Sparks) y B (con los tres) contra un bróker en `modo`, y la respuesta a una pregunta de A.
fn con_modo(modo: Modo) -> (Broker, Nodo, Nodo, ResultadoDelAsker) {
    let broker = Broker::en_modo(modo);
    let a = Nodo::conectado(&broker, "a@e2e.test", "7", false);
    let b = Nodo::conectado(&broker, "b@e2e.test", "7", true);
    let r = a.preguntar();
    (broker, a, b, r)
}

/// A cerró la sesión con un `aborto formato` en claro (registro inválido: canal roto).
fn a_aborto_con_formato(broker: &Broker, a: &Nodo) {
    assert!(broker.esperar_relay(&a.peer_id(), "aborto", "formato"));
    assert!(a.cuenta(Cuenta::SesionesAbortadas) >= 1);
}

#[test]
fn reordenar_dos_registros_no_adopta_nada() {
    let (broker, a, _b, r) = con_modo(Modo::Reordena);
    nada_adoptado(&broker, &a, &r);
    a_aborto_con_formato(&broker, &a);
}

#[test]
fn duplicar_un_registro_no_adopta_nada() {
    let (broker, a, _b, r) = con_modo(Modo::Duplica);
    nada_adoptado(&broker, &a, &r);
    a_aborto_con_formato(&broker, &a);
}

#[test]
fn alterar_un_bit_no_adopta_nada() {
    let (broker, a, _b, r) = con_modo(Modo::Altera);
    nada_adoptado(&broker, &a, &r);
    a_aborto_con_formato(&broker, &a);
}

#[test]
fn truncar_el_ultimo_trozo_agota_el_plazo_con_deliver_failed() {
    let (broker, a, _b, r) = con_modo(Modo::Trunca);
    nada_adoptado(&broker, &a, &r);
    assert!(a.eventos("deliver_failed") >= 1);
    assert_eq!(a.cuenta_de(Cuenta::FallosPropios, "plazo"), 1);
}

#[test]
fn un_aborto_inventado_sin_suite_comun_es_suite_incompatible() {
    let (broker, a, b, r) = con_modo(Modo::InventaAborto);
    nada_adoptado(&broker, &a, &r);
    assert_eq!(a.cuenta(Cuenta::SuiteIncompatible), 1);
    assert_eq!(a.eventos("suite_incompatible"), 1);
    // El bróker se tragó la apertura: B no llegó a abrir sesión.
    assert_eq!(b.diario().servidas.len(), 0);
}

#[test]
fn una_degradacion_de_suite_la_rechaza_el_respondedor() {
    let (broker, a, b, r) = con_modo(Modo::Degrada);
    nada_adoptado(&broker, &a, &r);
    assert!(broker.esperar_relay(&b.peer_id(), "aborto", "degradacion"));
    assert!(b.diario().servidas.is_empty());
}

#[test]
fn cambiar_el_vector_del_probe_hace_fallar_la_entrega() {
    let (broker, a, b, r) = con_modo(Modo::CambiaVector);
    nada_adoptado(&broker, &a, &r);
    assert!(a.eventos("deliver_failed") >= 1);
    assert!(
        b.diario().servidas.is_empty(),
        "nada servido sin mensaje 3 válido"
    );
}

#[test]
fn un_owner_falso_en_offers_no_atribuye_ni_adopta() {
    let (broker, a, b, r) = con_modo(Modo::OwnerFalso);
    nada_adoptado(&broker, &a, &r);
    assert!(a.eventos("deliver_failed") >= 1);
    assert!(b.diario().servidas.is_empty());
}

#[test]
fn un_broker_sin_from_deja_la_pregunta_vacia_y_las_tramas_descartadas() {
    let (broker, a, b, r) = con_modo(Modo::SinFrom);
    nada_adoptado(&broker, &a, &r);
    assert!(b.llega(|e| e.nodo.as_ref().is_some_and(|n| n
        .contadores
        .valor_de(Cuenta::TramasDescartadas, "falta_campo")
        >= 1)));
    assert_eq!(b.estado().nodo.unwrap().sesiones_respondedoras, 0);
}

#[test]
fn un_broker_que_no_reenvia_el_ask_tag_recibe_tengo_false() {
    let (broker, a, b, r) = con_modo(Modo::SinAskTag);
    assert_eq!(r.resultados, Some(Vec::new()));
    assert!(b.llega(|e| e
        .nodo
        .as_ref()
        .is_some_and(|n| n.contadores.valor(Cuenta::ProbesSinTag) == 1)));
    assert_eq!(
        b.diario().emparejados,
        0,
        "sin etiqueta ni se consulta el almacén"
    );
    assert!(
        broker.esperar_n(1, "match", |m| texto(m, "de") == b.peer_id()
            && m.campo("tengo").and_then(Valor::como_booleano) == Some(false))
    );
    nada_adoptado(&broker, &a, &r);
}

#[test]
fn un_par_de_otro_tenant_colado_por_el_broker_no_recibe_nada() {
    let broker = Broker::en_modo(Modo::RutaCruzada);
    let a = Nodo::conectado(&broker, "a@e2e.test", "7", true);
    let c = Nodo::conectado(&broker, "c@e2e.test", "8", false);
    let r = c.preguntar();
    nada_adoptado(&broker, &c, &r);
    assert_eq!(c.cuenta_de(Cuenta::ApretonesFallidos, "tenant"), 1);
    assert!(a.diario().servidas.is_empty(), "A no sirvió nada a C");
    assert_eq!(
        broker.relays(&a.peer_id(), "datos", ""),
        0,
        "ni un registro de datos cruzó la frontera"
    );
}

#[test]
fn una_trama_inflada_por_un_broker_laxo_aborta_la_sesion() {
    let (broker, a, _b, r) = con_modo(Modo::Infla);
    nada_adoptado(&broker, &a, &r);
    assert_eq!(
        a.cuenta_de(Cuenta::TramasDescartadas, "demasiado_grande"),
        1
    );
    a_aborto_con_formato(&broker, &a);
}

#[test]
fn el_broker_rechaza_la_trama_de_98305_bytes_y_la_relacion_inexistente() {
    let broker = Broker::lanzar();
    let b = Nodo::conectado(&broker, "b@e2e.test", "7", true);
    let hogar = crate::comun::dir_temporal("colmena-e2e-crudo");
    let _limpia = crate::comun::Limpieza(hogar.clone());
    let intruso = alta(&broker, &hogar, "x@e2e.test", "7");
    let mut crudo = Crudo::conectar(&broker, &intruso);

    // Sin pregunta ni oferta de por medio, no hay sesión que abrir con B (4.1, paso 3).
    crudo.enviar(&relay_crudo(
        &b.peer_id(),
        "sin-pregunta",
        "apreton",
        &[1; 32],
    ));
    let e = crudo.esperar("relay_error").unwrap();
    assert_eq!(texto(&e, "code"), "no_autorizado");

    // Una trama de un byte más que el tope no se reenvía (3.6). El relleno va en el `ask_id`: el
    // bróker mide el texto ANTES de mirar la forma, como exige 4.1.
    let base = relay_crudo(&b.peer_id(), "", "apreton", &[]);
    let trama = relay_crudo(
        &b.peer_id(),
        &"x".repeat(98_305 - base.len()),
        "apreton",
        &[],
    );
    assert_eq!(trama.len(), 98_305);
    crudo.enviar(&trama);
    let e = crudo.esperar("relay_error").unwrap();
    assert_eq!(texto(&e, "code"), "demasiado_grande");
    // B no recibió nada de esto.
    assert_eq!(b.cuenta(Cuenta::TramasSinSesion), 0);
    assert_eq!(b.estado().nodo.unwrap().sesiones_respondedoras, 0);
}
