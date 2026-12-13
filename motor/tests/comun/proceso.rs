//! Ayudantes comunes de las pruebas que lanzan procesos: nombre del ejecutable, texto de su
//! salida, huella de un árbol y espera con plazo.
//!
//! Dueño ÚNICO: cada binario de `engram/tests` y de `motor/tests` los trae por `comun`; si cambia
//! el nombre del ejecutable o el formato del diagnóstico hay un solo sitio que tocar.

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]
// `dead_code` lo cubre el `#![expect]` de `comun/mod.rs`: aquí ningún binario usa todo, pero uno que
// lo usara entero haría fallar una expectativa propia de este módulo.

use engram_motor::cifra::{hex_codificar, sha256};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::ops::{Deref, DerefMut};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

/// Nombre del ejecutable de Engram en la plataforma (`engram` o `engram.exe`).
pub fn nombre_exe() -> String {
    format!("engram{}", std::env::consts::EXE_SUFFIX)
}

/// Las líneas que escribe un hijo, por un canal acotado y desde un hilo propio: así la prueba espera
/// con `recv_timeout` en vez de bloquearse en una lectura. El hilo termina solo cuando el hijo
/// cierra su salida (muere o lo mata su guardia) o cuando se suelta el receptor.
pub fn lineas_de(salida: impl Read + Send + 'static) -> Receiver<String> {
    let (tx, rx) = std::sync::mpsc::sync_channel(64);
    std::thread::spawn(move || {
        for linea in std::io::BufRead::lines(std::io::BufReader::new(salida)) {
            let Ok(linea) = linea else { break };
            if tx.send(linea).is_err() {
                break;
            }
        }
    });
    rx
}

