//! Salida del servidor MCP: un mensaje JSON por línea, escrito de una pieza.
//!
//! Varios hilos escriben a la vez (las respuestas de las peticiones que van al demonio y
//! el aviso de lista de herramientas cambiada), y dos mensajes entremezclados romperían el
//! protocolo, así que cada mensaje se escribe entero y con vaciado bajo un cerrojo. Un
//! fallo de escritura (el cliente cerró la salida) se ignora a propósito: no hay a quién
//! contárselo y la lectura de la entrada es quien detecta el cierre; es lo que hacía Node.
//!
//! Puerta pública: [`Salida`].

use super::mensaje::notificacion;
use crate::json::Valor;
use crate::tuberia::marco::codificar_linea;
use std::io::Write;
use std::sync::{Mutex, PoisonError};

/// Destino compartido de los mensajes salientes.
pub struct Salida {
    destino: Mutex<Box<dyn Write + Send>>,
}

impl Salida {
    /// Salida sobre cualquier escritor (la estándar en producción, un búfer en pruebas).
    pub fn nueva(destino: Box<dyn Write + Send>) -> Self {
        Self {
            destino: Mutex::new(destino),
        }
    }

    /// Escribe un mensaje como una línea. Un valor no serializable (profundidad excesiva,
    /// imposible en lo que construye el servidor) se descarta.
    pub fn enviar(&self, mensaje: &Valor) {
        let Ok(linea) = codificar_linea(mensaje) else {
            return;
        };
        let mut d = self.destino.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = d.write_all(&linea);
        let _ = d.flush();
    }

    /// Avisa al cliente de que la lista de herramientas puede haber cambiado.
    pub fn lista_cambiada(&self) {
        self.enviar(&notificacion("notifications/tools/list_changed"));
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::{leer, Objeto};
    use std::sync::Arc;

    /// Escritor que parte cada escritura en trozos pequeños y cede el turno entre trozo y
    /// trozo: si `enviar` no mantuviera el cerrojo durante TODA la línea, los hilos
    /// entremezclarían aquí sus bytes (un `Vec` sin partir casi nunca lo delataría).
    struct Troceado(Arc<Mutex<Vec<u8>>>);

    impl Write for Troceado {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            let n = b.len().min(7);
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .extend_from_slice(&b[..n]);
            std::thread::yield_now();
            Ok(n)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Varios hilos escriben a la vez mensajes largos: cada línea sale entera, parseable, y no
    /// se pierde ninguna. Por qué: dos respuestas mezcladas a nivel de bytes rompen el
    /// protocolo del cliente; el orden entre hilos no se promete, la integridad sí.
    #[test]
    fn las_lineas_de_hilos_concurrentes_no_se_entremezclan() {
        const HILOS: usize = 8;
        const POR_HILO: usize = 40;
        let bytes = Arc::new(Mutex::new(Vec::new()));
        let salida = Arc::new(Salida::nueva(Box::new(Troceado(Arc::clone(&bytes)))));
        let hilos: Vec<_> = (0..HILOS)
            .map(|h| {
                let salida = Arc::clone(&salida);
                std::thread::spawn(move || {
                    for n in 0..POR_HILO {
                        let mut o = Objeto::new();
                        o.insertar("id", Valor::Texto(format!("{h}-{n}")));
                        o.insertar("relleno", Valor::Texto("x".repeat(300 + h * 17)));
                        salida.enviar(&Valor::Objeto(o));
                    }
                })
            })
            .collect();
        for h in hilos {
            assert!(h.join().is_ok());
        }
        let crudo = bytes.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let texto = String::from_utf8(crudo).unwrap_or_default();
        let mut vistos = std::collections::HashSet::new();
        for linea in texto.lines() {
            let v = leer(linea).ok();
            let id = v
                .as_ref()
                .and_then(|v| v.campo("id"))
                .and_then(Valor::como_texto)
                .map(str::to_string);
            let largo_ok = v
                .as_ref()
                .and_then(|v| v.campo("relleno"))
                .and_then(Valor::como_texto)
                .is_some_and(|r| r.bytes().all(|b| b == b'x'));
            assert!(id.is_some() && largo_ok, "línea rota o mezclada: {linea}");
            vistos.insert(id);
        }
        assert_eq!(vistos.len(), HILOS * POR_HILO, "se perdió alguna línea");
    }
}
