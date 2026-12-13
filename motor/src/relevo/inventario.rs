//! La lista blanca de ficheros del usuario que se trasladan de `data/` de Node a `data/` de Rust.
//!
//! Por qué lista blanca y no «todo lo que haya»: en `data/` conviven el corpus, los modelos, el
//! estado del usuario y mucho residuo de máquina (token del demonio, registros, cachés, copias
//! `.bak`) que no debe viajar. La base y los modelos tienen sus propios dueños ([`super::base`] y
//! [`super::traslado`] con las rutas de la instalación); aquí solo se decide qué FICHEROS PEQUEÑOS
//! del usuario acompañan al corpus.
//!
//! - `hive-identity.json`: el alta del nodo en la Colmena. Rust usa el mismo nombre y formato para
//!   que el nodo conserve su alta al pasar de 4.x a 5.0.
//! - `anchors-<backend>.json`: anclajes medidos sobre ESE corpus. Sin ellos el recall cae a la
//!   semilla. Los `*.default.json` vienen del producto, no del usuario, y no se trasladan.
//!
//! Deliberadamente fuera: `daemon.token` (lo regenera el demonio), logs, cachés y buzones de
//! telemetría, `*.bak-*` y `hive-token.json` (Rust no lo lee: copiar un secreto que nada usa solo
//! amplía su exposición).
//!
//! Puerta pública: [`ficheros_del_usuario`].

use std::path::Path;

/// Identidad de la Colmena.
const IDENTIDAD_COLMENA: &str = "hive-identity.json";

/// ¿Es `nombre` un fichero de anclajes medidos?
fn es_anclaje_medido(nombre: &str) -> bool {
    nombre.starts_with("anchors-")
        && nombre.ends_with(".json")
        && !nombre.ends_with(".default.json")
}

/// Nombres de los ficheros del usuario que existen en `carpeta_datos`, ordenados (salida estable).
/// Una carpeta ilegible o inexistente no tiene ninguno.
pub fn ficheros_del_usuario(carpeta_datos: &Path) -> Vec<String> {
    let Ok(lectura) = std::fs::read_dir(carpeta_datos) else {
        return Vec::new();
    };
    let mut nombres: Vec<String> = lectura
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n == IDENTIDAD_COLMENA || es_anclaje_medido(n))
        .collect();
    nombres.sort();
    nombres
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;

    #[test]
    fn solo_pasan_los_ficheros_de_la_lista_blanca() {
        let c = Carpeta::nueva();
        let d = c.ruta();
        for n in [
            "hive-identity.json",
            "hive-token.json",
            "anchors-qwen-gguf.json",
            "anchors-qwen-gguf.default.json",
            "daemon.token",
            "daemon.log",
            "update-check.json",
            "memories.db.bak-2026",
            "judge-golden-pairs.json",
        ] {
            std::fs::write(d.join(n), "x").unwrap();
        }
        // Una carpeta con nombre de la lista no es un fichero.
        std::fs::create_dir_all(d.join("anchors-carpeta.json")).unwrap();
        assert_eq!(
            ficheros_del_usuario(d),
            ["anchors-qwen-gguf.json", "hive-identity.json"]
        );
        assert!(ficheros_del_usuario(&d.join("no-existe")).is_empty());
    }
}
