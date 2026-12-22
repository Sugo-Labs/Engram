//! Bucle del servidor MCP: lee líneas JSON-RPC, reparte cada mensaje a su método y escribe
//! las respuestas.
//!
//! Hilos, los justos: el que lee la entrada (el que llama a [`servir`]) y uno por cada
//! petición que va al demonio (`tools/list`, `tools/call`), porque una herramienta puede
//! tardar decenas de segundos (el primer `recall` carga el modelo) y mientras tanto el
//! cliente debe seguir recibiendo respuesta a `ping` y a lo demás, igual que en Node, donde
//! cada petición es asíncrona. Lo que no toca el demonio (`initialize`, `ping`, prompts,
//! errores) se contesta en el propio hilo lector, en orden de llegada.
//!
//! Cancelación: `notifications/cancelled` marca la petición en vuelo y su respuesta se
//! suprime al terminar (el SDK aborta el manejador y no responde), pero la herramienta ya
//! enviada al demonio sigue su curso: el protocolo del demonio no tiene cancelación.
//!
//! Cierre: cuando el cliente cierra la entrada (o una línea supera los 10 MiB que tolera el
//! SDK, tras lo cual Node deja de leer) se espera a las peticiones en vuelo, se cierra la
//! conexión con el demonio y se devuelve; el proceso sale con 0.
//!
//! Puerta pública: [`servir`].

use super::esquemas::{
    pide_tarea, validar_cancelacion, validar_inicializar, validar_llamada, validar_pagina,
    validar_prompt, MENSAJE_SIN_TAREAS,
};
use super::mensaje::{
    interpretar, respuesta, respuesta_error, Entrada, Notificacion, Peticion, ERROR_INTERNO,
    METODO_NO_ENCONTRADO,
};
use super::negociacion::respuesta_inicializar;
use super::orden::{Turno, Turnos};
use super::prompts;
use super::rele::Rele;
use super::salida::Salida;
use crate::cifra::uuid_v4;
use crate::error::ErrorMcp;
use crate::hooks::Contexto;
use crate::json::{escribir, Objeto, Valor};
use crate::panico;
use crate::tuberia::marco::LectorLineas;
use std::collections::HashMap;
use std::io::{ErrorKind, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

/// Máximo de bytes que acumula el SDK antes de abandonar la entrada (10 MiB).
const LIMITE_ENTRADA: usize = 10 * 1024 * 1024;

/// Tamaño de lectura de la entrada.
const TROZO: usize = 64 * 1024;

/// Estado compartido entre el hilo lector y los que atienden peticiones.
struct Servidor {
    rele: Arc<Rele>,
    salida: Arc<Salida>,
    /// Orden de envío al demonio (ver `orden`).
    turnos: Turnos,
    /// Peticiones en vuelo hacia el demonio: clave = `id` serializado (el `1` numérico y el
    /// `"1"` de texto son identificadores distintos, como las claves de un `Map` de JS).
    en_vuelo: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

/// Sirve MCP sobre `entrada` y `salida` hasta que el cliente cierra la entrada.
///
/// # Errors
///
/// [`ErrorMcp`] solo si no se puede empezar (identificador de sesión). Todo lo demás se responde al
/// cliente o se ignora, como hace el SDK.
pub fn servir<R: Read>(
    ctx: &Contexto,
    mut entrada: R,
    salida: Arc<Salida>,
) -> Result<(), ErrorMcp> {
    let sesion = uuid_v4().map_err(ErrorMcp::Cifra)?;
    let servidor = Arc::new(Servidor {
        rele: Rele::nuevo(ctx, sesion, Arc::clone(&salida)),
        salida,
        turnos: Turnos::default(),
        en_vuelo: Mutex::new(HashMap::new()),
    });
    let mut hilos: Vec<JoinHandle<()>> = Vec::new();
    let mut lector = LectorLineas::con_limite(LIMITE_ENTRADA);
    let mut trozo = vec![0u8; TROZO];
    'lectura: loop {
        let n = match entrada.read(&mut trozo) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            // Un fallo de lectura de la entrada estándar es el cliente que se fue (tubería rota,
            // cierre brusco): no hay a quién avisar ni nada que reintentar, y salir con código 0 es
            // lo que hacía Node. Por eso `ErrorMcp` no tiene variante de E/S: nadie la construiría.
            Err(_) => break,
        };
        lector.empujar(&trozo[..n]);
        loop {
            match lector.siguiente() {
                Ok(Some(linea)) => servidor.atender(interpretar(&linea), &mut hilos),
                Ok(None) => break,
                Err(_) => break 'lectura,
            }
        }
        hilos.retain(|h| !h.is_finished());
    }
    for h in hilos {
        let _ = h.join();
    }
    servidor.rele.cerrar();
    Ok(())
}

