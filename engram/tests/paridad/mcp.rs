//! Arnés del servidor MCP: sesiones JSON-RPC guionizadas contra `engram mcp`.
//!
//! Una SESIÓN es una conversación guionizada: una lista de pasos (enviar una línea, bytes crudos,
//! esperar respuestas, pausar, apagar el demonio) seguida del cierre de la entrada. Se pasa al
//! servidor en su cajón y contra SU demonio (el real de Rust, que arranca el propio servidor, o
//! el falso de `demonio_falso.rs`, que además registra qué le llega), y se comparan las líneas
//! que salen por stdout tras normalizar lo inherentemente variable (identificadores, fechas, rutas
//! del cajón) y lo que recibe el demonio.
//!
//! VECTORES: cada sesión guardada en `engram/tests/vectores/mcp*.json` lleva, junto a sus pasos, la
//! salida que produjo `node src/server.js` en la última pasada en vivo (29/11/2026, 0 diferencias,
//! incluidas las lentas), y se reproduce contra Rust. El servidor de Node se borró en el relevo: los
//! vectores ya no se pueden regenerar y son el acta congelada de la paridad.
//!
//! Los demonios eran de Node y ya no (D-369): ver la cabecera de `paridad/mod.rs`.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]
#![expect(
    dead_code,
    reason = "andamiaje de pruebas: cada prueba usa solo parte de sus ayudantes"
)]

use super::demonio_falso::lanzar_falso;
use super::{comun, crear_base_imposible, de_texto, orden_bajo_prueba, raiz, Demonio, DemonioVivo};
use engram_motor::cifra::hex_decodificar;
use engram_motor::json::{escribir, leer, Objeto, Valor};
use engram_motor::regex::Regex;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Tiempo máximo que se espera a que lleguen las respuestas de un paso `Esperar`. Si vence no
/// es un fallo del arnés: la sesión sigue y la falta de líneas sale como diferencia concreta.
const TOPE_RESPUESTA: Duration = Duration::from_secs(20);
/// Tiempo máximo que se espera a que el servidor salga tras cerrar su entrada.
///
/// CAUSA RAÍZ del falso fallo «código de salida: esperado None, obtenido None» (flaky solo con
/// la máquina saturada, p. ej. `cargo test --workspace` con una compilación en marcha): con 3 s
/// el tope medía la planificación del sistema y no al servidor. Instrumentado, el servidor
/// termina su trabajo (`servir` + cierre del relé) en <1 ms desde el cierre de la entrada y
/// vuelve de `main`; lo que tarda es el sistema en completar la terminación del proceso o en
/// entregar el EOF al lector: bajo saturación (~7 hilos listos por núcleo) la salida llegó a
/// tardar 12 s, y con 3 s fallaba ~1 de cada 6 ejecuciones. Un servidor atascado de verdad no
/// sale nunca, así que el tope solo acota el camino de fallo: el sano sale en el primer sondeo
/// (5 ms) y subirlo no alarga ninguna ejecución correcta.
const TOPE_SALIDA: Duration = Duration::from_secs(45);

