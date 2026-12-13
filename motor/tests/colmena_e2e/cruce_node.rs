//! Prueba CRUZADA de la Colmena: nodos de Rust REALES (el `Enlace` de producto, no una
//! reimplementación) contra el bróker REAL de Node como proceso hijo, todo en 127.0.0.1.
//!
//! Por qué existe: el bróker de Node y el nodo de Rust solo se habían probado cada uno contra un
//! decorado escrito por el mismo equipo (clientes simulados en Node, bróker simulado en Rust, en
//! `colmena_e2e/broker`). Aquí cruzan bytes de verdad: el reto `challenge`, la prueba de posesión
//! Ed25519 del `hello`, el relé `relay/1` y el `usage` validado.
//!
//! El panel es el falso del e2e ([`PanelFalso`]); el bróker valida los carnets contra su JWKS, así
//! que no interviene ninguna clave real. La carpeta del bróker llega por
//! `ENGRAM_PRUEBAS_BROKER_NODE` (ver `comun/broker_node.rs`); sin ella la prueba FALLA, salvo que se
//! declare `ENGRAM_PRUEBAS_SIN_BROKER_NODE=1` (la integración continua), y entonces se omite con aviso.

use super::*;
use crate::comun::broker_node::{BrokerNode, EntornoNode};
use engram_motor::colmena::nodo::ResultadoDelAval;

/// El panel falso y el bróker de Node que valida con su JWKS. El bróker se declara primero: se
/// suelta (y muere) antes que el panel, y los nodos de cada prueba, declarados después, antes que los dos.
struct Banco {
    broker: BrokerNode,
    panel: PanelFalso,
}

impl Banco {
    /// `None` si la prueba se omite (sin carpeta del bróker y con la renuncia declarada).
    fn preparar(prueba: &str) -> Option<Banco> {
        let entorno = EntornoNode::preparar(prueba)?;
        let panel = PanelFalso::lanzar();
        let broker = BrokerNode::lanzar(&entorno, &panel.url_jwks());
        Some(Banco { broker, panel })
    }

    /// Un nodo del `tenant` dado de alta en el panel, conectado al bróker de Node y con el
    /// almacén de prueba (`sparks`) si se pide.
    fn nodo(&self, owner: &str, tenant: &str, sparks: bool) -> Nodo {
        Nodo::conectado_en(
            &self.panel,
            &self.broker.url_broker(),
            owner,
            tenant,
            sparks,
        )
    }
}

/// (a) Un nodo con `relay/1` recibe el reto, firma y queda dado de alta con lo que dice su carnet.
#[test]
fn un_nodo_con_relay_firma_el_reto_y_queda_dado_de_alta() {
    let Some(banco) = Banco::preparar("un_nodo_con_relay_firma_el_reto_y_queda_dado_de_alta")
    else {
        return;
    };
    let a = banco.nodo("a@cruce.test", "7", false);

    // El bróker lo dio de alta con la identidad del carnet y sin pasar por ningún rechazo.
    assert!(banco
        .broker
        .esperar_n(1, "hello", |h| texto(h, "owner") == "a@cruce.test"
            && texto(h, "tenant") == "7"
            && texto(h, "peer_id") == a.peer_id()));
    for rechazo in ["prueba_invalida", "hello_rechazado"] {
        assert!(
            banco.broker.eventos(rechazo).is_empty(),
            "el bróker registró {rechazo}:\n{}",
            banco.broker.volcado()
        );
    }

    // Y la presencia dice lo mismo que el panel dio de alta, con la capacidad que el nodo declaró.
    let presencia = banco.broker.admin("/api/v1/admin/presence");
    let pares = presencia
        .campo("peers")
        .and_then(Valor::como_lista)
        .unwrap();
    assert_eq!(pares.len(), 1);
    assert_eq!(texto(&pares[0], "node_id"), a.alta.node_id);
    assert_eq!(texto(&pares[0], "owner"), "a@cruce.test");
    let capacidades = pares[0]
        .campo("capacidades")
        .and_then(Valor::como_lista)
        .unwrap();
    assert!(capacidades
        .iter()
        .any(|c| c.como_texto() == Some("relay/1")));
}

