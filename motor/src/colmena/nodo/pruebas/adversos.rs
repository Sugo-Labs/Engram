//! Los casos adversos de 7.4 que le tocan al nodo (un bróker hostil, un par hostil, plazos y
//! caducidades) y los fallos inyectados de 7.5 que son del nodo: usar el `owner` de `offers`,
//! renovar una vez por oferta en vez de por pregunta y registrar la entrega antes de verificar.
//!
//! Regla común: en cualquier caso adverso NADA se adopta (ni se registra como servido ni se
//! cobra) y el fallo deja contador y línea de registro.

use super::topes::{abortos_en_claro, apreton_de_pregunta};
use super::*;
use crate::colmena::rele::suite::{NombreDeSuite, Suite};
use crate::colmena::rele::trama::{AskId, SesionId};

/// Un `relay` bróker a nodo de `desde` con ese cuerpo, para la sesión (`ask_id`, `sesion`).
pub(super) fn relay_del_par(desde: &Nodo, ask_id: &str, sesion: &str, cuerpo: CuerpoRele) -> Sobre {
    relay_de(&TramaRele {
        par: desde.id(),
        ask_id: AskId::nuevo(ask_id).unwrap(),
        sesion: SesionId::desde_texto(sesion).unwrap(),
        suite: NombreDeSuite::from(Suite::ColmenaRele1),
        cuerpo,
    })
}

/// (destino, sesión, ask_id) del apretón más reciente que mandó el nodo `i`.
pub(super) fn ultimo_apreton(r: &Red, i: usize) -> (String, String, String) {
    let (_, s) = r
        .enviadas
        .iter()
        .rev()
        .find(|(n, s)| {
            *n == i && s.tipo == TipoMensaje::Relay && texto_de(&s.payload, "fase") == "apreton"
        })
        .expect("el nodo mandó un apretón");
    (
        texto_de(&s.payload, "to"),
        texto_de(&s.payload, "sesion"),
        texto_de(&s.payload, "ask_id"),
    )
}

/// A (nodo 0) pregunta con la red reteniendo los `relay`: devuelve la sesión y el `ask_id` del
/// primer apretón, que queda retenido para B.
pub(super) fn pregunta_retenida(r: &mut Red, respuesta: u64) -> (String, String) {
    r.preguntar(0, respuesta, 60_000, 90_000);
    let (_, sesion, ask_id) = ultimo_apreton(r, 0);
    (sesion, ask_id)
}

/// Lleva la sesión retenida de A hasta que A ha mandado el mensaje 3 (queda retenido).
pub(super) fn hasta_el_mensaje_3(r: &mut Red) {
    assert!(r.soltar(), "mensaje 1");
    assert!(r.soltar(), "mensaje 2");
}

fn nada_adoptado(r: &Red, i: usize) {
    assert_eq!(r.sparks_recibidos(i), 0);
    assert_eq!(r.cuenta(i, Cuenta::EntregasRecibidas), 0);
    assert!(
        r.usos.iter().all(|(n, _)| *n != i),
        "no se cobra lo que no se adoptó"
    );
}

pub(super) fn con_modo(modo: Modo) -> Red {
    let mut r = Red::conectada(&[&A, &B], modo, &[1]);
    r.preguntar(0, 1, 2_000, 3_000);
    r.avanzar(3_000);
    r
}

#[test]
fn reordenar_dos_registros_no_adopta_nada() {
    let r = con_modo(Modo::Reordena);
    nada_adoptado(&r, 0);
    assert_eq!(r.respuestas.len(), 1);
    assert_eq!(r.cuenta(0, Cuenta::SesionesAbortadas), 1);
}

#[test]
fn duplicar_un_registro_no_adopta_nada() {
    let r = con_modo(Modo::Duplica);
    nada_adoptado(&r, 0);
    assert_eq!(r.respuestas.len(), 1);
    assert_eq!(r.cuenta(0, Cuenta::SesionesAbortadas), 1);
}

