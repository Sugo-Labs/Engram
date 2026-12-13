//! La interfaz web del panel, incrustada en el ejecutable: una sola tabla ruta → bytes → tipo.
//!
//! Porte de `#serveStatic` de `src/http-server.js`, con una diferencia de diseño que cierra de raíz
//! el recorrido de directorios: Node resuelve la ruta pedida contra una carpeta y comprueba que no
//! se sale; aquí NO se toca el disco jamás, la ruta pedida se normaliza y se busca por igualdad
//! exacta en la tabla. Lo que no esté en la tabla no existe, sea cual sea la ruta.
//!
//! La tabla se incrusta con `include_bytes!` (sin script de construcción): un ejecutable
//! autosuficiente que no depende de dónde esté instalada la carpeta `web/panel`. El riesgo de ese
//! diseño es que la tabla y la carpeta diverjan (un fichero nuevo del panel que nadie incrusta); lo
//! caza la prueba `la_tabla_coincide_con_la_carpeta`, que compara nombres y bytes.
//!
//! Puerta pública: [`servir`].

use super::respuesta::error_json;
use crate::red::http::servidor::{decodificar_componente, RespuestaHttp};

/// Un fichero incrustado del panel.
struct Fichero {
    /// Ruta relativa dentro de `web/panel`.
    ruta: &'static str,
    /// `Content-Type` (lista blanca: solo los tipos que el panel usa).
    tipo: &'static str,
    /// Contenido.
    bytes: &'static [u8],
}

/// Ruta (relativa a `web/panel`) del documento que sirve `GET /`.
const INDICE: &str = "index.html";

/// Prefijo de URL bajo el que cuelgan los demás ficheros.
const PREFIJO: &str = "/panel/";

macro_rules! fichero {
    ($ruta:literal, $tipo:literal) => {
        Fichero {
            ruta: $ruta,
            tipo: $tipo,
            bytes: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../web/panel/", $ruta)),
        }
    };
}

/// Todos los ficheros de `web/panel`.
const FICHEROS: &[Fichero] = &[
    fichero!("index.html", "text/html; charset=utf-8"),
    fichero!("panel.css", "text/css; charset=utf-8"),
    fichero!("panel.js", "text/javascript; charset=utf-8"),
    fichero!("paginacion.js", "text/javascript; charset=utf-8"),
];

/// ¿Esta ruta de URL (ya normalizada) pide un fichero del panel? Si lo es, devuelve la respuesta
/// (`200` o el `404` de lo que no está en la tabla); si no, `None` y el enrutador sigue.
pub(super) fn servir(ruta_url: &str) -> Option<RespuestaHttp> {
    if ruta_url == "/" {
        return Some(respuesta_de(INDICE));
    }
    let pedida = ruta_url.strip_prefix(PREFIJO)?;
    Some(match relativa(pedida) {
        Some(limpia) => respuesta_de(&limpia),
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

fn respuesta_de(ruta: &str) -> RespuestaHttp {
    match FICHEROS.iter().find(|f| f.ruta == ruta) {
        Some(f) => RespuestaHttp::nueva(200, f.tipo, f.bytes.to_vec()),
        None => no_encontrado(),
    }
}

fn no_encontrado() -> RespuestaHttp {
    error_json(404, "No encontrado")
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use std::fs;
    use std::path::Path;

    #[test]
    fn la_tabla_coincide_con_la_carpeta() {
        let carpeta = Path::new(env!("CARGO_MANIFEST_DIR")).join("../web/panel");
        let mut en_disco: Vec<String> = fs::read_dir(&carpeta)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        en_disco.sort();
        let mut en_tabla: Vec<&str> = FICHEROS.iter().map(|f| f.ruta).collect();
        en_tabla.sort_unstable();
        assert_eq!(
            en_disco, en_tabla,
            "fichero de web/panel sin incrustar (o sobrante)"
        );
        for f in FICHEROS {
            assert_eq!(
                fs::read(carpeta.join(f.ruta)).unwrap(),
                f.bytes,
                "{}",
                f.ruta
            );
        }
    }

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
