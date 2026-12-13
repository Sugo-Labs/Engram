//! Prueba DIFERENCIAL de `engram metamorficas` contra `bin/test-metamorphic.js` de Node (casos de
//! `tests/datos/gen_consola.mjs`): las cinco propiedades sobre bases sintéticas (una de ellas, la
//! `semillas`, con triggers que se reembeben a su propio vector, para que supersesión y duplicados
//! pasen de verdad y no solo fallen igual), salida y código, y que la base de origen no cambia.
//!
//! Node lee la base de `MCP_MEMORY_DB`; aquí se pasa con `--db`. Una base inexistente sale con 3
//! (el de la casa) en vez del 1 de Node: se fija aparte, sin base de oráculo.

use std::path::Path;

use super::ejecutar;
use crate::almacen::consola::banco::{con_entorno_de_prueba, estado_de, igual, Banco};
use crate::almacen::diferencial::estado::diferencias;
use crate::herramientas::diferencial::dobles::EmbebedorSintetico;
use crate::herramientas::SinEmbebedor;

#[test]
fn metamorficas_da_lo_mismo_que_test_metamorphic_js() {
    let banco = Banco::cargar();
    for c in banco.casos("metamorficas") {
        let (_carpeta, ruta) = banco.montar_base(c.base.as_deref().unwrap());
        let antes = estado_de(&ruta);
        let args = vec!["--db".to_owned(), ruta.display().to_string()];
        let (codigo, out, err) = con_entorno_de_prueba(
            c.reloj,
            &EmbebedorSintetico,
            &EmbebedorSintetico,
            |entorno, o, e| ejecutar(&args, entorno, o, e),
        );
        assert_eq!(codigo, c.codigo, "{}: código; stderr: {err}", c.nombre);
        igual(&format!("{}: stdout", c.nombre), &out, &c.stdout);
        // Trabaja sobre una copia: la base de origen queda exacta.
        let d = diferencias(&antes, &estado_de(&ruta));
        assert!(d.is_empty(), "{}: tocó la base de origen: {d:?}", c.nombre);
    }
}

#[test]
fn metamorficas_sin_base_sale_con_3_y_no_la_crea() {
    let args = vec!["--db".to_owned(), "no/existe.db".to_owned()];
    let (codigo, _, err) =
        con_entorno_de_prueba(0, &SinEmbebedor, &SinEmbebedor, |entorno, o, e| {
            ejecutar(&args, entorno, o, e)
        });
    assert_eq!(codigo, 3, "{err}");
    assert!(!Path::new("no/existe.db").exists());
}
