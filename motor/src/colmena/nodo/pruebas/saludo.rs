//! El saludo y la vida de la conexión: `challenge`, `hello` con la prueba de posesión (3.8),
//! `welcome`, `reauth`, plazos y silencio, y todo lo que se descarta antes de estar saludado.

use super::*;

fn fase_de(red: &Red, i: usize) -> FaseDeConexion {
    red.bancos[i].nucleo.instantanea().fase
}

#[test]
fn el_saludo_completo_prueba_la_posesion_y_deja_al_nodo_conectado() {
    let mut r = Red::nueva(&[&A], Modo::Honesto);
    r.conectar(0);
    // El bróker de mentira verifica de verdad la firma de 3.8: si el nodo firmara otra cosa, no
    // habría `welcome`.
    assert_eq!(r.saludos_validos, 1);
    assert_eq!(r.saludos_rechazados, 0);
    assert_eq!(fase_de(&r, 0), FaseDeConexion::Conectada);
    assert_eq!(
        r.sucesos,
        vec![(
            0,
            SucesoDelNodo::Saludado {
                peer_id: A.peer.to_owned(),
                owner: A.owner.to_owned(),
                tenant: A.tenant.to_owned(),
            }
        )]
    );
    assert_eq!(
        r.bancos[0].nucleo.instantanea().peer_id.as_deref(),
        Some(A.peer)
    );
    // El hello declara el relé y lleva el id propio del espacio de embeddings.
    let (_, hello) = &r.enviadas[0];
    assert_eq!(hello.tipo, TipoMensaje::Hello);
    assert_eq!(
        hello.payload.campo("capacidades"),
        Some(&Valor::Lista(vec![Valor::Texto("relay/1".to_owned())]))
    );
    assert_eq!(texto_de(&hello.payload, "embedder_id"), EMBEDDER);
}

#[test]
fn una_prueba_hecha_con_otra_clave_la_rechaza_el_broker() {
    let mut r = Red::nueva(&[&A], Modo::Honesto);
    // Un nodo que firma con la clave de otro: el carnet es de A pero la firma no.
    r.bancos[0].ext.credencial.clave = B.clave();
    r.conectar(0);
    assert_eq!(r.saludos_validos, 0);
    assert_eq!(r.saludos_rechazados, 1);
    assert_eq!(
        fase_de(&r, 0),
        FaseDeConexion::EsperandoWelcome {
            limite_ms: INICIO.monotono_ms + 10_000
        }
    );
}

#[test]
fn sin_carnet_no_hay_hello_y_se_pide_cerrar() {
    let mut r = Red::nueva(&[&A], Modo::Honesto);
    r.bancos[0].ext.credencial.carnet = Err("panel inalcanzable".to_owned());
    r.conectar(0);
    assert!(r.enviadas.is_empty());
    assert_eq!(r.eventos(0, "hello_fallido"), 1);
    assert_eq!(r.cierres, vec![(0, MotivoDeCierreLocal::SaludoSinCarnet)]);
    assert_eq!(fase_de(&r, 0), FaseDeConexion::Cerrada);
}

#[test]
fn un_reto_ilegible_cierra_la_conexion() {
    let mut r = Red::nueva(&[&A], Modo::Honesto);
    r.dar(0, Entrada::Conectado);
    let payload = objeto([("nonce", Valor::Texto("corto".to_owned()))]);
    r.dar(
        0,
        del_broker(Sobre::nuevo(TipoMensaje::Challenge, payload, None)),
    );
    assert_eq!(r.cierres, vec![(0, MotivoDeCierreLocal::RetoInvalido)]);
    assert_eq!(r.cuenta(0, Cuenta::MensajesDeConexionInvalidos), 1);
}

#[test]
fn sin_challenge_en_5_s_es_un_broker_sin_rele() {
    let mut r = Red::nueva(&[&A], Modo::Honesto);
    r.dar(0, Entrada::Conectado);
    assert_eq!(
        r.bancos[0].nucleo.proximo_vencimiento(),
        Some(INICIO.monotono_ms + 5_000)
    );
    r.avanzar(4_999);
    assert!(r.cierres.is_empty());
    r.avanzar(1);
    assert_eq!(r.cierres, vec![(0, MotivoDeCierreLocal::BrokerSinRele)]);
}

#[test]
fn sin_welcome_en_10_s_la_conexion_se_da_por_fallida() {
    let mut r = Red::nueva(&[&A], Modo::Honesto);
    r.bancos[0].ext.credencial.clave = B.clave();
    r.conectar(0);
    r.avanzar(9_999);
    assert!(r.cierres.is_empty());
    r.avanzar(1);
    assert_eq!(r.cierres, vec![(0, MotivoDeCierreLocal::WelcomeNoLlego)]);
}

