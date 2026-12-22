//! Demonio FALSO de las pruebas de paridad de los hooks que hablan con el demonio y del servidor MCP
//! y el puente: lo que estos clientes tienen que resistir y el demonio real no deja provocar de
//! forma determinista (un toque del oído, errores concretos, respuestas lentas, una caída a media
//! petición). Escucha en el extremo de la base del cajón con el saludo real (esqueleto común
//! `comun::falso`) y APUNTA cada petición que recibe tras el saludo, para que la prueba compare QUÉ
//! envía cada cliente al demonio y no solo lo que imprime.
//!
//! Era `demonio_falso.mjs`, un proceso de Node (D-369: en la 5.0 Node sale del repositorio); esta es
//! la misma conducta en el proceso de la prueba. Los vectores guardados la fijan byte a byte (la
//! respuesta a cada petición y el registro `peticiones.jsonl`), así que cualquier desvío lo delatan.
//!
//! Configuración (JSON): `{ "hook_event": Modo | [Modo...], "oido": Oido | [Oido...], "tool_call":
//! Modo | [Modo...], "herramientas": [...] }`. Cada elemento de una lista se aplica a la conexión
//! autenticada con ese número (0 la primera) y el último se repite. `Modo` (de `hook.event` y
//! `tool.call`): `{ modo: "resultado"|"error"|"mudo"|"muere", resultado, codigo, mensaje,
//! retardo_ms }`. `Oido` (de `oido.registrar`): `{ registrar: "registrado"|"duplicado"|"error"|
//! "mudo"|"muere", empuje_ms, texto, sin_texto (el empuje no lleva texto), metodo, cae_ms }`.
//! `herramientas` es lo que devuelve `admin.tools` (sin él, `{}`, como cualquier otro método).
//!
//! Las reglas de «valor ausente» y «valor falso» son las de JavaScript del guion original
//! ([`verdadero`]): los vectores se grabaron con él.

use super::comun;
use comun::cruda::{Cruda, Lectura};
use comun::falso::Falso;
use engram_motor::json::{escribir, leer, objeto, Objeto, Valor};
use engram_motor::tuberia::transporte::Conexion;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Lanza el falso de la base `bd` del `cajon` con la configuración `cfg` (texto JSON; vacío vale
/// `{}`) y su registro en `<cajon>/peticiones.jsonl`. Escucha desde que vuelve.
///
/// El extremo es el que calculará el ejecutable bajo prueba, lanzado con `TMPDIR` = `<cajón>/tmp` y
/// el `XDG_RUNTIME_DIR` heredado ([`comun::demonio::extremo_de`]). Si el caso no tiene `tmp` (lo
/// prueba a propósito) se calcula sobre otra carpeta para no crearla: solo cambia algo en Unix sin
/// `XDG_RUNTIME_DIR`, donde el cliente tampoco encontraría a nadie, como pasaba con el guion.
///
/// # Panics
/// Si la configuración no es JSON o no se puede escuchar: es el fallo de la prueba.
pub fn lanzar_falso(cajon: &Path, bd: &Path, cfg: &str) -> Falso {
    let cfg = if cfg.trim().is_empty() {
        Valor::Objeto(Objeto::new())
    } else {
        leer(cfg).unwrap_or_else(|e| panic!("configuración del demonio falso: {e}"))
    };
    let base = if cajon.join("tmp").is_dir() {
        cajon.to_path_buf()
    } else {
        cajon.join("tmp-falso")
    };
    let xdg = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let instancia = engram_motor::tuberia::extremo::Instancia {
        extremo: comun::demonio::extremo_de(&base, bd, xdg.as_deref()).unwrap(),
        ruta_token: comun::demonio::ruta_testigo(bd),
        anterior: None,
    };
    let falso = Arc::new(Configuracion {
        hooks: lista(cfg.campo("hook_event")),
        oidos: lista(cfg.campo("oido")),
        llamadas: lista(cfg.campo("tool_call")),
        herramientas: cfg.campo("herramientas").cloned(),
        registro: Mutex::new(cajon.join("peticiones.jsonl")),
    });
    Falso::lanzar(&instancia, move |c, k, _| falso.atender(c, k))
}

/// La configuración ya leída y el registro (el cerrojo serializa las líneas de varias conexiones).
struct Configuracion {
    hooks: Vec<Valor>,
    oidos: Vec<Valor>,
    llamadas: Vec<Valor>,
    herramientas: Option<Valor>,
    registro: Mutex<PathBuf>,
}

/// `lista(v)` del guion: una lista tal cual, un valor suelto como lista de uno y la ausencia como
/// `[{}]`. Una lista vacía también vale `[{}]` (el guion caía con ella).
fn lista(v: Option<&Valor>) -> Vec<Valor> {
    match v {
        Some(Valor::Lista(l)) if !l.is_empty() => l.clone(),
        Some(Valor::Lista(_)) | None => vec![Valor::Objeto(Objeto::new())],
        Some(otro) => vec![otro.clone()],
    }
}

/// `elegir(l, k)`: el elemento `k` o, si no lo hay, el último.
fn elegir(l: &[Valor], k: usize) -> &Valor {
    &l[k.min(l.len() - 1)]
}

/// Verdad de JavaScript: falsos son la ausencia, `null`, `false`, `0`, `NaN` y el texto vacío.
fn verdadero(v: Option<&Valor>) -> bool {
    match v {
        None | Some(Valor::Nulo) => false,
        Some(Valor::Booleano(b)) => *b,
        Some(Valor::Numero(n)) => *n != 0.0 && !n.is_nan(),
        Some(Valor::Texto(t)) => !t.is_empty(),
        Some(_) => true,
    }
}

/// `o.<campo> || <por_defecto>`.
fn o_por_defecto(o: &Valor, campo: &str, por_defecto: &str) -> Valor {
    match o.campo(campo) {
        v @ Some(x) if verdadero(v) => x.clone(),
        _ => Valor::Texto(por_defecto.to_string()),
    }
}

/// Texto de `o.<campo>` (o vacío si no es texto).
fn texto_de<'a>(o: &'a Valor, campo: &str) -> &'a str {
    o.campo(campo).and_then(Valor::como_texto).unwrap_or("")
}