#[test]
fn truncar_el_ultimo_registro_agota_el_plazo_y_no_adopta_nada() {
    let r = con_modo(Modo::Trunca);
    nada_adoptado(&r, 0);
    assert_eq!(r.eventos(0, "deliver_failed"), 1);
    assert_eq!(
        r.bancos[0]
            .nucleo
            .contadores()
            .valor_de(Cuenta::FallosPropios, "plazo"),
        1
    );
    assert_eq!(r.respuestas.len(), 1);
}

#[test]
fn alterar_un_bit_de_un_registro_no_adopta_nada() {
    let r = con_modo(Modo::Altera);
    nada_adoptado(&r, 0);
    assert_eq!(r.respuestas.len(), 1);
    assert!(r.cuenta(0, Cuenta::SesionesAbortadas) >= 1);
}

#[test]
fn cambiar_el_vector_del_probe_hace_fallar_la_entrega() {
    let r = con_modo(Modo::CambiaVector);
    // B emparejó con un vector distinto del que ligó A en el prólogo.
    let (_, v) = r.vectores.iter().find(|(i, _)| *i == 1).unwrap();
    assert_ne!(v[0], VECTOR[0]);
    nada_adoptado(&r, 0);
    assert_eq!(r.eventos(0, "deliver_failed"), 1);
}

#[test]
fn un_owner_falso_en_offers_no_atribuye_ni_adopta() {
    let r = con_modo(Modo::OwnerFalso);
    // El `owner` de `offers` es palabra del bróker: si no coincide con el del carnet, aborta.
    nada_adoptado(&r, 0);
    assert_eq!(r.eventos(0, "deliver_failed"), 1);
    assert_eq!(r.cuenta(0, Cuenta::SesionesAbortadas), 1);
    assert!(
        r.registros.is_empty(),
        "B no sirve a quien aborta antes del mensaje 3"
    );
}

#[test]
fn un_aborto_inventado_sin_suite_comun_es_suite_incompatible() {
    let r = con_modo(Modo::InventaAborto);
    nada_adoptado(&r, 0);
    assert_eq!(r.cuenta(0, Cuenta::SuiteIncompatible), 1);
    assert_eq!(r.cuenta(0, Cuenta::ReintentosDeSuite), 0);
    assert_eq!(r.eventos(0, "suite_incompatible"), 1);
    assert_eq!(
        r.bancos[0]
            .nucleo
            .contadores()
            .valor_de(Cuenta::AbortosRecibidos, "suite_desconocida"),
        1
    );
    assert_eq!(r.respuestas.len(), 1);
}

#[test]
fn un_broker_sin_from_descarta_la_trama_y_la_pregunta_vence_vacia() {
    let r = con_modo(Modo::SinFrom);
    nada_adoptado(&r, 0);
    // Se descartan el mensaje 1 y el aborto con el que A cierra al vencer su plazo: ninguno trae
    // `from`, así que B no puede ni abrir sesión ni saber de quién es.
    assert_eq!(
        r.bancos[1]
            .nucleo
            .contadores()
            .valor_de(Cuenta::TramasDescartadas, "falta_campo"),
        2
    );
    assert_eq!(r.bancos[1].nucleo.instantanea().sesiones_respondedoras, 0);
    assert_eq!(r.respuestas.len(), 1);
}

#[test]
fn un_broker_que_no_reenvia_el_ask_tag_recibe_tengo_false_y_se_cuenta() {
    let mut r = Red::conectada(&[&A, &B], Modo::SinAskTag, &[1]);
    r.preguntar(0, 1, 2_000, 3_000);
    assert_eq!(r.cuenta(1, Cuenta::ProbesSinTag), 1);
    let (_, m) = &r.matches[0];
    assert_eq!(
        m.payload.campo("tengo").and_then(Valor::como_booleano),
        Some(false)
    );
    // Sin ofertas la pregunta se resuelve en el acto y vacía; B no emparejó contra el almacén.
    assert_eq!(r.respuestas[0].2.resultados, Some(Vec::new()));
    assert!(r.vectores.is_empty());
}