#[test]
fn un_welcome_sin_peer_id_cierra_y_cuenta() {
    let mut r = Red::nueva(&[&A], Modo::Honesto);
    r.bancos[0].ext.credencial.clave = B.clave();
    r.conectar(0);
    let w = Sobre::nuevo(
        TipoMensaje::Welcome,
        objeto([("owner", Valor::Texto("x".into()))]),
        None,
    );
    r.dar(0, del_broker(w));
    assert_eq!(r.cierres, vec![(0, MotivoDeCierreLocal::WelcomeInvalido)]);
    assert_eq!(r.cuenta(0, Cuenta::MensajesDeConexionInvalidos), 1);
}

#[test]
fn un_segundo_challenge_en_la_misma_conexion_no_es_del_contrato() {
    let mut r = Red::conectada(&[&A], Modo::Honesto, &[]);
    let antes = r.enviadas.len();
    r.reto(0, "challenge");
    assert_eq!(r.enviadas.len(), antes, "no se vuelve a saludar");
    assert_eq!(r.cuenta(0, Cuenta::MensajesDeConexionInvalidos), 1);
}

#[test]
fn reauth_manda_un_hello_fresco_sin_cortar_y_una_rafaga_solo_uno() {
    let mut r = Red::conectada(&[&A], Modo::Honesto, &[]);
    let hellos = |r: &Red| {
        r.enviadas
            .iter()
            .filter(|(_, s)| s.tipo == TipoMensaje::Hello)
            .count()
    };
    assert_eq!(hellos(&r), 1);
    // Un reto nuevo en el `reauth`; el bróker contesta con `welcome` al hello verificado, pero
    // antes llega la ráfaga: el segundo `reauth` (sin welcome de por medio) no genera otro hello.
    let nonce = [0x77u8; 32];
    r.retos.insert(0, nonce);
    let reauth = Sobre::nuevo(
        TipoMensaje::Reauth,
        objeto([
            ("nonce", Valor::Texto(base64url_codificar(&nonce))),
            ("plazo_ms", Valor::Numero(30_000.0)),
        ]),
        None,
    );
    // Se entrega a mano al banco para poder meter el segundo antes del `welcome`.
    let salidas = r.bancos[0].dar(del_broker(reauth.clone()), r.ahora);
    let envios: Vec<_> = salidas
        .iter()
        .filter(|s| matches!(s, Salida::Enviar(_)))
        .collect();
    assert_eq!(envios.len(), 1);
    let segunda = r.bancos[0].dar(del_broker(reauth), r.ahora);
    assert!(!segunda.iter().any(|s| matches!(s, Salida::Enviar(_))));
    assert_eq!(r.cuenta(0, Cuenta::MensajesDeConexionInvalidos), 1);
    assert_eq!(fase_de(&r, 0), FaseDeConexion::Conectada);
    // El hello salió por las salidas del banco, no por la red: lo pasa a la red y llega el welcome.
    r.procesar(0, salidas);
    r.drenar();
    assert_eq!(r.saludos_validos, 2);
    assert!(r.sucesos.contains(&(0, SucesoDelNodo::Reautenticado)));
    assert_eq!(hellos(&r), 2);
}

#[test]
fn un_reauth_sin_acuse_en_su_margen_cierra_la_conexion() {
    let mut r = Red::conectada(&[&A], Modo::Honesto, &[]);
    let nonce = [0x55u8; 32];
    r.retos.insert(0, nonce);
    let reauth = Sobre::nuevo(
        TipoMensaje::Reauth,
        objeto([("nonce", Valor::Texto(base64url_codificar(&nonce)))]),
        None,
    );
    // El hello sale por las salidas del banco y NO se pasa a la red: el welcome no llega nunca.
    let salidas = r.bancos[0].dar(del_broker(reauth), r.ahora);
    assert!(salidas.iter().any(|s| matches!(s, Salida::Enviar(_))));
    assert_eq!(
        r.bancos[0].nucleo.proximo_vencimiento(),
        Some(r.ahora.monotono_ms + 30_000)
    );
    r.avanzar(29_999);
    assert!(r.cierres.is_empty());
    r.avanzar(1);
    assert_eq!(
        r.cierres,
        vec![(0, MotivoDeCierreLocal::ReautenticacionSinAcuse)]
    );
}

#[test]
fn un_reauth_sin_reto_no_se_contesta() {
    let mut r = Red::conectada(&[&A], Modo::Honesto, &[]);
    let antes = r.enviadas.len();
    let reauth = Sobre::nuevo(
        TipoMensaje::Reauth,
        objeto([("plazo_ms", Valor::Numero(1.0))]),
        None,
    );
    r.dar(0, del_broker(reauth));
    // Sin reto nuevo un hello no llevaría prueba valida: se calla y se deja rastro.
    assert_eq!(r.enviadas.len(), antes);
    assert_eq!(r.eventos(0, "reauth_sin_reto"), 1);
    assert_eq!(r.cuenta(0, Cuenta::MensajesDeConexionInvalidos), 1);
}

#[test]
fn un_reauth_sin_conexion_no_se_atiende() {
    let mut r = Red::nueva(&[&A], Modo::Honesto);
    r.dar(0, Entrada::Conectado);
    r.reto(0, "reauth");
    assert!(r.enviadas.is_empty());
    assert_eq!(r.cuenta(0, Cuenta::MensajesDeConexionInvalidos), 1);
}

