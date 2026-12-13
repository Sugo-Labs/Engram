//! Abrir una conexión hacia una [`Url`]: resolver el nombre, conectar por TCP con plazo, fijar el
//! plazo de inactividad y, si el esquema es cifrado, envolverla en el TLS del sistema.
//!
//! Es el ÚNICO sitio que decide «`https`/`wss` → TLS, `http`/`ws` → TCP llano»; HTTP y WebSocket
//! piden una conexión y no saben cuál les tocó.
//!
//! Plazos: la resolución de nombres no lleva plazo propio (la biblioteca estándar no lo admite);
//! la acota el resolvedor del sistema con los suyos (varios segundos por servidor DNS). Conectar
//! por TCP y el apretón TLS comparten el plazo [`Plazos::conexion`]. Cada lectura o escritura
//! posterior lo acota [`Plazos::inactividad`].
//!
//! Proxy: no se admite (ni `HTTP_PROXY` ni `CONNECT`): la conexión va siempre directa.
//!
//! Puerta pública: [`Conexion`], [`Plazos`], [`ErrorConexion`].

use std::fmt;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use super::flujo::Flujo;
use super::tls::{ErrorTls, FlujoTls};
use super::url::Url;
use crate::plazos::limite_tras;

/// Plazos de una conexión.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plazos {
    /// Tope para conectar por TCP y terminar el apretón TLS (juntos).
    pub conexion: Duration,
    /// Tope de cada lectura o escritura una vez conectada. Vencerlo rompe la conexión.
    pub inactividad: Duration,
}

impl Default for Plazos {
    /// 15 s para conectar y 30 s de inactividad.
    fn default() -> Plazos {
        Plazos {
            conexion: Duration::from_secs(15),
            inactividad: Duration::from_secs(30),
        }
    }
}

/// Por qué no se pudo abrir la conexión.
#[derive(Debug)]
pub enum ErrorConexion {
    /// El resolvedor del sistema no pudo traducir el nombre.
    Resolucion {
        /// Nombre buscado.
        nombre: String,
        /// Error del sistema.
        fuente: io::Error,
    },
    /// El nombre se resolvió, pero sin ninguna dirección.
    SinDirecciones {
        /// Nombre buscado.
        nombre: String,
    },
    /// Ninguna dirección aceptó la conexión TCP (lleva el error de la última).
    Conectar {
        /// Error del sistema de la última dirección probada.
        fuente: io::Error,
    },
    /// Venció [`Plazos::conexion`] antes de terminar.
    PlazoVencido,
    /// No se pudieron fijar las opciones del socket.
    Configurar {
        /// Error del sistema.
        fuente: io::Error,
    },
    /// Falló el apretón TLS (validación del certificado incluida).
    Tls(ErrorTls),
}

impl fmt::Display for ErrorConexion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorConexion::Resolucion { nombre, fuente } => {
                write!(f, "no se pudo resolver «{nombre}»: {fuente}")
            }
            ErrorConexion::SinDirecciones { nombre } => {
                write!(f, "«{nombre}» no tiene ninguna dirección")
            }
            ErrorConexion::Conectar { fuente } => write!(f, "no se pudo conectar: {fuente}"),
            ErrorConexion::PlazoVencido => write!(f, "venció el plazo para conectar"),
            ErrorConexion::Configurar { fuente } => {
                write!(f, "no se pudo configurar el socket: {fuente}")
            }
            ErrorConexion::Tls(e) => write!(f, "TLS: {e}"),
        }
    }
}

impl std::error::Error for ErrorConexion {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ErrorConexion::Resolucion { fuente, .. }
            | ErrorConexion::Conectar { fuente }
            | ErrorConexion::Configurar { fuente } => Some(fuente),
            ErrorConexion::Tls(e) => Some(e),
            ErrorConexion::SinDirecciones { .. } | ErrorConexion::PlazoVencido => None,
        }
    }
}

/// Conexión abierta: TCP llano o cifrada con el TLS del sistema.
#[derive(Debug)]
pub enum Conexion {
    /// `http://` o `ws://`.
    Llana(TcpStream),
    /// `https://` o `wss://`.
    Cifrada(FlujoTls),
}

