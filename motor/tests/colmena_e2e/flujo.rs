//! El flujo honrado de punta a punta: pregunta, apretón, entrega troceada, acuse, `usage`
//! validado por el bróker, aval y líneas de registro; con dos y con tres enlaces.

use super::*;
use engram_motor::colmena::nodo::ResultadoDelAval;

#[test]
fn con_dos_enlaces_la_entrega_llega_se_registra_se_cobra_y_se_avala() {
    let broker = Broker::lanzar();
    let a = Nodo::conectado(&broker, "a@e2e.test", "7", false);
    let b = Nodo::conectado(&broker, "b@e2e.test", "7", true);

    let r = a.preguntar();
    let entregas = r.resultados.clone().unwrap();
    assert_eq!(entregas.len(), 1);
    let e = &entregas[0];
    // La autoría es la del carnet verificado en el apretón, no la palabra del bróker.
    assert_eq!(e.dueno.as_deref(), Some("b@e2e.test"));
    assert_eq!(e.par.as_deref(), Some(b.peer_id().as_str()));
    let sparks = e.sparks.as_ref().unwrap();
    assert_eq!(sparks.len(), 3);
    // La evidencia de 20 000 caracteres viajó en dos TROZO y llegó entera.
    assert!(sparks.iter().any(|s| texto(s, "evidence").len() == 20_000));
    assert!(
        sparks.iter().all(|s| s.campo("id").is_none()),
        "el id local no viaja"
    );

    // B sirvió y lo anotó (hive_serves) con el dueño VERIFICADO de A.
    assert!(esperar_hasta(PLAZO, || b.diario().servidas.len() == 1));
    let servida = b.diario().servidas[0].clone();
    assert_eq!(servida.to_owner, "a@e2e.test");
    assert_eq!(servida.to_peer, a.peer_id());
    assert_eq!(servida.spark_ids.len(), 3);

    // El bróker acepta el recibo (4.4: hubo sesión con datos de B).
    assert!(
        broker.esperar_n(1, "usage", |u| texto(u, "de") == a.peer_id()
            && u.campo("endorsed").and_then(Valor::como_booleano) == Some(false)
            && u.campo("aceptado").and_then(Valor::como_booleano) == Some(true))
    );

    // Aval dentro de la ventana: `usage endorsed:true`, aceptado una vez; el segundo no sale.
    assert_eq!(
        a.avalar(&servida.ask_id, "b@e2e.test"),
        ResultadoDelAval::Avalado { n: 3 }
    );
    assert!(broker.esperar_n(1, "usage", |u| u
        .campo("endorsed")
        .and_then(Valor::como_booleano)
        == Some(true)
        && u.campo("aceptado").and_then(Valor::como_booleano) == Some(true)));
    assert_eq!(
        a.avalar(&servida.ask_id, "b@e2e.test"),
        ResultadoDelAval::YaAvalado
    );

    // Las líneas de registro llegan al anfitrión.
    assert_eq!(a.eventos("welcome"), 1);
    assert_eq!(b.eventos("welcome"), 1);
    assert_eq!(b.eventos("delivered"), 1);
    assert!(esperar_hasta(PLAZO, || b.eventos("acuse") == 1));
    assert!(a
        .diario()
        .lineas
        .iter()
        .any(|l| l.starts_with("[hive-daemon]")));

    // Nada se mandó sin socket ni falló al enviar.
    let c = a.estado().contadores;
    assert_eq!((c.envios_fallidos, c.envios_sin_socket), (0, 0));
    assert_eq!(c.intentos_de_conexion, 1);
}

#[test]
fn con_tres_enlaces_llegan_las_dos_entregas_y_otro_tenant_ni_se_entera() {
    let broker = Broker::lanzar();
    let a = Nodo::conectado(&broker, "a@e2e.test", "7", false);
    let b = Nodo::conectado(&broker, "b@e2e.test", "7", true);
    let d = Nodo::conectado(&broker, "d@e2e.test", "7", true);
    let c = Nodo::conectado(&broker, "c@e2e.test", "8", true);

    let r = a.preguntar();
    let mut duenos: Vec<String> = r
        .resultados
        .iter()
        .flatten()
        .filter_map(|e| e.dueno.clone())
        .collect();
    duenos.sort();
    assert_eq!(duenos, ["b@e2e.test", "d@e2e.test"]);
    assert_eq!(recibidos(&r), 6);
    assert_eq!(a.cuenta(Cuenta::EntregasRecibidas), 2);
    assert!(esperar_hasta(PLAZO, || b.diario().servidas.len() == 1
        && d.diario().servidas.len() == 1));
    // El bróker no puso a C en la audiencia: ni le llegó el `probe`.
    assert_eq!(c.diario().emparejados, 0);
    assert!(
        broker.esperar_n(2, "usage", |u| texto(u, "de") == a.peer_id()
            && u.campo("aceptado").and_then(Valor::como_booleano) == Some(true))
    );
}