#[test]
fn un_par_de_otro_tenant_no_recibe_nada_aunque_el_broker_lo_cuele() {
    // El bróker hostil mete a A (tenant 7) en la audiencia de C (tenant 8): A ofrece, C abre sesión
    // y rechaza el carnet de A en el paso del tenant (el tenant propio sale del carnet propio,
    // nunca del `welcome`). C aborta antes de mandar su mensaje 3: nada se sirve ni se cruza.
    let mut r = Red::conectada(&[&A, &B, &C], Modo::RutaCruzada, &[0]);
    r.preguntar(2, 1, 2_000, 3_000);
    r.avanzar(3_000);
    nada_adoptado(&r, 2);
    assert!(r.registros.is_empty(), "A no sirvió nada a C");
    let c = r.bancos[2].nucleo.contadores();
    assert_eq!(c.valor_de(Cuenta::ApretonesFallidos, "tenant"), 1);
    assert_eq!(r.eventos(2, "deliver_failed"), 1);
    assert_eq!(
        r.bancos[0]
            .nucleo
            .contadores()
            .valor_de(Cuenta::AbortosRecibidos, "abortado"),
        1
    );
    assert_eq!(
        r.relays_de_fase("datos"),
        0,
        "ni un registro de datos cruzó la frontera"
    );
}

#[test]
fn repetir_el_mensaje_1_con_la_misma_sesion_se_ignora_y_se_cuenta() {
    let mut r = Red::conectada(&[&A, &B], Modo::Retiene, &[1]);
    pregunta_retenida(&mut r, 1);
    let (destino, m1) = r.retenidas[0].clone();
    r.soltar();
    r.dar(destino, del_broker(m1));
    assert_eq!(r.cuenta(1, Cuenta::TramasDuplicadas), 1);
    assert_eq!(r.bancos[1].nucleo.instantanea().sesiones_respondedoras, 1);
}

#[test]
fn un_apreton_de_una_pregunta_sin_preparados_recibe_aborto_caducada() {
    let mut r = Red::conectada(&[&A, &B], Modo::Retiene, &[1]);
    pregunta_retenida(&mut r, 1);
    let (_, m1) = r.retenidas.pop_front().unwrap();
    // Se cambia el ask_id del apretón por uno que B nunca preparó.
    let mut p = m1.payload.como_objeto().cloned().unwrap();
    p.insertar("ask_id", Valor::Texto(ask_de(99)));
    r.dar(
        1,
        del_broker(Sobre::nuevo(TipoMensaje::Relay, Valor::Objeto(p), None)),
    );
    assert_eq!(r.cuenta(1, Cuenta::SesionesCaducadas), 1);
    assert_eq!(r.relays_de_fase("aborto"), 1);
    assert_eq!(r.bancos[1].nucleo.instantanea().sesiones_respondedoras, 0);
}

#[test]
fn un_datos_o_un_aborto_sin_sesion_se_cuentan_y_jamas_se_contestan() {
    let mut r = Red::conectada(&[&B], Modo::Honesto, &[]);
    let antes = r.enviadas.len();
    let datos = CuerpoRele::Datos {
        datos: crate::colmena::rele::trama::DatosRele::nuevo(vec![1, 2, 3]).unwrap(),
    };
    let sesion = SesionId::desde_bytes([7; 16]).a_texto();
    r.dar(0, del_broker(relay_del_par(&A, &ask_de(1), &sesion, datos)));
    r.dar(
        0,
        del_broker(relay_del_par(&A, &ask_de(1), &sesion, aborto("abortado"))),
    );
    // Contestar a un aborto abriría un bucle de abortos.
    assert_eq!(r.cuenta(0, Cuenta::TramasSinSesion), 2);
    assert_eq!(r.enviadas.len(), antes, "no se contesta ni un byte");
}