/// Milisegundos de `o.<campo>` si es un número (`typeof === 'number'`), con los negativos y `NaN` a 0
/// como hace `setTimeout`.
fn milisegundos(o: &Valor, campo: &str) -> Option<Duration> {
    let n = o.campo(campo).and_then(Valor::como_numero)?;
    Some(Duration::from_millis(if n.is_finite() && n > 0.0 {
        n as u64
    } else {
        0
    }))
}

/// `{id, <clave>: valor}` sin `id` si la petición no lo traía (`JSON.stringify` omite lo indefinido).
fn mensaje(id: Option<&Valor>, clave: &str, valor: Valor) -> Valor {
    let mut o = Objeto::new();
    if let Some(id) = id {
        o.insertar("id", id.clone());
    }
    o.insertar(clave, valor);
    Valor::Objeto(o)
}

/// Respuesta de error `{code, message}`.
fn error(id: Option<&Valor>, codigo: Valor, texto: Valor) -> Valor {
    mensaje(id, "error", objeto([("code", codigo), ("message", texto)]))
}

/// Hace `accion` ahora o, con retardo, en otro hilo: la conexión sigue leyendo mientras tanto, como
/// el `setTimeout` del guion.
fn ahora_o_tras(retardo: Option<Duration>, accion: impl FnOnce() + Send + 'static) {
    match retardo.filter(|d| !d.is_zero()) {
        Some(d) => {
            std::thread::spawn(move || {
                std::thread::sleep(d);
                accion();
            });
        }
        None => accion(),
    }
}

impl Configuracion {
    /// Una conexión autenticada con número `k`: lee peticiones hasta que el cliente cierra.
    fn atender(&self, mut c: Cruda, k: usize) {
        loop {
            let m = match c.leer(Duration::from_secs(60)) {
                Lectura::Mensaje(m) => m,
                Lectura::Silencio => continue,
                Lectura::Cierre => return,
            };
            self.apuntar(&m);
            let conexion = Arc::clone(&c.conexion);
            let id = m.campo("id");
            match m.campo("method").and_then(Valor::como_texto) {
                Some("hook.event") => {
                    let defecto = objeto([
                        ("output", Valor::Texto(String::new())),
                        ("exitCode", Valor::Numero(0.0)),
                    ]);
                    actuar(&conexion, id, elegir(&self.hooks, k), defecto);
                }
                Some("tool.call") => {
                    actuar(&conexion, id, elegir(&self.llamadas, k), objeto([]));
                }
                Some("admin.tools") if self.herramientas.is_some() => {
                    let tools =
                        objeto([("tools", self.herramientas.clone().unwrap_or(Valor::Nulo))]);
                    Cruda::enviar_por(&conexion, &mensaje(id, "result", tools));
                }
                Some("oido.registrar") => {
                    registrar(&conexion, id, m.campo("params"), elegir(&self.oidos, k));
                }
                _ => {
                    Cruda::enviar_por(&conexion, &mensaje(id, "result", objeto([])));
                }
            }
        }
    }

