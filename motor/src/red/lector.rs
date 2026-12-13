//! Lector con búfer sobre un [`Flujo`]: el único que guarda los bytes recibidos y aún no
//! consumidos. HTTP lee de él la cabecera y el cuerpo; el WebSocket lo hereda tras el apretón con
//! lo que sobró (las primeras tramas pueden llegar pegadas a la respuesta `101`).
//!
//! Puerta (del módulo `red`): [`Lector`].

use std::io;
use std::time::Instant;

use super::flujo::Flujo;

/// Bytes que se piden al flujo en cada lectura.
const TROZO: usize = 16 * 1024;

/// Lector con búfer y plazo total opcional. Invariante: `pos <= datos.len()`; lo pendiente es
/// `datos[pos..]`.
#[derive(Debug)]
pub(crate) struct Lector<F> {
    flujo: F,
    datos: Vec<u8>,
    pos: usize,
    limite_total: Option<Instant>,
}

impl<F: Flujo> Lector<F> {
    /// Lector vacío sobre `flujo`. Con `limite_total`, ninguna lectura empieza pasado ese instante.
    pub(crate) fn nuevo(flujo: F, limite_total: Option<Instant>) -> Lector<F> {
        Lector {
            flujo,
            datos: Vec::new(),
            pos: 0,
            limite_total,
        }
    }

    /// Bytes recibidos y aún sin consumir.
    pub(crate) fn pendiente(&self) -> &[u8] {
        self.datos.get(self.pos..).unwrap_or(&[])
    }

    /// Da por consumidos `n` bytes de lo pendiente (como mucho, todo lo pendiente).
    pub(crate) fn consumir(&mut self, n: usize) {
        self.pos = self.pos.saturating_add(n).min(self.datos.len());
        if self.pos == self.datos.len() {
            self.datos.clear();
            self.pos = 0;
        }
    }

    /// Lee del flujo y añade lo leído a lo pendiente. `Ok(0)` es fin del flujo.
    ///
    /// # Errors
    ///
    /// `TimedOut` si ya pasó el plazo total; si no, el error del flujo.
    pub(crate) fn rellenar(&mut self) -> io::Result<usize> {
        if self.limite_total.is_some_and(|l| Instant::now() >= l) {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "venció el plazo total de la petición",
            ));
        }
        // Compacta antes de crecer: lo consumido no vuelve a hacer falta.
        if self.pos > 0 {
            self.datos.drain(..self.pos);
            self.pos = 0;
        }
        let antes = self.datos.len();
        self.datos.resize(antes + TROZO, 0);
        let leidos = match self.flujo.read(&mut self.datos[antes..]) {
            Ok(n) => n,
            Err(e) => {
                self.datos.truncate(antes);
                return Err(e);
            }
        };
        self.datos.truncate(antes + leidos);
        Ok(leidos)
    }

    /// Acceso al flujo para escribir o esperar datos nuevos.
    pub(crate) fn flujo(&mut self) -> &mut F {
        &mut self.flujo
    }

    /// Quita el plazo total (el WebSocket lo hereda sin él: vive lo que dure la sesión).
    pub(crate) fn sin_plazo_total(&mut self) {
        self.limite_total = None;
    }

    /// Fija el plazo total de lo que sigue (el servidor lo renueva en cada petición de una
    /// conexión persistente: un plazo fijado al abrir la conexión mataría las peticiones tardías).
    pub(crate) fn fijar_plazo_total(&mut self, limite: Option<Instant>) {
        self.limite_total = limite;
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use std::io::Write;
    use std::net::{TcpListener, TcpStream};
    use std::time::Duration;

    #[test]
    fn acumula_consume_y_compacta() {
        let oyente = TcpListener::bind("127.0.0.1:0").unwrap();
        let cliente = TcpStream::connect(oyente.local_addr().unwrap()).unwrap();
        let (mut servidor, _) = oyente.accept().unwrap();
        let mut lector = Lector::nuevo(cliente, None);

        servidor.write_all(b"hola mundo").unwrap();
        let limite = Instant::now() + Duration::from_secs(5);
        assert!(lector.flujo().esperar_datos(limite).unwrap());
        while lector.pendiente().len() < 10 {
            assert!(lector.rellenar().unwrap() > 0);
        }
        assert_eq!(lector.pendiente(), b"hola mundo");
        lector.consumir(5);
        assert_eq!(lector.pendiente(), b"mundo");
        lector.consumir(99);
        assert!(lector.pendiente().is_empty());
        drop(servidor);
        assert_eq!(lector.rellenar().unwrap(), 0);
    }

    #[test]
    fn el_plazo_total_corta_la_siguiente_lectura() {
        let oyente = TcpListener::bind("127.0.0.1:0").unwrap();
        let cliente = TcpStream::connect(oyente.local_addr().unwrap()).unwrap();
        let _servidor = oyente.accept().unwrap();
        let mut lector = Lector::nuevo(cliente, Some(Instant::now()));
        let e = lector.rellenar().unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::TimedOut);
    }
}