#[test]
fn una_trama_ilegible_sin_sesion_conocida_solo_se_cuenta() {
    let mut r = Red::conectada(&[&B], Modo::Honesto, &[]);
    let antes = r.enviadas.len();
    let basura = Sobre::nuevo(
        TipoMensaje::Relay,
        objeto([("fase", Valor::Texto("apreton".into()))]),
        None,
    );
    r.dar(0, del_broker(basura));
    assert_eq!(
        r.bancos[0]
            .nucleo
            .contadores()
            .valor_de(Cuenta::TramasDescartadas, "falta_campo"),
        1
    );
    assert_eq!(r.enviadas.len(), antes);
}

#[test]
fn una_trama_de_98305_bytes_aborta_la_sesion_con_aborto_formato() {
    let mut r = Red::conectada(&[&A, &B], Modo::Retiene, &[1]);
    let (sesion, ask_id) = pregunta_retenida(&mut r, 1);
    // Un bróker en modo laxo entrega una trama que mide un byte más que el tope.
    let sobre = relay_del_par(&B, &ask_id, &sesion, aborto("abortado"));
    r.dar(
        0,
        Entrada::DelBroker {
            sobre,
            bytes: 98_305,
        },
    );
    assert_eq!(
        r.bancos[0]
            .nucleo
            .contadores()
            .valor_de(Cuenta::TramasDescartadas, "demasiado_grande"),
        1
    );
    assert_eq!(r.bancos[0].nucleo.instantanea().sesiones_iniciadoras, 0);
    let aborto_enviado = r
        .enviadas
        .iter()
        .find(|(n, s)| *n == 0 && texto_de(&s.payload, "fase") == "aborto")
        .expect("A avisa a B con un aborto en claro");
    assert_eq!(texto_de(&aborto_enviado.1.payload, "code"), "formato");
    nada_adoptado(&r, 0);
}

#[test]
fn un_relay_error_del_broker_termina_la_sesion_como_fallo() {
    let mut r = Red::conectada(&[&A, &B], Modo::Retiene, &[1]);
    let (sesion, _) = pregunta_retenida(&mut r, 1);
    let p = objeto([
        ("to", Valor::Texto(A.peer.to_owned())),
        ("sesion", Valor::Texto(sesion)),
        ("code", Valor::Texto("par_desconectado".to_owned())),
    ]);
    r.dar(
        0,
        del_broker(Sobre::nuevo(TipoMensaje::RelayError, p, None)),
    );
    assert_eq!(
        r.bancos[0]
            .nucleo
            .contadores()
            .valor_de(Cuenta::ErroresDeRelayRecibidos, "par_desconectado"),
        1
    );
    assert_eq!(r.bancos[0].nucleo.instantanea().sesiones_iniciadoras, 0);
    nada_adoptado(&r, 0);
}

#[test]
fn un_relay_error_de_una_sesion_ajena_o_ilegible_se_cuenta() {
    let mut r = Red::conectada(&[&A], Modo::Honesto, &[]);
    let ajena = objeto([
        (
            "sesion",
            Valor::Texto(SesionId::desde_bytes([9; 16]).a_texto()),
        ),
        ("code", Valor::Texto("no_peer".to_owned())),
    ]);
    r.dar(
        0,
        del_broker(Sobre::nuevo(TipoMensaje::RelayError, ajena, None)),
    );
    assert_eq!(r.cuenta(0, Cuenta::ErroresDeRelayAjenos), 1);
    r.dar(
        0,
        del_broker(Sobre::nuevo(TipoMensaje::RelayError, objeto([]), None)),
    );
    assert_eq!(
        r.bancos[0]
            .nucleo
            .contadores()
            .valor_de(Cuenta::TramasDescartadas, "falta_campo"),
        1
    );
}

// ---------------------------------------------------------------------------------------------
// Carnet caducado: renovación forzada una vez por pregunta (7.4 y 7.5)
// ---------------------------------------------------------------------------------------------

/// Una red A, B con la renovación preparada: lo que daría el panel al renovar el carnet de A.
pub(super) fn red_con_renovacion() -> Red {
    let mut r = Red::conectada(&[&A, &B], Modo::Retiene, &[1]);
    r.bancos[0].carnet_renovado = Some(crate::colmena::rele::sesion::pruebas::carnet(&A));
    r
}

