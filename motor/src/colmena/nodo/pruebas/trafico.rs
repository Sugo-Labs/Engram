//! El tráfico que cuenta el nodo: una prueba por cada suceso que suma, y por los que NO deben sumar
//! (reintentos, repetidos, malformados).

use std::collections::BTreeMap;

use super::adversos::{
    con_modo, hasta_el_mensaje_3, pregunta_retenida, rechazo_de_carnet, red_con_renovacion,
    relay_del_par,
};
use super::topes::{apreton_de_pregunta, probe};
use super::*;
use crate::almacen::trafico::{CuentaDeTrafico, HuellaDePar};
use crate::colmena::nodo::trafico::{TraficoPendiente, MAX_CLAVES};

/// Lo contado por el nodo `i` desde la última vez, como `(cuenta, compañero) -> n`, sin el «enviadas
/// 0» de nacimiento.
fn contado(r: &mut Red, i: usize) -> BTreeMap<(&'static str, String), u64> {
    r.bancos[i]
        .nucleo
        .tomar_trafico()
        .into_iter()
        .filter(|a| a.n > 0)
        .map(|a| {
            let par = a
                .par
                .map_or_else(String::new, |p| p.como_texto().to_owned());
            ((a.cuenta.como_texto(), par), a.n)
        })
        .collect()
}

