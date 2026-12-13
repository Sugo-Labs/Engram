//! Un `ENGRAM_HTTP_PORT` fuera de rango no tumba el demonio: el catálogo lo descarta, el registro
//! lo dice y rige el puerto por defecto.
//!
//! Vive en su PROPIO binario porque el aviso del catálogo es global al proceso
//! (`config::drenar_avisos`) y lo escribe en su registro el primer demonio que loguea una línea:
//! con otros demonios de pruebas vivos en el mismo proceso, uno ajeno se lo llevaba y esta prueba
//! fallaba de forma intermitente. En producción hay un solo demonio por proceso, así que allí no
//! se pierde; aquí, con un único caso en el binario, tampoco.

mod comun;

use comun::rest::{con_rest, http_del_estado};
use engram_motor::json::Valor;

#[test]
fn un_puerto_fuera_de_rango_se_avisa_y_no_abre_el_rest() {
    // Rige el de por defecto (3001), que aquí se ocupa para que la prueba no abra un panel de
    // verdad (si el puerto ya lo tiene otro proceso, el `bind` falla y da igual: el demonio
    // tampoco podrá abrirlo).
    let _por_defecto = std::net::TcpListener::bind("127.0.0.1:3001").ok();
    let b = con_rest("rest-fuera-de-rango", &[("ENGRAM_HTTP_PORT", "70000")]);
    assert_eq!(
        http_del_estado(&b).campo("enabled"),
        Some(&Valor::Booleano(false))
    );
    assert!(b.log().contains("ENGRAM_HTTP_PORT no puede pasar de 65535"));
}
