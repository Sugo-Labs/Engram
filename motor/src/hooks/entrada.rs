//! Lectura de la entrada estándar de un hook con tope de tiempo.
//!
//! Por qué un tope y no «hasta fin de fichero»: el `readStdin` de Node resuelve con
//! lo acumulado a los 200 ms aunque el cliente no cierre el extremo (el temporizador
//! NO se reinicia con los datos). Un cliente que dejara la entrada abierta colgaría
//! al hook entero si se leyera hasta EOF, y el cliente lo mataría por tiempo.
//!
//! Puerta pública: [`TOPE_STDIN`], [`leer_stdin`], [`leer_con_tope`], [`decodificar`].

use crate::plazos::limite_tras;
use std::io::Read;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Plazo máximo de lectura, el mismo de `readStdin` de Node.
pub const TOPE_STDIN: Duration = Duration::from_millis(200);

/// Lee la entrada estándar del proceso con el tope de [`TOPE_STDIN`].
pub fn leer_stdin() -> String {
    leer_con_tope(std::io::stdin(), TOPE_STDIN)
}

/// Trozos de 8 KiB que pueden esperar en la cola entre el hilo lector y quien los junta.
const TROZOS_EN_COLA: usize = 16;

/// Lee de `origen` hasta fin de datos o hasta que pase `tope` desde la llamada.
///
/// Devuelve el texto decodificado como `setEncoding('utf-8')` de Node (bytes
/// inválidos pasan a U+FFFD) y sin la marca de orden de bytes inicial (un U+FEFF
/// que algún intérprete de órdenes antepone y que haría fallar a `JSON.parse`).
///
/// La lectura bloqueante vive en un hilo aparte porque `Read::read` no admite
/// plazos: si vence el tope, el hilo queda bloqueado y muere con el proceso (un hook
/// siempre termina con `exit`). Por eso esta función es de proceso corto: el demonio
/// no debe usarla para su propia entrada. Si el sistema no deja crear el hilo, la
/// entrada se da por vacía (lo mismo que un hook sin carga) en vez de leer sin plazo.
pub fn leer_con_tope<R: Read + Send + 'static>(origen: R, tope: Duration) -> String {
    leer_acotada(origen, tope, TOPE_BYTES_ENTRADA)
}

/// Bytes máximos que un hook acepta de su entrada. Ningún evento legítimo se acerca (los hooks
/// reciben rutas y fragmentos, el transcript va por ruta); sin cota, un emisor desbocado dentro
/// de los 200 ms llenaría la memoria del proceso (rust.md B.9: lo leído de otro proceso se acota).
/// Al rebasarla se corta como por tiempo: la entrada queda truncada y el hook la trata como
/// no válida.
const TOPE_BYTES_ENTRADA: usize = 32 * 1024 * 1024;