impl Servidor {
    fn atender(self: &Arc<Self>, entrada: Entrada, hilos: &mut Vec<JoinHandle<()>>) {
        match entrada {
            Entrada::Peticion(p) => self.peticion(p, hilos),
            Entrada::Notificacion(n) => self.notificacion(&n),
            Entrada::Ignorada => {}
        }
    }

    /// Reparte una petición por su método. Métodos desconocidos: `-32601`, como el SDK.
    fn peticion(self: &Arc<Self>, p: Peticion, hilos: &mut Vec<JoinHandle<()>>) {
        let params = p.params.as_ref();
        match p.metodo.as_str() {
            "initialize" => {
                let programa = params
                    .and_then(|p| p.campo("clientInfo"))
                    .and_then(|c| c.campo("name"))
                    .and_then(Valor::como_texto);
                if let Some(nombre) = programa {
                    self.rele.anotar_programa(nombre);
                }
                let r = validar_inicializar(params)
                    .map(|v| respuesta_inicializar(&v))
                    .map_err(|e| e.mensaje());
                self.responder_ahora(&p.id, r);
            }
            "ping" => self.responder_ahora(&p.id, Ok(Valor::Objeto(Objeto::new()))),
            "prompts/list" => {
                let r = validar_pagina(params)
                    .map(|()| prompts::listar())
                    .map_err(|e| e.mensaje());
                self.responder_ahora(&p.id, r);
            }
            "prompts/get" => {
                let r = validar_prompt(params)
                    .map_err(|e| e.mensaje())
                    .and_then(|q| prompts::obtener(&q.nombre, q.tema.as_deref()));
                self.responder_ahora(&p.id, r);
            }
            "tools/list" => match validar_pagina(params) {
                Ok(()) => {
                    self.en_hilo(p.id, hilos, |s, turno| {
                        s.rele
                            .listar_herramientas(turno)
                            .map_err(|e| e.mensaje().to_string())
                    });
                }
                Err(e) => self.responder_ahora(&p.id, Err(e.mensaje())),
            },
            "tools/call" if pide_tarea(params) => {
                self.responder_ahora(&p.id, Err(MENSAJE_SIN_TAREAS.to_string()));
            }
            "tools/call" => match validar_llamada(params) {
                Ok(l) => {
                    self.en_hilo(p.id, hilos, move |s, turno| {
                        Ok(s.rele.llamar_herramienta(&l.nombre, l.argumentos, turno))
                    });
                }
                Err(e) => self.responder_ahora(&p.id, Err(e.mensaje())),
            },
            _ => self.salida.enviar(&respuesta_error(
                &p.id,
                METODO_NO_ENCONTRADO,
                "Method not found",
            )),
        }
    }

    /// Notificaciones: solo `cancelled` hace algo. `initialized`, `progress` y las
    /// desconocidas no tienen efecto (el SDK las ignora si nadie está suscrito).
    fn notificacion(&self, n: &Notificacion) {
        if n.metodo != "notifications/cancelled" {
            return;
        }
        let Some(id) = validar_cancelacion(n.params.as_ref()) else {
            return;
        };
        let Ok(clave) = escribir(&id) else { return };
        if let Some(marca) = self.en_vuelo().get(&clave) {
            marca.store(true, Ordering::SeqCst);
        }
    }

