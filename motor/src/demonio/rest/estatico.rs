//! La interfaz web del panel, incrustada en el ejecutable: una sola tabla ruta → bytes → tipo.
//!
//! Porte de `#serveStatic` de `src/http-server.js`, con una diferencia de diseño que cierra de raíz
//! el recorrido de directorios: Node resuelve la ruta pedida contra una carpeta y comprueba que no
//! se sale; aquí NO se toca el disco jamás, la ruta pedida se normaliza y se busca por igualdad
//! exacta en la tabla. Lo que no esté en la tabla no existe, sea cual sea la ruta.
//!
//! La tabla vive en [`tabla`] y se incrusta con `include_bytes!`: un ejecutable autosuficiente que
//! no depende de dónde esté instalada la carpeta `web/panel` ni la de la vista del mapa. Aquí solo
//! queda el enrutado: normalizar la ruta pedida y buscarla por igualdad exacta.
//!
//! Puerta pública: [`servir`].

mod tabla;

use self::tabla::FICHEROS;
use super::respuesta::error_json;
use crate::red::http::servidor::{decodificar_componente, RespuestaHttp};

/// Ruta (relativa a `/panel/`) del documento que sirve `GET /`.
const INDICE: &str = "index.html";

/// Prefijo de URL bajo el que cuelgan los demás ficheros.
const PREFIJO: &str = "/panel/";

/// ¿Esta ruta de URL (ya normalizada) pide un fichero del panel? Si lo es, devuelve la respuesta
/// (`200` o el `404` de lo que no está en la tabla); si no, `None` y el enrutador sigue.
pub(super) fn servir(ruta_url: &str) -> Option<RespuestaHttp> {
    if ruta_url == "/" {
        return Some(respuesta_de(INDICE));
    }
    let pedida = ruta_url.strip_prefix(PREFIJO)?;
    Some(match relativa(pedida) {
        Some(limpia) => respuesta_o_indice(&limpia, pedida.ends_with('/')),
        None => no_encontrado(),
    })
}

/// La ruta pedida tras el prefijo, decodificada y con `.`/`..` resueltos. `None` si la
/// decodificación falla (secuencia `%` inválida) o si el `..` intenta salir de la raíz.
///
/// Se decodifica DESPUÉS de normalizar la URL porque `%2f` (una `/` codificada) solo se convierte
/// en separador aquí: es el truco clásico para colar un `..` que el normalizador de URL no vio.
fn relativa(pedida: &str) -> Option<String> {
    let decodificada = decodificar_componente(pedida)?;
    // Una ruta que, ya decodificada, empieza por `/` (`/panel//panel.css`, `/panel/%2fpanel.css`)
    // es ABSOLUTA: Node la resuelve contra la raíz del disco, cae fuera de la carpeta del panel y
    // responde 404. Aquí se rechaza igual (antes se colapsaban las barras y servía el fichero:
    // divergencia que sacó el diferencial del REST, sin riesgo de seguridad pero sin motivo).
    if decodificada.starts_with('/') {
        return None;
    }
    let mut tramos: Vec<&str> = Vec::new();
    for tramo in decodificada.split('/') {
        match tramo {
            "" | "." => {}
            ".." => {
                // Salir de la raíz del panel: nunca.
                tramos.pop()?;
            }
            otro => tramos.push(otro),
        }
    }
    Some(tramos.join("/"))
}

/// Como [`respuesta_de`], pero una carpeta pedida con barra final sirve su `index.html` si no hay un
/// fichero con ese nombre (`/panel/mapa/`: el marco del panel apunta ahí para que las rutas
/// relativas de la página queden bajo `mapa/`). El fichero va primero porque Node ignora la barra
/// final de un fichero (`/panel/panel.css/` sirve la hoja) y el diferencial lo exige. La raíz del
/// panel (`/panel/`) no tiene página propia: `/` ya sirve la suya y sigue siendo 404.
fn respuesta_o_indice(limpia: &str, con_barra_final: bool) -> RespuestaHttp {
    if limpia.is_empty() || !con_barra_final || FICHEROS.iter().any(|f| f.ruta == limpia) {
        return respuesta_de(limpia);
    }
    respuesta_de(&format!("{limpia}/{INDICE}"))
}

/// La respuesta de una ruta de la tabla (o el `404` si no está).
fn respuesta_de(ruta: &str) -> RespuestaHttp {
    match FICHEROS.iter().find(|f| f.ruta == ruta) {
        Some(f) => RespuestaHttp::nueva(200, f.tipo, f.bytes.to_vec()),
        None => no_encontrado(),
    }
}

