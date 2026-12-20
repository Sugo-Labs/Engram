//! Compila la SQLite ADOPTADA (`adoptadas/sqlite/sqlite3.c`) y la enlaza de forma estática.
//!
//! Por qué un `build.rs` propio y sin la crate `cc` (decisión del dueño: cero crates de
//! terceros): quien clona y compila ya tiene un compilador de C, porque Rust lo exige para
//! enlazar (el `cl.exe` del paquete C++ de Visual Studio en Windows, `cc` en Linux, las
//! herramientas de línea de órdenes de Xcode en macOS). Así la integración continua y el
//! usuario que compila no necesitan pasos nuevos, y el ejecutable final no depende de ninguna
//! biblioteca del sistema: SQLite va dentro. La alternativa (bibliotecas precompiladas en git)
//! se descartó por opaca y pesada; queda como salida de emergencia con `ENGRAM_SQLITE_LIB_DIR`.
//!
//! Las opciones de compilación son las de la especificación del almacén (§8.2) y NO se cambian
//! a la ligera: `compile_options`, la versión y el modo de hilos las vigila una prueba
//! (`tests/sqlite_adoptada.rs`). Un fallo imprime el remedio en español y sale con código 1.

use std::env;
use std::path::{Path, PathBuf};
use std::process::{self, Command};

/// Opciones `-D` de la SQLite adoptada (nombre y valor; valor vacío = `-DNOMBRE` a secas).
/// El porqué de cada una está en la especificación del almacén (§8.2) y en `PROCEDENCIA.txt`.
const OPCIONES: &[(&str, &str)] = &[
    // Multihilo sin cerrojos por conexión: el `Mutex` del almacén ya serializa (como better-sqlite3).
    ("SQLITE_THREADSAFE", "2"),
    ("SQLITE_ENABLE_FTS5", ""),
    // Comillas dobles solo para identificadores: un literal mal entrecomillado es un error.
    ("SQLITE_DQS", "0"),
    ("SQLITE_DEFAULT_MEMSTATUS", "0"),
    // Nunca se cargan extensiones (ni sqlite-vec por accidente); en Linux evita `libdl`.
    ("SQLITE_OMIT_LOAD_EXTENSION", "1"),
    ("SQLITE_OMIT_DEPRECATED", ""),
    ("SQLITE_OMIT_SHARED_CACHE", ""),
    ("SQLITE_OMIT_PROGRESS_CALLBACK", ""),
    // Claves ajenas activas en cualquier conexión de nuestro ejecutable aunque falte el PRAGMA.
    ("SQLITE_DEFAULT_FOREIGN_KEYS", "1"),
    ("SQLITE_DEFAULT_RECURSIVE_TRIGGERS", "1"),
    ("SQLITE_LIKE_DOESNT_MATCH_BLOBS", ""),
    // Temporales siempre en memoria: igual en todas las plataformas (Android no tiene una
    // carpeta temporal fiable para SQLite).
    ("SQLITE_TEMP_STORE", "3"),
    // Red barata bajo la FFI escrita a mano: `SQLITE_MISUSE` en vez de romper ante un mal uso.
    ("SQLITE_ENABLE_API_ARMOR", ""),
];

/// Ficheros del módulo del pintor con tarjeta gráfica, relativos a la raíz del repositorio. No se
/// guardan en git: los genera `extension/vscode/scripts/construir-pintor.js` y compilarlos exige
/// herramientas (objetivo wasm, wasm-bindgen) que no tiene todo el que compila el motor.
const PINTOR: [&str; 2] = [
    "../extension/vscode/src/grafo/vista/pintor/engram_pintor.js",
    "../extension/vscode/src/grafo/vista/pintor/engram_pintor_bg.wasm",
];

fn main() {
    marcar_pintor();
    if let Err(mensaje) = compilar() {
        eprintln!("error: no se pudo compilar la SQLite adoptada: {mensaje}");
        process::exit(1);
    }
}

/// Emite la marca `pintor_incrustado` si los dos ficheros del pintor existen ahora.
///
/// Por qué una marca y no un `include_bytes!` incondicional: sin el pintor el motor debe compilar
/// igual (la integración continua de verificación no lo construye) y el mapa del panel cae a 2D.
/// Los ficheros se declaran como motivo de recompilación AUNQUE falten: cargo reconstruye el motor
/// en cuanto aparecen, para que un ejecutable no se quede sin pintor por una caché vieja.
fn marcar_pintor() {
    println!("cargo:rustc-check-cfg=cfg(pintor_incrustado)");
    let Some(raiz) = variable("CARGO_MANIFEST_DIR").map(PathBuf::from) else {
        return;
    };
    for f in PINTOR {
        println!("cargo:rerun-if-changed={}", raiz.join(f).display());
    }
    if PINTOR.iter().all(|f| raiz.join(f).is_file()) {
        println!("cargo:rustc-cfg=pintor_incrustado");
    }
}

