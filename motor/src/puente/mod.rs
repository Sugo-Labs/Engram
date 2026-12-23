//! Puente de líneas hacia el demonio (`engram puente`): el relé genérico que usa la extensión
//! de VS Code para hablar con el demonio SIN reimplementar la tubería.
//!
//! El contrato de la tubería (nombre del extremo, saludo HMAC, marco, arranque automático,
//! reintentos) tiene UN dueño: [`crate::tuberia`]. La extensión, que sigue siendo JavaScript
//! porque VS Code lo exige, lanza este proceso una vez, le pasa peticiones por la entrada
//! estándar y lee las respuestas por la salida. Aquí no hay lógica de negocio: no se interpreta
//! ningún método, se reenvía.
//!
//! # Protocolo de líneas (fuente única; referido desde `extension/core/README.md`)
//!
//! Una línea JSON por mensaje, terminada en `\n`, en ambos sentidos. Stdout es protocolo puro;
//! stderr no se usa salvo el fallo fatal de arranque.
//!
//! Petición (entrada):
//!
//! ```text
//! {"id": <texto|entero>, "metodo": "<método del demonio>", "params": {…},
//!  "arrancar": <bool>, "tiempo_ms": <entero>}
//! ```
//!
//! - `id`: obligatorio; texto o entero seguro. Se devuelve idéntico en la respuesta.
//! - `metodo`: obligatorio; cualquier método del contrato del demonio (`admin.status`,
//!   `tool.call`...). No se valida contra una lista: el demonio es el juez.
//! - `params`: objeto; por defecto `{}`. Viaja tal cual (el `session_id` de `tool.call` lo pone
//!   quien llama).
//! - `arrancar`: por defecto `false`. Con `true` la petición puede lanzar el demonio si nadie
//!   escucha (herramientas y administración); con `false` jamás lo lanza (sondeo de estado: no
//!   debe resucitar un demonio que el usuario paró).
//! - `tiempo_ms`: opcional, 1 a 600000. Sin él rige el tiempo del contrato (30 s; 60 s para
//!   `hook.event` y la primera `tool.call`).
//!
//! Respuesta (salida), una por petición y con el mismo `id`, en orden de FINALIZACIÓN (no de
//! llegada: hay varias en vuelo a la vez):
//!
//! ```text
//! {"id": …, "resultado": <result del demonio>}
//! {"id": …, "error": {"codigo": "<código>", "mensaje": "<texto>"}}
//! ```
//!
//! Los códigos son los de la tubería: remotos (`unauthorized`, `bad_request`, `unknown_tool`,
//! `tool_error`, `shutting_down`, `internal`, `not_implemented`...) y locales (`sin_daemon`,
//! `base_ocupada`, `sin_conexion`, `conexion_caida`, `timeout`, `proto_incompatible`). `sin_daemon` con
//! `arrancar:false` es la respuesta NORMAL a «no hay demonio»: el proceso sigue vivo. Una línea
//! ilegible o con campos inválidos se contesta con `bad_request` (y `id` `null` si no se pudo
//! leer) sin cerrar el puente. Con demasiadas en vuelo (64) la nueva recibe `overloaded`.
//!
//! Orden: las peticiones salen hacia el demonio en el orden en que llegaron (dos `tool.call`
//! seguidas, `set` y `get`, no se invierten); solo las respuestas son concurrentes.
//!
//! Cierre: al cerrarse la entrada se espera a las peticiones en vuelo, se cierra la conexión y el
//! proceso sale con 0. Una línea de entrada de más de 10 MiB se contesta con `bad_request` y
//! cierra el puente (no hay forma de resincronizar el flujo).
//!
//! Puerta pública: [`servir_proceso`] (la orden `engram puente`) y [`servir`] (cualquier entrada
//! y salida, para pruebas).

mod enlace;
pub mod mensaje;

use crate::argumentos::Gramatica;
use crate::config::Config;
use crate::error::ErrorRutas;
use crate::error::ErrorTuberia;
use crate::hooks::Contexto;
use crate::json::Valor;
use crate::mcp::orden::Turnos;
use crate::mcp::Salida;
use crate::panico;
use crate::rutas::Rutas;
use crate::tuberia::marco::LectorLineas;
use enlace::Enlace;
use mensaje::{interpretar, respuesta_de, respuesta_error};
use std::io::{ErrorKind, Read};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// Declaración de la orden: de aquí salen la lectura de argumentos y la ayuda. No admite nada: la
/// extensión de VS Code lanza `engram puente` tal cual.
pub static GRAMATICA: Gramatica = Gramatica::nueva(
    "puente",
    "relé de líneas JSON hacia el demonio por entrada/salida estándar (lo usa la extensión de VS Code)",
)
.con_detalle(
    "Lo lanza la extensión de VS Code y lo mantiene vivo; stdout es protocolo puro y stderr solo lleva
el fallo fatal de arranque.",
);

