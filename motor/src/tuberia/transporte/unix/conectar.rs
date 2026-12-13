//! Conexión cliente al socket Unix con plazo: el `connect` que la biblioteca estándar no ofrece.
//!
//! CAUSA RAÍZ (auditoría 09/12, M9-01): `UnixStream::connect` es bloqueante y sin plazo, y con la
//! cola de escucha del demonio llena (Linux) el `connect` se queda esperando sin tope. Aquí el
//! socket se crea a mano, se pone en modo no bloqueante y un `connect` que devuelve «inténtalo
//! luego» (`EAGAIN`, la señal de cola llena en los sockets Unix de Linux) se reintenta en cortos
//! intervalos hasta `limite`. En macOS una cola llena se rechaza al instante (`ECONNREFUSED`) y no
//! hay espera que acotar. No hay `poll`: un `connect` Unix no avisa de cuándo hay hueco, así que
//! esperar sobre el descriptor no despertaría antes que el reintento.
//!
//! Puerta del módulo: [`conectar_antes_de`].

#![expect(
    unsafe_code,
    reason = "frontera con el sistema operativo: socket y connect de dominio Unix sin equivalente con plazo en std"
)]

use crate::error::ErrorTuberia;
use crate::plazos::restante_hasta;
use std::ffi::c_int;
use std::io::ErrorKind;
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

/// Pausa entre reintentos con la cola llena: corta para entrar en cuanto haya hueco, y larga lo
/// bastante para no girar en vacío.
const PAUSA_ENTRE_INTENTOS: Duration = Duration::from_millis(5);

/// `AF_UNIX` y `SOCK_STREAM` valen 1 en Linux y en macOS.
const AF_UNIX: c_int = 1;
const SOCK_STREAM: c_int = 1;
/// `F_SETFD` y `FD_CLOEXEC` coinciden en Linux y macOS.
const F_SETFD: c_int = 2;
const FD_CLOEXEC: c_int = 1;

/// `struct sockaddr_un` de Linux: familia de 16 bits y 108 bytes de ruta.
#[cfg(not(target_os = "macos"))]
#[repr(C)]
struct DireccionUnix {
    familia: u16,
    ruta: [u8; 108],
}

/// `struct sockaddr_un` de macOS: longitud y familia de 8 bits y 104 bytes de ruta.
#[cfg(target_os = "macos")]
#[repr(C)]
struct DireccionUnix {
    longitud: u8,
    familia: u8,
    ruta: [u8; 104],
}

extern "C" {
    fn socket(dominio: c_int, tipo: c_int, protocolo: c_int) -> c_int;
    fn connect(fd: c_int, direccion: *const DireccionUnix, longitud: u32) -> c_int;
    fn fcntl(fd: c_int, orden: c_int, ...) -> c_int;
}

impl DireccionUnix {
    /// La dirección de `extremo`, o `None` si no cabe (con su NUL final) o lleva un NUL dentro.
    fn de(extremo: &str) -> Option<Self> {
        let bytes = extremo.as_bytes();
        #[cfg(not(target_os = "macos"))]
        let mut dir = Self {
            familia: 1,
            ruta: [0; 108],
        };
        #[cfg(target_os = "macos")]
        let mut dir = Self {
            longitud: 0,
            familia: 1,
            ruta: [0; 104],
        };
        // Un byte siempre queda a cero como terminador.
        if bytes.len() >= dir.ruta.len() || bytes.contains(&0) {
            return None;
        }
        dir.ruta.get_mut(..bytes.len())?.copy_from_slice(bytes);
        #[cfg(target_os = "macos")]
        {
            dir.longitud = u8::try_from(size_of::<Self>()).ok()?;
        }
        Some(dir)
    }
}