fn variable(nombre: &str) -> Option<String> {
    env::var(nombre).ok().filter(|v| !v.is_empty())
}

fn compilar() -> Result<(), String> {
    let raiz = PathBuf::from(variable("CARGO_MANIFEST_DIR").ok_or("falta CARGO_MANIFEST_DIR")?);
    let salida = PathBuf::from(variable("OUT_DIR").ok_or("falta OUT_DIR")?);
    let fuente_dir = raiz.join("adoptadas").join("sqlite");
    let fuente = fuente_dir.join("sqlite3.c");

    println!("cargo:rerun-if-changed={}", fuente.display());
    println!("cargo:rerun-if-changed=build.rs");
    for v in [
        "ENGRAM_SQLITE_LIB_DIR",
        "MACOSX_DEPLOYMENT_TARGET",
        "CC",
        "AR",
        "TARGET_CC",
        "TARGET_AR",
    ] {
        println!("cargo:rerun-if-env-changed={v}");
    }

    // Salida de emergencia: una biblioteca ya compilada por quien la aporta.
    if let Some(dir) = variable("ENGRAM_SQLITE_LIB_DIR") {
        println!("cargo:rustc-link-search=native={dir}");
        println!("cargo:rustc-link-lib=static=sqlite3");
        return Ok(());
    }

    let objetivo = variable("TARGET").ok_or("falta TARGET")?;
    let entorno = variable("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let resultado = if entorno == "msvc" {
        compilar_msvc(&fuente, &fuente_dir, &salida)
    } else {
        compilar_unix(&objetivo, &fuente, &fuente_dir, &salida)
    };

    match resultado {
        Ok(()) => {
            println!("cargo:rustc-link-search=native={}", salida.display());
            println!("cargo:rustc-link-lib=static=sqlite3");
            Ok(())
        }
        // Causa raíz: `cargo check --target <otro>` ejecuta el `build.rs` aunque no enlace, y
        // desde otra máquina (p. ej. comprobar macOS desde Windows) no hay compilador de C
        // para ese destino. Comprobar tipos no necesita SQLite; un enlace real sí, y fallaría
        // con símbolos sin resolver, que el aviso explica. Con el destino igual al anfitrión
        // NO se perdona nada: ahí la falta de compilador es un error de verdad.
        Err(motivo) if variable("HOST").as_deref() != Some(objetivo.as_str()) => {
            println!(
                "cargo:warning=SQLite adoptada SIN compilar para {objetivo} ({motivo}); \
                 valdrá para `cargo check`, no para enlazar"
            );
            Ok(())
        }
        Err(motivo) => Err(motivo),
    }
}

/// `-DNOMBRE[=VALOR]` / `/DNOMBRE[=VALOR]` según el prefijo del compilador.
fn definiciones(prefijo: &str) -> Vec<String> {
    OPCIONES
        .iter()
        .map(|(n, v)| {
            if v.is_empty() {
                format!("{prefijo}D{n}")
            } else {
                format!("{prefijo}D{n}={v}")
            }
        })
        .collect()
}

/// Ejecuta una orden y convierte su fallo en un mensaje con la salida del compilador.
fn ejecutar(orden: &mut Command, que: &str) -> Result<(), String> {
    let s = orden
        .output()
        .map_err(|e| format!("no se pudo lanzar {que}: {e}"))?;
    if s.status.success() {
        return Ok(());
    }
    Err(format!(
        "{que} terminó con {}:\n{}{}",
        s.status,
        String::from_utf8_lossy(&s.stdout),
        String::from_utf8_lossy(&s.stderr)
    ))
}

// ---------------------------------------------------------------------------------------------
// Linux, macOS y Android (y Windows con MinGW): compilador y archivador del entorno.
// ---------------------------------------------------------------------------------------------

