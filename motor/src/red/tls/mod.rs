//! TLS de cliente con la biblioteca del SISTEMA: SChannel en Windows, `libssl` cargada en
//! ejecución en Linux y Secure Transport (Security.framework) en macOS. Sin crates (decisión del
//! dueño): los parches y la criptografía nueva llegan con el sistema sin publicar versión.
//!
//! Garantías comunes a las tres plataformas y sin interruptor para desactivarlas (lo que NO es
//! común: macOS negocia como mucho TLS 1.2, y la comprobación de revocación es «lo mejor posible»
//! en Windows y no la hace ninguna de las otras dos):
//! - TLS 1.2 como mínimo (1.3 donde el sistema lo ofrece).
//! - El SISTEMA valida la cadena del certificado contra sus raíces y el nombre del servidor; un
//!   fallo de validación es un error ([`ErrorTls::Certificado`]).
//! - SNI siempre: por eso solo se admiten nombres DNS (un literal IP es [`ErrorTls::NombreInvalido`]).
//!
//! Cada plataforma vive en su módulo frontera con su `unsafe` acotado; este fichero es la puerta
//! común y lo compartido por el apretón (plazos sobre el socket).
//!
//! Puerta pública: [`FlujoTls`], [`ErrorTls`], [`MotivoCertificado`].

use std::fmt;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::time::Instant;

use super::espera::{esperar, Interes};
use super::flujo::Flujo;
use super::url::Url;

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
mod entrada;
mod error;

pub use error::{ErrorTls, MotivoCertificado};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod otra;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as plataforma;
#[cfg(target_os = "macos")]
use macos as plataforma;
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
use otra as plataforma;
#[cfg(windows)]
use windows as plataforma;

#[cfg(test)]
mod pruebas_publicas;

/// Conexión TCP cifrada con el TLS del sistema, ya autenticada (cadena y nombre validados).
///
/// Se lee y se escribe como un flujo; [`FlujoTls::cerrar`] manda el aviso de cierre. Leer o
/// escribir tras un error deja de ser fiable: la conexión se desecha.
pub struct FlujoTls {
    sesion: plataforma::Sesion,
}

impl FlujoTls {
    /// Hace el apretón TLS sobre `tcp` (ya conectado) contra el servidor de `url`, con SNI y
    /// validación del sistema, antes de `limite`. Se recibe la [`Url`] y no un texto: el juego de
    /// caracteres del nombre ya lo valida [`Url`] (único dueño) y aquí solo quedan las dos reglas
    /// propias del TLS (M7-21).
    ///
    /// `tcp` debe venir en modo bloqueante con sus plazos de inactividad puestos: se conservan
    /// para el resto de la conexión (el apretón los sustituye mientras dura por el `limite`).
    ///
    /// # Errors
    ///
    /// [`ErrorTls`]: nombre no válido, biblioteca ausente, certificado rechazado, negociación
    /// fallida (por ejemplo, un servidor que solo ofrece TLS 1.0/1.1), plazo vencido o E/S.
    pub fn conectar(tcp: TcpStream, url: &Url, limite: Instant) -> Result<FlujoTls, ErrorTls> {
        let nombre = url.nombre();
        validar_nombre(nombre)?;
        plataforma::Sesion::conectar(tcp, nombre, limite).map(|sesion| FlujoTls { sesion })
    }

    /// Manda el aviso de cierre (`close_notify`). Tras él no se puede escribir más.
    ///
    /// # Errors
    ///
    /// [`ErrorTls`] si el sistema no pudo componer el aviso o el socket no lo aceptó.
    pub fn cerrar(&mut self) -> Result<(), ErrorTls> {
        self.sesion.cerrar()
    }
}

impl fmt::Debug for FlujoTls {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FlujoTls").finish_non_exhaustive()
    }
}

impl Read for FlujoTls {
    /// `Ok(0)` solo si el servidor cerró con aviso; un corte del TCP sin aviso es un error
    /// (`UnexpectedEof`): podría ser un truncamiento malicioso.
    fn read(&mut self, destino: &mut [u8]) -> io::Result<usize> {
        self.sesion.leer(destino)
    }
}

impl Write for FlujoTls {
    fn write(&mut self, datos: &[u8]) -> io::Result<usize> {
        self.sesion.escribir(datos)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.sesion.vaciar()
    }
}

