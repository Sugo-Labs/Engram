//! Transporte de Unix (Linux y macOS): socket de dominio Unix de la biblioteca estándar.
//!
//! Verificado en ejecución en Linux (batería completa en Debian 12 sobre WSL, 11/12/2026); en
//! macOS sigue sin ejecutarse. Se compila solo en Unix y sigue el contrato del módulo de Windows.
//!
//! Leer y escribir no necesita FFI: `UnixStream` permite hacerlo
//! desde hilos distintos sin serializarse si cada uno usa su propio descriptor, por
//! eso se duplica con `try_clone` (lector y escritor). `shutdown` despierta al lector
//! bloqueado al cerrar (el equivalente del evento de cierre de Windows).
//!
//! La conexión sí necesita un poco (`conectar.rs`): `UnixStream::connect` no admite plazo y con
//! la cola de escucha llena se bloquearía sin tope.
//!
//! Una escritura que no termina deja el marco a medias: el cliente debe descartar la
//! conexión ante cualquier error de escritura, igual que en Windows.
//!
//! El mismo `Conexion` sirve a los dos lados: el cliente la abre con [`Conexion::abrir`] y el
//! servidor recibe el flujo ya aceptado de [`Escucha`] (`escucha.rs`) por
//! [`Conexion::desde_flujo`].
//!
//! Puerta pública: [`Conexion`], [`Escucha`], [`ErrorEscucha`], [`nadie_escucha`].

mod conectar;
mod escucha;

pub use escucha::{nadie_escucha, ErrorEscucha, Escucha};