/// Configuración del demonio falso con la herramienta `stats` y una respuesta fija a `tool.call`
/// (con `retardo_ms` si se pide). Dueño único: la repetían tres pruebas con un solo campo distinto.
pub fn config_con_stats(retardo_ms: Option<u32>, texto: &str) -> String {
    let retardo = retardo_ms.map_or(String::new(), |ms| format!(r#""retardo_ms":{ms},"#));
    format!(
        r#"{{"herramientas":[{{"name":"stats","description":"Estadísticas","inputSchema":{{"type":"object","properties":{{}}}}}}],"tool_call":{{{retardo}"resultado":{{"content":[{{"type":"text","text":"{texto}"}}]}}}}}}"#
    )
}

/// Un paso de la sesión.
#[derive(Clone, Debug, PartialEq)]
pub enum Paso {
    /// Una línea de texto (se le añade `\n`).
    Enviar(String),
    /// Bytes tal cual, sin salto de línea añadido.
    Crudo(Vec<u8>),
    /// Espera a tener en total `n` líneas de respuesta.
    Esperar(usize),
    /// Pausa en milisegundos (para lo que NO debe responderse).
    Pausa(u64),
    /// Apaga el demonio por el contrato (`admin.shutdown`) y espera a que muera.
    Apagar,
}

/// Una sesión guionizada.
#[derive(Clone, Debug)]
pub struct Sesion {
    pub nombre: String,
    /// Orden del ejecutable bajo prueba: `mcp` (por defecto) o `puente`, que comparten arnés porque
    /// ambos son relés de líneas hacia el demonio.
    pub orden: String,
    pub demonio: Demonio,
    /// Variables de entorno adicionales para el servidor.
    pub env: Vec<(String, String)>,
    pub pasos: Vec<Paso>,
    /// Se exige el MISMO orden de salida. Por defecto no: Node respondía las peticiones
    /// independientes según la profundidad de microtareas de cada manejador (los errores de
    /// esquema salían antes que los éxitos aunque llegaran después) y Rust en orden de llegada;
    /// JSON-RPC correlaciona por `id`, así que se compara ordenado por id. Las sesiones cuyo
    /// asunto ES el orden (concurrencia, cancelación, aviso antes de la respuesta) lo exigen.
    pub estricto: bool,
}

impl Sesion {
    pub fn nueva(nombre: &str, demonio: Demonio) -> Self {
        Self {
            nombre: nombre.to_string(),
            orden: "mcp".to_string(),
            demonio,
            env: vec![],
            pasos: vec![],
            estricto: false,
        }
    }

    /// Añade una línea de texto.
    pub fn envia(mut self, linea: &str) -> Self {
        self.pasos.push(Paso::Enviar(linea.to_string()));
        self
    }

    pub fn espera(mut self, n: usize) -> Self {
        self.pasos.push(Paso::Esperar(n));
        self
    }

    /// Cambia la orden del ejecutable que se prueba.
    pub fn con_orden(mut self, orden: &str) -> Self {
        self.orden = orden.to_string();
        self
    }

    /// Añade una pausa en milisegundos.
    pub fn con_pausa(mut self, ms: u64) -> Self {
        self.pasos.push(Paso::Pausa(ms));
        self
    }

    pub fn con_env(mut self, k: &str, v: &str) -> Self {
        self.env.push((k.to_string(), v.to_string()));
        self
    }
}

/// Todo lo observable de una sesión.
#[derive(Clone, Debug, PartialEq)]
pub struct Observado {
    /// Líneas de stdout, ya normalizadas.
    pub lineas: Vec<String>,
    /// Código de salida; `None` si hubo que matar al servidor porque no salió solo.
    pub codigo: Option<i32>,
    /// Lo que recibió el demonio falso (normalizado); `None` si no hay registro.
    pub peticiones: Option<String>,
    /// stderr, solo para diagnóstico (no se compara: el texto de V8 no se reproduce).
    pub stderr: String,
    /// Cajón de la ejecución. Solo es válido si se pidió conservarlo; en lo guardado en un vector
    /// va vacío.
    pub cajon: PathBuf,
}

// ---------------------------------------------------------------------------
// Normalización
// ---------------------------------------------------------------------------

/// Sustituye con `rep` todas las coincidencias de `patron` en `texto`.
fn sustituir(texto: &str, patron: &str, rep: &str) -> String {
    Regex::nueva(patron, "g")
        .unwrap()
        .reemplazar(texto, rep)
        .unwrap()
}

/// Normaliza un texto: ruta del cajón, UUID, fechas ISO y sellos de tiempo en milisegundos.
fn normalizar_texto(texto: &str, cajon: &Path) -> String {
    let c = cajon.to_string_lossy();
    let mut t = texto.replace(c.as_ref(), "<CAJON>");
    t = t.replace(&c.replace('\\', "/"), "<CAJON>");
    t = sustituir(
        &t,
        "[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}",
        "<UUID>",
    );
    t = sustituir(
        &t,
        "[0-9]{4}-[0-9]{2}-[0-9]{2}[T ][0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]+)?Z?",
        "<FECHA>",
    );
    sustituir(&t, "\\b1[0-9]{12}\\b", "<MS>")
}

/// Los textos de error LOCALES del cliente de la tubería (los del demonio no) no se reproducen
/// de Node (decisión D-5): se compara el código estable y no el mensaje.
fn normalizar_error_local(texto: &str) -> String {
    let prefijo = "[engram] no se pudo contactar con el daemon (";
    let Some(resto) = texto.strip_prefix(prefijo) else {
        return texto.to_string();
    };
    let Some(fin) = resto.find("): ") else {
        return texto.to_string();
    };
    let codigo = &resto[..fin];
    if matches!(
        codigo,
        "sin_conexion" | "sin_daemon" | "conexion_caida" | "timeout"
    ) {
        format!("{prefijo}{codigo}): <MENSAJE-LOCAL>. Reintenta la operación; el daemon puede estar reiniciándose.")
    } else {
        texto.to_string()
    }
}

fn normalizar_valor(v: &Valor, cajon: &Path) -> Valor {
    match v {
        Valor::Texto(t) => Valor::Texto(normalizar_error_local(&normalizar_texto(t, cajon))),
        Valor::Lista(l) => Valor::Lista(l.iter().map(|x| normalizar_valor(x, cajon)).collect()),
        Valor::Objeto(o) => Valor::Objeto(Objeto::desde_pares(
            o.iter()
                .map(|(k, x)| (k.to_string(), normalizar_valor(x, cajon)))
                .collect(),
        )),
        otro => otro.clone(),
    }
}

/// Normaliza una línea de stdout: si es JSON, valor a valor; si no, el texto tal cual.
fn normalizar_linea(linea: &str, cajon: &Path) -> String {
    match leer(linea) {
        Ok(v) => escribir(&normalizar_valor(&v, cajon)).unwrap(),
        Err(_) => normalizar_texto(linea, cajon),
    }
}

// ---------------------------------------------------------------------------
// Ejecución
// ---------------------------------------------------------------------------

/// Líneas de stdout recibidas, con un aviso al llegar cada una.
type Recibido = Arc<(Mutex<Vec<String>>, Condvar)>;

/// Orden del servidor con el entorno aislado: solo lo mínimo del sistema, la carpeta temporal y
/// la base del cajón, sin colmena, REST ni precarga del modelo, y con el ámbito fijado para que
/// las salidas no dependan del nombre de la carpeta del repositorio.
fn orden_aislada(sesion: &Sesion, cajon: &Path, tmp: &Path, bd: &Path) -> Command {
    // El servidor bajo prueba (`mcp` o `puente`) con el aislamiento de su único dueño.
    let mut orden = orden_bajo_prueba(&sesion.demonio, cajon, tmp);
    orden.arg(&sesion.orden).current_dir(raiz());
    comun::entorno::heredar_xdg(&mut orden);
    comun::entorno::apagar_lo_del_demonio(&mut orden);
    orden
        .env("MCP_MEMORY_DB", bd)
        .env("ENGRAM_DISABLE_UPDATE_CHECK", "1")
        .env("ENGRAM_PROJECT_SCOPE", "proyecto-prueba");
    for (k, v) in &sesion.env {
        orden.env(k, v.replace("{CAJON}", &cajon.to_string_lossy()));
    }
    comun::entorno::comprobar_confinado(&orden, cajon);
    orden
}

/// Ejecuta una sesión entera en un cajón nuevo, que se borra al terminar, y devuelve lo observado.
pub fn ejecutar(sesion: &Sesion) -> Observado {
    lanzar(sesion, None, false)
}

/// Ejecuta una sesión.
///
/// `respuestas` limita cada `Esperar` a ese total de líneas: una sesión guardada espera
/// exactamente las que tiene su salida esperada, y un `Esperar` mayor (el guion cuenta una de
/// más) agotaría siempre el tope de 20 s y dejaría una respuesta tardía como un desfase de líneas
/// indescifrable; así el tope solo cubre el fallo real. Con `conservar` el cajón sobrevive para
/// poder inspeccionarlo si la comparación falla (quien lo pide lo borra si todo va bien).
fn lanzar(sesion: &Sesion, respuestas: Option<usize>, conservar: bool) -> Observado {
    let cajon = comun::dir_temporal("mcp");
    let tmp = cajon.join("tmp");
    std::fs::create_dir_all(&tmp).unwrap();
    let bd = match sesion.demonio {
        Demonio::Ninguno => crear_base_imposible(&cajon),
        _ => cajon.join("memorias.db"),
    };
    let falso = match &sesion.demonio {
        Demonio::Falso(cfg) => Some(lanzar_falso(&cajon, &bd, cfg)),
        _ => None,
    };
    let mut demonio = DemonioVivo::de_bd(bd.clone(), falso);

    let mut orden = orden_aislada(sesion, &cajon, &tmp, &bd);
    let mut hijo = comun::proceso::HijoGuardado(
        comun::proceso::lanzar_hijo(
            orden
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped()),
        )
        .expect("lanzar el servidor MCP"),
    );

    // stdout y stderr en hilos: un servidor que escribe más de lo que cabe en la tubería no
    // debe bloquearse mientras el arnés espera.
    let recibido: Recibido = Arc::new((Mutex::new(Vec::new()), Condvar::new()));
    let lector = {
        let recibido = Arc::clone(&recibido);
        let mut out = std::io::BufReader::new(hijo.0.stdout.take().unwrap());
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            while out.read_until(b'\n', &mut buf).unwrap_or(0) > 0 {
                let linea = String::from_utf8_lossy(&buf)
                    .trim_end_matches(['\n', '\r'])
                    .to_string();
                buf.clear();
                let (m, cv) = &*recibido;
                m.lock().unwrap().push(linea);
                cv.notify_all();
            }
        })
    };
    let lector_err = {
        let mut err = hijo.0.stderr.take().unwrap();
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = std::io::Read::read_to_end(&mut err, &mut b);
            String::from_utf8_lossy(&b).into_owned()
        })
    };
    // La escritura va en otro hilo: si el servidor deja de leer (línea demasiado larga) un
    // `write_all` grande se quedaría bloqueado y arrastraría a toda la sesión.
    let (tx, rx) = channel::<Vec<u8>>();
    let escritor = {
        let mut entrada = hijo.0.stdin.take().unwrap();
        std::thread::spawn(move || {
            for datos in rx {
                if entrada.write_all(&datos).is_err() || entrada.flush().is_err() {
                    break;
                }
            }
        })
    };

    for paso in &sesion.pasos {
        ejecutar_paso(paso, respuestas, &tx, &recibido, &mut demonio);
    }
    drop(tx); // cierra la entrada del servidor cuando el escritor termine de vaciar

    let estado = comun::proceso::esperar_hijo(&mut hijo.0, TOPE_SALIDA);
    if estado.is_none() {
        let _ = hijo.0.kill();
        let _ = hijo.0.wait();
    }
    let _ = escritor.join();
    let _ = lector.join();
    let stderr = lector_err.join().unwrap_or_default();
    let lineas: Vec<String> = recibido
        .0
        .lock()
        .unwrap()
        .iter()
        .map(|l| normalizar_linea(l, &cajon))
        .collect();
    let peticiones = std::fs::read(cajon.join("peticiones.jsonl"))
        .ok()
        .map(|b| normalizar_peticiones(&String::from_utf8_lossy(&b), &cajon));
    drop(hijo);
    demonio.apagar();
    drop(demonio);
    if !conservar {
        let _ = std::fs::remove_dir_all(&cajon);
    }
    Observado {
        lineas,
        codigo: estado.and_then(|e| e.code()),
        peticiones,
        stderr,
        cajon,
    }
}

