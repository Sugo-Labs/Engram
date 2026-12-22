//! Ayudantes de las pruebas del REST local: un servidor real sobre el estado de un demonio de
//! pruebas (puerto 0, loopback) y un cliente HTTP en bruto, para poder mandar `Host`, `Origin` y
//! rutas hostiles que un cliente cortés nunca enviaría. Una sola copia para las pruebas de
//! rutas y las diferenciales.
//!
//! La API exige una sesión del panel: [`servir`] abre una y [`pedir`] la manda siempre, como hace el
//! panel; [`pedir_sin_sesion`] y [`enviar`] mandan solo lo que se les da.

#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

use super::armado::Armado;
use super::cruda::json;
use super::herramientas::{con_variables, UnCubo};
use engram_motor::demonio::accesos::{AccesosDelPanel, Canje};
use engram_motor::demonio::rest::ManejadorRest;
use engram_motor::demonio::Documentos;
use engram_motor::json::Valor;
use engram_motor::red::http::servidor::{LimitesServidor, ServidorHttp};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

/// Respuesta ya troceada.
pub struct Recibida {
    pub estado: u16,
    pub cabeceras: String,
    pub cuerpo: Vec<u8>,
}

impl Recibida {
    /// Valor de una cabecera (sin distinguir mayúsculas).
    pub fn cabecera(&self, nombre: &str) -> Option<&str> {
        self.cabeceras.lines().find_map(|l| {
            let (n, v) = l.split_once(':')?;
            n.eq_ignore_ascii_case(nombre).then(|| v.trim())
        })
    }

    /// El cuerpo como texto.
    pub fn texto(&self) -> String {
        String::from_utf8_lossy(&self.cuerpo).into_owned()
    }
}

/// Cuerpo de una respuesta como JSON.
pub fn cuerpo(r: &Recibida) -> Valor {
    json(&r.texto())
}

/// Un REST en marcha y una sesión abierta en él.
pub struct Rest {
    servidor: ServidorHttp,
    /// Clave de la sesión que manda [`pedir`].
    pub sesion: String,
}

impl Rest {
    /// Puerto de escucha.
    pub fn puerto(&self) -> u16 {
        self.servidor.puerto()
    }
}

/// Servidor REST sobre el estado del demonio de `a`.
pub fn servir(a: &Armado) -> Rest {
    let manejador = ManejadorRest::nuevo(Arc::clone(a.d().estado()));
    Rest {
        servidor: ServidorHttp::iniciar(0, LimitesServidor::default(), Arc::new(manejador))
            .unwrap(),
        sesion: abrir_sesion(&a.d().estado().accesos),
    }
}

/// La clave de una sesión nueva, por el camino de producción (vale y canje) pero sin HTTP.
pub fn abrir_sesion(accesos: &AccesosDelPanel) -> String {
    let vale = accesos.emitir_vale().unwrap();
    match accesos.canjear(&vale).unwrap() {
        Canje::Abierta(clave) => clave.texto(),
        otro => panic!("el vale recién emitido no abre sesión: {otro:?}"),
    }
}

/// Manda `peticion` tal cual y lee hasta el cierre (la petición debe llevar `Connection: close`).
pub fn enviar(rest: &Rest, peticion: &[u8]) -> Recibida {
    let mut s = TcpStream::connect(("127.0.0.1", rest.puerto())).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    s.write_all(peticion).unwrap();
    let mut todo = Vec::new();
    s.read_to_end(&mut todo).unwrap();
    // El servidor cerró sin responder (peticiones que ningún servidor serio contesta, como un
    // `CONNECT`): estado 0, para que las pruebas diferenciales lo comparen con el de Node.
    let Some(corte) = todo.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Recibida {
            estado: 0,
            cabeceras: String::new(),
            cuerpo: Vec::new(),
        };
    };
    let cabeza = String::from_utf8_lossy(&todo[..corte]).into_owned();
    let (linea, resto) = cabeza.split_once("\r\n").unwrap_or((&cabeza, ""));
    let estado = linea.split(' ').nth(1).unwrap().parse().unwrap();
    Recibida {
        estado,
        cabeceras: resto.to_string(),
        cuerpo: todo[corte + 4..].to_vec(),
    }
}

/// Petición con `Host` correcto, la sesión abierta por [`servir`], `Connection: close` y, si hay `cuerpo`, su
/// `Content-Length`.
pub fn pedir(rest: &Rest, metodo: &str, ruta: &str, extra: &str, cuerpo: Option<&str>) -> Recibida {
    let con_sesion = format!("Authorization: Bearer {}\r\n{extra}", rest.sesion);
    pedir_sin_sesion(rest, metodo, ruta, &con_sesion, cuerpo)
}

/// Como [`pedir`], pero sin añadir la sesión: la cabecera `Authorization`, si alguna, va en `extra`.
pub fn pedir_sin_sesion(
    rest: &Rest,
    metodo: &str,
    ruta: &str,
    extra: &str,
    cuerpo: Option<&str>,
) -> Recibida {
    let mut texto = format!(
        "{metodo} {ruta} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n{extra}",
        rest.puerto()
    );
    if let Some(c) = cuerpo {
        texto.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{c}",
            c.len()
        ));
    } else {
        texto.push_str("\r\n");
    }
    enviar(rest, texto.as_bytes())
}

/// Demonio con el panel REST activado en un puerto efímero (jamás el 3001 de una instalación real);
/// `extra` pisa las variables del REST (p. ej. un puerto concreto).
pub fn con_rest(nombre: &str, extra: &[(&str, &str)]) -> Armado {
    let mut a = Armado::nuevo(nombre);
    let mut variables = vec![("ENGRAM_HTTP", "1"), ("ENGRAM_HTTP_PORT", "0")];
    variables.extend_from_slice(extra);
    a.config = con_variables(&a.config, &variables);
    a.arrancar_con(|o| o.documentos = Documentos(Arc::new(UnCubo)));
    a
}

/// El bloque `http` de `admin.status`, tal como lo ve un cliente del demonio.
pub fn http_del_estado(a: &Armado) -> Valor {
    let mut c = a.cruda_autenticada();
    let r = c.llamar(1.0, "admin.status", json("{}"));
    r.campo("result")
        .and_then(|r| r.campo("http"))
        .cloned()
        .unwrap()
}