pub(super) fn rechazo_de_carnet(
    r: &mut Red,
    desde: &Nodo,
    hacia: usize,
    sesion: &str,
    ask_id: &str,
) {
    let sobre = relay_del_par(desde, ask_id, sesion, aborto("carnet_caducado"));
    r.dar(hacia, del_broker(sobre));
}

#[test]
fn carnet_caducado_tras_el_mensaje_3_fuerza_la_renovacion_y_reintenta_con_sesion_nueva() {
    let mut r = red_con_renovacion();
    let (sesion, ask_id) = pregunta_retenida(&mut r, 1);
    hasta_el_mensaje_3(&mut r);
    // El m3 que A acaba de mandar lleva SU carnet: B lo rechaza por caducado.
    r.retenidas.clear();
    rechazo_de_carnet(&mut r, &B, 0, &sesion, &ask_id);
    assert_eq!(r.forzados, vec![0]);
    assert_eq!(r.cuenta(0, Cuenta::RenovacionesForzadas), 1);
    let (_, nueva, _) = ultimo_apreton(&r, 0);
    assert_ne!(nueva, sesion, "el reintento es una sesión nueva");

    // El reintento, con el carnet renovado, sale adelante.
    r.modo = Modo::Honesto;
    r.soltar();
    assert_eq!(r.sparks_recibidos(0), 3);
    assert_eq!(r.cuenta(0, Cuenta::EntregasRecibidas), 1);
    assert_eq!(r.cuenta(1, Cuenta::EntregasServidas), 1);
}

#[test]
fn un_segundo_rechazo_por_carnet_es_fallo_de_la_entrega() {
    let mut r = red_con_renovacion();
    let (sesion, ask_id) = pregunta_retenida(&mut r, 1);
    hasta_el_mensaje_3(&mut r);
    r.retenidas.clear();
    rechazo_de_carnet(&mut r, &B, 0, &sesion, &ask_id);
    // La sesión nueva también llega a mandar su mensaje 3 y también se rechaza.
    hasta_el_mensaje_3(&mut r);
    let (_, nueva, _) = ultimo_apreton(&r, 0);
    r.retenidas.clear();
    rechazo_de_carnet(&mut r, &B, 0, &nueva, &ask_id);
    assert_eq!(r.cuenta(0, Cuenta::RenovacionesForzadas), 1);
    assert_eq!(r.eventos(0, "deliver_failed"), 1);
    assert_eq!(r.sesiones_abiertas_por(0), 2, "no hay un tercer intento");
    assert_eq!(r.respuestas.len(), 1);
    nada_adoptado(&r, 0);
}

#[test]
fn un_carnet_rechazado_antes_del_mensaje_3_no_fuerza_renovacion() {
    let mut r = red_con_renovacion();
    let (sesion, ask_id) = pregunta_retenida(&mut r, 1);
    // Antes de mandar el 3 nadie ha visto aún el carnet de A: un `carnet_caducado` así no puede
    // ser legítimo y no debe convertirse en una petición al panel.
    r.soltar();
    r.retenidas.clear();
    rechazo_de_carnet(&mut r, &B, 0, &sesion, &ask_id);
    assert!(r.forzados.is_empty());
    assert_eq!(r.cuenta(0, Cuenta::RenovacionesForzadas), 0);
    assert_eq!(r.sesiones_abiertas_por(0), 1);
    assert_eq!(r.eventos(0, "deliver_failed"), 1);
}