/// Registro del demonio falso: cada línea es JSON y se normaliza como una de stdout.
fn normalizar_peticiones(texto: &str, cajon: &Path) -> String {
    texto
        .lines()
        .map(|l| format!("{}\n", normalizar_linea(l, cajon)))
        .collect()
}

/// DIFERENCIA DELIBERADA CON NODE: cada `tool.call` dice además la carpeta de la sesión y el programa
/// (`client_cwd`, `client_id`). Se quitan de lo observado para seguir comparando el resto; que viajan
/// lo prueba `cada_llamada_dice_la_carpeta_y_el_programa`.
fn sin_lo_que_node_no_mandaba(peticiones: &str) -> String {
    peticiones
        .lines()
        .map(|l| {
            let Ok(Valor::Objeto(mut linea)) = leer(l) else {
                return format!("{l}\n");
            };
            if let Some(Valor::Objeto(p)) = linea.obtener_mut("params") {
                p.eliminar("client_cwd");
                p.eliminar("client_id");
            }
            format!("{}\n", escribir(&Valor::Objeto(linea)).unwrap())
        })
        .collect()
}

fn ejecutar_paso(
    paso: &Paso,
    respuestas: Option<usize>,
    tx: &Sender<Vec<u8>>,
    recibido: &Recibido,
    demonio: &mut DemonioVivo,
) {
    match paso {
        Paso::Enviar(l) => {
            let mut b = l.clone().into_bytes();
            b.push(b'\n');
            let _ = tx.send(b);
        }
        Paso::Crudo(b) => {
            let _ = tx.send(b.clone());
        }
        Paso::Esperar(n) => {
            let n = respuestas.map_or(*n, |tope| (*n).min(tope));
            let (m, cv) = &**recibido;
            let limite = Instant::now() + TOPE_RESPUESTA;
            let mut g = m.lock().unwrap();
            while g.len() < n {
                let resto = limite.saturating_duration_since(Instant::now());
                if resto.is_zero() {
                    break;
                }
                g = cv.wait_timeout(g, resto).unwrap().0;
            }
        }
        Paso::Pausa(ms) => std::thread::sleep(Duration::from_millis(*ms)),
        Paso::Apagar => demonio.apagar(),
    }
}

