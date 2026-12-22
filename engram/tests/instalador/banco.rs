#![expect(
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]
//! Banco de pruebas AISLADO del instalador: materializa un [`Estado`] en carpetas temporales,
//! ejecuta el instalador (o el desinstalador) de Rust sobre él y fotografía el resultado.
//!
//! AISLAMIENTO (regla de oro: jamás se toca la configuración real de ningún cliente):
//! - `HOME`, `USERPROFILE`, `TEMP`/`TMP` y el directorio de trabajo son carpetas del banco; el
//!   entorno del hijo se construye DESDE VACÍO (`env_clear`), así que no hereda `CLAUDECODE`,
//!   `ANTIGRAVITY_*`, `ENGRAM_*` ni nada del proceso que lanza las pruebas.
//! - La raíz de la instalación (el marcador `package.json` de un clon) es una copia del código del
//!   repositorio bajo `target/dif-instalador/…`, con el genoma de mentira: el ejecutable deduce la
//!   raíz de su ubicación y el banco lo lanza desde la suya.
//! - Antes de la primera ejecución real, [`Banco::comprobar_aislamiento`] lanza el instalador en
//!   simulación (`--dry-run --yes`, que no escribe nada) y exige que TODAS las rutas que imprime
//!   cuelguen del banco.
//! - `claude --version` lo responde un `claude` de mentira en el PATH del hijo.
//!
//! El diferencial contra el instalador de Node (`node bin/init-engram.js`) se retiró con D-369: el
//! oráculo son los vectores guardados (`vectores.rs`).

use super::estado::{Contenido, Estado, ExeBin};
use engram_motor::cifra::{hex_codificar, sha256};
use engram_motor::regex::Regex;
use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Qué orden se ejecuta.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quien {
    /// `engram instalar`.
    Rust,
    /// `engram desinstalar`, desde el ejecutable INSTALADO en `bin/` (es de donde la orden saca su
    /// raíz). Solo lo usan las pruebas de la desinstalación; no entra en ningún vector.
    Desinstalar,
}

/// Resultado de una ejecución.
#[derive(Clone, Debug)]
pub struct Resultado {
    /// Salida estándar.
    pub stdout: String,
    /// Salida de error.
    pub stderr: String,
    /// Código de salida.
    pub codigo: i32,
}

/// Una hoja del árbol de ficheros.
#[derive(Clone, Debug, PartialEq)]
pub enum Hoja {
    /// Texto UTF-8.
    Texto(String),
    /// Binario: huella y tamaño.
    Binario(String, usize),
    /// Enlace a carpeta y su destino (rutas con barras).
    Enlace(String),
}

/// Árbol de ficheros: ruta lógica a hoja.
pub type Arbol = BTreeMap<String, Hoja>;

/// Nombres de las carpetas del banco.
pub struct Nombres {
    /// Carpeta de la raíz de la instalación.
    pub raiz: &'static str,
    /// Directorio personal.
    pub home: &'static str,
    /// Workspace.
    pub ws: &'static str,
}

/// Nombres sencillos.
pub const NOMBRES_SIMPLES: Nombres = Nombres {
    raiz: "raiz",
    home: "home",
    ws: "ws",
};

/// Banco de pruebas.
pub struct Banco {
    /// Carpeta del banco.
    pub base: PathBuf,
    /// Raíz de la instalación (copia del código del repositorio).
    pub raiz: PathBuf,
    /// Directorio personal.
    pub home: PathBuf,
    /// Workspace.
    pub ws: PathBuf,
    shim: PathBuf,
    tmp: PathBuf,
    exe: PathBuf,
    codigo: HashSet<PathBuf>,
    /// ÚLTIMO campo: borra la carpeta del banco cuando la prueba pasa y la deja si falla, para
    /// poder inspeccionarla. Sin esto cada `cargo test` dejaba en `target/` una copia del código y
    /// del ejecutable por proceso (el nombre lleva el pid, nada la reutilizaba).
    _limpieza: crate::comun::LimpiezaAlPasar,
}