/// [`leer_con_tope`] con la cota de bytes explícita, para poder probarla sin 32 MiB.
fn leer_acotada<R: Read + Send + 'static>(
    mut origen: R,
    tope: Duration,
    max_bytes: usize,
) -> String {
    let limite = limite_tras(Instant::now(), tope);
    // Cola acotada con contrapresión (rust.md B.3): si el lector va por delante, espera a que se
    // vacíe; si vence el tope, el receptor se suelta, su `send` falla y el hilo termina.
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(TROZOS_EN_COLA);
    let lanzado = std::thread::Builder::new().spawn(move || {
        let mut trozo = [0u8; 8192];
        loop {
            match origen.read(&mut trozo) {
                // EOF o error de lectura: se cierra el canal y el lector termina con lo acumulado
                // (el `error` de stdin en Node también resolvía con lo recibido).
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.send(trozo[..n].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    });
    if lanzado.is_err() {
        return String::new();
    }
    let mut datos: Vec<u8> = Vec::new();
    let mut cortado_por_tiempo = false;
    loop {
        let restante = limite.saturating_duration_since(Instant::now());
        match rx.recv_timeout(restante) {
            Ok(trozo) => {
                datos.extend_from_slice(&trozo);
                if datos.len() >= max_bytes {
                    datos.truncate(max_bytes);
                    cortado_por_tiempo = true;
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                cortado_por_tiempo = true;
                break;
            }
        }
    }
    decodificar(&datos, cortado_por_tiempo)
}

/// Decodifica bytes de entrada como `setEncoding('utf-8')` y quita un U+FEFF inicial.
///
/// `cortado`: la lectura terminó por el tope y no por fin de datos. En ese caso un
/// carácter multibyte partido en el borde se descarta, porque el decodificador de
/// Node lo retiene a la espera del resto y nunca lo emite; con EOF real, en cambio,
/// los bytes sueltos del final sí salen como U+FFFD.
pub fn decodificar(bytes: &[u8], cortado: bool) -> String {
    let mut fin = bytes.len();
    if cortado {
        if let Err(e) = std::str::from_utf8(bytes) {
            if e.error_len().is_none() {
                fin = e.valid_up_to();
            }
        }
    }
    let texto = String::from_utf8_lossy(&bytes[..fin]).into_owned();
    match texto.strip_prefix('\u{FEFF}') {
        Some(sin_marca) => sin_marca.to_string(),
        None => texto,
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use std::io::Cursor;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    #[test]
    fn lee_hasta_el_final_y_quita_la_marca() {
        let t = leer_con_tope(
            Cursor::new(b"\xEF\xBB\xBF{\"a\":1}".to_vec()),
            Duration::from_secs(2),
        );
        assert_eq!(t, "{\"a\":1}");
    }

    #[test]
    fn la_cota_de_bytes_trunca_una_entrada_desbocada() {
        let t = leer_acotada(
            Cursor::new(vec![b'x'; 100_000]),
            Duration::from_secs(2),
            20_000,
        );
        assert_eq!(t.len(), 20_000);
    }

    #[test]
    fn entrada_vacia() {
        assert_eq!(
            leer_con_tope(Cursor::new(Vec::new()), Duration::from_secs(2)),
            ""
        );
    }

    #[test]
    fn el_tope_corta_una_entrada_que_no_termina() {
        // Tras entregar «ab» el lector se queda esperando a que la prueba lo suelte (con tope de
        // seguridad): si el tope no cortase, `leer_con_tope` no volvería hasta entonces. La
        // aserción va sobre el CORTE (volvió con el lector aún retenido), no sobre cuántos
        // segundos tardó: antes se exigía volver en menos de 5 s con un lector dormido 30 s, y la
        // carga de la máquina podía comerse ese margen (patrón del barrido «pruebas sin reloj»).
        struct Bloqueado {
            entregado: bool,
            suelta: mpsc::Receiver<()>,
            despertado: Arc<AtomicBool>,
        }
        impl Read for Bloqueado {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if self.entregado {
                    let _ = self.suelta.recv_timeout(Duration::from_secs(30));
                    self.despertado.store(true, Ordering::SeqCst);
                    return Ok(0);
                }
                self.entregado = true;
                buf[..2].copy_from_slice(b"ab");
                Ok(2)
            }
        }
        let (soltar, suelta) = mpsc::channel::<()>();
        let despertado = Arc::new(AtomicBool::new(false));
        // El tope es holgado para que el hilo lector llegue a entregar «ab» aunque la máquina
        // vaya cargada: con 100 ms el hilo podía ni haber arrancado y la lectura salía vacía.
        let t = leer_con_tope(
            Bloqueado {
                entregado: false,
                suelta,
                despertado: Arc::clone(&despertado),
            },
            Duration::from_secs(2),
        );
        assert_eq!(t, "ab");
        assert!(
            !despertado.load(Ordering::SeqCst),
            "volvió porque el lector terminó, no porque el tope cortase"
        );
        let _ = soltar.send(());
    }

    #[test]
    fn decodificacion_como_node() {
        // Byte inválido en medio: U+FFFD.
        assert_eq!(decodificar(b"a\xFFb", false), "a\u{FFFD}b");
        // Multibyte partido al final: con EOF sale U+FFFD, con corte por tiempo se retiene.
        assert_eq!(decodificar(b"a\xF0\x9F", false), "a\u{FFFD}");
        assert_eq!(decodificar(b"a\xF0\x9F", true), "a");
        // Solo se quita UNA marca inicial.
        assert_eq!(
            decodificar("\u{FEFF}\u{FEFF}x".as_bytes(), false),
            "\u{FEFF}x"
        );
    }
}