/// Primer valor definido entre `<base>_<objetivo con _>`, `TARGET_<base>` y `<base>`; si no,
/// `por_defecto`. Son los nombres que usa la crate `cc`, para que quien ya configura así sus
/// compiladores cruzados (el clang del NDK de Android, p. ej.) no tenga que aprender otros.
fn herramienta(base: &str, objetivo: &str, por_defecto: &str) -> String {
    let con_guiones_bajos = objetivo.replace('-', "_");
    variable(&format!("{base}_{con_guiones_bajos}"))
        .or_else(|| variable(&format!("TARGET_{base}")))
        .or_else(|| variable(base))
        .unwrap_or_else(|| por_defecto.to_string())
}

fn compilar_unix(
    objetivo: &str,
    fuente: &Path,
    fuente_dir: &Path,
    salida: &Path,
) -> Result<(), String> {
    let cc = herramienta("CC", objetivo, "cc");
    let ar = herramienta("AR", objetivo, "ar");
    let objeto = salida.join("sqlite3.o");
    let biblioteca = salida.join("libsqlite3.a");

    let mut orden = Command::new(&cc);
    // `-fPIC`: Rust genera ejecutables PIE en Linux y el objeto debe poder reubicarse.
    // `-O2` también en depuración: no se depura SQLite y así las pruebas van rápidas.
    orden.arg("-c").arg("-O2").arg("-fPIC").arg("-w");
    orden.args(definiciones("-"));
    if variable("CARGO_CFG_TARGET_VENDOR").as_deref() == Some("apple") {
        // Sin esto, compilar para el otro procesador de Apple con el clang del sistema
        // produciría un objeto del anfitrión. SIN PROBAR (no hay macOS en el entorno).
        let arq = match variable("CARGO_CFG_TARGET_ARCH").as_deref() {
            Some("aarch64") => "arm64".to_string(),
            Some(otra) => otra.to_string(),
            None => "arm64".to_string(),
        };
        orden.arg("-arch").arg(arq);
        // Mezclar versiones mínimas con el resto del enlace da avisos del enlazador.
        if let Some(minima) = variable("MACOSX_DEPLOYMENT_TARGET") {
            orden.arg(format!("-mmacosx-version-min={minima}"));
        }
    }
    orden
        .arg(format!("-I{}", fuente_dir.display()))
        .arg(fuente)
        .arg("-o")
        .arg(&objeto);
    ejecutar(
        &mut orden,
        &format!("el compilador de C `{cc}` (defina CC o CC_<destino>)"),
    )?;

    // `crs`: crear, reemplazar e indexar; sin `ranlib` aparte.
    // Se borra antes la biblioteca vieja para no acumular objetos de una configuración anterior.
    let _ = std::fs::remove_file(&biblioteca);
    ejecutar(
        Command::new(&ar).arg("crs").arg(&biblioteca).arg(&objeto),
        &format!("el archivador `{ar}` (defina AR o AR_<destino>)"),
    )
}

// ---------------------------------------------------------------------------------------------
// Windows con MSVC.
// ---------------------------------------------------------------------------------------------

#[cfg(not(windows))]
fn compilar_msvc(_: &Path, _: &Path, _: &Path) -> Result<(), String> {
    Err("compilar para MSVC solo es posible desde Windows".to_string())
}