/// Máximo de bytes por línea de entrada (10 MiB, como el servidor MCP).
const LIMITE_LINEA: usize = 10 * 1024 * 1024;

/// Tamaño de lectura de la entrada.
const TROZO: usize = 64 * 1024;

/// Peticiones simultáneas en vuelo. Cada una ocupa un hilo mientras espera al demonio; sin cota,
/// un cliente descontrolado agotaría los hilos del sistema. Superada, la nueva se rechaza con
/// `overloaded` en el momento (contrapresión explícita).
const MAX_EN_VUELO: usize = 64;

/// Estado compartido entre el hilo lector y los que atienden peticiones.
struct Puente {
    enlace: Enlace,
    salida: Arc<Salida>,
    /// Orden de envío al demonio: el mismo mecanismo que el servidor MCP.
    turnos: Turnos,
    en_vuelo: AtomicUsize,
}

/// Sirve el puente por la entrada y salida estándar del proceso hasta que se cierra la entrada.
/// Carga el `.env` de la raíz de instalación sin pisar el entorno (la extensión lo lanza desde un
/// directorio que no controlamos), igual que `engram mcp`.
///
/// # Errors
///
/// [`ErrorRutas`] si no se encuentra la raíz de instalación.
pub fn servir_proceso() -> Result<(), ErrorRutas> {
    let mut ctx = Contexto::nuevo(Config::desde_proceso(), Rutas::detectar()?);
    ctx.cargar_env();
    let salida = Arc::new(Salida::nueva(Box::new(std::io::stdout())));
    servir(&ctx, std::io::stdin().lock(), salida);
    Ok(())
}

/// Sirve el puente sobre `entrada` y `salida` hasta que `entrada` se cierra (o una línea supera
/// `LIMITE_LINEA`). Un fallo de lectura equivale al cierre de la entrada.
pub fn servir<R: Read>(ctx: &Contexto, mut entrada: R, salida: Arc<Salida>) {
    let puente = Puente {
        enlace: Enlace::nuevo(ctx),
        salida,
        turnos: Turnos::default(),
        en_vuelo: AtomicUsize::new(0),
    };
    let mut lector = LectorLineas::con_limite(LIMITE_LINEA);
    let mut trozo = vec![0u8; TROZO];
    // `scope` espera a todas las peticiones en vuelo antes de volver: el cierre de la entrada no
    // corta respuestas a medias.
    std::thread::scope(|ambito| 'lectura: loop {
        let n = match entrada.read(&mut trozo) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        lector.empujar(&trozo[..n]);
        loop {
            match lector.siguiente() {
                Ok(Some(linea)) => puente.recibir(&linea, ambito),
                Ok(None) => break,
                Err(_) => {
                    puente.salida.enviar(&respuesta_error(
                        &Valor::Nulo,
                        "bad_request",
                        "línea de entrada demasiado larga: se cierra el puente",
                    ));
                    break 'lectura;
                }
            }
        }
    });
    puente.enlace.cerrar();
}

/// Ejecuta `trabajo` y construye la respuesta de la petición `id`; un pánico se convierte en
/// `internal` con su causa.
///
/// Auditoría 09/12, M1-01: sin captura, el pánico mataba el hilo sin respuesta, no decrementaba
/// `en_vuelo` (64 pánicos dejaban el puente rechazando todo con `overloaded`) y `thread::scope` lo
/// relanzaba al cerrar la entrada, tumbando el proceso. El turno se suelta al desenrollar.
fn responder_protegido(id: &Valor, trabajo: impl FnOnce() -> Result<Valor, ErrorTuberia>) -> Valor {
    match panico::capturar(trabajo) {
        Ok(r) => respuesta_de(id, r),
        Err(causa) => respuesta_error(
            id,
            "internal",
            &format!("fallo interno al atender la petición: {causa}"),
        ),
    }
}