impl Conexion {
    /// Abre una conexión hacia el servidor de `url`, cifrada si su esquema lo es.
    ///
    /// # Errors
    ///
    /// [`ErrorConexion`]: resolución, conexión TCP, plazo, configuración del socket o TLS.
    pub fn abrir(url: &Url, plazos: &Plazos) -> Result<Conexion, ErrorConexion> {
        let limite = limite_tras(Instant::now(), plazos.conexion);
        let tcp = conectar_tcp(url, limite)?;
        // Un plazo de cero no es válido para el socket: se sube al mínimo representable.
        let inactividad = plazos.inactividad.max(Duration::from_millis(1));
        let configurar = |tcp: &TcpStream| -> io::Result<()> {
            tcp.set_nodelay(true)?;
            tcp.set_read_timeout(Some(inactividad))?;
            tcp.set_write_timeout(Some(inactividad))
        };
        configurar(&tcp).map_err(|fuente| ErrorConexion::Configurar { fuente })?;
        if url.esquema().es_cifrado() {
            FlujoTls::conectar(tcp, url, limite)
                .map(Conexion::Cifrada)
                .map_err(ErrorConexion::Tls)
        } else {
            Ok(Conexion::Llana(tcp))
        }
    }
}

fn conectar_tcp(url: &Url, limite: Instant) -> Result<TcpStream, ErrorConexion> {
    let direcciones: Vec<SocketAddr> = (url.nombre(), url.puerto())
        .to_socket_addrs()
        .map_err(|fuente| ErrorConexion::Resolucion {
            nombre: url.nombre().to_string(),
            fuente,
        })?
        .collect();
    let mut ultimo = None;
    // Cota: una vuelta por dirección resuelta (lista finita del sistema).
    for direccion in &direcciones {
        let resto = limite.saturating_duration_since(Instant::now());
        if resto.is_zero() {
            return Err(ErrorConexion::PlazoVencido);
        }
        match TcpStream::connect_timeout(direccion, resto) {
            Ok(tcp) => return Ok(tcp),
            Err(e) => ultimo = Some(e),
        }
    }
    match ultimo {
        Some(fuente) if fuente.kind() == io::ErrorKind::TimedOut => {
            Err(ErrorConexion::PlazoVencido)
        }
        Some(fuente) => Err(ErrorConexion::Conectar { fuente }),
        None => Err(ErrorConexion::SinDirecciones {
            nombre: url.nombre().to_string(),
        }),
    }
}

impl Read for Conexion {
    fn read(&mut self, destino: &mut [u8]) -> io::Result<usize> {
        match self {
            Conexion::Llana(tcp) => tcp.read(destino),
            Conexion::Cifrada(tls) => tls.read(destino),
        }
    }
}

impl Write for Conexion {
    fn write(&mut self, datos: &[u8]) -> io::Result<usize> {
        match self {
            Conexion::Llana(tcp) => tcp.write(datos),
            Conexion::Cifrada(tls) => tls.write(datos),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Conexion::Llana(tcp) => tcp.flush(),
            Conexion::Cifrada(tls) => tls.flush(),
        }
    }
}

impl Flujo for Conexion {
    fn esperar_datos(&mut self, limite: Instant) -> io::Result<bool> {
        match self {
            Conexion::Llana(tcp) => tcp.esperar_datos(limite),
            Conexion::Cifrada(tls) => tls.esperar_datos(limite),
        }
    }

    fn cerrar_aviso(&mut self) -> io::Result<()> {
        match self {
            Conexion::Llana(tcp) => tcp.cerrar_aviso(),
            Conexion::Cifrada(tls) => tls.cerrar_aviso(),
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn abre_tcp_llano_con_los_plazos_puestos() {
        let oyente = TcpListener::bind("127.0.0.1:0").unwrap();
        let puerto = oyente.local_addr().unwrap().port();
        let url = Url::leer(&format!("http://127.0.0.1:{puerto}/")).unwrap();
        let plazos = Plazos {
            conexion: Duration::from_secs(5),
            inactividad: Duration::from_millis(1500),
        };
        let conexion = Conexion::abrir(&url, &plazos).unwrap();
        let Conexion::Llana(tcp) = &conexion else {
            panic!("debía ser llana");
        };
        assert_eq!(
            tcp.read_timeout().unwrap(),
            Some(Duration::from_millis(1500))
        );
        assert_eq!(
            tcp.write_timeout().unwrap(),
            Some(Duration::from_millis(1500))
        );
    }

    #[test]
    fn puerto_cerrado_es_error_de_conexion() {
        // Se reserva un puerto y se suelta: nadie escucha en él.
        let puerto = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let url = Url::leer(&format!("http://127.0.0.1:{puerto}/")).unwrap();
        let r = Conexion::abrir(&url, &Plazos::default());
        assert!(
            matches!(
                r,
                Err(ErrorConexion::Conectar { .. } | ErrorConexion::PlazoVencido)
            ),
            "{r:?}"
        );
    }
}