#[cfg(windows)]
fn compilar_msvc(fuente: &Path, fuente_dir: &Path, salida: &Path) -> Result<(), String> {
    let entorno = entorno_msvc()?;
    let cl = buscar_en_path(&entorno, "cl.exe")?;
    let lib = buscar_en_path(&entorno, "lib.exe")?;
    let objeto = salida.join("sqlite3.obj");
    let biblioteca = salida.join("sqlite3.lib");

    // `/MT` solo si el destino pide la biblioteca de C estática (`crt-static`); por defecto
    // Rust enlaza la dinámica (`/MD`) y mezclar las dos da símbolos duplicados.
    let estatica = variable("CARGO_CFG_TARGET_FEATURE")
        .map(|f| f.split(',').any(|x| x == "crt-static"))
        .unwrap_or(false);
    let mut orden = Command::new(&cl);
    orden.envs(entorno.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    // `/O2` también en depuración (no se depura SQLite); `/w` calla los avisos del C ajeno.
    orden
        .args(["/nologo", "/c", "/O2", "/w"])
        .arg(if estatica { "/MT" } else { "/MD" });
    orden.args(definiciones("/"));
    orden
        .arg(format!("/I{}", fuente_dir.display()))
        .arg(fuente)
        .arg(format!("/Fo{}", objeto.display()));
    ejecutar(&mut orden, "cl.exe")?;

    ejecutar(
        Command::new(&lib)
            .envs(entorno.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .arg("/nologo")
            .arg(format!("/OUT:{}", biblioteca.display()))
            .arg(&objeto),
        "lib.exe",
    )
}

/// Entorno con el que se puede ejecutar `cl.exe`: el actual si ya es una consola de
/// desarrollador (`cl.exe` en el `PATH` e `INCLUDE` definida); si no, el que deja
/// `vcvarsall.bat` de la instalación más reciente de Visual Studio con las herramientas de C++
/// (localizada con `vswhere.exe`, que trae el instalador de Visual Studio desde 2017).
#[cfg(windows)]
fn entorno_msvc() -> Result<Vec<(String, String)>, String> {
    let actual: Vec<(String, String)> = env::vars().collect();
    if variable("INCLUDE").is_some() && buscar_en_path(&actual, "cl.exe").is_ok() {
        return Ok(actual);
    }

    let datos = variable("ProgramFiles(x86)")
        .or_else(|| variable("ProgramFiles"))
        .ok_or("falta la variable ProgramFiles(x86)")?;
    let vswhere = Path::new(&datos)
        .join("Microsoft Visual Studio")
        .join("Installer")
        .join("vswhere.exe");
    let remedio = "instale «Herramientas de compilación de Visual Studio» con la carga de trabajo \
                   «Desarrollo para el escritorio con C++», o ejecute cargo desde la consola \
                   «Developer Command Prompt»";
    if !vswhere.exists() {
        return Err(format!("no se encuentra vswhere.exe; {remedio}"));
    }
    let r = Command::new(&vswhere)
        .args([
            "-latest",
            "-products",
            "*",
            "-requires",
            "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
            "-property",
            "installationPath",
        ])
        .output()
        .map_err(|e| format!("no se pudo lanzar vswhere.exe: {e}"))?;
    let instalacion = String::from_utf8_lossy(&r.stdout).trim().to_string();
    if instalacion.is_empty() {
        return Err(format!("vswhere no halló herramientas de C++; {remedio}"));
    }
    let vcvars = Path::new(&instalacion)
        .join("VC")
        .join("Auxiliary")
        .join("Build")
        .join("vcvarsall.bat");
    let arquitectura = match variable("CARGO_CFG_TARGET_ARCH").as_deref() {
        Some("x86_64") => "x64",
        // SIN PROBAR: compilación cruzada x64 a ARM64 (no hay máquina ARM en el entorno).
        Some("aarch64") => "x64_arm64",
        Some(otra) => return Err(format!("arquitectura {otra} no soportada en Windows")),
        None => return Err("falta CARGO_CFG_TARGET_ARCH".to_string()),
    };

    // `cmd` tiene su propio entrecomillado: con `/c`, si la línea empieza por comilla y lleva
    // más de dos, se quita la primera y la última. Por eso la orden va envuelta en un par
    // extra y se pasa EXACTA con `raw_arg`, sin que Rust la reescape.
    use std::os::windows::process::CommandExt;
    let s = Command::new("cmd")
        .raw_arg(format!(
            "/d /c \"\"{}\" {arquitectura} >nul && set\"",
            vcvars.display()
        ))
        .output()
        .map_err(|e| format!("no se pudo lanzar cmd: {e}"))?;
    if !s.status.success() {
        return Err(format!("vcvarsall.bat falló con {}; {remedio}", s.status));
    }
    let texto = String::from_utf8_lossy(&s.stdout);
    let entorno: Vec<(String, String)> = texto
        .lines()
        .filter_map(|l| {
            let (k, v) = l.split_once('=')?;
            (!k.is_empty()).then(|| (k.to_string(), v.trim_end_matches('\r').to_string()))
        })
        .collect();
    if buscar_en_path(&entorno, "cl.exe").is_err() {
        return Err(format!(
            "vcvarsall.bat no dejó cl.exe en el PATH; {remedio}"
        ));
    }
    Ok(entorno)
}

/// Busca un ejecutable en el `PATH` de un entorno dado. Se resuelve a mano porque el
/// `PATH` que vale es el capturado, no el de este proceso.
#[cfg(windows)]
fn buscar_en_path(entorno: &[(String, String)], nombre: &str) -> Result<PathBuf, String> {
    // Los nombres de variable de Windows no distinguen mayúsculas (`Path` frente a `PATH`).
    let path = entorno
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("PATH"))
        .map(|(_, v)| v.as_str())
        .unwrap_or("");
    env::split_paths(path)
        .map(|d| d.join(nombre))
        .find(|p| p.is_file())
        .ok_or_else(|| format!("{nombre} no está en el PATH"))
}
