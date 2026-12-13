//! Pruebas unitarias del enlace que no necesitan bróker: la admisión de la URL. El hilo contra un
//! bróker real se prueba de extremo a extremo en `tests/colmena_rele_e2e.rs`.

use super::{url_admitida, ErrorDelEnlace};

#[test]
fn admite_wss_y_ws_del_bucle_local() {
    assert!(url_admitida("wss://broker.example/hive").is_ok());
    assert!(url_admitida("ws://127.0.0.1:9000/").is_ok());
    assert!(url_admitida("ws://localhost:9000/").is_ok());
}

#[test]
fn rechaza_ws_fuera_del_bucle_local() {
    // FIX MED-1: el `hello` lleva el carnet al portador; en claro fuera de la máquina se roba.
    assert_eq!(
        url_admitida("ws://broker.example/hive").err(),
        Some(ErrorDelEnlace::TransporteInseguro)
    );
}

#[test]
fn rechaza_esquemas_que_no_son_websocket() {
    assert!(matches!(
        url_admitida("https://broker.example/"),
        Err(ErrorDelEnlace::UrlInvalida(_))
    ));
    assert!(matches!(
        url_admitida("no es una url"),
        Err(ErrorDelEnlace::UrlInvalida(_))
    ));
}
