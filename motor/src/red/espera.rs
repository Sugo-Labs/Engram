//! Espera con plazo a que un socket esté listo para leer o escribir, SIN consumir datos.
//!
//! Por qué `poll` y no el plazo de lectura del socket (`set_read_timeout`): en Windows un
//! `SO_RCVTIMEO` vencido deja el socket en estado «indeterminado» (documentación de Winsock: la
//! operación puede cancelarse justo cuando se completaba y perder datos). Por eso el plazo de
//! lectura del socket se usa solo como plazo de INACTIVIDAD, y vencerlo es fatal para la
//! conexión; esperar «hasta el siguiente latido» sin romper nada se hace aquí, preguntando al
//! sistema si hay datos sin leerlos. Unix usa `poll(2)` y Windows `WSAPoll`, con la misma forma.
//!
//! Puerta (del módulo `red`): [`esperar`], [`Interes`]; y, en Unix, `esperar_a_alguno` (para la escucha
//! del demonio).

#![expect(
    unsafe_code,
    reason = "frontera con el sistema operativo: poll(2) en Unix y WSAPoll en Windows"
)]

use std::io;
use std::net::TcpStream;
#[cfg(unix)]
use std::os::fd::BorrowedFd;
use std::time::Instant;

/// Qué se espera del socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Interes {
    /// Hay datos que leer (o el otro extremo cerró, o hay un error que leer).
    Lectura,
    /// Se puede escribir sin bloquear.
    Escritura,
}

/// Espera hasta que `socket` esté listo para `interes` o venza `limite`. `Ok(true)` si está
/// listo (incluido un cierre o un error pendientes, que la siguiente operación revelará),
/// `Ok(false)` si venció el plazo.
///
/// # Errors
///
/// El error del sistema si la espera misma falla (no una interrupción por señal, que se
/// reintenta con el plazo que quede).
pub(crate) fn esperar(socket: &TcpStream, interes: Interes, limite: Instant) -> io::Result<bool> {
    // Cota del bucle: cada vuelta o devuelve, o consume plazo (una interrupción por señal
    // reintenta con el resto); al vencer, `restante_ms` es 0 y `poll` vuelve en el acto.
    loop {
        let ms = restante_ms(limite);
        match plataforma::poll(socket, interes, ms) {
            Ok(listo) => return Ok(listo),
            Err(e) if e.kind() == io::ErrorKind::Interrupted && ms > 0 => continue,
            Err(e) => return Err(e),
        }
    }
}

/// Milisegundos hasta `limite`, redondeando hacia arriba (para no despertar un pelo antes y dar
/// una vuelta en vacío) y acotados a lo que cabe en el `int` de `poll`.
fn restante_ms(limite: Instant) -> i32 {
    let d = limite.saturating_duration_since(Instant::now());
    let ms = d.as_millis() + u128::from(!d.subsec_nanos().is_multiple_of(1_000_000));
    i32::try_from(ms).unwrap_or(i32::MAX)
}

/// Duerme, sin plazo, hasta que uno de los dos descriptores tenga algo que leer (una conexión en
/// espera, datos o el cierre del otro extremo). Cuál es lo dice la operación siguiente, que debe ser
/// sin bloqueo.
///
/// # Errors
///
/// El error del sistema si la espera misma falla; una interrupción por señal se reintenta.
#[cfg(unix)]
pub(crate) fn esperar_a_alguno(a: BorrowedFd<'_>, b: BorrowedFd<'_>) -> io::Result<()> {
    loop {
        match plataforma::poll_de_dos(a, b) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            r => return r,
        }
    }
}

#[cfg(unix)]
mod plataforma {
    use super::Interes;
    use std::ffi::{c_int, c_short};
    use std::io;
    use std::net::TcpStream;
    use std::os::fd::{AsRawFd, BorrowedFd};

    #[repr(C)]
    struct PollFd {
        fd: c_int,
        events: c_short,
        revents: c_short,
    }

    // `nfds_t` es `unsigned long` en Linux y `unsigned int` en macOS.
    #[cfg(target_os = "linux")]
    type NumFds = std::ffi::c_ulong;
    #[cfg(not(target_os = "linux"))]
    type NumFds = std::ffi::c_uint;

    // Mismos valores en Linux y macOS.
    const POLLIN: c_short = 0x001;
    const POLLOUT: c_short = 0x004;
    const POLLERR: c_short = 0x008;
    const POLLHUP: c_short = 0x010;
    const POLLNVAL: c_short = 0x020;

    extern "C" {
        // Nombre propio en Rust para no chocar con el envoltorio `poll` de este módulo, que es
        // la puerta común con la rama de Windows; el símbolo enlazado sigue siendo `poll`.
        #[link_name = "poll"]
        fn poll_sistema(fds: *mut PollFd, nfds: NumFds, timeout: c_int) -> c_int;
    }

