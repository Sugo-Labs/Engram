//! Cabeza de un mensaje HTTP/1.1: escribir la de la petición y leer la de la respuesta. Es el
//! único sitio que sabe la sintaxis de la línea de estado y de las cabeceras; el apretón del
//! WebSocket lo usa igual.

use super::ErrorHttp;
use crate::red::flujo::Flujo;
use crate::red::lector::Lector;
use crate::red::url::Url;

/// Tope de la cabeza entera de una respuesta (línea de estado y cabeceras).
const TOPE_CABEZA: usize = 64 * 1024;
/// Tope de cabeceras de una respuesta.
const TOPE_CABECERAS: usize = 128;

/// Cabeceras de una respuesta, en el orden en que llegaron. Los nombres se comparan sin
/// distinguir mayúsculas (RFC 9110 §5.1).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cabeceras(pub(super) Vec<(String, String)>);

impl Cabeceras {
    /// Valor de la primera cabecera `nombre`, si llegó.
    pub fn obtener(&self, nombre: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(nombre))
            .map(|(_, v)| v.as_str())
    }

    /// Valores de todas las cabeceras `nombre`, en orden.
    pub fn todas<'a>(&'a self, nombre: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.0
            .iter()
            .filter(move |(n, _)| n.eq_ignore_ascii_case(nombre))
            .map(|(_, v)| v.as_str())
    }

    /// `Content-Length` único: `None` si no llegó; `Some(n)` si todos sus valores (puede venir
    /// repetida o partida por comas, RFC 9110 §8.6) coinciden, son solo dígitos y caben en `u64`.
    ///
    /// Único dueño de la regla, para el cliente (respuestas) y el servidor (peticiones): dos
    /// copias que difirieran en cómo tratan una longitud repetida o con signo abrirían el hueco
    /// del contrabando de mensajes (un extremo leería un cuerpo y el otro, otro). Cada llamador
    /// traduce [`ErrorLongitud`] a su propio error y aplica sus topes.
    ///
    /// # Errors
    /// [`ErrorLongitud`] si los valores se contradicen, no son dígitos o no caben en `u64`.
    pub(crate) fn longitud_unica(&self) -> Result<Option<u64>, ErrorLongitud> {
        let mut valores = self
            .todas("content-length")
            .flat_map(|v| v.split(','))
            .map(str::trim);
        let Some(primero) = valores.next() else {
            return Ok(None);
        };
        if valores.any(|v| v != primero) {
            return Err(ErrorLongitud::Contradictoria);
        }
        if primero.is_empty() || !primero.bytes().all(|b| b.is_ascii_digit()) {
            return Err(ErrorLongitud::NoValida(primero.to_owned()));
        }
        primero
            .parse::<u64>()
            .map(Some)
            .map_err(|_| ErrorLongitud::FueraDeRango(primero.to_owned()))
    }
}

/// Por qué [`Cabeceras::longitud_unica`] no da una longitud.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ErrorLongitud {
    /// Valores distintos entre sí.
    Contradictoria,
    /// Vacío o con algo que no es un dígito (signo, espacios, letras); lleva el texto.
    NoValida(String),
    /// Solo dígitos pero mayor que `u64::MAX`; lleva el texto.
    FueraDeRango(String),
}

/// Línea de estado y cabeceras de una respuesta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Cabeza {
    pub(crate) estado: u16,
    pub(crate) cabeceras: Cabeceras,
}

/// Comprueba que un nombre es un `token` de HTTP y que el valor no lleva saltos de línea ni
/// controles (así una cabecera no puede inyectar otra).
pub(crate) fn validar_cabecera(nombre: &str, valor: &str) -> Result<(), ErrorHttp> {
    let nombre_valido = !nombre.is_empty()
        && nombre
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
    let valor_valido = valor
        .bytes()
        .all(|b| b == b'\t' || (b >= 0x20 && b != 0x7f));
    if nombre_valido && valor_valido {
        Ok(())
    } else {
        Err(ErrorHttp::CabeceraNoValida {
            nombre: nombre.to_string(),
        })
    }
}