/// Un socket Unix de flujo nuevo, no bloqueante y con cierre al ejecutar.
fn socket_nuevo() -> std::io::Result<UnixStream> {
    // SAFETY: `socket` solo reserva un descriptor; no toca memoria.
    let fd: RawFd = unsafe { socket(AF_UNIX, SOCK_STREAM, 0) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `fd` es un descriptor recién creado y sin dueño: `UnixStream` lo cierra al caer,
    // también en las salidas por error de abajo.
    let flujo = unsafe { UnixStream::from_raw_fd(fd) };
    // SAFETY: `fcntl(F_SETFD, FD_CLOEXEC)` sobre un descriptor válido; no toca memoria.
    // Sin esto un hijo lanzado por el cliente heredaría el socket.
    if unsafe { fcntl(fd, F_SETFD, FD_CLOEXEC) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    flujo.set_nonblocking(true)?;
    Ok(flujo)
}

/// Conecta con el socket Unix `extremo` sin pasar de `limite`.
///
/// Siempre hace al menos un intento, aunque `limite` ya haya vencido: contra un socket con hueco
/// el `connect` es inmediato y no hay por qué fallar.
///
/// # Errors
///
/// [`ErrorTuberia::SinDaemon`] si la ruta no es válida, no hay nadie escuchando o el sistema
/// rechaza la conexión; [`ErrorTuberia::Timeout`] si la cola de escucha sigue llena al vencer
/// `limite`.
pub(super) fn conectar_antes_de(
    extremo: &str,
    limite: Instant,
) -> Result<UnixStream, ErrorTuberia> {
    let sin_daemon = |motivo: &dyn std::fmt::Display| {
        ErrorTuberia::SinDaemon(format!("no se pudo conectar con {extremo}: {motivo}"))
    };
    let direccion = DireccionUnix::de(extremo).ok_or_else(|| sin_daemon(&"ruta no válida"))?;
    let longitud = u32::try_from(size_of::<DireccionUnix>()).map_err(|e| sin_daemon(&e))?;
    let flujo = socket_nuevo().map_err(|e| sin_daemon(&e))?;
    loop {
        // SAFETY: `direccion` está viva y es un `sockaddr_un` completo de `longitud` bytes; el
        // descriptor es válido mientras viva `flujo`.
        let resultado = unsafe { connect(flujo.as_raw_fd(), &direccion, longitud) };
        if resultado == 0 {
            // El resto del transporte lee y escribe con plazos de socket, en modo bloqueante.
            flujo.set_nonblocking(false).map_err(|e| sin_daemon(&e))?;
            return Ok(flujo);
        }
        let error = std::io::Error::last_os_error();
        match error.kind() {
            ErrorKind::Interrupted => {}
            ErrorKind::WouldBlock => {
                let queda = restante_hasta(limite);
                if queda.is_zero() {
                    return Err(ErrorTuberia::Timeout(format!(
                        "la cola de {extremo} sigue llena al agotarse el tiempo de conexión"
                    )));
                }
                std::thread::sleep(queda.min(PAUSA_ENTRE_INTENTOS));
            }
            _ => return Err(sin_daemon(&error)),
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use std::os::unix::net::UnixListener;

    fn ruta(nombre: &str) -> std::path::PathBuf {
        let ruta =
            std::env::temp_dir().join(format!("engram-{nombre}-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&ruta);
        ruta
    }

    #[test]
    fn conecta_con_un_socket_que_escucha_aunque_el_plazo_haya_vencido() {
        let ruta = ruta("conectar-ok");
        let _escucha = UnixListener::bind(&ruta).expect("bind");
        let conexion = conectar_antes_de(ruta.to_str().expect("ruta"), Instant::now());
        let _ = std::fs::remove_file(&ruta);
        assert!(conexion.is_ok());
    }

    #[test]
    fn sin_nadie_escuchando_es_sin_daemon() {
        let ruta = ruta("conectar-nadie");
        let r = conectar_antes_de(
            ruta.to_str().expect("ruta"),
            Instant::now() + Duration::from_secs(1),
        );
        assert!(matches!(r, Err(ErrorTuberia::SinDaemon(_))));
    }

    #[test]
    fn una_ruta_con_nul_o_demasiado_larga_se_rechaza() {
        let limite = Instant::now() + Duration::from_secs(1);
        assert!(matches!(
            conectar_antes_de("a\0b", limite),
            Err(ErrorTuberia::SinDaemon(_))
        ));
        let larga = "x".repeat(300);
        assert!(matches!(
            conectar_antes_de(&larga, limite),
            Err(ErrorTuberia::SinDaemon(_))
        ));
    }

    /// Solo Linux: allí una cola llena deja el `connect` esperando; macOS la rechaza al instante.
    ///
    /// La cola la fija la prueba en 1 con su propio `listen`: `UnixListener::bind` pide la máxima
    /// del sistema (`somaxconn`, 4096 en los núcleos actuales), que no se llena con una cota
    /// razonable de intentos, y la prueba acababa sin demostrar nada.
    #[cfg(target_os = "linux")]
    #[test]
    fn con_la_cola_llena_vence_el_plazo_en_lugar_de_bloquearse() {
        extern "C" {
            fn listen(fd: c_int, cola: c_int) -> c_int;
        }
        let ruta = ruta("conectar-llena");
        // Nadie hace `accept`: los conectados se mantienen vivos y ocupan la cola.
        let escucha = UnixListener::bind(&ruta).expect("bind");
        // SAFETY: `listen` sobre el descriptor vivo de `escucha`; repetirlo solo cambia la cola.
        assert_eq!(unsafe { listen(escucha.as_raw_fd(), 1) }, 0, "listen");
        let extremo = ruta.to_str().expect("ruta");
        let plazo = Duration::from_millis(200);
        let mut ocupantes = Vec::new();
        let mut espera = None;
        // Con cola 1 Linux admite dos pendientes; la cota solo evita girar sin fin si no se llena.
        for _ in 0..64 {
            let antes = Instant::now();
            match conectar_antes_de(extremo, antes + plazo) {
                Ok(s) => ocupantes.push(s),
                Err(ErrorTuberia::Timeout(_)) => {
                    espera = Some(antes.elapsed());
                    break;
                }
                Err(otro) => panic!("error inesperado: {otro:?}"),
            }
        }
        let _ = std::fs::remove_file(&ruta);
        let espera = espera.expect("la cola nunca se llenó");
        assert!(espera >= plazo, "se rindió antes del plazo: {espera:?}");
        assert!(
            espera < plazo + Duration::from_secs(2),
            "no respetó el plazo: {espera:?}"
        );
    }
}