    pub(super) fn poll(socket: &TcpStream, interes: Interes, ms: i32) -> io::Result<bool> {
        let eventos = match interes {
            Interes::Lectura => POLLIN,
            Interes::Escritura => POLLOUT,
        };
        let mut fd = PollFd {
            fd: socket.as_raw_fd(),
            events: eventos,
            revents: 0,
        };
        // SAFETY: `fd` es un único `pollfd` válido y exclusivo durante la llamada; el
        // descriptor pertenece a `socket`, que sigue vivo (prestado) hasta que `poll` vuelve.
        let r = unsafe { poll_sistema(&mut fd, 1, ms) };
        if r < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(r > 0 && fd.revents & (eventos | POLLERR | POLLHUP | POLLNVAL) != 0)
    }

    pub(super) fn poll_de_dos(a: BorrowedFd<'_>, b: BorrowedFd<'_>) -> io::Result<()> {
        const SIN_PLAZO: c_int = -1;
        let mut fds = [a, b].map(|d| PollFd {
            fd: d.as_raw_fd(),
            events: POLLIN,
            revents: 0,
        });
        // SAFETY: `fds` son dos `pollfd` válidos y exclusivos durante la llamada; los descriptores
        // siguen abiertos (prestados) hasta que `poll` vuelve.
        if unsafe { poll_sistema(fds.as_mut_ptr(), 2, SIN_PLAZO) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

#[cfg(windows)]
mod plataforma {
    use super::Interes;
    use std::ffi::{c_int, c_short, c_ulong};
    use std::io;
    use std::net::TcpStream;
    use std::os::windows::io::AsRawSocket;

    #[repr(C)]
    struct WsaPollFd {
        fd: usize,
        events: c_short,
        revents: c_short,
    }

    // `POLLIN` de Winsock es `POLLRDNORM | POLLRDBAND`; `WSAPoll` rechaza otras banderas de
    // entrada (como `POLLPRI`) con `WSAEINVAL`.
    const POLLIN: c_short = 0x0300;
    const POLLOUT: c_short = 0x0010;
    const POLLERR: c_short = 0x0001;
    const POLLHUP: c_short = 0x0002;
    const POLLNVAL: c_short = 0x0004;
    const SOCKET_ERROR: c_int = -1;

    #[link(name = "ws2_32")]
    extern "system" {
        fn WSAPoll(fds: *mut WsaPollFd, n: c_ulong, timeout: c_int) -> c_int;
        fn WSAGetLastError() -> c_int;
    }

    pub(super) fn poll(socket: &TcpStream, interes: Interes, ms: i32) -> io::Result<bool> {
        let eventos = match interes {
            Interes::Lectura => POLLIN,
            Interes::Escritura => POLLOUT,
        };
        let mut fd = WsaPollFd {
            fd: socket.as_raw_socket() as usize,
            events: eventos,
            revents: 0,
        };
        // SAFETY: `fd` es una única `WSAPOLLFD` válida y exclusiva durante la llamada; el socket
        // es de `socket`, vivo hasta que `WSAPoll` vuelve. Winsock ya está iniciado: existe un
        // `TcpStream` (la biblioteca estándar llama a `WSAStartup` al crear el primero).
        let r = unsafe { WSAPoll(&mut fd, 1, ms) };
        if r == SOCKET_ERROR {
            // SAFETY: sin argumentos; lee el último error de Winsock de este hilo.
            let codigo = unsafe { WSAGetLastError() };
            return Err(io::Error::from_raw_os_error(codigo));
        }
        Ok(r > 0 && fd.revents & (eventos | POLLERR | POLLHUP | POLLNVAL) != 0)
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;
    use std::time::Duration;

    #[test]
    fn espera_sin_consumir_y_respeta_el_plazo() {
        let oyente = TcpListener::bind("127.0.0.1:0").unwrap();
        let cliente = TcpStream::connect(oyente.local_addr().unwrap()).unwrap();
        let (mut servidor, _) = oyente.accept().unwrap();

        let t = Instant::now();
        let listo = esperar(&cliente, Interes::Lectura, t + Duration::from_millis(80)).unwrap();
        assert!(!listo);
        assert!(
            t.elapsed() >= Duration::from_millis(75),
            "{:?}",
            t.elapsed()
        );

        assert!(esperar(&cliente, Interes::Escritura, Instant::now()).unwrap());

        servidor.write_all(b"x").unwrap();
        let limite = Instant::now() + Duration::from_secs(5);
        assert!(esperar(&cliente, Interes::Lectura, limite).unwrap());
        // Sigue listo: la espera no consumió el byte.
        assert!(esperar(&cliente, Interes::Lectura, Instant::now()).unwrap());

        drop(servidor);
        let mut c2 = &cliente;
        let mut b = [0u8; 4];
        assert_eq!(std::io::Read::read(&mut c2, &mut b).unwrap(), 1);
        // Cierre del otro extremo: también «listo» (la lectura dará 0).
        assert!(esperar(&cliente, Interes::Lectura, limite).unwrap());
    }
}
