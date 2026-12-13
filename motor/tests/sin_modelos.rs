//! Pruebas de la regla de renuncia explícita (`comun/sin_modelos.rs`): la decisión pura, sin tocar
//! el entorno del proceso (las pruebas corren en paralelo y compartirían variables).

#[path = "comun/sin_modelos.rs"]
mod sin_modelos;

use sin_modelos::{
    aviso, aviso_de, omitir_si_no_existe, renuncia_en, RENUNCIA, RENUNCIA_BROKER_NODE,
};

#[test]
fn solo_el_valor_exacto_uno_renuncia() {
    assert!(renuncia_en(Some("1")));
    for no in [
        None,
        Some(""),
        Some("0"),
        Some("true"),
        Some("11"),
        Some(" 1"),
    ] {
        assert!(!renuncia_en(no), "{no:?} no es una renuncia");
    }
}

#[test]
fn el_aviso_dice_que_falta_y_la_renuncia() {
    assert_eq!(
        aviso("una_prueba", "ENGRAM_PRUEBAS_GGUF"),
        "AVISO: una_prueba OMITIDA: falta ENGRAM_PRUEBAS_GGUF y ENGRAM_PRUEBAS_SIN_MODELOS=1"
    );
    assert_eq!(RENUNCIA, "ENGRAM_PRUEBAS_SIN_MODELOS");
}

#[test]
fn la_renuncia_del_broker_de_node_tiene_su_propia_variable_y_su_propio_aviso() {
    assert_eq!(RENUNCIA_BROKER_NODE, "ENGRAM_PRUEBAS_SIN_BROKER_NODE");
    assert_ne!(RENUNCIA_BROKER_NODE, RENUNCIA);
    assert_eq!(
        aviso_de(
            RENUNCIA_BROKER_NODE,
            "otra_prueba",
            "ENGRAM_PRUEBAS_BROKER_NODE"
        ),
        "AVISO: otra_prueba OMITIDA: falta ENGRAM_PRUEBAS_BROKER_NODE y ENGRAM_PRUEBAS_SIN_BROKER_NODE=1"
    );
}

#[test]
fn un_fichero_existente_nunca_se_omite() {
    // `Cargo.toml` del crate existe siempre: aunque la renuncia estuviera puesta, no se omite.
    let ruta = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    assert!(!omitir_si_no_existe("p", "el manifiesto", &ruta));
}