    fn en_vuelo(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<AtomicBool>>> {
        self.en_vuelo.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Responde en el momento. Un `Err` es un error JSON-RPC interno con ese texto: así
    /// responde el SDK a todo lo que lanza el manejador sin código propio, incluidos los
    /// parámetros inválidos.
    fn responder_ahora(&self, id: &Valor, resultado: Result<Valor, String>) {
        self.salida.enviar(&match resultado {
            Ok(r) => respuesta(id, r),
            Err(m) => respuesta_error(id, ERROR_INTERNO, &m),
        });
    }

    /// Atiende en un hilo propio una petición que habla con el demonio.
    ///
    /// Si el cliente la cancela mientras tanto, la respuesta se descarta. Si no se puede
    /// crear el hilo (recursos agotados) se responde un error interno en lugar de callar:
    /// una petición sin respuesta dejaría al cliente esperando hasta su propio tiempo límite.
    fn en_hilo<F>(self: &Arc<Self>, id: Valor, hilos: &mut Vec<JoinHandle<()>>, trabajo: F)
    where
        F: FnOnce(&Arc<Servidor>, &Turno<'_>) -> Result<Valor, String> + Send + 'static,
    {
        // El turno se reserva AQUÍ, en el hilo lector, para que sea el de llegada.
        let ticket = self.turnos.emitir();
        let clave = escribir(&id).unwrap_or_default();
        let cancelada = Arc::new(AtomicBool::new(false));
        self.en_vuelo()
            .insert(clave.clone(), Arc::clone(&cancelada));
        let servidor = Arc::clone(self);
        let id_hilo = id.clone();
        let clave_hilo = clave.clone();
        let lanzado = std::thread::Builder::new()
            .name("mcp-peticion".to_string())
            .spawn(move || {
                // Auditoría 09/12, M1-01: sin captura, un pánico mataba el hilo SIN responder (el
                // cliente esperaba hasta su plazo) y dejaba la entrada de `en_vuelo` para siempre.
                // Se captura en la cima del hilo (rust.md B.6): el turno se suelta al desenrollar
                // (`Drop` de `Turno`) y la petición recibe un error interno con la causa.
                let r = panico::capturar(|| {
                    let turno = servidor.turnos.esperar(ticket);
                    trabajo(&servidor, &turno)
                })
                .unwrap_or_else(|causa| {
                    Err(format!("fallo interno al atender la petición: {causa}"))
                });
                servidor.en_vuelo().remove(&clave_hilo);
                if !cancelada.load(Ordering::SeqCst) {
                    servidor.responder_ahora(&id_hilo, r);
                }
            });
        match lanzado {
            Ok(h) => hilos.push(h),
            Err(e) => {
                // Sin hilo el turno reservado no se usará: se cede para no bloquear a los demás.
                drop(self.turnos.esperar(ticket));
                self.en_vuelo().remove(&clave);
                self.responder_ahora(&id, Err(format!("no se pudo atender la petición: {e}")));
            }
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::config::Config;
    use crate::rutas::Rutas;
    use std::io::{Cursor, Write};

    /// Escritor compartido para leer lo que el servidor escribió.
    struct Compartido(Arc<Mutex<Vec<u8>>>);

    impl Write for Compartido {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Sirve `entrada` sin demonio (`ENGRAM_DAEMON=0`) y devuelve las líneas de salida.
    fn servir_texto(entrada: &str) -> Vec<String> {
        let raiz = std::env::temp_dir().join("engram-servidor-prueba-sin-raiz");
        let ctx = Contexto::nuevo(
            Config::desde_pares([("ENGRAM_DAEMON", "0")]),
            Rutas::desde_raiz(raiz),
        );
        let buf = Arc::new(Mutex::new(Vec::new()));
        let salida = Arc::new(Salida::nueva(Box::new(Compartido(Arc::clone(&buf)))));
        servir(&ctx, Cursor::new(entrada.as_bytes().to_vec()), salida).unwrap();
        let bytes = buf.lock().unwrap().clone();
        String::from_utf8(bytes)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// Auditoría 09/12, M1-01: un pánico en el trabajo de una petición responde error interno,
    /// libera `en_vuelo` y no deja bloqueado el turno de la siguiente.
    #[test]
    fn panico_en_el_hilo_de_peticion_responde_error_y_limpia() {
        let ctx = Contexto::nuevo(
            Config::desde_pares([("ENGRAM_DAEMON", "0")]),
            Rutas::desde_raiz(std::env::temp_dir().join("engram-servidor-prueba-panico")),
        );
        let buf = Arc::new(Mutex::new(Vec::new()));
        let salida = Arc::new(Salida::nueva(Box::new(Compartido(Arc::clone(&buf)))));
        let servidor = Arc::new(Servidor {
            rele: Rele::nuevo(&ctx, "sesion-prueba".to_string(), Arc::clone(&salida)),
            salida,
            turnos: Turnos::default(),
            en_vuelo: Mutex::new(HashMap::new()),
        });
        let mut hilos = Vec::new();
        let previo = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        servidor.en_hilo(Valor::Numero(7.0), &mut hilos, |_, _| {
            std::panic::panic_any("fallo inducido")
        });
        // La siguiente petición debe poder pasar: el turno de la caída se soltó.
        servidor.en_hilo(Valor::Numero(8.0), &mut hilos, |_, _| {
            Ok(Valor::Objeto(Objeto::new()))
        });
        for h in hilos {
            h.join().unwrap();
        }
        std::panic::set_hook(previo);
        assert!(servidor.en_vuelo().is_empty());
        let texto = String::from_utf8(buf.lock().unwrap().clone()).unwrap();
        let l: Vec<&str> = texto.lines().collect();
        assert_eq!(l.len(), 2, "{l:?}");
        assert!(
            l.iter()
                .any(|x| x.contains("\"id\":7") && x.contains("fallo inducido")),
            "{l:?}"
        );
        assert!(
            l.iter()
                .any(|x| x.contains("\"id\":8") && x.contains("result")),
            "{l:?}"
        );
    }

    #[test]
    fn initialize_ping_y_metodo_desconocido() {
        let l = servir_texto(concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"c","version":"1"}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":"x","method":"nada/nada"}"#,
            "\n",
        ));
        assert_eq!(l.len(), 3, "{l:?}");
        assert!(l[0].starts_with(r#"{"result":{"protocolVersion":"2024-11-05","capabilities":"#));
        assert_eq!(l[1], r#"{"result":{},"jsonrpc":"2.0","id":2}"#);
        assert_eq!(
            l[2],
            r#"{"jsonrpc":"2.0","id":"x","error":{"code":-32601,"message":"Method not found"}}"#
        );
    }

    #[test]
    fn basura_se_descarta_y_el_servidor_sigue() {
        let l = servir_texto("no json\n\n[]\n{\"jsonrpc\":\"2.0\",\"id\":1.5,\"method\":\"ping\"}\n{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"ping\"}\r\n");
        assert_eq!(l, vec![r#"{"result":{},"jsonrpc":"2.0","id":3}"#]);
    }

    #[test]
    fn sin_demonio_la_herramienta_da_iserror_y_la_lista_error_jsonrpc() {
        let l = servir_texto(concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"stats"}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            "\n",
        ));
        assert_eq!(l.len(), 2, "{l:?}");
        // Las dos peticiones van en hilos propios: pueden salir en cualquier orden.
        let tool = l.iter().find(|x| x.contains(r#""id":1"#)).unwrap();
        let lista = l.iter().find(|x| x.contains(r#""id":2"#)).unwrap();
        assert!(tool.contains(r#""isError":true"#) && tool.contains("ENGRAM_DAEMON=0"));
        assert!(lista.contains(r#""code":-32603"#) && lista.contains("ENGRAM_DAEMON=0"));
    }

    #[test]
    fn linea_demasiado_larga_detiene_la_lectura() {
        let mut entrada = "x".repeat(LIMITE_ENTRADA + 10);
        entrada.push('\n');
        entrada.push_str(r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#);
        entrada.push('\n');
        assert!(servir_texto(&entrada).is_empty());
    }
}
