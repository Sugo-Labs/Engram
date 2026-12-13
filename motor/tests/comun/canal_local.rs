//! Canal de releases LOCAL para las pruebas de proceso (`engram actualizar` contra
//! `ENGRAM_CANAL_PRUEBAS`): un servidor HTTP del bucle local que sirve lo que la prueba publica y
//! contesta 404 a lo demás. Un solo dueño: lo usan las pruebas del flujo de actualizar y las de la
//! descarga de la VSIX.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// Canal de releases local: sirve lo que haya publicado y un 404 en lo demás. Una conexión por
/// petición (`Connection: close`); se para y se espera al soltarse.
pub struct Servidor {
    puerto: u16,
    rutas: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    parar: Arc<AtomicBool>,
    hilo: Option<JoinHandle<()>>,
}

impl Servidor {
    pub fn nuevo() -> Servidor {
        let oyente = TcpListener::bind("127.0.0.1:0").unwrap();
        oyente.set_nonblocking(true).unwrap();
        let puerto = oyente.local_addr().unwrap().port();
        let rutas: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::default();
        let parar = Arc::new(AtomicBool::new(false));
        let (r, p) = (Arc::clone(&rutas), Arc::clone(&parar));
        let hilo = std::thread::spawn(move || {
            while !p.load(Ordering::Relaxed) {
                match oyente.accept() {
                    Ok((s, _)) => atender(s, &r),
                    Err(_) => std::thread::sleep(Duration::from_millis(10)),
                }
            }
        });
        Servidor {
            puerto,
            rutas,
            parar,
            hilo: Some(hilo),
        }
    }

    pub fn base(&self) -> String {
        format!("http://127.0.0.1:{}", self.puerto)
    }

    /// Sustituye todo lo publicado.
    pub fn publicar(&self, rutas: HashMap<String, Vec<u8>>) {
        *self.rutas.lock().unwrap() = rutas;
    }
}

impl Drop for Servidor {
    fn drop(&mut self) {
        self.parar.store(true, Ordering::Relaxed);
        if let Some(h) = self.hilo.take() {
            let _ = h.join();
        }
    }
}

/// Lee la cabeza de una petición y contesta con lo publicado en su ruta.
fn atender(mut s: TcpStream, rutas: &Mutex<HashMap<String, Vec<u8>>>) {
    // En Windows el socket aceptado hereda el modo sin bloqueo del oyente.
    let _ = s.set_nonblocking(false);
    let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
    let mut cabeza = Vec::new();
    let mut trozo = [0u8; 1024];
    while !cabeza.windows(4).any(|w| w == b"\r\n\r\n") && cabeza.len() < 16 * 1024 {
        match s.read(&mut trozo) {
            Ok(0) | Err(_) => break,
            Ok(n) => cabeza.extend_from_slice(&trozo[..n]),
        }
    }
    let texto = String::from_utf8_lossy(&cabeza);
    let ruta = texto.split_whitespace().nth(1).unwrap_or("").to_string();
    let cuerpo = rutas.lock().unwrap().get(&ruta).cloned();
    let (estado, cuerpo) = match cuerpo {
        Some(c) => ("200 OK", c),
        None => ("404 Not Found", Vec::new()),
    };
    let _ = write!(
        s,
        "HTTP/1.1 {estado}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        cuerpo.len()
    );
    let _ = s.write_all(&cuerpo);
    let _ = s.flush();
}