/// Cabeza de una petición: línea de petición, `Host` y las cabeceras dadas (ya validadas por
/// quien las construyó), terminada en la línea vacía.
pub(crate) fn cabeza_de_peticion(metodo: &str, url: &Url, cabeceras: &[(&str, &str)]) -> Vec<u8> {
    let mut texto = format!(
        "{metodo} {} HTTP/1.1\r\nHost: {}\r\n",
        url.ruta(),
        url.cabecera_host()
    );
    for (nombre, valor) in cabeceras {
        texto.push_str(nombre);
        texto.push_str(": ");
        texto.push_str(valor);
        texto.push_str("\r\n");
    }
    texto.push_str("\r\n");
    texto.into_bytes()
}

/// Lee una línea terminada en `\n` (sin el `\r\n`) de como mucho `tope` bytes.
pub(crate) fn leer_linea<F: Flujo>(
    lector: &mut Lector<F>,
    tope: usize,
) -> Result<Vec<u8>, ErrorHttp> {
    // Cota: cada vuelta o devuelve, o añade bytes (y el tope corta), o falla en el fin del flujo.
    loop {
        if let Some(i) = lector.pendiente().iter().position(|&b| b == b'\n') {
            let mut linea = lector.pendiente().get(..i).unwrap_or(&[]).to_vec();
            lector.consumir(i + 1);
            if linea.last() == Some(&b'\r') {
                linea.pop();
            }
            return Ok(linea);
        }
        if lector.pendiente().len() >= tope {
            return Err(ErrorHttp::CabezaDemasiadoGrande);
        }
        if lector.rellenar().map_err(ErrorHttp::de_io)? == 0 {
            return Err(ErrorHttp::RespuestaMalFormada {
                detalle: "la conexión se cerró antes de terminar la cabecera".to_string(),
            });
        }
    }
}

/// Lee la cabeza de una respuesta. Las respuestas informativas (1xx salvo 101) se saltan, como
/// manda el RFC 9110 §15.2.
pub(crate) fn leer_cabeza<F: Flujo>(lector: &mut Lector<F>) -> Result<Cabeza, ErrorHttp> {
    for _ in 0..8 {
        let cabeza = leer_una_cabeza(lector)?;
        if !(100..200).contains(&cabeza.estado) || cabeza.estado == 101 {
            return Ok(cabeza);
        }
    }
    Err(mal("demasiadas respuestas informativas seguidas"))
}

fn leer_una_cabeza<F: Flujo>(lector: &mut Lector<F>) -> Result<Cabeza, ErrorHttp> {
    let mut restante = TOPE_CABEZA;
    let linea = leer_linea(lector, restante)?;
    restante = restante.saturating_sub(linea.len() + 2);
    let estado = leer_estado(&linea)?;
    let mut cabeceras = Vec::new();
    loop {
        let linea = leer_linea(lector, restante)?;
        restante = restante
            .checked_sub(linea.len() + 2)
            .ok_or(ErrorHttp::CabezaDemasiadoGrande)?;
        if linea.is_empty() {
            return Ok(Cabeza {
                estado,
                cabeceras: Cabeceras(cabeceras),
            });
        }
        if cabeceras.len() >= TOPE_CABECERAS {
            return Err(ErrorHttp::CabezaDemasiadoGrande);
        }
        cabeceras.push(leer_cabecera(&linea)?);
    }
}

/// `HTTP/1.x SSS motivo`.
fn leer_estado(linea: &[u8]) -> Result<u16, ErrorHttp> {
    let texto = std::str::from_utf8(linea).map_err(|_| mal("línea de estado no UTF-8"))?;
    let mut partes = texto.splitn(3, ' ');
    let version = partes.next().unwrap_or("");
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return Err(mal(&format!("versión no soportada: «{version}»")));
    }
    let codigo = partes.next().unwrap_or("");
    match codigo.parse::<u16>() {
        Ok(c) if codigo.len() == 3 && (100..600).contains(&c) => Ok(c),
        Ok(_) | Err(_) => Err(mal(&format!("código de estado no válido: «{codigo}»"))),
    }
}