/// Raíz del repositorio de Engram.
fn repo() -> PathBuf {
    crate::comun::raiz_repo()
}

/// Copia un ejecutable BORRANDO antes el destino si existe.
///
/// Causa raíz del `-1` (muerte por señal) en macOS arm64: `fs::copy` sobre un ejecutable que ya
/// corrió reescribe el mismo inodo, y el sistema, que guarda la firma ad-hoc por inodo, la da por
/// inválida y mata el proceso en el siguiente arranque. Con un fichero nuevo (borrar y crear) no
/// hay firma previa que invalidar. `preparar` repite el banco varias veces sobre la misma raíz.
fn copiar_ejecutable(origen: &Path, destino: &Path) {
    match std::fs::remove_file(destino) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => panic!("no se pudo retirar {}: {e}", destino.display()),
    }
    std::fs::copy(origen, destino).unwrap();
}

fn copiar_arbol(origen: &Path, destino: &Path) {
    std::fs::create_dir_all(destino).unwrap();
    for e in std::fs::read_dir(origen).unwrap().flatten() {
        let (o, d) = (e.path(), destino.join(e.file_name()));
        if o.is_dir() {
            copiar_arbol(&o, &d);
        } else {
            std::fs::copy(&o, &d).unwrap();
        }
    }
}

fn listar_ficheros(dir: &Path, salida: &mut HashSet<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            listar_ficheros(&p, salida);
        } else {
            salida.insert(p);
        }
    }
}

/// Genoma de mentira: pequeño, estable entre máquinas y con los casos que importan al instalador
/// (varios reflejos con matcher en el mismo evento, uno repetido, uno `*` y uno sin evento).
const ADN_FALSO: &str = r#"{
  "version": "t-1",
  "referencia": [
    { "id": "ref-1", "trigger": "Referencia de prueba", "lesson": "Texto de referencia." }
  ],
  "reflejos": [
    { "id": "adn-901", "trigger": "Arranque de prueba", "lesson": "🧠 Arrancado y listo" },
    { "id": "adn-902", "trigger": "Antes de investigar", "lesson": "Haz recall antes.", "event": "PreToolUse", "matcher": "Read|Grep", "tap": "recall" },
    { "id": "adn-903", "trigger": "Antes de corregir", "lesson": "Mira si vivió.", "event": "PreToolUse", "matcher": "mcp__engram__(correct|forget)", "tap": "vivio" },
    { "id": "adn-904", "trigger": "Tras leer", "lesson": "Captura.", "event": "PostToolUse", "matcher": "Read|WebFetch", "tap": "captura" },
    { "id": "adn-905", "trigger": "Tras leer otra vez", "lesson": "Captura 2.", "event": "PostToolUse", "matcher": "Read|WebFetch", "tap": "captura2" },
    { "id": "adn-906", "trigger": "Tras un fallo", "lesson": "Recall del error.", "event": "PostToolUseFailure", "matcher": "*", "tap": "error" }
  ]
}
"#;

