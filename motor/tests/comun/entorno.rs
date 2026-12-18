//! Dueño ÚNICO del aislamiento de los procesos que lanzan las pruebas (`engram`, `node`, hooks).
//!
//! Regla: una prueba no lee ni escribe fuera de su carpeta temporal ni habla con un demonio que
//! no haya arrancado ella. Quien lanza un proceso se lo pide a este módulo ([`aislada`]); no arma
//! variables de entorno a mano, porque cada copia olvidaba algo distinto (el `HOME` real, un
//! `ENGRAM_*` heredado de quien lanzaba la batería).
//!
//! Por qué importa cada pieza:
//! - Entorno desde VACÍO: un `ENGRAM_*` o un `MCP_MEMORY_DB` del lanzador cambiaría de base, de
//!   tubería o de interruptores sin que el caso lo pidiera (y la batería daría un resultado
//!   distinto según quién la lance).
//! - `HOME` y `USERPROFILE` propios: el motor de Rust los lee del entorno, y Node (`os.homedir()`)
//!   cae al perfil real del sistema si faltan, así que no basta con quitarlos: se fijan a una
//!   carpeta del cajón. De ella cuelgan `~/.claude/agents`, el espejo de preferencias y la guarda
//!   del ámbito.
//! - La tubería del demonio sale del hash de usuario + ruta de la base: con una base dentro del
//!   cajón (comprobada por [`comprobar_confinado`]) el extremo es único y no puede ser el real.
//!
//! - Servidor de modelos SIN RED ([`ENDPOINT_SIN_RED`]): desde que el demonio baja el GGUF del
//!   reranker en segundo plano (D-570), cualquier demonio de pruebas con `ENGRAM_RERANKER` activo y
//!   el fichero ausente descargaría 600 MiB reales de la URI por defecto. Todas las URI `hf:` se
//!   resuelven contra `HF_ENDPOINT` (variable de producto que ya existía), así que apuntarla a un
//!   puerto donde no escucha nadie hace que la descarga falle al instante, sin red. Una prueba que
//!   quiera descargar de verdad lo pide con una URL `http://127.0.0.1:<puerto>/…` propia (una URL
//!   no pasa por el endpoint) o pisando la variable.
//!
//! Excepción documentada: `XDG_RUNTIME_DIR` ([`heredar_xdg`]). En Linux el socket del demonio vive
//! ahí y el demonio falso y el ejecutable bajo prueba deben buscarlo en el mismo sitio; el nombre
//! del socket lleva el hash de la base del cajón, así que compartir el directorio no mezcla casos.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Lo único que se hereda del entorno de quien lanza: lo que el sistema exige para arrancar un
/// proceso. Todo lo demás (incluido `HOME`) se aísla.
///
/// `SystemDrive` (una letra de unidad, no una ruta del dueño) está porque todo Windows real la
/// tiene y sin ella el sistema se comporta distinto: cada `Get-CimInstance Win32_Process` (el
/// listado de procesos del relevo) tardaba unas cuatro veces más, y con varios relevos a la vez en
/// una máquina lenta la orden superaba su plazo y la prueba fallaba por un entorno que ningún
/// usuario tiene.
pub const DEL_SISTEMA: [&str; 6] = [
    "PATH",
    "SystemRoot",
    "SystemDrive",
    "windir",
    "ComSpec",
    "PATHEXT",
];

/// Servidor de modelos que no existe: puerto 1 de la propia máquina, donde nadie escucha. Lo usan
/// [`variables`] (procesos lanzados) y el montaje en proceso (`armado`) para que ninguna prueba
/// llegue a la red real al resolver una URI `hf:`.
pub const ENDPOINT_SIN_RED: &str = "http://127.0.0.1:1";

/// Variables cuyo valor es una ruta y TIENE que colgar del cajón. `XDG_RUNTIME_DIR` no está:
/// es la excepción de [`heredar_xdg`].
const RUTAS_CONFINADAS: [&str; 8] = [
    "HOME",
    "USERPROFILE",
    "TEMP",
    "TMP",
    "TMPDIR",
    "MCP_MEMORY_DB",
    "ENGRAM_HOOK_LOG",
    "ENGRAM_PREFS_MIRROR_HOME",
];

/// Carpeta que hace de hogar del proceso aislado.
pub fn hogar_de(cajon: &Path) -> PathBuf {
    cajon.join("hogar")
}