// ---------------------------------------------------------------------------
// Comparación
// ---------------------------------------------------------------------------

/// Compara lo guardado en el vector (esperado, lo que dio Node) con lo que da Rust (obtenido).
pub fn comparar(sesion: &Sesion, esperado: &Observado, obtenido: &Observado) -> Result<(), String> {
    let mut dif = Vec::new();
    // Los prompts salen de los `SKILL.md` del árbol de trabajo, y su fin de línea lo decide la
    // máquina que hace la copia (git con `autocrlf`: CRLF en Windows, LF en Linux y macOS). Los
    // vectores se guardaron en Windows, así que el texto esperado trae la secuencia escapada
    // barra-r barra-n. Se iguala el fin de línea en ambos lados (las líneas son JSON ya
    // serializado): el contenido no cambia, solo cómo se copió el fichero.
    let sin_cr = |lineas: &[String]| -> Vec<String> {
        lineas.iter().map(|l| l.replace("\\r\\n", "\\n")).collect()
    };
    let (esp, obt) = (sin_cr(&esperado.lineas), sin_cr(&obtenido.lineas));
    let (el, ol) = if sesion.estricto {
        (esp, obt)
    } else {
        (por_id(&esp), por_id(&obt))
    };
    if el != ol {
        let n = el.len().max(ol.len());
        for i in 0..n {
            let (e, o) = (el.get(i), ol.get(i));
            if e != o {
                dif.push(format!(
                    "línea {i}:\n   esperada: {e:?}\n   obtenida: {o:?}"
                ));
            }
        }
    }
    // DIFERENCIA ACEPTADA (D-15): el servidor de Node NO salía al cerrarse la entrada (el socket del
    // demonio mantenía vivo su bucle de eventos y el arnés tenía que matarlo: código guardado
    // `None`); el de Rust sale con 0. Se exige que Rust salga limpio y que, si Node salió, coincida.
    let codigo_ok = match esperado.codigo {
        None => obtenido.codigo == Some(0),
        c => c == obtenido.codigo,
    };
    if !codigo_ok {
        dif.push(format!(
            "código de salida: esperado {:?}, obtenido {:?}",
            esperado.codigo, obtenido.codigo
        ));
    }
    let peticiones = obtenido
        .peticiones
        .as_deref()
        .map(sin_lo_que_node_no_mandaba);
    if esperado.peticiones != peticiones {
        dif.push(format!(
            "peticiones al demonio:\n   esperadas: {:?}\n   obtenidas: {:?}",
            esperado.peticiones, peticiones
        ));
    }
    if dif.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "[{}] {} diferencias\n{}\n   líneas recibidas: {} (esperadas: {})\n   stderr obtenido:\n{}",
            sesion.nombre,
            dif.len(),
            dif.join("\n"),
            obtenido.lineas.len(),
            esperado.lineas.len(),
            obtenido.stderr
        ))
    }
}