impl Puente {
    /// Valida una línea y, si es una petición, la atiende en un hilo propio (una herramienta puede
    /// tardar decenas de segundos y las demás no deben esperar).
    fn recibir<'a>(&'a self, linea: &[u8], ambito: &'a std::thread::Scope<'a, '_>) {
        let peticion = match interpretar(linea) {
            Ok(Some(p)) => p,
            Ok(None) => return,
            Err(rechazo) => {
                self.salida.enviar(&rechazo.respuesta());
                return;
            }
        };
        if self.en_vuelo.fetch_add(1, Ordering::SeqCst) >= MAX_EN_VUELO {
            self.en_vuelo.fetch_sub(1, Ordering::SeqCst);
            self.salida.enviar(&respuesta_error(
                &peticion.id,
                "overloaded",
                "demasiadas peticiones en vuelo en el puente",
            ));
            return;
        }
        // El turno se reserva AQUÍ, en el hilo lector, para que sea el de llegada.
        let ticket = self.turnos.emitir();
        let lanzado = std::thread::Builder::new()
            .name("puente-peticion".to_string())
            .spawn_scoped(ambito, {
                let peticion = peticion.clone();
                move || {
                    let respuesta = responder_protegido(&peticion.id, || {
                        let turno = self.turnos.esperar(ticket);
                        self.enlace.atender(&peticion, &turno)
                    });
                    // Siempre se decrementa, también tras un pánico (ver `responder_protegido`).
                    self.en_vuelo.fetch_sub(1, Ordering::SeqCst);
                    self.salida.enviar(&respuesta);
                }
            });
        if let Err(e) = lanzado {
            // Sin hilo el turno reservado no se usará: se cede para no bloquear a los demás.
            drop(self.turnos.esperar(ticket));
            self.en_vuelo.fetch_sub(1, Ordering::SeqCst);
            self.salida.enviar(&respuesta_error(
                &peticion.id,
                "internal",
                &format!("no se pudo atender la petición: {e}"),
            ));
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::leer;
    use std::io::Cursor;
    use std::sync::Mutex;

    /// Escritor compartido para leer lo que el puente escribió.
    struct Compartido(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Compartido {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn servir_texto(entrada: &[u8]) -> Vec<String> {
        let ctx = Contexto::nuevo(
            Config::desde_pares(Vec::<(String, String)>::new()),
            Rutas::desde_raiz(std::env::temp_dir()),
        );
        let bytes = Arc::new(Mutex::new(Vec::new()));
        let salida = Arc::new(Salida::nueva(Box::new(Compartido(Arc::clone(&bytes)))));
        servir(&ctx, Cursor::new(entrada.to_vec()), salida);
        let texto = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
        texto.lines().map(str::to_string).collect()
    }

    /// Auditoría 09/12, M1-01: el pánico del trabajo se contesta como `internal` con el mismo id.
    #[test]
    fn un_panico_en_la_peticion_responde_internal() {
        let previo = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let r = responder_protegido(&Valor::Texto("a".into()), || {
            std::panic::panic_any("fallo inducido")
        });
        std::panic::set_hook(previo);
        assert_eq!(r.campo("id"), Some(&Valor::Texto("a".into())));
        let e = r.campo("error").unwrap();
        assert_eq!(
            e.campo("codigo").and_then(Valor::como_texto),
            Some("internal")
        );
        assert!(e
            .campo("mensaje")
            .and_then(Valor::como_texto)
            .unwrap()
            .contains("fallo inducido"));
    }

    #[test]
    fn una_linea_sobredimensionada_se_contesta_y_cierra_el_puente() {
        let mut entrada = vec![b'a'; LIMITE_LINEA + 1];
        entrada.extend_from_slice(b"\n{\"id\":1,\"metodo\":\"admin.ping\"}\n");
        let lineas = servir_texto(&entrada);
        // Solo la del límite: lo que venga después ya no se lee (no hay forma de resincronizar).
        assert_eq!(lineas.len(), 1, "{lineas:?}");
        let r = leer(&lineas[0]).unwrap();
        assert_eq!(r.campo("id"), Some(&Valor::Nulo));
        assert_eq!(
            r.campo("error")
                .and_then(|e| e.campo("codigo"))
                .and_then(Valor::como_texto),
            Some("bad_request")
        );
    }

    #[test]
    fn entrada_vacia_sale_sin_responder() {
        assert!(servir_texto(b"").is_empty());
        assert!(servir_texto(b"\n   \n").is_empty());
    }
}
