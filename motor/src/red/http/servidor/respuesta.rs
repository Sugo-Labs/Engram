//! Respuesta HTTP/1.1 saliente: el único sitio que sabe serializar la línea de estado y las
//! cabeceras de una respuesta del servidor.

use super::super::validar_cabecera;

/// Una respuesta entera en memoria. El panel pide cuerpos de varios MiB de una sola vez y ningún
/// cliente necesita envío progresivo, así que se emite con `Content-Length`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RespuestaHttp {
    /// Código de estado.
    pub estado: u16,
    /// Cabeceras de contenido y CORS. `Content-Length` y `Connection` NO van aquí: los pone
    /// [`RespuestaHttp::serializar`] porque dependen de la conexión.
    pub cabeceras: Vec<(String, String)>,
    /// Cuerpo.
    pub cuerpo: Vec<u8>,
}

impl RespuestaHttp {
    /// Respuesta con un cuerpo de tipo `tipo_contenido`.
    pub fn nueva(estado: u16, tipo_contenido: &str, cuerpo: Vec<u8>) -> RespuestaHttp {
        RespuestaHttp {
            estado,
            cabeceras: vec![("Content-Type".to_string(), tipo_contenido.to_string())],
            cuerpo,
        }
    }

    /// Respuesta de texto llano (para los rechazos que da el propio servidor antes de que exista
    /// un manejador al que preguntar).
    pub fn texto(estado: u16, texto: &str) -> RespuestaHttp {
        RespuestaHttp::nueva(
            estado,
            "text/plain; charset=utf-8",
            texto.as_bytes().to_vec(),
        )
    }

    /// Respuesta sin cuerpo ni tipo (`204`).
    pub fn vacia(estado: u16) -> RespuestaHttp {
        RespuestaHttp {
            estado,
            cabeceras: Vec::new(),
            cuerpo: Vec::new(),
        }
    }

    /// Añade una cabecera (consume y devuelve la respuesta, para encadenar).
    pub fn con_cabecera(mut self, nombre: &str, valor: &str) -> RespuestaHttp {
        self.cabeceras.push((nombre.to_string(), valor.to_string()));
        self
    }

    /// Los bytes que van al cable. `mantener_viva` decide `Connection`; `sin_cuerpo` (respuesta a
    /// `HEAD`) conserva `Content-Length` pero no envía el cuerpo.
    ///
    /// Una cabecera con nombre o valor no válido se OMITE en vez de emitirse: un valor con salto
    /// de línea inyectaría una cabecera ajena. Los valores que reflejan datos del cliente (el
    /// `Origin`) ya salen validados del analizador, así que esto es solo la última red.
    pub fn serializar(&self, mantener_viva: bool, sin_cuerpo: bool) -> Vec<u8> {
        let mut texto = format!("HTTP/1.1 {} {}\r\n", self.estado, motivo(self.estado));
        for (nombre, valor) in &self.cabeceras {
            if validar_cabecera(nombre, valor).is_ok() {
                texto.push_str(nombre);
                texto.push_str(": ");
                texto.push_str(valor);
                texto.push_str("\r\n");
            }
        }
        // `nosniff` en TODA respuesta, también en los rechazos que da el propio servidor: sin él un
        // navegador puede reinterpretar un cuerpo por su contenido y no por su `Content-Type` (un
        // JSON o un texto que pasa por script o por HTML). Se emite aquí, único punto por el que
        // sale cada respuesta, y no en cada constructor, para que ninguna ruta nueva lo olvide.
        texto.push_str("X-Content-Type-Options: nosniff\r\n");
        // 204 y 304 no llevan `Content-Length` (RFC 9110 §8.6).
        if self.estado != 204 && self.estado != 304 {
            texto.push_str(&format!("Content-Length: {}\r\n", self.cuerpo.len()));
        }
        texto.push_str(if mantener_viva {
            "Connection: keep-alive\r\n\r\n"
        } else {
            "Connection: close\r\n\r\n"
        });
        let mut bytes = texto.into_bytes();
        if !sin_cuerpo {
            bytes.extend_from_slice(&self.cuerpo);
        }
        bytes
    }
}

/// Frase de motivo de los estados que emite este servidor (RFC 9110 §15).
fn motivo(estado: u16) -> &'static str {
    match estado {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        408 => "Request Timeout",
        413 => "Content Too Large",
        414 => "URI Too Long",
        415 => "Unsupported Media Type",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        505 => "HTTP Version Not Supported",
        // Otros estados válidos sin frase propia: el RFC permite una frase vacía.
        _ => "",
    }
}