/// Nombres de lo que hay directamente en `dir`, ordenados. Sirve para afirmar qué dejó una orden
/// en una carpeta sin depender del orden de lectura del sistema de ficheros.
pub fn nombres_en(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

/// Salida estándar de un proceso como texto.
pub fn stdout_de(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// Salida de error de un proceso como texto.
pub fn stderr_de(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

/// Diagnóstico completo de un proceso (código, stdout y stderr) para el mensaje de una aserción.
pub fn texto_de(o: &Output) -> String {
    format!(
        "código {:?}\n--- stdout\n{}\n--- stderr\n{}",
        o.status.code(),
        stdout_de(o),
        stderr_de(o)
    )
}

/// Huella del árbol bajo `raiz`: ruta relativa, tamaño y SHA-256 de cada fichero, y cada carpeta
/// (una carpeta vacía de más también delata una escritura). Cualquier fichero creado, borrado o
/// modificado cambia el resultado; sirve para probar que una orden no tocó nada.
pub fn huella_arbol(raiz: &Path) -> BTreeMap<String, String> {
    fn recorrer(raiz: &Path, dir: &Path, h: &mut BTreeMap<String, String>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let ruta = e.path();
            let rel = ruta
                .strip_prefix(raiz)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if ruta.is_dir() {
                h.insert(rel, "carpeta".to_owned());
                recorrer(raiz, &ruta, h);
            } else {
                let bytes = std::fs::read(&ruta).unwrap();
                h.insert(
                    rel,
                    format!("{} {}", bytes.len(), hex_codificar(&sha256(&bytes))),
                );
            }
        }
    }
    let mut h = BTreeMap::new();
    recorrer(raiz, raiz, &mut h);
    h
}

/// Intentos de [`lanzar_hijo`] ante «Text file busy»: 100 × 20 ms = 2 s, de sobra para que el hijo
/// que otro hilo está creando pase del `fork` al `exec`.
const INTENTOS_TEXTO_OCUPADO: u32 = 100;

/// `Command::spawn` para un ejecutable COPIADO por la propia prueba. Lo usa todo sitio que lanza una
/// copia recién escrita (cajón, instalador, actualizador).
///
/// CAUSA RAÍZ (solo Unix): mientras un hilo copia el ejecutable tiene su descriptor de escritura
/// abierto; si otro hilo de la batería hace `fork` en ese instante, el hijo hereda ese descriptor
/// hasta su `exec` (el `O_CLOEXEC` no lo cierra antes), y lanzar la copia en esa ventana da
/// `ETXTBSY`. Ninguna prueba puede cerrar descriptores de otro hilo, así que la ventana se espera
/// con reintentos acotados en vez de bajar el paralelismo de toda la batería.
///
/// # Errors
///
/// El de `spawn` si no es `ExecutableFileBusy`, o si lo sigue siendo al agotar los intentos.
pub fn lanzar_hijo(orden: &mut Command) -> std::io::Result<Child> {
    let mut intentos = 1;
    loop {
        match orden.spawn() {
            Err(e)
                if e.kind() == std::io::ErrorKind::ExecutableFileBusy
                    && intentos < INTENTOS_TEXTO_OCUPADO =>
            {
                intentos += 1;
                std::thread::sleep(Duration::from_millis(20));
            }
            resultado => return resultado,
        }
    }
}

/// Espera a que el hijo termine hasta `plazo`. `None` si sigue vivo al vencer (no lo toca).
pub fn esperar_hijo(hijo: &mut Child, plazo: Duration) -> Option<ExitStatus> {
    let limite = Instant::now() + plazo;
    loop {
        if let Some(estado) = hijo.try_wait().ok().flatten() {
            return Some(estado);
        }
        if Instant::now() >= limite {
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Como [`esperar_hijo`], pero si vence el plazo lo mata (es del propio test) y falla: un hijo
/// colgado no puede dejar la batería esperando para siempre ni quedar huérfano.
pub fn esperar_o_matar(hijo: &mut Child, plazo: Duration, que: &str) -> ExitStatus {
    if let Some(estado) = esperar_hijo(hijo, plazo) {
        return estado;
    }
    let _ = hijo.kill();
    let _ = hijo.wait();
    panic!("{que} no terminó en {plazo:?}");
}

/// Espera hasta que `cond` se cumpla o venza `plazo` (mira cada 10 ms). Dueño único de «esperar un
/// estado observable con tope»: sustituye a los `sleep` fijos (que dan falsos verdes si el estado
/// nunca llega y intermitencias si tarda más que el sueño) y a los bucles `while` hechos a mano.
pub fn esperar_hasta(plazo: Duration, mut cond: impl FnMut() -> bool) -> bool {
    let limite = Instant::now() + plazo;
    loop {
        if cond() {
            return true;
        }
        if Instant::now() >= limite {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Plazo por defecto de una orden que debe terminar sola. Holgado para una máquina saturada
/// (una salida de <1 ms llegó a tardar 12 s bajo carga) y aun así finito.
pub const PLAZO_ORDEN: Duration = Duration::from_secs(120);

/// Hijo que se mata y se recoge al soltarse, también si la prueba falla a mitad: sin esto un
/// `assert!` fallido dejaba el proceso vivo, reteniendo su carpeta (en Windows impide borrarla).
/// Hay que declararlo DESPUÉS de la guardia de la carpeta que usa el hijo: se suelta antes y el
/// borrado de la carpeta ya no choca con un proceso vivo.
pub struct HijoGuardado(pub Child);

impl Deref for HijoGuardado {
    type Target = Child;
    fn deref(&self) -> &Child {
        &self.0
    }
}

impl DerefMut for HijoGuardado {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

impl Drop for HijoGuardado {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Lo que dejó una orden lanzada con [`capturar_con_plazo`]: `estado` es `None` si hubo que
/// matarla por vencer el plazo (lo emitido hasta entonces se conserva).
pub struct Capturada {
    pub estado: Option<ExitStatus>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Drena una tubería en un hilo propio. Causa raíz que evita: leerla solo tras esperar al hijo lo
/// bloquea en cuanto llena la tubería (~64 KiB) y el plazo lo mata por una escritura legítima.
fn drenar<R: Read + Send + 'static>(tuberia: Option<R>) -> Receiver<Vec<u8>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut b = Vec::new();
        if let Some(mut t) = tuberia {
            let _ = t.read_to_end(&mut b);
        }
        let _ = tx.send(b);
    });
    rx
}

/// Lanza `orden` con stdout y stderr capturados y espera a que termine hasta `plazo`; si vence la
/// mata. Es el único sitio que espera a un hijo con salida capturada: `output()` y
/// `wait_with_output()` esperan sin tope.
///
/// `entrada`: `Some` la escribe por stdin en un hilo (un hijo que no lee no bloquea al escritor
/// contra el plazo) y la cierra al acabar; `None` deja stdin como lo configurase el llamador
/// (p. ej. apuntado a un fichero, que ya trae el fin de entrada).
///
/// Un descendiente que herede las tuberías (un demonio autoarrancado) no cuelga la espera: tras la
/// muerte del hijo se concede un margen corto a los lectores y se devuelve lo leído.
pub fn capturar_con_plazo(
    orden: &mut Command,
    entrada: Option<&[u8]>,
    plazo: Duration,
) -> Capturada {
    if entrada.is_some() {
        orden.stdin(Stdio::piped());
    }
    let mut hijo = HijoGuardado(
        lanzar_hijo(orden.stdout(Stdio::piped()).stderr(Stdio::piped()))
            .unwrap_or_else(|e| panic!("no se pudo lanzar la orden: {e}")),
    );
    if let (Some(datos), Some(mut stdin)) = (entrada, hijo.stdin.take()) {
        let datos = datos.to_vec();
        std::thread::spawn(move || {
            let _ = stdin.write_all(&datos);
        });
    }
    let out = drenar(hijo.stdout.take());
    let err = drenar(hijo.stderr.take());
    let estado = esperar_hijo(&mut hijo, plazo);
    if estado.is_none() {
        let _ = hijo.kill();
        let _ = hijo.wait();
    }
    let margen = Duration::from_secs(5);
    Capturada {
        estado,
        stdout: out.recv_timeout(margen).unwrap_or_default(),
        stderr: err.recv_timeout(margen).unwrap_or_default(),
    }
}

/// Como `Command::output` pero con plazo: `entrada` por stdin (`None` = stdin vacío, no heredado,
/// igual que `output()`), y si el hijo no termina en `plazo` lo mata y falla la prueba mostrando lo
/// emitido. Una orden colgada no puede dejar la batería esperando ni quedar huérfana.
pub fn ejecutar_con_plazo(orden: &mut Command, entrada: Option<&[u8]>, plazo: Duration) -> Output {
    if entrada.is_none() {
        orden.stdin(Stdio::null());
    }
    let c = capturar_con_plazo(orden, entrada, plazo);
    let Some(status) = c.estado else {
        panic!(
            "la orden no terminó en {plazo:?} y se mató
--- stdout
{}
--- stderr
{}",
            String::from_utf8_lossy(&c.stdout),
            String::from_utf8_lossy(&c.stderr)
        );
    };
    Output {
        status,
        stdout: c.stdout,
        stderr: c.stderr,
    }
}

/// Mata por PID un proceso que no obedeció al apagado limpio (el demonio autoarrancado por un
/// cliente nace desligado y no hay manejador). `taskkill` solo existe en Windows y `kill` en el
/// resto: sin elegir bien, la orden fallaba en silencio y el demonio retenía el cajón.
pub fn matar_pid(pid: u32) {
    let _ = if cfg!(windows) {
        Command::new("taskkill")
            .args(["/F", "/PID", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
    } else {
        Command::new("kill")
            .args(["-9", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
    };
}