#[test]
fn con_dos_ofertas_la_renovacion_se_fuerza_una_sola_vez_por_pregunta() {
    // Fallo inyectado de 7.5: forzar la renovación una vez por oferta en lugar de una por
    // pregunta convertiría a un bróker hostil en un generador de peticiones al panel.
    let mut r = Red::conectada(&[&A, &B, &D], Modo::Retiene, &[1, 2]);
    r.bancos[0].carnet_renovado = Some(crate::colmena::rele::sesion::pruebas::carnet(&A));
    r.preguntar(0, 1, 60_000, 90_000);
    let apretones: Vec<(String, String, String)> = r
        .enviadas
        .iter()
        .filter(|(n, s)| *n == 0 && texto_de(&s.payload, "fase") == "apreton")
        .map(|(_, s)| {
            (
                texto_de(&s.payload, "to"),
                texto_de(&s.payload, "sesion"),
                texto_de(&s.payload, "ask_id"),
            )
        })
        .collect();
    assert_eq!(apretones.len(), 2);
    // Mensajes 1 a B y D, luego sus mensajes 2 a A: A manda sus dos mensajes 3 y quedan retenidos.
    for _ in 0..4 {
        assert!(r.soltar());
    }
    r.retenidas.clear();
    for (to, sesion, ask_id) in &apretones {
        let desde: &Nodo = if to == B.peer { &B } else { &D };
        rechazo_de_carnet(&mut r, desde, 0, sesion, ask_id);
    }
    assert_eq!(r.forzados, vec![0]);
    assert_eq!(r.cuenta(0, Cuenta::RenovacionesForzadas), 1);
    assert_eq!(r.cuenta(0, Cuenta::RenovacionesNegadas), 1);
    assert_eq!(
        r.sesiones_abiertas_por(0),
        4,
        "las dos ofertas se reintentan una vez"
    );
}

/// B responde al mensaje 1 con su carnet en el 2 y A lo rechaza por caducado.
fn ronda_del_respondedor(r: &mut Red, k: u64) {
    // Tras un `avanzar` hay abortos de plazo retenidos de rondas anteriores: no son de esta.
    r.retenidas.clear();
    let (sesion, ask_id) = pregunta_retenida(r, k);
    assert!(r.soltar());
    r.retenidas.clear();
    rechazo_de_carnet(r, &A, 1, &sesion, &ask_id);
}

#[test]
fn el_respondedor_cura_su_carnet_como_mucho_una_vez_por_minuto() {
    let mut r = red_con_renovacion();
    r.bancos[1].carnet_renovado = Some(crate::colmena::rele::sesion::pruebas::carnet(&B));
    ronda_del_respondedor(&mut r, 1);
    assert_eq!(r.forzados, vec![1]);
    ronda_del_respondedor(&mut r, 2);
    assert_eq!(
        r.forzados,
        vec![1],
        "dentro del minuto no se vuelve a forzar"
    );
    assert_eq!(r.cuenta(1, Cuenta::RenovacionesNegadas), 1);
    r.avanzar(60_000);
    ronda_del_respondedor(&mut r, 3);
    eprintln!(
        "B: {:?}
{:?}",
        r.bancos[1].nucleo.contadores(),
        r.registro
    );
    assert_eq!(r.forzados, vec![1, 1]);
    assert_eq!(r.cuenta(1, Cuenta::RenovacionesForzadas), 2);
}

// ---------------------------------------------------------------------------------------------
// Fallos inyectados de 7.5 que son del nodo
// ---------------------------------------------------------------------------------------------

#[test]
fn la_entrega_no_se_registra_hasta_verificar_el_mensaje_3() {
    // Fallo inyectado de 7.5: registrar `hive_serves` antes de verificar el mensaje 3 anotaría
    // como servido a quien nunca llegó a probar quién era.
    let mut r = Red::conectada(&[&A, &B], Modo::Retiene, &[1]);
    pregunta_retenida(&mut r, 1);
    assert!(r.soltar(), "mensaje 1 a B");
    assert!(
        r.registros.is_empty(),
        "B ya contestó el 2 pero aún no verificó el 3"
    );
    assert_eq!(r.relays_de_fase("datos"), 0);
    assert!(r.soltar(), "mensaje 2 a A");
    assert!(r.registros.is_empty());
    assert!(r.soltar(), "mensaje 3 a B: ahora sí");
    assert_eq!(r.registros.len(), 1);
}