impl Banco {
    /// Banco que ejecuta el instalador de Rust con el genoma de mentira. Su oráculo son los vectores
    /// guardados, no un instalador en vivo: no busca ni lanza Node.
    pub fn solo_rust(nombre: &str, nombres: &Nombres, exe: &Path) -> Self {
        let repo = repo();
        let base = repo
            .join("target")
            .join("dif-instalador")
            .join(format!("{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        // Cerrada a otras cuentas: si el repositorio está en una carpeta abierta, el instalador lo
        // avisaría y la salida dependería de la máquina.
        engram_motor::carpeta_privada::crear(&base).unwrap();
        let raiz = base.join(nombres.raiz);
        let home = base.join(nombres.home);
        let ws = base.join(nombres.ws);
        for d in [&raiz, &home, &ws, &base.join("shim"), &base.join("tmp")] {
            std::fs::create_dir_all(d).unwrap();
        }
        // La raíz de un clon: su `package.json` (el marcador de la raíz) y los recursos, con el
        // genoma de mentira. El código de Node (`src/`, `bin/init-engram.js`) solo lo usaba el
        // instalador de Node del diferencial retirado.
        copiar_arbol(&repo.join("recursos"), &raiz.join("recursos"));
        std::fs::copy(repo.join("package.json"), raiz.join("package.json")).unwrap();
        std::fs::create_dir_all(raiz.join("docs")).unwrap();
        // Sin fichero de reglas: el ejecutable de Rust las lleva incrustadas (D-603) y no hay
        // sustituto en disco, así que escribir unas falsas no probaría nada.
        std::fs::write(raiz.join("recursos").join("adn.json"), ADN_FALSO).unwrap();
        let mut codigo = HashSet::new();
        listar_ficheros(&raiz, &mut codigo);
        let nombre_exe = crate::comun::proceso::nombre_exe();
        let compilado = raiz.join("target").join("release");
        std::fs::create_dir_all(&compilado).unwrap();
        copiar_ejecutable(exe, &compilado.join(nombre_exe));
        let banco = Self {
            shim: base.join("shim"),
            tmp: base.join("tmp"),
            exe: exe.to_path_buf(),
            codigo,
            _limpieza: crate::comun::LimpiezaAlPasar(base.clone()),
            base,
            raiz,
            home,
            ws,
        };
        banco.comprobar_aislamiento();
        banco
    }

    /// Dónde queda el ejecutable INSTALADO (`<raíz>/bin/engram`).
    pub fn exe_instalado(&self) -> PathBuf {
        self.raiz
            .join("bin")
            .join(crate::comun::proceso::nombre_exe())
    }

    /// Dónde está el ejecutable COMPILADO (`<raíz>/target/release/engram`), el de `cargo build`.
    pub fn exe_compilado(&self) -> PathBuf {
        self.raiz
            .join("target")
            .join("release")
            .join(crate::comun::proceso::nombre_exe())
    }

    /// Ruta física de una ruta lógica (`home/…`, `ws/…`, `raiz/…`).
    pub fn fisica(&self, logica: &str) -> PathBuf {
        let (prefijo, resto) = logica.split_once('/').unwrap_or((logica, ""));
        let base = match prefijo {
            "home" => &self.home,
            "ws" => &self.ws,
            "raiz" => &self.raiz,
            otro => panic!("ruta lógica sin prefijo conocido: {otro}"),
        };
        if resto.is_empty() {
            base.clone()
        } else {
            base.join(resto)
        }
    }

    /// Deja el banco en el estado inicial descrito: borra todo lo que no es código y lo recrea.
    pub fn preparar(&self, e: &Estado) {
        for d in [&self.home, &self.ws, &self.tmp] {
            let _ = std::fs::remove_dir_all(d);
            std::fs::create_dir_all(d).unwrap();
        }
        self.vaciar_estado_de_la_raiz();
        engram_motor::carpeta_privada::crear(&self.raiz.join("data")).unwrap();
        // El anclaje semilla es del repositorio, como en una raíz real: sin él el instalador lo
        // crearía y diría que lo crea (línea que los vectores no traen).
        let semilla = "anchors-qwen-gguf.default.json";
        std::fs::copy(
            crate::comun::raiz_repo().join("data").join(semilla),
            self.raiz.join("data").join(semilla),
        )
        .unwrap();
        // El estado decide si hay compilado (`exe_target`): sin él se esconde y el instalador se
        // lanza desde el instalado.
        let compilado = self.exe_compilado();
        std::fs::create_dir_all(compilado.parent().unwrap()).unwrap();
        if e.exe_target {
            copiar_ejecutable(&self.exe, &compilado);
        } else {
            let _ = std::fs::remove_file(&compilado);
        }
        if let Some(b) = e.exe_bin {
            let destino = self.exe_instalado();
            // `bin/` no sobrevive a `vaciar_estado_de_la_raiz` (vacía, se borra): se crea aquí.
            std::fs::create_dir_all(destino.parent().unwrap()).unwrap();
            copiar_ejecutable(&self.exe, &destino);
            if b == ExeBin::Alterado {
                let mut f = std::fs::OpenOptions::new()
                    .append(true)
                    .open(&destino)
                    .unwrap();
                f.write_all(b"\n").unwrap();
            }
        }
        if e.sin_reglas {
            let _ = std::fs::remove_file(self.raiz.join("docs").join("universal-agent-rules.md"));
        }
        for d in &e.dirs {
            std::fs::create_dir_all(self.fisica(d)).unwrap();
        }
        // Cada fichero lleva una fecha de modificación DISTINTA y en el orden de la lista: el
        // detector de la versión de Claude Code elige el transcript más reciente, y con las fechas
        // al reloj del sistema dos ficheros escritos seguidos empataban según el reloj de cada
        // ejecución (dos pasadas habrían visto estados distintos).
        let base = std::time::SystemTime::now() - Duration::from_secs(7200);
        for (i, (ruta, c)) in e.ficheros.iter().enumerate() {
            let p = self.fisica(ruta);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            match c {
                Contenido::Texto(t) => std::fs::write(&p, self.expandir(t)).unwrap(),
                Contenido::Bytes(b) => std::fs::write(&p, b).unwrap(),
            }
            let f = std::fs::OpenOptions::new().write(true).open(&p).unwrap();
            f.set_modified(base + Duration::from_secs(10 * i as u64))
                .unwrap();
        }
        for (enlace, destino) in &e.enlaces {
            let (l, d) = (self.fisica(enlace), self.fisica(destino));
            std::fs::create_dir_all(l.parent().unwrap()).unwrap();
            std::fs::create_dir_all(&d).unwrap();
            engram_motor::instalador::enlace::crear_enlace_de_carpeta(
                &d.to_string_lossy(),
                &l.to_string_lossy(),
            )
            .unwrap();
        }
        self.escribir_claude_de_mentira(e.claude.as_deref());
    }

    /// Sustituye las marcas de ruta de un contenido: `{RAIZ}`, `{WS}` y `{HOME}` (rutas nativas),
    /// sus formas `_J` (escapadas para JSON) y `_F` (con barras), y `{EXE}`/`{EXE_J}` (el ejecutable
    /// instalado). Así los estados no llevan rutas de ninguna máquina y sirven como vectores.
    pub fn expandir(&self, texto: &str) -> String {
        let mut t = texto.to_string();
        let exe = self.exe_instalado();
        for (nombre, ruta) in [
            ("RAIZ", &self.raiz),
            ("WS", &self.ws),
            ("HOME", &self.home),
            ("EXE", &exe),
        ] {
            let nativa = ruta.to_string_lossy().into_owned();
            t = t
                .replace(&format!("{{{nombre}_J}}"), &nativa.replace('\\', "\\\\"))
                .replace(&format!("{{{nombre}_F}}"), &nativa.replace('\\', "/"))
                .replace(&format!("{{{nombre}}}"), &nativa);
        }
        t
    }

    /// Inversa de [`Banco::expandir`]: cambia las rutas del banco por marcas (`{RAIZ_J}`,
    /// `{WS}`, `{HOME_F}`...). Es lo que hace portables los estados que salen de una instalación
    /// real (la segunda pasada): sus ficheros llevan rutas del banco que lo crea.
    pub fn a_marcas(&self, texto: &str) -> String {
        let mut t = texto.to_string();
        for (nombre, ruta) in [("RAIZ", &self.raiz), ("WS", &self.ws), ("HOME", &self.home)] {
            let nativa = ruta.to_string_lossy().into_owned();
            let json = nativa.replace('\\', "\\\\");
            let barras = nativa.replace('\\', "/");
            t = t
                .replace(&json, &format!("{{{nombre}_J}}"))
                .replace(&nativa, &format!("{{{nombre}}}"))
                .replace(&barras, &format!("{{{nombre}_F}}"));
        }
        t
    }

    /// Borra de la raíz todo lo que no es código ni el ejecutable compilado.
    fn vaciar_estado_de_la_raiz(&self) {
        fn recorrer(banco: &Banco, dir: &Path) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                let meta = std::fs::symlink_metadata(&p).unwrap();
                if meta.file_type().is_symlink() {
                    let _ = std::fs::remove_file(&p).or_else(|_| std::fs::remove_dir(&p));
                } else if meta.is_dir() {
                    recorrer(banco, &p);
                    let _ = std::fs::remove_dir(&p);
                } else if !banco.codigo.contains(&p) && !p.starts_with(banco.raiz.join("target")) {
                    std::fs::remove_file(&p).unwrap();
                }
            }
        }
        recorrer(self, &self.raiz);
        std::fs::create_dir_all(&self.raiz).unwrap();
    }

