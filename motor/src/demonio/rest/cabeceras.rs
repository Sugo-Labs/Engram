//! Las cabeceras que lleva cada clase de respuesta del REST local. Dueño único: el enrutador dice de
//! qué clase es cada respuesta y no monta ninguna.
//!
//! | Clase | Lleva |
//! |---|---|
//! | Documento del panel (HTML) | [`POLITICA_DE_CONTENIDO`], `Referrer-Policy`, `Cross-Origin-Opener-Policy` |
//! | Lo demás que se sirve | `Cross-Origin-Resource-Policy` |
//! | La API y los rechazos | la anterior y `Cache-Control: no-store` |
//!
//! `X-Content-Type-Options: nosniff` va en toda respuesta y lo pone el servidor HTTP
//! ([`crate::red::http::servidor`]), que también responde sin pasar por aquí.
//!
//! Puerta pública (del REST): [`estatica`], [`de_la_api`] y [`con_cors`].

use crate::red::http::servidor::{PeticionHttp, RespuestaHttp};

/// Lo que puede hacer una página del panel: solo lo suyo. Aunque algo lograra meter marcado en ella, no
/// ejecutaría scripts ni mandaría nada fuera.
///
/// - Por defecto, nada; y de ahí se abre lo que el panel usa: sus scripts, sus estilos, su API y el
///   marco del mapa, todo del propio origen. Nada en línea (`unsafe-inline`) ni `eval`.
/// - `'wasm-unsafe-eval'`: sin él el navegador no compila el módulo del pintor con GPU. No habilita
///   `eval` de JavaScript.
/// - `frame-ancestors`: solo pueden enmarcarlo el propio panel (la página del mapa) y el editor, que lo
///   enseña dentro de un webview (`vscode-webview:`) de su ventana (`vscode-file:`). Ninguna web.
/// - `base-uri` y `form-action` no heredan de `default-src`, y `worker-src` hereda antes de `script-src`:
///   sin nombrarlas quedarían abiertas.
const POLITICA_DE_CONTENIDO: &str = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; \
style-src 'self'; connect-src 'self'; frame-src 'self'; worker-src 'none'; base-uri 'none'; \
form-action 'none'; frame-ancestors 'self' vscode-webview: vscode-file:";

/// `Access-Control-Allow-Methods`: `PUT` entra por la pestaña de configuración (`PUT /api/env`) y sin
/// anunciarlo el navegador ni intentaría la petición real tras el preflight.
const METODOS_PERMITIDOS: &str = "GET, POST, PUT, OPTIONS";

/// Un fichero incrustado del panel, o el `404` de uno que no existe. No lleva `no-store`: es la interfaz,
/// sin datos, y guardarla en caché es lo deseable.
pub(super) fn estatica(respuesta: RespuestaHttp) -> RespuestaHttp {
    if es_documento(&respuesta) {
        documento(respuesta)
    } else {
        solo_del_origen(respuesta)
    }
}

/// Una respuesta de la API, o un rechazo. Lleva datos del corpus y de la configuración: sin `no-store` el
/// navegador (o un proxy del equipo) puede guardarlos y volver a servirlos con el panel ya cerrado.
pub(super) fn de_la_api(respuesta: RespuestaHttp) -> RespuestaHttp {
    solo_del_origen(respuesta).con_cabecera("Cache-Control", "no-store")
}

/// Cabeceras CORS. Same-origin no necesita `Access-Control-Allow-Origin`; si el navegador manda `Origin`
/// (siempre en los `POST`) se refleja, ya validado por la guarda. Nunca `*`: reabriría el CSRF desde
/// cualquier web.
pub(super) fn con_cors(respuesta: RespuestaHttp, peticion: &PeticionHttp) -> RespuestaHttp {
    let mut r = respuesta;
    if let Some(origen) = peticion.cabeceras.obtener("origin") {
        if !origen.is_empty() {
            r = r.con_cabecera("Access-Control-Allow-Origin", origen);
        }
    }
    r.con_cabecera("Vary", "Origin")
        .con_cabecera("Access-Control-Allow-Methods", METODOS_PERMITIDOS)
        .con_cabecera("Access-Control-Allow-Headers", "Content-Type")
}

/// Una página: su política, sin `Referer` hacia ningún sitio y sin relación con la ventana que la abrió
/// (una web que abriera el panel con `window.open` conservaría si no una referencia a él).
///
/// No lleva `Cross-Origin-Resource-Policy`: la página se carga también en un marco del editor, que es
/// otro origen, y quién puede enmarcarla ya lo dice `frame-ancestors`.
fn documento(respuesta: RespuestaHttp) -> RespuestaHttp {
    respuesta
        .con_cabecera("Content-Security-Policy", POLITICA_DE_CONTENIDO)
        .con_cabecera("Referrer-Policy", "no-referrer")
        .con_cabecera("Cross-Origin-Opener-Policy", "same-origin")
}

/// Ninguna página de otro origen puede cargar la respuesta como script, imagen o estilo.
fn solo_del_origen(respuesta: RespuestaHttp) -> RespuestaHttp {
    respuesta.con_cabecera("Cross-Origin-Resource-Policy", "same-origin")
}

fn es_documento(respuesta: &RespuestaHttp) -> bool {
    respuesta
        .cabeceras
        .iter()
        .any(|(n, v)| n == "Content-Type" && v.starts_with("text/html"))
}