/// `Nombre: valor`. Se rechazan el plegado obsoleto y el espacio antes de los dos puntos
/// (RFC 9112 §5.1 y §5.2).
pub(super) fn leer_cabecera(linea: &[u8]) -> Result<(String, String), ErrorHttp> {
    if linea.first().is_some_and(|b| *b == b' ' || *b == b'\t') {
        return Err(mal("cabecera plegada (obsoleta)"));
    }
    let texto = String::from_utf8_lossy(linea);
    let Some((nombre, valor)) = texto.split_once(':') else {
        return Err(mal("cabecera sin dos puntos"));
    };
    let valor = valor.trim_matches([' ', '\t']);
    validar_cabecera(nombre, valor).map_err(|_| mal(&format!("cabecera no válida: «{nombre}»")))?;
    Ok((nombre.to_string(), valor.to_string()))
}

fn mal(detalle: &str) -> ErrorHttp {
    ErrorHttp::RespuestaMalFormada {
        detalle: detalle.to_string(),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn valida_nombres_y_valores() {
        assert!(validar_cabecera("Content-Type", "application/json").is_ok());
        assert!(validar_cabecera("X-Uno", "con\ttab y espacios").is_ok());
        for (n, v) in [
            ("", "x"),
            ("Con espacio", "x"),
            ("X", "a\r\nInyectada: 1"),
            ("X", "a\0"),
        ] {
            assert!(validar_cabecera(n, v).is_err(), "{n:?} {v:?}");
        }
    }

    #[test]
    fn compone_la_cabeza_de_la_peticion() {
        let url = Url::leer("http://h.test:8080/a?b=1").unwrap();
        let cabeza = cabeza_de_peticion("GET", &url, &[("Accept", "*/*")]);
        assert_eq!(
            String::from_utf8(cabeza).unwrap(),
            "GET /a?b=1 HTTP/1.1\r\nHost: h.test:8080\r\nAccept: */*\r\n\r\n"
        );
    }

    #[test]
    fn longitud_unica_aplica_la_regla_una_sola_vez() {
        let cab = |pares: &[(&str, &str)]| {
            Cabeceras(
                pares
                    .iter()
                    .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
                    .collect(),
            )
        };
        assert_eq!(cab(&[]).longitud_unica(), Ok(None));
        assert_eq!(
            cab(&[("Content-Length", "12")]).longitud_unica(),
            Ok(Some(12))
        );
        assert_eq!(
            cab(&[("content-length", "7, 7")]).longitud_unica(),
            Ok(Some(7))
        );
        assert_eq!(
            cab(&[("Content-Length", "3"), ("content-length", "3")]).longitud_unica(),
            Ok(Some(3))
        );
        assert_eq!(
            cab(&[("Content-Length", "3"), ("Content-Length", "4")]).longitud_unica(),
            Err(ErrorLongitud::Contradictoria)
        );
        for malo in ["-1", "+1", "", "1x"] {
            assert_eq!(
                cab(&[("Content-Length", malo)]).longitud_unica(),
                Err(ErrorLongitud::NoValida(malo.to_owned())),
                "{malo:?}"
            );
        }
        assert_eq!(
            cab(&[("Content-Length", "99999999999999999999")]).longitud_unica(),
            Err(ErrorLongitud::FueraDeRango(
                "99999999999999999999".to_owned()
            ))
        );
    }

    #[test]
    fn lee_estado_y_cabeceras() {
        assert_eq!(leer_estado(b"HTTP/1.1 200 OK").unwrap(), 200);
        assert_eq!(leer_estado(b"HTTP/1.0 404").unwrap(), 404);
        for malo in [
            &b"HTTP/2 200 OK"[..],
            b"HTTP/1.1 20 OK",
            b"HTTP/1.1 999 X",
            b"basura",
        ] {
            assert!(leer_estado(malo).is_err());
        }
        assert_eq!(
            leer_cabecera(b"Content-Length:  12 ").unwrap(),
            ("Content-Length".to_string(), "12".to_string())
        );
        assert!(leer_cabecera(b" plegada").is_err());
        assert!(leer_cabecera(b"Nombre : valor").is_err());
        assert!(leer_cabecera(b"sin-dos-puntos").is_err());
    }
}