#[test]
fn un_broker_que_latia_y_enmudece_tres_ciclos_cierra_la_conexion() {
    let mut r = Red::conectada(&[&A], Modo::Honesto, &[]);
    r.dar(0, Entrada::Latido);
    assert_eq!(
        r.bancos[0].nucleo.proximo_vencimiento(),
        Some(INICIO.monotono_ms + 90_000)
    );
    r.avanzar(89_999);
    assert!(r.cierres.is_empty());
    r.avanzar(1);
    assert_eq!(r.cierres, vec![(0, MotivoDeCierreLocal::SilencioDelBroker)]);
}

#[test]
fn cualquier_mensaje_del_broker_cuenta_como_senal_de_vida() {
    let mut r = Red::conectada(&[&A], Modo::Honesto, &[]);
    r.dar(0, Entrada::Latido);
    r.avanzar(60_000);
    // Un mensaje cualquiera (aunque el nodo no lo use) renueva la vigilancia.
    let ack = objeto([
        ("ask_id", Valor::Texto("ajena".into())),
        ("audiencia", Valor::Numero(1.0)),
    ]);
    r.dar(0, del_broker(Sobre::nuevo(TipoMensaje::AskAck, ack, None)));
    r.avanzar(60_000);
    assert!(r.cierres.is_empty());
}

#[test]
fn un_broker_que_nunca_latio_no_provoca_cierres_por_silencio() {
    // Uno que jamás latió (bróker antiguo) no debe provocar reconexiones en bucle.
    let mut r = Red::conectada(&[&A], Modo::Honesto, &[]);
    r.avanzar(1_000_000);
    assert!(r.cierres.is_empty());
    assert_eq!(r.bancos[0].nucleo.proximo_vencimiento(), None);
}

#[test]
fn antes_del_saludo_no_se_atiende_nada_de_la_audiencia() {
    let mut r = Red::nueva(&[&B], Modo::Honesto);
    r.dar(0, Entrada::Conectado);
    let probe = objeto([
        ("ask_id", Valor::Texto(ASK_ID.to_owned())),
        ("q_embedding", Valor::Lista(vec![Valor::Numero(1.0)])),
        ("ask_tag", Valor::Texto(etiqueta_de_prueba())),
    ]);
    r.dar(0, del_broker(Sobre::nuevo(TipoMensaje::Probe, probe, None)));
    assert!(r.enviadas.is_empty());
    assert_eq!(r.cuenta(0, Cuenta::MensajesDeConexionInvalidos), 1);
}

#[test]
fn los_tipos_que_el_nodo_solo_manda_se_cuentan_como_inesperados() {
    let mut r = Red::conectada(&[&A], Modo::Honesto, &[]);
    for tipo in [
        TipoMensaje::Hello,
        TipoMensaje::Ask,
        TipoMensaje::Match,
        TipoMensaje::Usage,
    ] {
        r.dar(0, del_broker(Sobre::nuevo(tipo, objeto([]), None)));
    }
    assert_eq!(r.cuenta(0, Cuenta::TiposInesperados), 4);
}

#[test]
fn un_error_del_broker_se_cuenta_y_se_registra() {
    let mut r = Red::conectada(&[&A], Modo::Honesto, &[]);
    let p = objeto([
        ("code", Valor::Texto("rate_limit".into())),
        ("message", Valor::Texto("despacio".into())),
    ]);
    r.dar(0, del_broker(Sobre::nuevo(TipoMensaje::Error, p, None)));
    assert_eq!(r.cuenta(0, Cuenta::ErroresDelBroker), 1);
    assert_eq!(r.eventos(0, "broker_error"), 1);
}

#[test]
fn la_desconexion_abandona_todo_y_permite_volver_a_saludar() {
    let mut r = Red::conectada(&[&A], Modo::Honesto, &[]);
    r.dar(0, Entrada::Desconectado);
    let i = r.bancos[0].nucleo.instantanea();
    assert_eq!(i.fase, FaseDeConexion::Desconectada);
    assert_eq!(i.peer_id, None);
    r.conectar(0);
    assert_eq!(r.saludos_validos, 2);
    assert_eq!(fase_de(&r, 0), FaseDeConexion::Conectada);
}

#[test]
fn la_instantanea_se_puede_volcar_a_json() {
    let r = Red::conectada(&[&A], Modo::Honesto, &[]);
    let j = r.bancos[0].nucleo.instantanea().a_json();
    assert_eq!(
        j.campo("fase").and_then(Valor::como_texto),
        Some("conectada")
    );
    assert_eq!(j.campo("peer_id").and_then(Valor::como_texto), Some(A.peer));
    assert!(j
        .campo("sesiones")
        .and_then(|s| s.campo("iniciadoras"))
        .is_some());
    assert!(j.campo("contadores").is_some());
}
