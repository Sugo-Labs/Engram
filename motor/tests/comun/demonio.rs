//! Apagado y localización del demonio de pruebas: UNA secuencia para todos los bancos.
//!
//! Un demonio que sobreviviera a su prueba retendría el cajón y la memoria de la máquina del
//! dueño. Quien lo lanzó conoce el entorno con que lo hizo, y el extremo (socket o tubería) sale
//! de ese entorno: por eso el apagado recibe el extremo ya calculado con [`extremo_de`] y no
//! reconstruye el entorno por su cuenta (heredar el `XDG_RUNTIME_DIR` real hacía mirar otra
//! carpeta, no encontrar el demonio y dejarlo vivo).

// `dead_code` lo cubre el `#![expect]` de `comun/mod.rs`: aquí ningún binario usa todo, pero uno que
// lo usara entero haría fallar una expectativa propia de este módulo.

use super::cruda::{peticion, Cruda, Lectura};
use super::proceso::matar_pid;
use engram_motor::config::Config;
use engram_motor::error::ErrorTuberia;
use engram_motor::json::{objeto, Valor};
use engram_motor::tuberia::extremo::resolver_instancia;
use engram_motor::tuberia::usuario::nombre_usuario;
use engram_motor::tuberia::ContextoRutas;
use std::path::Path;
use std::time::{Duration, Instant};

/// Crea la carpeta que hace de `XDG_RUNTIME_DIR` de un montaje de prueba con modo 0700 en Unix.
///
/// CAUSA RAÍZ: el producto solo acepta `XDG_RUNTIME_DIR` si es del usuario y sin permisos de
/// grupo ni otros (si no, cae a `<TMPDIR>/sugo-engram`); con el modo por defecto (0755) del
/// `create_dir_all` el cliente y el demonio de prueba calculaban extremos distintos. Dueño único:
/// lo usan [`extremo_de`] y el aislamiento de procesos lanzados.
pub fn crear_xdg_privado(xdg: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let _ = std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(xdg);
        // Si ya existía (de otra prueba o con otro modo) `create` no lo toca.
        let _ = std::fs::set_permissions(xdg, std::fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    let _ = std::fs::create_dir_all(xdg);
}

/// Extremo del demonio sobre `bd` para un proceso lanzado con el `TMPDIR` de `dir/tmp` y el
/// `XDG_RUNTIME_DIR` dado (`None` si el proceso no lo lleva). Crea las carpetas que el cálculo
/// necesita.
///
/// Falible A PROPÓSITO: en Unix sin `XDG_RUNTIME_DIR` calcular el extremo NO es puro, porque el
/// producto crea y valida `<TMPDIR>/sugo-engram` (0700) al resolverlo: así protege también al cliente
/// de un directorio plantado por otro. Si `tmp` no puede ser carpeta (cuelga de un fichero, o es un
/// fichero a propósito) el proceso bajo prueba tampoco pudo calcular su extremo, y quien apaga debe
/// enterarse con un `Err` en vez de con un pánico (que dentro de un `Drop` abortaba el banco entero).
///
/// # Errors
///
/// El de [`resolver_instancia`] o [`nombre_usuario`]: el mismo que vería el proceso bajo prueba.
pub fn extremo_de(dir: &Path, bd: &Path, xdg: Option<&Path>) -> Result<String, ErrorTuberia> {
    let tmp = dir.join("tmp");
    // Sin `unwrap`: hay casos que dejan `tmp` como un FICHERO a propósito (el cliente debe sobrevivir
    // sin carpeta temporal); si el cálculo la necesita, lo dice `resolver_instancia`.
    let _ = std::fs::create_dir_all(&tmp);
    let mut pares = vec![("TMPDIR", tmp.to_string_lossy().into_owned())];
    if let Some(xdg) = xdg {
        crear_xdg_privado(xdg);
        pares.push(("XDG_RUNTIME_DIR", xdg.to_string_lossy().into_owned()));
    }
    Ok(resolver_instancia(
        &ContextoRutas::del_proceso(),
        &nombre_usuario()?,
        &bd.to_string_lossy(),
        &Config::desde_pares(pares),
    )?
    .extremo)
}

/// Testigo del demonio de la base `bd` (el fichero que deja al arrancar y borra al salir limpio).
pub fn ruta_testigo(bd: &Path) -> std::path::PathBuf {
    bd.with_file_name("daemon.token")
}

/// Pide `admin.shutdown` al demonio del `extremo` y devuelve el PID que declaró en
/// `admin.status`. Sin fallar: se llama desde `Drop`. `None` si no hay testigo, no se conecta o
/// el saludo no se completa (no hay demonio al que apagar: un testigo huérfano no debe hacer
/// esperar su baja); `Some(pid)` si lo hubo, con `pid` vacío si no llegó a declararlo.
pub fn pedir_apagado(extremo: &str, testigo: &Path) -> Option<Option<u32>> {
    let clave = std::fs::read_to_string(testigo).ok()?;
    let mut c = Cruda::conectar_con_tope(extremo, Duration::from_millis(500)).ok()?;
    c.saludar_si_puede(clave.trim(), "test")?.campo("result")?;
    let vacio = || objeto([]);
    c.enviar(&peticion(1.0, "admin.status", vacio()));
    let mut pid = None;
    // Se saltan los empujes sin `id`; la cota evita esperar sin fin a una respuesta que no llega.
    for _ in 0..8 {
        match c.leer(Duration::from_secs(5)) {
            Lectura::Mensaje(m) if m.campo("id").is_some() => {
                pid = m
                    .campo("result")
                    .and_then(|r| r.campo("pid"))
                    .and_then(Valor::como_numero)
                    .map(|n| n as u32);
                break;
            }
            Lectura::Mensaje(_) => {}
            Lectura::Cierre | Lectura::Silencio => break,
        }
    }
    c.enviar(&peticion(2.0, "admin.shutdown", vacio()));
    let _ = c.leer(Duration::from_secs(2));
    Some(pid)
}

/// Espera hasta `plazo` a que el demonio retire su testigo (salida limpia) y, si no lo hace y se
/// conoce su PID, lo mata.
pub fn esperar_baja_o_matar(testigo: &Path, pid: Option<u32>, plazo: Duration) {
    let limite = Instant::now() + plazo;
    while testigo.exists() && Instant::now() < limite {
        std::thread::sleep(Duration::from_millis(50));
    }
    if let Some(pid) = pid.filter(|_| testigo.exists()) {
        matar_pid(pid);
    }
}

/// Secuencia completa de apagado de un demonio de la base `bd` en el `extremo` dado: lo pide por
/// el contrato, espera su baja y, si no obedece, lo mata por PID.
pub fn apagar_por_extremo(extremo: &str, bd: &Path, plazo: Duration) {
    let testigo = ruta_testigo(bd);
    if let Some(pid) = pedir_apagado(extremo, &testigo) {
        esperar_baja_o_matar(&testigo, pid, plazo);
    }
}