/// Líneas ordenadas por `id` (las notificaciones, sin `id`, delante), estable.
fn por_id(lineas: &[String]) -> Vec<String> {
    let clave = |l: &String| -> String {
        leer(l)
            .ok()
            .and_then(|v| v.campo("id").and_then(|i| escribir(i).ok()))
            .map(|i| format!("{:>24}", i))
            .unwrap_or_default()
    };
    let mut v = lineas.to_vec();
    v.sort_by_key(clave);
    v
}

// ---------------------------------------------------------------------------
// Vectores guardados
// ---------------------------------------------------------------------------

fn valor_a_sesion(v: &Valor) -> (Sesion, Observado) {
    let d = v.campo("demonio").unwrap();
    let demonio = Demonio::de_vector(d, "cfg");
    let mut s = Sesion::nueva(&de_texto(v, "nombre"), demonio);
    s.estricto = v.campo("estricto") == Some(&Valor::Booleano(true));
    for par in v.campo("env").and_then(Valor::como_lista).unwrap() {
        let p = par.como_lista().unwrap();
        s.env.push((
            p[0].como_texto().unwrap().into(),
            p[1].como_texto().unwrap().into(),
        ));
    }
    for p in v.campo("pasos").and_then(Valor::como_lista).unwrap() {
        s.pasos.push(match de_texto(p, "t").as_str() {
            "enviar" => Paso::Enviar(de_texto(p, "v")),
            "crudo" => Paso::Crudo(hex_decodificar(&de_texto(p, "v")).unwrap()),
            "esperar" => Paso::Esperar(p.campo("v").and_then(Valor::como_numero).unwrap() as usize),
            "pausa" => Paso::Pausa(p.campo("v").and_then(Valor::como_numero).unwrap() as u64),
            _ => Paso::Apagar,
        });
    }
    let e = v.campo("esperado").unwrap();
    let obs = Observado {
        lineas: e
            .campo("lineas")
            .and_then(Valor::como_lista)
            .unwrap()
            .iter()
            .map(|l| l.como_texto().unwrap().to_string())
            .collect(),
        codigo: e
            .campo("codigo")
            .and_then(Valor::como_numero)
            .map(|c| c as i32),
        peticiones: e
            .campo("peticiones")
            .and_then(Valor::como_texto)
            .map(str::to_string),
        stderr: String::new(),
        cajon: PathBuf::new(),
    };
    (s, obs)
}

/// Reproduce los vectores guardados contra Rust. Devuelve (fallos, total).
pub fn comprobar_vectores(archivo: &str) -> (Vec<String>, usize) {
    let crudo = std::fs::read_to_string(super::dir_vectores().join(archivo)).unwrap();
    let raiz = leer(&crudo).unwrap();
    let todos = raiz.como_lista().unwrap();
    let fallos = todos
        .iter()
        .filter_map(|v| {
            let (s, esperado) = valor_a_sesion(v);
            let obtenido = lanzar(&s, Some(esperado.lineas.len()), true);
            match comparar(&s, &esperado, &obtenido) {
                Ok(()) => {
                    let _ = std::fs::remove_dir_all(&obtenido.cajon);
                    None
                }
                Err(e) => Some(format!(
                    "{e}\n   cajón conservado: {}",
                    obtenido.cajon.display()
                )),
            }
        })
        .collect();
    (fallos, todos.len())
}

/// Petición JSON-RPC con `params` opcionales (texto JSON tal cual).
pub fn pet(id: &str, metodo: &str, params: Option<&str>) -> String {
    match params {
        Some(p) => format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"{metodo}","params":{p}}}"#),
        None => format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"{metodo}"}}"#),
    }
}