#[test]
fn la_entrega_se_atribuye_al_owner_del_carnet() {
    // Fallo inyectado de 7.5 «usar el `owner` de `offers` en vez del del carnet»: con un bróker
    // honesto los dos coinciden y el nodo no puede distinguirlos; la divergencia la rechaza la
    // sesión (`un_owner_falso_en_offers_no_atribuye_ni_adopta`). Aquí se fija que la entrega y el
    // `usage` llevan el dueño del carnet.
    let mut r = Red::conectada(&[&A, &B], Modo::Honesto, &[1]);
    r.preguntar(0, 1, 2_000, 3_000);
    let entregas = r.respuestas[0].2.resultados.as_ref().unwrap();
    assert_eq!(entregas[0].dueno.as_deref(), Some(B.owner));
    assert_eq!(texto_de(&r.usos[0].1.payload, "from"), B.owner);
}

// ---------------------------------------------------------------------------------------------
// Vida del lote preparado: se suelta al terminar su entrega y no antes
// ---------------------------------------------------------------------------------------------

#[test]
fn tras_el_acuse_el_lote_se_suelta_y_no_vuelve_a_servirse() {
    let mut r = Red::conectada(&[&A, &B], Modo::Honesto, &[1]);
    r.preguntar(0, 1, 2_000, 3_000);
    assert_eq!(r.cuenta(1, Cuenta::EntregasAcusadas), 1);
    assert_eq!(r.bancos[1].nucleo.instantanea().preparados, 0);
    // Una sesión nueva sobre la misma pregunta ya no encuentra lote: nada se sirve otra vez.
    let (_, _, ask_id) = ultimo_apreton(&r, 0);
    r.dar(1, apreton_de_pregunta(A.peer, 7, &ask_id));
    assert_eq!(abortos_en_claro(&r, "caducada"), 1);
    assert_eq!(r.cuenta(1, Cuenta::EntregasServidas), 1);
}

#[test]
fn servido_y_sin_acuse_no_se_ofrece_a_una_segunda_sesion_y_se_suelta_al_terminar() {
    let mut r = Red::conectada(&[&A, &B], Modo::Retiene, &[1]);
    let (_, ask_id) = pregunta_retenida(&mut r, 1);
    while r.cuenta(1, Cuenta::EntregasServidas) == 0 {
        assert!(r.soltar(), "la entrega se sirve");
    }
    // Entre la entrega y el acuse el lote sigue contando para el tope, pero ya no se ofrece.
    assert_eq!(r.bancos[1].nucleo.instantanea().preparados, 1);
    r.dar(1, apreton_de_pregunta(A.peer, 7, &ask_id));
    assert_eq!(abortos_en_claro(&r, "caducada"), 1);
    // El plazo del acuse vence sin acuse: la sesión falla y, ya servido, el lote se suelta.
    // Bastan 10 s (el plazo del acuse): lejos del TTL de 60 s, que soltaría el lote igualmente.
    r.avanzar(10_000);
    assert_eq!(r.bancos[1].nucleo.instantanea().preparados, 0);
}

#[test]
fn un_fallo_antes_de_servir_conserva_el_lote_y_el_reintento_por_carnet_lo_sirve_una_vez() {
    let mut r = red_con_renovacion();
    let (sesion, ask_id) = pregunta_retenida(&mut r, 1);
    hasta_el_mensaje_3(&mut r);
    r.retenidas.clear();
    // B rechaza el carnet de A (la sesión de B cae antes de servir) y A reintenta con otra sesión.
    rechazo_de_carnet(&mut r, &A, 1, &sesion, &ask_id);
    rechazo_de_carnet(&mut r, &B, 0, &sesion, &ask_id);
    assert_eq!(r.bancos[1].nucleo.instantanea().preparados, 1);
    assert_eq!(r.cuenta(1, Cuenta::EntregasServidas), 0);

    r.modo = Modo::Honesto;
    r.soltar();
    assert_eq!(r.sparks_recibidos(0), 3);
    assert_eq!(r.cuenta(1, Cuenta::EntregasServidas), 1);
    assert_eq!(r.cuenta(1, Cuenta::EntregasAcusadas), 1);
    assert_eq!(r.bancos[1].nucleo.instantanea().preparados, 0);
}