    /// Añade `{metodo, params}` al registro (sin las claves que la petición no traía).
    fn apuntar(&self, m: &Valor) {
        let mut linea = Objeto::new();
        if let Some(metodo) = m.campo("method") {
            linea.insertar("metodo", metodo.clone());
        }
        if let Some(params) = m.campo("params") {
            linea.insertar("params", params.clone());
        }
        let ruta = self.registro.lock().unwrap_or_else(|e| e.into_inner());
        let texto = format!("{}\n", escribir(&Valor::Objeto(linea)).unwrap_or_default());
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&*ruta)
        {
            let _ = f.write_all(texto.as_bytes());
        }
    }
}

/// `hook.event` y `tool.call`: comparten los modos; solo cambia el resultado por defecto.
fn actuar(conexion: &Arc<Conexion>, id: Option<&Valor>, o: &Valor, por_defecto: Valor) {
    let conexion = Arc::clone(conexion);
    let respuesta = match texto_de(o, "modo") {
        "muere" | "mudo" => None,
        "error" => Some(error(
            id,
            o_por_defecto(o, "codigo", "internal"),
            o_por_defecto(o, "mensaje", "fallo del demonio falso"),
        )),
        _ => Some(mensaje(
            id,
            "result",
            o.campo("resultado").cloned().unwrap_or(por_defecto),
        )),
    };
    let muere = texto_de(o, "modo") == "muere";
    let retardo = if verdadero(o.campo("retardo_ms")) {
        milisegundos(o, "retardo_ms")
    } else {
        None
    };
    ahora_o_tras(retardo, move || {
        if muere {
            conexion.cerrar();
        } else if let Some(r) = respuesta {
            Cruda::enviar_por(&conexion, &r);
        }
    });
}

/// `oido.registrar`: el estado que pide la configuración y, si toca, el empuje y la caída
/// programados.
fn registrar(conexion: &Arc<Conexion>, id: Option<&Valor>, params: Option<&Valor>, o: &Valor) {
    let r = o_por_defecto(o, "registrar", "registrado");
    match r.como_texto().unwrap_or("") {
        "muere" => {
            conexion.cerrar();
            return;
        }
        "mudo" => return,
        "error" => {
            let e = error(
                id,
                Valor::Texto("internal".into()),
                Valor::Texto("registro fallido".into()),
            );
            Cruda::enviar_por(conexion, &e);
            return;
        }
        "duplicado" => {
            let d = objeto([
                ("estado", Valor::Texto("duplicado".into())),
                ("scope", Valor::Nulo),
            ]);
            Cruda::enviar_por(conexion, &mensaje(id, "result", d));
            return;
        }
        _ => {}
    }
    // `scope: m.params ? m.params.client_scope : null`: sin parámetros, `null`; con ellos y sin
    // `client_scope`, la clave no sale.
    let mut resultado = Objeto::new();
    resultado.insertar("estado", Valor::Texto("registrado".into()));
    if !verdadero(params) {
        resultado.insertar("scope", Valor::Nulo);
    } else if let Some(s) = params.and_then(|p| p.campo("client_scope")) {
        resultado.insertar("scope", s.clone());
    }
    Cruda::enviar_por(conexion, &mensaje(id, "result", Valor::Objeto(resultado)));
    if let Some(espera) = milisegundos(o, "empuje_ms") {
        let mut p = Objeto::new();
        if !verdadero(o.campo("sin_texto")) {
            let texto = o
                .campo("texto")
                .cloned()
                .unwrap_or_else(|| Valor::Texto("despierta".into()));
            p.insertar("texto", texto);
        }
        p.insertar("pendingId", Valor::Numero(7.0));
        let empuje = objeto([
            ("method", o_por_defecto(o, "metodo", "oido.toque")),
            ("params", Valor::Objeto(p)),
        ]);
        let conexion = Arc::clone(conexion);
        ahora_o_tras(Some(espera), move || {
            Cruda::enviar_por(&conexion, &empuje);
        });
    }
    if let Some(espera) = milisegundos(o, "cae_ms") {
        let conexion = Arc::clone(conexion);
        ahora_o_tras(Some(espera), move || conexion.cerrar());
    }
}