    fn escribir_claude_de_mentira(&self, version: Option<&str>) {
        for n in ["claude.cmd", "claude"] {
            let _ = std::fs::remove_file(self.shim.join(n));
        }
        let Some(v) = version else { return };
        if cfg!(windows) {
            std::fs::write(
                self.shim.join("claude.cmd"),
                format!("@echo off\r\necho {v} (Claude Code)\r\n"),
            )
            .unwrap();
        } else {
            let p = self.shim.join("claude");
            std::fs::write(&p, format!("#!/bin/sh\necho '{v} (Claude Code)'\n")).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
    }

    /// Entorno del hijo: construido desde vacío por la política única de `comun::entorno`, con el
    /// hogar `home` del banco y un `PATH` que es SOLO el `claude` de mentira más lo mínimo del
    /// sistema: con el `PATH` real, un `claude` de la máquina que lanza la batería cambiaría lo que
    /// detecta el instalador.
    fn entorno_del_hijo(&self, e: &Estado) -> Vec<(OsString, OsString)> {
        let sistema_minimo = if cfg!(windows) {
            Path::new(&std::env::var_os("SystemRoot").unwrap_or_default()).join("System32")
        } else {
            PathBuf::from("/usr/bin")
        };
        let mut rutas = vec![self.shim.clone(), sistema_minimo];
        if !cfg!(windows) {
            rutas.push("/bin".into());
        }
        let path = std::env::join_paths(rutas).unwrap();
        let mut v = crate::comun::entorno::variables_con_hogar(
            &self.home,
            &self.tmp,
            Some(path),
            std::env::vars_os(),
        );
        let mut poner = |k: &str, val: OsString| v.push((k.into(), val));
        // El diagnóstico de salud de la verificación posterior compara el backend activo con el
        // sello del corpus: se fija el real (`qwen-gguf`, D-112), con el que se grabaron los vectores.
        poner("ENGRAM_EMBEDDING_BACKEND", "qwen-gguf".into());
        // Sin esto el instalador sondearía la gráfica REAL y sembraría `ENGRAM_GPU=cuda` en las
        // máquinas con NVIDIA: los vectores dependerían del equipo. Con la variable fijada el
        // instalador entiende que el usuario ya eligió y no sondea: el banco es siempre «sin GPU».
        // Los casos con GPU simulada son pruebas unitarias del `.env`.
        poner("ENGRAM_GPU", "off".into());
        // La salud de la verificación mira en Windows si existe `wscript.exe` y si hay arranque
        // registrado en el equipo. La puerta de pruebas del demonio («ninguno»: jamás el servicio
        // del usuario) fija ese veredicto en «sin problema», y la salida deja de depender de la
        // máquina.
        poner("ENGRAM_DEMONIO_PRUEBAS", "ninguno".into());
        for (k, val) in &e.env {
            poner(k, val.into());
        }
        v
    }

    /// Ejecuta la orden sobre el estado ACTUAL del banco (llamar antes a [`Banco::preparar`]).
    pub fn ejecutar(&self, quien: Quien, e: &Estado) -> Resultado {
        let cwd = e
            .cwd
            .as_deref()
            .map_or_else(|| self.ws.clone(), |c| self.fisica(c));
        let mut orden;
        match quien {
            Quien::Desinstalar => {
                orden = Command::new(self.exe_instalado());
                orden.arg("desinstalar");
                orden.args(&e.args);
            }
            Quien::Rust => {
                // Se lanza DESDE donde la deja el estado: el instalado si no hay compilado, y el
                // compilado si lo hay (como `cargo build` seguido de instalar).
                let compilado = self.exe_compilado();
                let origen = if compilado.exists() {
                    compilado
                } else {
                    self.exe_instalado()
                };
                orden = Command::new(origen);
                orden.arg("instalar");
                orden.args(&e.args);
            }
        }
        orden
            .current_dir(&cwd)
            .env_clear()
            .envs(self.entorno_del_hijo(e));
        // Red final: ningún vector puede reapuntar el hogar, el temporal ni nada a un sitio ajeno.
        crate::comun::entorno::comprobar_confinado(&orden, &self.base);
        lanzar(
            orden,
            e.stdin.as_deref().map(|t| self.expandir(t)).as_deref(),
        )
    }

    /// Fotografía de todo lo que el instalador puede haber escrito: el directorio personal, el
    /// workspace y la raíz (sin el código del repositorio, el compilado ni la base de datos).
    pub fn arbol(&self) -> Arbol {
        let mut a = Arbol::new();
        self.recorrer("home", &self.home, &mut a);
        self.recorrer("ws", &self.ws, &mut a);
        self.recorrer("raiz", &self.raiz, &mut a);
        a
    }

    fn recorrer(&self, prefijo: &str, dir: &Path, salida: &mut Arbol) {
        let Ok(entradas) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entradas.flatten() {
            let p = e.path();
            let rel = p.strip_prefix(match prefijo {
                "home" => &self.home,
                "ws" => &self.ws,
                _ => &self.raiz,
            });
            let clave = format!(
                "{prefijo}/{}",
                rel.unwrap().to_string_lossy().replace('\\', "/")
            );
            let meta = std::fs::symlink_metadata(&p).unwrap();
            if meta.file_type().is_symlink() {
                let t = std::fs::read_link(&p).unwrap();
                salida.insert(clave, Hoja::Enlace(t.to_string_lossy().replace('\\', "/")));
            } else if meta.is_dir() {
                let es_de_la_raiz = prefijo == "raiz";
                if es_de_la_raiz && (p == self.raiz.join("target") || p == self.raiz.join("data")) {
                    continue;
                }
                self.recorrer(prefijo, &p, salida);
            } else {
                if prefijo == "raiz" && self.codigo.contains(&p) {
                    continue;
                }
                let bytes = std::fs::read(&p).unwrap();
                let nombre = p.file_name().unwrap().to_string_lossy();
                let es_ejecutable = *nombre == *crate::comun::proceso::nombre_exe()
                    || nombre.starts_with("engram-viejo-")
                    || nombre.starts_with(".engram-nuevo-");
                let hoja = match String::from_utf8(bytes.clone()) {
                    Ok(t) if !es_ejecutable => Hoja::Texto(t),
                    _ => Hoja::Binario(hex_codificar(&sha256(&bytes)), bytes.len()),
                };
                salida.insert(clave, hoja);
            }
        }
    }

    /// Exige que TODA ruta que lista `stdout` (líneas `  · <ruta>`) cuelgue del banco y devuelve
    /// cuántas vio. Dueño único de la regla: la usan la comprobación al crear el banco y la prueba
    /// de la desinstalación, y cada una exige su propio mínimo de rutas para no dar un verde vacío.
    ///
    /// # Panics
    /// Si alguna ruta cae fuera del banco (el aislamiento está roto).
    pub fn afirmar_confinada(&self, stdout: &str) -> usize {
        let base = self
            .base
            .to_string_lossy()
            .replace('\\', "/")
            .to_lowercase();
        let mut rutas = 0;
        for linea in stdout.lines().filter(|l| l.starts_with("  \u{b7} ")) {
            let t = linea.trim_start_matches("  \u{b7} ").replace('\\', "/");
            let parece_ruta = t.chars().nth(1) == Some(':') || t.starts_with('/');
            if parece_ruta && !t.contains(" · ") {
                rutas += 1;
                assert!(
                    t.to_lowercase().starts_with(&base),
                    "AISLAMIENTO ROTO: {t} no cuelga de {base}"
                );
            }
        }
        rutas
    }

    /// Comprueba que NINGUNA ruta que imprime el instalador en simulación cuelga de fuera del banco.
    /// Se ejecuta al crear el banco, antes de cualquier ejecución que pueda escribir.
    fn comprobar_aislamiento(&self) {
        let e = Estado::nuevo("aislamiento")
            .con_args(&["--dry-run", "--yes"])
            .con_env("CLAUDECODE", "1")
            .con_claude("2.1.400")
            .con_dir("home/.claude")
            .con_dir("home/.gemini")
            .con_texto("ws/.claude/skills/uno/SKILL.md", "x");
        self.preparar(&e);
        let r = self.ejecutar(Quien::Rust, &e);
        assert_eq!(
            r.codigo, 0,
            "el instalador falló en la comprobación de aislamiento:\n{}\n{}",
            r.stdout, r.stderr
        );
        let rutas = self.afirmar_confinada(&r.stdout);
        assert!(
            rutas > 5,
            "la comprobación de aislamiento no vio rutas:\n{}",
            r.stdout
        );
        // Y nada se escribió en la simulación: solo está lo que puso el propio estado.
        let esperado: Vec<String> = vec!["ws/.claude/skills/uno/SKILL.md".to_string()];
        assert_eq!(
            self.arbol().into_keys().collect::<Vec<_>>(),
            esperado,
            "la simulación escribió algo"
        );
    }
}

/// Lanza el proceso con tope de tiempo. Las respuestas de `stdin` se escriben UNA A UNA y solo
/// cuando el instalador ha impreso su siguiente pregunta (una salida que termina en `: `, sin
/// salto de línea): así cada respuesta llega a SU pregunta (Node descartaba las que llegaban antes
/// de hacerla y los vectores se grabaron con ese ritmo), y escribirlas por tiempo daba pruebas que
/// dependían de la carga de la máquina.
fn lanzar(mut orden: Command, stdin: Option<&str>) -> Resultado {
    use std::sync::{Arc, Mutex};
    orden
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut hijo =
        crate::comun::proceso::lanzar_hijo(&mut orden).expect("no se pudo lanzar el instalador");
    let mut so = hijo.stdout.take().unwrap();
    let mut se = hijo.stderr.take().unwrap();
    let salida = Arc::new(Mutex::new(Vec::<u8>::new()));
    let salida_hilo = Arc::clone(&salida);
    let t_out = std::thread::spawn(move || {
        let mut trozo = [0u8; 4096];
        while let Ok(n) = so.read(&mut trozo) {
            if n == 0 {
                break;
            }
            salida_hilo.lock().unwrap().extend_from_slice(&trozo[..n]);
        }
    });
    let t_err = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = se.read_to_end(&mut b);
        b
    });
    let limite = Instant::now() + Duration::from_secs(180);
    if let Some(texto) = stdin {
        let mut entrada = hijo.stdin.take().unwrap();
        let mut consumido = 0;
        for linea in texto.split_inclusive('\n') {
            // Espera la siguiente pregunta (o el fin del proceso: sin más preguntas no hay a quién
            // contestar).
            loop {
                let (largo, pregunta) = {
                    let b = salida.lock().unwrap();
                    (b.len(), b.ends_with(b": "))
                };
                if largo > consumido && pregunta {
                    consumido = largo;
                    break;
                }
                if hijo.try_wait().unwrap().is_some() || Instant::now() > limite {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            if entrada.write_all(linea.as_bytes()).is_err() {
                break;
            }
            let _ = entrada.flush();
        }
        // Se cierra al soltarla: el fin de la entrada.
    }
    let estado = loop {
        if let Some(s) = hijo.try_wait().unwrap() {
            break s;
        }
        if Instant::now() > limite {
            let _ = hijo.kill();
            panic!("el instalador no terminó en 180 s");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    t_out.join().unwrap();
    let bytes = salida.lock().unwrap().clone();
    let mut stderr = String::from_utf8_lossy(&t_err.join().unwrap()).into_owned();
    // Un hijo muerto por señal no tiene código de salida (`-1`) y, sin más, el fallo sale mudo: se
    // anota qué señal fue para que el próximo ensayo diga la causa (p. ej. 9 = lo mató el sistema).
    if let Some(senal) = senal_de(&estado) {
        stderr.push_str(&format!("\n[el proceso murió por la señal {senal}]"));
    }
    Resultado {
        stdout: String::from_utf8_lossy(&bytes).into_owned(),
        stderr,
        codigo: estado.code().unwrap_or(-1),
    }
}

/// Señal que mató al proceso, si lo mató una (solo Unix; en Windows no existe el concepto).
fn senal_de(estado: &std::process::ExitStatus) -> Option<i32> {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        estado.signal()
    }
    #[cfg(not(unix))]
    {
        let _ = estado;
        None
    }
}

/// Sustituye las rutas del banco por marcas (`<RAIZ>`, `<WS>`, `<HOME>`) en sus tres formas
/// (nativa, con barras y escapada para JSON), para que los vectores no dependan de la máquina.
pub fn tokenizar_rutas(texto: &str, banco: &Banco) -> String {
    let mut t = texto.to_string();
    for (ruta, marca) in [
        (&banco.raiz, "<RAIZ>"),
        (&banco.ws, "<WS>"),
        (&banco.home, "<HOME>"),
    ] {
        let nativa = ruta.to_string_lossy().into_owned();
        let barras = nativa.replace('\\', "/");
        let json = nativa.replace('\\', "\\\\");
        for forma in [json, nativa, barras] {
            t = t.replace(&forma, marca);
        }
    }
    t
}

/// Normaliza lo inherentemente variable de un texto: las marcas de tiempo ISO (con `:` y `.`, y la
/// forma de los nombres de copia con `-`).
pub fn sin_marcas_de_tiempo(texto: &str) -> String {
    con_marcas_de_tiempo(texto, "<ISO>", "<ISO->")
}

/// Sustituye cada marca de tiempo ISO por `iso` (forma con `:`) o `iso_guiones` (forma de los
/// nombres de copia). Dueño único de qué es una marca de tiempo: lo usan la normalización y el
/// estado inicial de la segunda pasada, que necesita un valor FIJO válido y no un marcador.
pub fn con_marcas_de_tiempo(texto: &str, iso: &str, iso_guiones: &str) -> String {
    let con_dos_puntos = Regex::nueva(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z", "g").unwrap();
    let con_guiones = Regex::nueva(r"\d{4}-\d{2}-\d{2}T\d{2}-\d{2}-\d{2}-\d{3}Z", "g").unwrap();
    let t = con_dos_puntos.reemplazar(texto, iso).unwrap();
    con_guiones.reemplazar(&t, iso_guiones).unwrap()
}