fn mismo_nombre(a: &OsStr, b: &str) -> bool {
    // Windows no distingue mayúsculas en los nombres de variable (`Path` frente a `PATH`).
    if cfg!(windows) {
        a.to_string_lossy().eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

/// De un entorno dado, solo las variables de [`DEL_SISTEMA`]. Pura: el filtro se prueba con un
/// entorno inventado sin tocar el del proceso.
pub fn del_sistema_de(
    vars: impl IntoIterator<Item = (OsString, OsString)>,
) -> Vec<(OsString, OsString)> {
    vars.into_iter()
        .filter(|(k, _)| DEL_SISTEMA.iter().any(|n| mismo_nombre(k, n)))
        .collect()
}

/// El entorno COMPLETO de un proceso aislado: lo mínimo del sistema de `origen` más hogar y
/// temporal propios. Es la política entera en un sitio; [`aislada_desde`] la aplica a un
/// `Command` y quien arma el entorno a mano para otra API (`.envs(...)`) la pide aquí.
/// `tmp` no tiene por qué existir: algunos casos prueban justo eso.
pub fn variables(
    cajon: &Path,
    tmp: &Path,
    origen: impl IntoIterator<Item = (OsString, OsString)>,
) -> Vec<(OsString, OsString)> {
    variables_con_hogar(&hogar_de(cajon), tmp, None, origen)
}

/// Como [`variables`] pero con el hogar elegido por quien llama y, opcionalmente, un `PATH` propio
/// que SUSTITUYE al heredado.
///
/// Por qué existe: los bancos que fabrican su propia distribución de carpetas (el del instalador
/// llama `home` al hogar y pone delante del `PATH` un `claude` de mentira, y sin ningún `claude`
/// real detrás) necesitan la misma política que todos, no una copia hecha a mano que olvide
/// `HF_ENDPOINT` o la comprobación de confinamiento (auditoría 09/12/2026).
pub fn variables_con_hogar(
    hogar: &Path,
    tmp: &Path,
    path_propio: Option<OsString>,
    origen: impl IntoIterator<Item = (OsString, OsString)>,
) -> Vec<(OsString, OsString)> {
    // Sin la carpeta, el proceso que quiera escribir en su hogar fallaría distinto a como lo haría
    // en una máquina real; con ella vacía, no encuentra `.claude` ni nada del dueño.
    let _ = std::fs::create_dir_all(hogar);
    let mut v = del_sistema_de(origen);
    if let Some(path) = path_propio {
        v.retain(|(k, _)| !mismo_nombre(k, "PATH"));
        v.push(("PATH".into(), path));
    }
    for k in ["HOME", "USERPROFILE"] {
        v.push((k.into(), hogar.as_os_str().to_os_string()));
    }
    for k in ["TEMP", "TMP", "TMPDIR"] {
        v.push((k.into(), tmp.as_os_str().to_os_string()));
    }
    v.push(("HF_ENDPOINT".into(), ENDPOINT_SIN_RED.into()));
    v
}

/// Interruptores que apagan lo que un demonio de pruebas abriría sin que nadie lo pida: Colmena,
/// REST, precarga del modelo y registro de conexiones. Dueño único de la lista: la usan el demonio
/// como proceso, los hooks y el servidor MCP de las baterías de paridad; antes cada uno la
/// copiaba y un interruptor nuevo había que recordarlo en tres sitios.
pub const INTERRUPTORES_DEL_DEMONIO: [(&str, &str); 4] = [
    ("ENGRAM_HIVE", "0"),
    ("ENGRAM_HTTP", "0"),
    ("ENGRAM_WARMUP", "0"),
    ("ENGRAM_DEBUG_CONNECTION", "0"),
];

/// Pone a `orden` los [`INTERRUPTORES_DEL_DEMONIO`].
pub fn apagar_lo_del_demonio(orden: &mut Command) {
    orden.envs(INTERRUPTORES_DEL_DEMONIO);
}

/// Como [`aislada`] pero con el entorno de origen explícito (la prueba del aislamiento le da uno
/// envenenado).
pub fn aislada_desde(
    programa: impl AsRef<OsStr>,
    cajon: &Path,
    tmp: &Path,
    origen: impl IntoIterator<Item = (OsString, OsString)>,
) -> Command {
    let mut orden = Command::new(programa);
    orden.env_clear().envs(variables(cajon, tmp, origen));
    orden
}

/// Orden de `programa` con el entorno aislado del cajón: desde vacío, lo mínimo del sistema, hogar
/// y temporal propios. Cada llamador añade encima solo lo suyo (base, interruptores, argumentos).
pub fn aislada(programa: impl AsRef<OsStr>, cajon: &Path, tmp: &Path) -> Command {
    aislada_desde(programa, cajon, tmp, std::env::vars_os())
}

/// Hereda `XDG_RUNTIME_DIR` (única excepción al aislamiento, ver la cabecera del módulo).
pub fn heredar_xdg(orden: &mut Command) {
    if let Some(v) = std::env::var_os("XDG_RUNTIME_DIR") {
        orden.env("XDG_RUNTIME_DIR", v);
    }
}

/// Falla (pánico = fallo de la prueba) si alguna variable de ruta de la orden apunta fuera del
/// cajón. Se llama con la orden ya completa: es la red que atrapa un caso (o un vector con su
/// `env`) que reapunte la base, el hogar o el temporal a un sitio ajeno, p. ej. al corpus real.
///
/// # Panics
/// Si una variable de [`RUTAS_CONFINADAS`] cae fuera de `cajon`.
pub fn comprobar_confinado(orden: &Command, cajon: &Path) {
    for (k, v) in orden.get_envs() {
        let Some(v) = v else { continue };
        // Solo cuentan las rutas absolutas: un valor como `off` o `0` (interruptor del registro,
        // con o sin espacios alrededor) no apunta a ningún sitio, y un vector lo usa a propósito.
        let valor = v.to_string_lossy();
        let valor = valor.trim();
        if RUTAS_CONFINADAS.iter().any(|n| mismo_nombre(k, n)) && Path::new(valor).is_absolute() {
            assert!(
                Path::new(valor).starts_with(cajon),
                "aislamiento roto: {} = {} cae fuera del cajón {}",
                k.to_string_lossy(),
                v.to_string_lossy(),
                cajon.display()
            );
        }
    }
}
