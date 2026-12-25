//! El tráfico contado llega al «almacén» del anfitrión: por intervalo, al apagarse, y sin perder ni
//! duplicar cuando el almacén falla.

use super::*;
use engram_motor::almacen::trafico::HuellaDePar;

/// Lo apuntado de `cuenta` para el compañero `dueno`.
fn de_companero(n: &Nodo, cuenta: &'static str, dueno: &str) -> u64 {
    let par = HuellaDePar::de_dueno(dueno).como_texto().to_owned();
    n.diario().trafico.get(&(cuenta, par)).copied().unwrap_or(0)
}

#[test]
fn una_pregunta_deja_las_cifras_en_los_dos_nodos() {
    let broker = Broker::lanzar();
    let a = Nodo::conectado(&broker, "a@e2e.test", "7", false);
    let b = Nodo::conectado(&broker, "b@e2e.test", "7", true);
    assert_eq!(recibidos(&a.preguntar()), 3);

    assert!(esperar_hasta(PLAZO, || de_companero(
        &a,
        "memorias_recibidas",
        "b@e2e.test"
    ) == 3
        && a.trafico("con_respuesta") == 1));
    assert_eq!(a.trafico("enviadas"), 1);
    assert_eq!(a.trafico("recibidas"), 0);
    assert!(esperar_hasta(PLAZO, || b.trafico("contestables") == 1));
    assert_eq!(b.trafico("recibidas"), 1);
    assert_eq!(b.trafico("enviadas"), 0);
}

#[test]
fn un_almacen_roto_no_pierde_ni_duplica_y_deja_una_sola_linea() {
    let broker = Broker::lanzar();
    let a = Nodo::conectado(&broker, "a@e2e.test", "7", false);
    let _b = Nodo::conectado(&broker, "b@e2e.test", "7", true);
    a.diario().trafico_roto = true;
    assert_eq!(recibidos(&a.preguntar()), 3);
    assert!(a.llega(|e| e.contadores.volcados_de_trafico_fallidos >= 3));
    assert_eq!(a.eventos("trafico_sin_apuntar"), 1);

    a.diario().trafico_roto = false;
    assert!(esperar_hasta(PLAZO, || a.trafico("con_respuesta") == 1));
    // Varios intervalos más: lo ya apuntado no vuelve a sumarse.
    let volcados = a.diario().volcados;
    assert_eq!(recibidos(&a.preguntar()), 3);
    assert!(esperar_hasta(PLAZO, || a.diario().volcados > volcados
        && a.trafico("con_respuesta") == 2));
    assert_eq!(a.trafico("enviadas"), 2);
    assert_eq!(
        de_companero(&a, "memorias_recibidas", "b@e2e.test"),
        6,
        "ni perdido ni duplicado"
    );

    // Una racha nueva vuelve a dejar su línea.
    a.diario().trafico_roto = true;
    a.preguntar();
    assert!(esperar_hasta(PLAZO, || a.eventos("trafico_sin_apuntar") == 2));
}

#[test]
fn al_apagarse_se_vuelca_tambien_lo_que_se_corta() {
    let broker = Broker::en_modo(Modo::Trunca);
    let mut a = Nodo::nuevo(&broker, "a@e2e.test", "7");
    let mut cfg = config(&broker.url_broker());
    cfg.intervalo_de_trafico = Duration::from_secs(3_600);
    a.arrancar(cfg);
    assert!(a.esperar_conexion());
    let b = Nodo::conectado(&broker, "b@e2e.test", "7", true);
    let _en_curso = a.preguntar_en_curso(Duration::from_secs(30));
    // B ya sirvió, pero el último registro no llega: la entrega de A sigue a medias.
    assert!(esperar_hasta(PLAZO, || b.diario().servidas.len() == 1));
    assert_eq!(a.diario().volcados, 0, "sin intervalo no hay volcado");

    assert!(a.parar(Duration::from_secs(5)));
    assert_eq!(a.diario().volcados, 1);
    assert_eq!(a.trafico("enviadas"), 1);
    assert_eq!(a.trafico("cortadas"), 1);
}