/// (b) y (c) Dos nodos del mismo tenant completan una pregunta y su respuesta por el relé, y el
/// bróker acepta los `usage` (el del recibo y el del aval) y los cobra a quien toca.
#[test]
fn dos_nodos_se_intercambian_una_pregunta_por_el_rele_y_el_usage_se_acepta() {
    let Some(banco) =
        Banco::preparar("dos_nodos_se_intercambian_una_pregunta_por_el_rele_y_el_usage_se_acepta")
    else {
        return;
    };
    let a = banco.nodo("a@cruce.test", "7", false);
    let b = banco.nodo("b@cruce.test", "7", true);

    let r = a.preguntar();
    let entregas = r.resultados.clone().unwrap();
    assert_eq!(entregas.len(), 1, "{:#?}\n{}", r, banco.broker.volcado());
    let e = &entregas[0];
    // La autoría es la del carnet verificado en el apretón extremo a extremo, no la que diga el bróker.
    assert_eq!(e.dueno.as_deref(), Some("b@cruce.test"));
    assert_eq!(e.par.as_deref(), Some(b.peer_id().as_str()));
    assert_eq!(recibidos(&r), 3);
    // La evidencia de 20 000 caracteres obliga a dos TROZO: atraviesa el relé de Node entera.
    let sparks = e.sparks.as_ref().unwrap();
    assert!(sparks.iter().any(|s| texto(s, "evidence").len() == 20_000));

    // (c) El recibo de A: el bróker lo aceptó (hubo sesión con datos de B) y lo cobró.
    assert!(
        banco.broker.esperar_n(1, "usage", |u| !u
            .campo("endorsed")
            .and_then(Valor::como_booleano)
            .unwrap_or(true)
            && texto(u, "reporter") == "a@cruce.test"),
        "{}",
        banco.broker.volcado()
    );
    assert!(banco.broker.eventos("usage_rechazado").is_empty());
    let a_cobrado = banco.broker.admin("/api/v1/metering/a@cruce.test");
    assert_eq!(
        a_cobrado
            .campo("counters")
            .and_then(|c| c.campo("consumed"))
            .and_then(Valor::como_numero),
        Some(3.0)
    );

    // El aval de A sobre B: otro `usage`, con `endorsed`, también aceptado.
    assert!(esperar_servida(&b));
    let servida = b.diario().servidas[0].clone();
    assert_eq!(
        a.avalar(&servida.ask_id, "b@cruce.test"),
        ResultadoDelAval::Avalado { n: 3 }
    );
    assert!(
        banco.broker.esperar_n(1, "usage", |u| u
            .campo("endorsed")
            .and_then(Valor::como_booleano)
            == Some(true)),
        "{}",
        banco.broker.volcado()
    );
    assert!(banco.broker.eventos("usage_rechazado").is_empty());
    let b_avalado = banco.broker.admin("/api/v1/metering/b@cruce.test");
    assert_eq!(
        b_avalado
            .campo("counters")
            .and_then(|c| c.campo("valid"))
            .and_then(Valor::como_numero),
        Some(3.0)
    );
    // Ninguna entrega se perdió por el camino.
    assert!(banco.broker.eventos("ws_error").is_empty());
}

/// B anotó la entrega que sirvió (el anfitrión del nodo la registra al terminar).
fn esperar_servida(b: &Nodo) -> bool {
    esperar_hasta(PLAZO, || !b.diario().servidas.is_empty())
}

/// (d) Un saludo con la firma de OTRA clave (un par que vio el carnet pero no posee su clave
/// privada) se rechaza: error `prueba_invalida` y cierre 4004, sin dar de alta a nadie.
#[test]
fn una_firma_de_otra_clave_se_rechaza_con_el_cierre_4004() {
    let Some(banco) = Banco::preparar("una_firma_de_otra_clave_se_rechaza_con_el_cierre_4004")
    else {
        return;
    };
    let hogar = dir_temporal("colmena-cruce");
    let _limpieza = Limpieza(hogar.clone());
    let intruso: Alta = alta(&banco.panel, &hogar, "x@cruce.test", "7");
    let otra = ClavePrivadaEd25519::generar().unwrap();

    let mut c = Crudo::saludar(&banco.broker.url_broker(), &intruso, Some(&otra));
    assert_eq!(c.esperar_cierre(), Some(4004), "{}", banco.broker.volcado());
    assert!(banco.broker.esperar_n(1, "prueba_invalida", |_| true));
    assert!(
        banco.broker.eventos("hello").is_empty(),
        "no debe haber alta: {}",
        banco.broker.volcado()
    );
    assert!(banco
        .broker
        .admin("/api/v1/admin/presence")
        .campo("peers")
        .and_then(Valor::como_lista)
        .is_some_and(<[Valor]>::is_empty));
}