impl Flujo for FlujoTls {
    fn esperar_datos(&mut self, limite: Instant) -> io::Result<bool> {
        self.sesion.esperar_datos(limite)
    }

    fn cerrar_aviso(&mut self) -> io::Result<()> {
        self.cerrar().map_err(io::Error::from)
    }
}

/// Las dos reglas que son del TLS y no de la URL: nombre de DNS de hasta 253 bytes y no un literal
/// IP (el SNI no admite IP y la validación del nombre se hace contra el certificado). Los
/// caracteres admitidos (ASCII, sin nulos ni espacios) ya los garantiza [`Url`].
fn validar_nombre(nombre: &str) -> Result<(), ErrorTls> {
    let valido = nombre.len() <= 253 && nombre.parse::<std::net::IpAddr>().is_err();
    if valido {
        Ok(())
    } else {
        Err(ErrorTls::NombreInvalido {
            nombre: nombre.to_string(),
        })
    }
}

/// Espera el turno del socket durante el apretón (en modo no bloqueante) sin pasar de `limite`.
#[cfg_attr(
    not(any(windows, target_os = "linux", target_os = "macos")),
    expect(dead_code, reason = "sin TLS en esta plataforma")
)]
fn esperar_turno(tcp: &TcpStream, interes: Interes, limite: Instant) -> Result<(), ErrorTls> {
    if esperar(tcp, interes, limite).map_err(ErrorTls::Io)? {
        Ok(())
    } else {
        Err(ErrorTls::PlazoVencido)
    }
}

/// Lee del socket. En modo no bloqueante (apretón) espera con `limite`; en modo bloqueante
/// (`limite = None`) lo acota el plazo de inactividad del propio socket.
#[cfg_attr(
    not(windows),
    expect(
        dead_code,
        reason = "OpenSSL y Secure Transport leen el socket por su cuenta"
    )
)]
fn recibir(
    tcp: &mut TcpStream,
    destino: &mut [u8],
    limite: Option<Instant>,
) -> Result<usize, ErrorTls> {
    // Cota: cada vuelta lee, o espera consumiendo plazo, o devuelve.
    loop {
        match tcp.read(destino) {
            Ok(n) => return Ok(n),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => match limite {
                Some(l) => esperar_turno(tcp, Interes::Lectura, l)?,
                None => return Err(ErrorTls::Io(e)),
            },
            Err(e) => return Err(ErrorTls::Io(e)),
        }
    }
}

/// Escribe `datos` enteros. Mismo régimen de plazos que [`recibir`].
#[cfg_attr(
    not(windows),
    expect(
        dead_code,
        reason = "OpenSSL y Secure Transport escriben el socket por su cuenta"
    )
)]
fn enviar_todo(
    tcp: &mut TcpStream,
    mut datos: &[u8],
    limite: Option<Instant>,
) -> Result<(), ErrorTls> {
    // Cota: cada vuelta escribe al menos un byte, o espera consumiendo plazo, o devuelve.
    while !datos.is_empty() {
        match tcp.write(datos) {
            Ok(0) => return Err(ErrorTls::Io(io::ErrorKind::WriteZero.into())),
            Ok(n) => datos = datos.get(n..).unwrap_or(&[]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => match limite {
                Some(l) => esperar_turno(tcp, Interes::Escritura, l)?,
                None => return Err(ErrorTls::Io(e)),
            },
            Err(e) => return Err(ErrorTls::Io(e)),
        }
    }
    Ok(())
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn el_tls_solo_rechaza_ips_y_nombres_largos() {
        assert!(validar_nombre("ejemplo.test").is_ok());
        assert!(validar_nombre("a-b_c.ejemplo.test").is_ok());
        assert!(validar_nombre(&"a".repeat(253)).is_ok());
        for malo in ["127.0.0.1", "::1", &"a".repeat(254)] {
            assert!(
                matches!(validar_nombre(malo), Err(ErrorTls::NombreInvalido { .. })),
                "{malo:?}"
            );
        }
    }

    /// El juego de caracteres ya no se repite en el TLS: lo rechaza la URL antes de llegar aquí.
    #[test]
    fn la_url_rechaza_los_caracteres_que_el_tls_ya_no_comprueba() {
        for mala in [
            "https://ejémplo.test/",
            "https://a b/",
            "https://a\0b/",
            "https:///",
        ] {
            assert!(Url::leer(mala).is_err(), "{mala:?}");
        }
    }
}