/// El `404` JSON de lo que no está en la tabla.
fn no_encontrado() -> RespuestaHttp {
    error_json(404, "No encontrado")
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn sirve_raiz_y_ficheros_con_su_tipo() {
        let raiz = servir("/").unwrap();
        assert_eq!(raiz.estado, 200);
        assert!(
            raiz.cuerpo.starts_with(b"<!DOCTYPE html>")
                || raiz.cuerpo.starts_with(b"<!doctype html>")
        );
        let js = servir("/panel/panel.js").unwrap();
        assert_eq!(js.estado, 200);
        assert_eq!(js.cabeceras[0].1, "text/javascript; charset=utf-8");
        assert_eq!(servir("/panel/index.html").unwrap().estado, 200);
        assert_eq!(servir("/panel//panel.css").unwrap().estado, 404);
        assert_eq!(servir("/panel/%2fpanel.css").unwrap().estado, 404);
        // Una barra doble DENTRO de la ruta sí se colapsa (como `path.resolve`).
        assert_eq!(servir("/panel/x//..//panel.css").unwrap().estado, 200);
        assert!(servir("/mcp/stats").is_none());
    }

    /// La vista del mapa se sirve bajo `/panel/mapa/` con el tipo de cada fichero.
    #[test]
    fn sirve_la_vista_del_mapa_con_su_tipo() {
        let js = servir("/panel/mapa/puente.js").unwrap();
        assert_eq!(js.estado, 200);
        assert_eq!(js.cabeceras[0].1, "text/javascript; charset=utf-8");
        let css = servir("/panel/mapa/mapa.css").unwrap();
        assert_eq!(css.cabeceras[0].1, "text/css; charset=utf-8");
        // La carpeta del mapa sirve su página (criterio 1); la raíz del panel, que no tiene
        // página, y una carpeta sin página siguen en 404.
        let pagina = servir("/panel/mapa/").unwrap();
        assert_eq!(pagina.estado, 200);
        assert_eq!(pagina.cabeceras[0].1, "text/html; charset=utf-8");
        assert_eq!(servir("/panel/").unwrap().estado, 404);
        assert_eq!(servir("/panel/nada/").unwrap().estado, 404);
        // Un fichero con barra final se sirve como en Node (el diferencial lo exige).
        assert_eq!(servir("/panel/panel.css/").unwrap().estado, 200);
        // El anfitrión web es de web/panel/mapa, no de la vista: cuelga del mismo prefijo.
        assert_eq!(servir("/panel/mapa/anfitrion-web.js").unwrap().estado, 200);
        // El panel no ve los de la vista sin su prefijo.
        assert_eq!(servir("/panel/puente.js").unwrap().estado, 404);
    }

    /// Con el módulo del pintor compilado antes que el motor, se sirve con `application/wasm`
    /// (criterio 2).
    #[cfg(pintor_incrustado)]
    #[test]
    fn con_pintor_compilado_se_sirve_el_wasm() {
        let wasm = servir("/panel/mapa/pintor/engram_pintor_bg.wasm").unwrap();
        assert_eq!(wasm.estado, 200);
        assert_eq!(wasm.cabeceras[0].1, "application/wasm");
        let js = servir("/panel/mapa/pintor/engram_pintor.js").unwrap();
        assert_eq!(js.estado, 200);
        assert_eq!(js.cabeceras[0].1, "text/javascript; charset=utf-8");
    }

    /// Sin el pintor compilado el motor compila igual y esas rutas dan 404: la vista cae al 2D por
    /// su camino normal de fallo del módulo (criterio 2).
    #[cfg(not(pintor_incrustado))]
    #[test]
    fn sin_pintor_compilado_el_wasm_da_404() {
        for ruta in [
            "/panel/mapa/pintor/engram_pintor_bg.wasm",
            "/panel/mapa/pintor/engram_pintor.js",
        ] {
            assert_eq!(servir(ruta).unwrap().estado, 404, "{ruta}");
        }
    }

    /// El panel se sirve desde el ejecutable de Rust: ningún texto suyo manda al usuario a órdenes
    /// de Node, y el reinicio que sugiere es la orden real del servicio (D-597).
    #[test]
    fn los_textos_del_panel_nombran_ordenes_de_engram() {
        let js = String::from_utf8(servir("/panel/panel.js").unwrap().cuerpo).unwrap();
        assert!(!js.contains("npm run"), "órdenes de npm en panel.js");
        assert!(js.contains("engram servicio restart"));
    }

    #[test]
    fn lo_que_no_esta_en_la_tabla_no_existe() {
        for ruta in [
            "/panel/",
            "/panel/nada.js",
            "/panel/../.env",
            "/panel/%2e%2e/.env",
            "/panel/..%2f.env",
            "/panel/%2e%2e%2f%2e%2e%2fCargo.toml",
            "/panel/sub/../../x",
            "/panel/%zz",
            "/panel/%ff",
            "/panel/panel.js%00.png",
            r"/panel/..\panel.js",
        ] {
            let r = servir(ruta).unwrap();
            assert_eq!(r.estado, 404, "{ruta}");
        }
        // Un `..` que se queda dentro sí resuelve (misma semántica que `path.resolve`).
        assert_eq!(servir("/panel/x%2f..%2fpanel.css").unwrap().estado, 200);
    }
}