use crate::error::ErrorTuberia;
use crate::plazos::{
    escribir_antes_de, limite_tras, vaciar_acotado, PLAZO_DE_VACIADO, TOPE_DE_VACIADO,
};
use crate::sincro::bloquear;
use std::io::{ErrorKind, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Conexión a un socket Unix: un lector y un escritor pueden operar a la vez.
pub struct Conexion {
    lectura: UnixStream,
    escritura: UnixStream,
    cerrada: AtomicBool,
    lector: Mutex<()>,
    escritor: Mutex<()>,
}

/// Tiempo que queda hasta `limite` para `set_*_timeout`, que rechaza el cero: se
/// deja 1 ms, que equivale a «ya vencido» sin cambiar a bloqueo infinito.
fn restante(limite: Option<Instant>) -> Option<Duration> {
    limite.map(|t| {
        t.saturating_duration_since(Instant::now())
            .max(Duration::from_millis(1))
    })
}

impl Conexion {
    /// Conecta con el socket `extremo` sin pasar de `limite`, también con la cola de escucha del
    /// demonio llena (como en Windows con la tubería ocupada).
    ///
    /// # Errors
    ///
    /// [`ErrorTuberia::SinDaemon`] si no hay nadie escuchando o no se puede conectar;
    /// [`ErrorTuberia::Timeout`] si la cola de escucha sigue llena al vencer `limite`.
    pub fn abrir(extremo: &str, limite: Instant) -> Result<Self, ErrorTuberia> {
        Self::desde_flujo(conectar::conectar_antes_de(extremo, limite)?)
    }

    /// Envuelve un flujo YA conectado (el del cliente o el que acepta el servidor) con su
    /// duplicado para escribir y sus cerrojos: puerta común de los dos lados.
    fn desde_flujo(flujo: UnixStream) -> Result<Self, ErrorTuberia> {
        let otro = flujo
            .try_clone()
            .map_err(|e| ErrorTuberia::Internal(format!("no se pudo duplicar el socket: {e}")))?;
        Ok(Self {
            lectura: flujo,
            escritura: otro,
            cerrada: AtomicBool::new(false),
            lector: Mutex::new(()),
            escritor: Mutex::new(()),
        })
    }

    /// Lee como mucho `destino.len()` bytes; `Ok(0)` es el fin de la conexión.
    ///
    /// # Errors
    ///
    /// [`ErrorTuberia::Timeout`] al vencer `limite`; [`ErrorTuberia::SinConexion`] si se cerró
    /// aquí; [`ErrorTuberia::ConexionCaida`] ante cualquier otro fallo del socket.
    pub fn leer(&self, destino: &mut [u8], limite: Option<Instant>) -> Result<usize, ErrorTuberia> {
        let _g = bloquear(&self.lector);
        loop {
            if self.cerrada.load(Ordering::SeqCst) {
                return Err(ErrorTuberia::SinConexion("conexión cerrada".to_string()));
            }
            self.lectura
                .set_read_timeout(restante(limite))
                .map_err(|e| ErrorTuberia::ConexionCaida(format!("socket inutilizable: {e}")))?;
            match (&self.lectura).read(destino) {
                Ok(n) => return Ok(n),
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    return Err(ErrorTuberia::Timeout(
                        "tiempo agotado en la lectura".to_string(),
                    ))
                }
                // Tras `shutdown` local el lector ve fin de fichero o un error: es el cierre.
                Err(_) if self.cerrada.load(Ordering::SeqCst) => {
                    return Err(ErrorTuberia::SinConexion("conexión cerrada".to_string()))
                }
                Err(e) => {
                    return Err(ErrorTuberia::ConexionCaida(format!(
                        "fallo del sistema en la lectura: {e}"
                    )))
                }
            }
        }
    }

    /// Escribe todos los bytes antes de `limite`.
    ///
    /// Con límite, el plazo del socket se recalcula antes de cada escritura parcial
    /// ([`escribir_antes_de`]), como hace el bucle de Windows: fijarlo una vez y llamar a
    /// `write_all` acotaba cada `write` pero no el total (auditoría 09/12, M9-16).
    ///
    /// # Errors
    ///
    /// [`ErrorTuberia::Timeout`] al vencer `limite`; [`ErrorTuberia::SinConexion`] si la conexión
    /// se cerró o falla la escritura.
    pub fn escribir(&self, datos: &[u8], limite: Option<Instant>) -> Result<(), ErrorTuberia> {
        let _g = bloquear(&self.escritor);
        if self.cerrada.load(Ordering::SeqCst) {
            return Err(ErrorTuberia::SinConexion("conexión cerrada".to_string()));
        }
        let mut flujo = &self.escritura;
        let escrito = match limite {
            Some(limite) => escribir_antes_de(&mut flujo, datos, limite, |s, queda| {
                s.set_write_timeout(Some(queda))
            }),
            None => flujo
                .set_write_timeout(None)
                .and_then(|()| flujo.write_all(datos)),
        };
        match escrito {
            Ok(()) => Ok(()),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => Err(
                ErrorTuberia::Timeout("tiempo agotado en la escritura".to_string()),
            ),
            Err(e) => Err(ErrorTuberia::SinConexion(format!(
                "el daemon cerró el socket: {e}"
            ))),
        }
    }

    /// Despide al cliente sin perder lo último que se le escribió (un mensaje de error): cierra
    /// SOLO el sentido de escritura (el cliente lee el mensaje y ve el fin), descarta con cotas
    /// la entrada que aún le queda por enviar ([`vaciar_acotado`]) y entonces cierra del todo.
    ///
    /// Por qué: cerrar con datos recibidos sin leer provoca en macOS un reinicio que descarta lo
    /// que ya enviamos, y el cliente ve un corte sin su error. Acotado en bytes, tiempo total y
    /// silencio: un cliente hostil no retiene el hilo.
    pub fn cerrar_ordenado(&self) {
        // Un socket ya roto no se puede despedir: da igual, se cierra abajo.
        let _ = self.escritura.shutdown(Shutdown::Write);
        let limite = limite_tras(Instant::now(), PLAZO_DE_VACIADO);
        vaciar_acotado(
            |buffer, espera| {
                self.leer(buffer, Some(limite_tras(Instant::now(), espera)))
                    .ok()
            },
            TOPE_DE_VACIADO,
            limite,
        );
        self.cerrar();
    }

    /// Cierra la conexión y despierta al lector bloqueado.
    pub fn cerrar(&self) {
        self.cerrada.store(true, Ordering::SeqCst);
        // Ya cerrado o desconectado por el otro lado: no hay nada más que hacer.
        let _ = self.lectura.shutdown(Shutdown::Both);
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// Causa raíz de «el cliente ve un corte sin el error» (macOS): cerrar con entrada del cliente
    /// aún sin leer descarta lo que acabamos de escribir. Aquí el cliente envía 2 MiB (más que el
    /// búfer del socket, así que su escritura sigue en vuelo cuando el servidor decide despedirlo)
    /// y debe poder terminar de escribir y leer el mensaje entero.
    #[test]
    fn despedir_vacia_la_entrada_en_vuelo_y_el_cliente_lee_el_error() {
        let (lado_servidor, mut cliente) = UnixStream::pair().unwrap();
        let servidor = Conexion::desde_flujo(lado_servidor).unwrap();
        let hilo = std::thread::spawn(move || {
            let escrito = cliente.write_all(&vec![7u8; 2 << 20]);
            // Fin del envío: el servidor lo ve como el fin de la entrada y deja de esperar.
            let _ = cliente.shutdown(Shutdown::Write);
            let mut recibido = Vec::new();
            let leido = cliente.read_to_end(&mut recibido);
            (escrito, leido, recibido)
        });
        servidor.escribir(b"{\"error\":1}\n", None).unwrap();
        servidor.cerrar_ordenado();
        let (escrito, leido, recibido) = hilo.join().unwrap();
        assert!(
            escrito.is_ok(),
            "el cliente no pudo terminar de escribir: {escrito:?}"
        );
        assert!(leido.is_ok(), "{leido:?}");
        assert_eq!(recibido, b"{\"error\":1}\n");
    }

    /// Un cliente que ni escribe ni cierra no retiene el hilo: el silencio corta el vaciado.
    #[test]
    fn despedir_a_un_cliente_callado_no_cuelga_el_hilo() {
        let (lado_servidor, _cliente) = UnixStream::pair().unwrap();
        let servidor = Conexion::desde_flujo(lado_servidor).unwrap();
        let inicio = Instant::now();
        servidor.cerrar_ordenado();
        assert!(inicio.elapsed() < crate::plazos::PLAZO_DE_VACIADO);
    }
}