fn mapa(pares: &[(&'static str, u64)]) -> BTreeMap<(&'static str, String), u64> {
    pares
        .iter()
        .map(|(c, n)| ((*c, String::new()), *n))
        .collect()
}

#[test]
fn nace_con_enviadas_a_cero_para_que_exista_la_fila_del_primer_dia() {
    let mut r = Red::nueva(&[&A], Modo::Honesto);
    let primero = r.bancos[0].nucleo.tomar_trafico();
    assert_eq!(primero.len(), 1);
    assert_eq!(
        (primero[0].cuenta, primero[0].n),
        (CuentaDeTrafico::Enviadas, 0)
    );
    assert!(r.bancos[0].nucleo.tomar_trafico().is_empty());
}

#[test]
fn una_pregunta_entregada_suma_en_los_dos_lados() {
    let mut r = Red::conectada(&[&A, &B], Modo::Honesto, &[1]);
    r.preguntar(0, 1, 2_000, 3_000);
    let huella = HuellaDePar::de_dueno(B.owner).como_texto().to_owned();
    let mut de_a = mapa(&[("enviadas", 1), ("con_respuesta", 1)]);
    de_a.insert(("memorias_recibidas", huella), 3);
    assert_eq!(contado(&mut r, 0), de_a);
    assert_eq!(
        contado(&mut r, 1),
        mapa(&[("recibidas", 1), ("contestables", 1)])
    );
}

#[test]
fn preguntar_sin_conexion_cuenta_y_una_rechazada_no() {
    let mut r = Red::nueva(&[&A], Modo::Honesto);
    r.preguntar(0, 1, 2_000, 3_000);
    assert_eq!(contado(&mut r, 0), mapa(&[("sin_conexion", 1)]));
    r.conectar(0);
    r.dar(0, entrada_preguntar(2, Vec::new(), 2_000, 3_000));
    assert!(contado(&mut r, 0).is_empty());
}

#[test]
fn sin_memorias_recibidas_no_hay_con_respuesta() {
    let mut r = Red::conectada(&[&A, &B], Modo::Honesto, &[]);
    r.preguntar(0, 1, 2_000, 3_000);
    r.avanzar(3_000);
    assert_eq!(r.respuestas.len(), 1);
    assert_eq!(contado(&mut r, 0), mapa(&[("enviadas", 1)]));
    assert_eq!(contado(&mut r, 1), mapa(&[("recibidas", 1)]));
}

#[test]
fn los_probes_repetidos_o_malformados_no_cuentan() {
    let mut r = Red::conectada(&[&B], Modo::Honesto, &[0]);
    r.dar(0, probe(&ask_de(1)));
    r.dar(0, probe(&ask_de(1)));
    r.dar(
        0,
        del_broker(Sobre::nuevo(TipoMensaje::Probe, objeto([]), None)),
    );
    let sin_etiqueta = objeto([
        ("ask_id", Valor::Texto(ask_de(2))),
        ("q_embedding", Valor::Lista(vec![Valor::Numero(1.0)])),
    ]);
    r.dar(
        0,
        del_broker(Sobre::nuevo(TipoMensaje::Probe, sin_etiqueta, None)),
    );
    assert_eq!(
        contado(&mut r, 0),
        mapa(&[("recibidas", 1), ("contestables", 1)])
    );
}

#[test]
fn un_probe_sin_sitio_limitado_o_con_el_almacen_roto_queda_sin_atender() {
    // Limitado por ritmo: 70 seguidos, 64 se emparejan.
    let mut r = Red::conectada(&[&B], Modo::Honesto, &[0]);
    for k in 0..70 {
        r.dar(0, probe(&ask_de(k)));
    }
    assert_eq!(
        contado(&mut r, 0),
        mapa(&[("recibidas", 70), ("contestables", 64), ("sin_atender", 6)])
    );
    // Sin sitio en los preparados (256).
    for k in 64..256 {
        if k % 64 == 0 {
            r.avanzar(10_000);
        }
        r.dar(0, probe(&ask_de(1_000 + k)));
    }
    r.avanzar(10_000);
    assert_eq!(r.bancos[0].nucleo.instantanea().preparados, 256);
    contado(&mut r, 0);
    r.dar(0, probe(&ask_de(9_999)));
    assert_eq!(
        contado(&mut r, 0),
        mapa(&[("recibidas", 1), ("sin_atender", 1)])
    );
    // El almacén falla al emparejar.
    let mut r = Red::conectada(&[&B], Modo::Honesto, &[]);
    r.bancos[0].almacen = Err("base bloqueada".to_owned());
    r.dar(0, probe(&ask_de(1)));
    assert_eq!(
        contado(&mut r, 0),
        mapa(&[("recibidas", 1), ("sin_atender", 1)])
    );
}

#[test]
fn una_entrega_fallida_sin_reintento_queda_cortada() {
    let mut r = con_modo(Modo::Altera);
    assert_eq!(
        contado(&mut r, 0).get(&("cortadas", String::new())),
        Some(&1)
    );
}

#[test]
fn el_reintento_por_carnet_no_cuenta_y_el_segundo_rechazo_si() {
    let mut r = red_con_renovacion();
    let (sesion, ask_id) = pregunta_retenida(&mut r, 1);
    hasta_el_mensaje_3(&mut r);
    r.retenidas.clear();
    rechazo_de_carnet(&mut r, &B, 0, &sesion, &ask_id);
    assert!(!contado(&mut r, 0).contains_key(&("cortadas", String::new())));

    hasta_el_mensaje_3(&mut r);
    let (_, sesion_nueva, _) = super::adversos::ultimo_apreton(&r, 0);
    r.retenidas.clear();
    rechazo_de_carnet(&mut r, &B, 0, &sesion_nueva, &ask_id);
    assert_eq!(
        contado(&mut r, 0).get(&("cortadas", String::new())),
        Some(&1)
    );
}

#[test]
fn un_reintento_que_no_llega_a_abrirse_queda_cortado() {
    let mut r = red_con_renovacion();
    let (sesion, ask_id) = pregunta_retenida(&mut r, 1);
    hasta_el_mensaje_3(&mut r);
    r.retenidas.clear();
    r.bancos[0].azar.agotado = true;
    rechazo_de_carnet(&mut r, &B, 0, &sesion, &ask_id);
    assert_eq!(
        contado(&mut r, 0).get(&("cortadas", String::new())),
        Some(&1)
    );
}

/// B con una sesión respondedora abierta que A rechaza con `codigo`: cuántas cortadas cuenta B.
fn cortadas_del_respondedor_tras(codigo: &str) -> u64 {
    let mut r = Red::conectada(&[&B], Modo::Retiene, &[0]);
    r.dar(0, probe(ASK_ID));
    r.dar(0, apreton_de_pregunta(A.peer, 7, ASK_ID));
    assert_eq!(r.bancos[0].nucleo.instantanea().sesiones_respondedoras, 1);
    contado(&mut r, 0);
    let sesion = crate::colmena::rele::trama::SesionId::desde_bytes([7; 16]).a_texto();
    let cuerpo = if codigo == "suite_desconocida" {
        CuerpoRele::Aborto {
            codigo: crate::colmena::rele::trama::CodigoDeAborto::SuiteDesconocida,
            suites: Some(crate::colmena::rele::suite::ListaDeSuites::admitidas()),
            mensaje: None,
        }
    } else {
        aborto(codigo)
    };
    let sobre = relay_del_par(&A, ASK_ID, &sesion, cuerpo);
    r.dar(0, del_broker(sobre));
    assert_eq!(r.bancos[0].nucleo.instantanea().sesiones_respondedoras, 0);
    contado(&mut r, 0)
        .get(&("cortadas", String::new()))
        .copied()
        .unwrap_or(0)
}

#[test]
fn el_respondedor_no_cuenta_lo_que_el_otro_reintenta() {
    assert_eq!(cortadas_del_respondedor_tras("carnet_caducado"), 0);
    assert_eq!(cortadas_del_respondedor_tras("suite_desconocida"), 0);
    assert_eq!(cortadas_del_respondedor_tras("abortado"), 1);
}

#[test]
fn al_perder_la_conexion_las_sesiones_vivas_quedan_cortadas() {
    let mut r = Red::conectada(&[&A, &B], Modo::Retiene, &[1]);
    pregunta_retenida(&mut r, 1);
    contado(&mut r, 0);
    r.dar(0, Entrada::Desconectado);
    assert_eq!(contado(&mut r, 0), mapa(&[("cortadas", 1)]));
    // Sin sesiones vivas no se corta nada.
    r.dar(0, Entrada::Desconectado);
    assert!(contado(&mut r, 0).is_empty());
}

#[test]
fn el_acumulado_esta_acotado_y_lo_que_no_cabe_se_cuenta() {
    let mut pendiente = TraficoPendiente::nuevo();
    let mut cuentas = Contadores::default();
    for i in 0..600 {
        pendiente.memorias_recibidas(&format!("dueno-{i}"), 1, &mut cuentas);
    }
    // Lo ya presente sigue sumando aunque no quede sitio.
    pendiente.memorias_recibidas("dueno-0", 2, &mut cuentas);
    let apuntes = pendiente.tomar();
    assert_eq!(apuntes.len(), MAX_CLAVES);
    // 600 compañeros más la clave de nacimiento, menos las que caben.
    assert_eq!(
        cuentas.valor(Cuenta::TraficoDescartado),
        601 - MAX_CLAVES as u64
    );
    let primero = HuellaDePar::de_dueno("dueno-0");
    let suyo = apuntes.iter().find(|a| a.par.as_ref() == Some(&primero));
    assert_eq!(suyo.map(|a| a.n), Some(3));
}

#[test]
fn lo_devuelto_se_suma_a_lo_nuevo_sin_duplicarse() {
    let mut pendiente = TraficoPendiente::nuevo();
    let mut cuentas = Contadores::default();
    pendiente.enviada(&mut cuentas);
    let lote = pendiente.tomar();
    pendiente.enviada(&mut cuentas);
    pendiente.devolver(lote, &mut cuentas);
    let total = pendiente.tomar();
    assert_eq!(total.len(), 1);
    assert_eq!(total[0].n, 2);
}
