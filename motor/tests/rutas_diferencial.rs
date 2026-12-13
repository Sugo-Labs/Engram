//! Prueba DIFERENCIAL de `rutas` contra `src/paths.js` y `resolveDbPath` (`src/db.js`).
//!
//! Dos montajes: (1) el repo real (Rust deduce la raíz desde el ejecutable de la
//! prueba, Node desde la ubicación de `paths.js`) y (2) una raíz TEMPORAL con una copia
//! de `paths.js` y un `package.json` marcador, lanzando Node con otro directorio de
//! trabajo para probar que ninguno depende del CWD. En ambos se comparan raíz,
//! `.env` (el `join` que repite cada entry-point de Node), el log
//! del canary para una batería de valores de `ENGRAM_HOOK_LOG` y la ruta de la BD para
//! valores de `MCP_MEMORY_DB`.
//!
//! Oráculo CONGELADO: `tests/datos/rutas_diferencial_node.json`, grabado el 2026-12-10 en Windows con
//! `congelar_llamadas.mjs` (Node 24) a partir de las entradas de esta misma prueba; las carpetas de la
//! máquina que lo grabó viajan como `{{REPO}}` y `{{RAIZ}}`. Ya no lanza `node`; tras borrarlo el JSON se
//! mantiene como los vectores del instalador (D-369): se edita a propósito revisando el diff. El cambio
//! de directorio de trabajo con que se probaba que Node no depende del CWD queda cubierto por la
//! grabación (el generador corre desde otra carpeta que la raíz) y ya no se repite aquí.

// Solo Windows: el oráculo congelado lo grabó Node en Windows (separadores, letra de unidad y el
// `path.resolve` de rutas absolutas sin unidad). Su oráculo de Linux y macOS no llegó a grabarse y ya
// no se puede sin Node (D-721): fuera de Windows la prueba no se compila.
#![cfg(windows)]
#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

mod comun;

use comun::congelado::{salida, Arg};
use comun::dir_temporal;
use engram_motor::json::{leer, Valor};
use engram_motor::rutas::{Rutas, NOMBRE_PAQUETE};
use std::path::Path;

/// Contenido del `src/paths.js` de la raíz temporal. Idéntico al que guarda el oráculo en el árbol
/// de la llamada (sustituyó a la copia del fichero de Node, que traía además los finales de línea de
/// la máquina): Rust no lo lee, solo hace falta que la clave coincida.
const PATHS_JS: &str =
    "// src/paths.js de Node, retirado en la 5.0 (D-724): ver el historial de git.\n";

const VALORES_LOG: [Option<&str>; 14] = [
    None,
    Some(""),
    Some("  "),
    Some("0"),
    Some("off"),
    Some("OFF"),
    Some(" Off "),
    Some("ruta/x.log"),
    Some(" /abs/y.log "),
    Some("offf"),
    Some("00"),
    Some(r"C:\datos\canary.log"),
    Some("\toff\t"),
    Some("falso"),
];
const VALORES_BD: [Option<&str>; 6] = [
    None,
    Some(""),
    Some(" "),
    Some("/x/y.db"),
    Some("rel.db"),
    Some(" con espacios.db "),
];

/// Guion común: `argv[1]` = raíz donde está `src/paths.js`; `argv[2]` = "1" si también
/// debe evaluar `resolveDbPath` (solo en el repo real, `db.js` arrastra dependencias nativas).
const GUION: &str = r#"
const path = require('path'); const { pathToFileURL } = require('url');
(async () => {
  const p = await import(pathToFileURL(path.join(process.argv[1], 'src', 'paths.js')).href);
  const logs = JSON.parse(process.argv[3]).map(v => { const r = p.hookLogPath(v === null ? {} : { ENGRAM_HOOK_LOG: v }); return r === null ? null : r; });
  let bds = [];
  if (process.argv[2] === '1') {
    const d = await import(pathToFileURL(path.join(process.argv[1], 'src', 'db.js')).href);
    bds = JSON.parse(process.argv[4]).map(v => { if (v === null) delete process.env.MCP_MEMORY_DB; else process.env.MCP_MEMORY_DB = v; return d.resolveDbPath(); });
  }
  process.stdout.write(JSON.stringify({ raiz: p.PROJECT_ROOT, env: path.join(p.PROJECT_ROOT, '.env'), logs, bds }));
})();
"#;

fn lista(vals: &[Option<&str>]) -> String {
    let v = Valor::Lista(
        vals.iter()
            .map(|o| o.map_or(Valor::Nulo, |s| Valor::Texto(s.to_string())))
            .collect(),
    );
    engram_motor::json::escribir(&v).unwrap()
}

/// Normaliza para comparar: en Windows la letra de unidad puede variar de caja entre el
/// ejecutable (Rust) y la URL del módulo (Node), y son la misma ruta.
fn norm(s: &str) -> String {
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s.to_string()
    }
}

fn texto(v: &Valor, campo: &str) -> String {
    v.campo(campo)
        .and_then(Valor::como_texto)
        .unwrap()
        .to_string()
}

/// Compara `rutas` con lo que Node respondió con `raiz_node` como raíz (`Arg::Raiz` el repositorio o
/// `Arg::Arbol` una raíz temporal montada).
fn comparar(rutas: &Rutas, raiz_node: Arg<'_>, con_bd: bool) {
    let de_node = salida(
        "rutas_diferencial_node.json",
        GUION,
        &[
            raiz_node,
            Arg::Texto(if con_bd { "1" } else { "0" }),
            Arg::Texto(&lista(&VALORES_LOG)),
            Arg::Texto(&lista(&VALORES_BD)),
        ],
    );
    let node = leer(&de_node).unwrap();
    let eq = |rust: &Path, campo: &str| {
        assert_eq!(
            norm(&rust.to_string_lossy()),
            norm(&texto(&node, campo)),
            "campo {campo}"
        )
    };
    eq(rutas.raiz(), "raiz");
    eq(&rutas.archivo_env(), "env");
    let logs = node.campo("logs").and_then(Valor::como_lista).unwrap();
    assert_eq!(
        logs.len(),
        VALORES_LOG.len(),
        "Node no devolvió todos los casos de log"
    );
    for (v, esperado) in VALORES_LOG.iter().zip(logs) {
        let rust = rutas.log_hook(*v).map(|p| norm(&p.to_string_lossy()));
        let nodo = esperado.como_texto().map(norm);
        assert_eq!(rust, nodo, "ENGRAM_HOOK_LOG = {v:?}");
    }
    if con_bd {
        let bds = node.campo("bds").and_then(Valor::como_lista).unwrap();
        assert_eq!(
            bds.len(),
            VALORES_BD.len(),
            "Node no devolvió todos los casos de BD"
        );
        for (v, esperado) in VALORES_BD.iter().zip(bds) {
            assert_eq!(
                norm(&rutas.ruta_bd(*v).to_string_lossy()),
                norm(esperado.como_texto().unwrap()),
                "MCP_MEMORY_DB = {v:?}"
            );
        }
    }
}

#[test]
fn repo_real_mismas_rutas_que_node() {
    let rutas = Rutas::detectar().unwrap();
    comparar(&rutas, Arg::Raiz, true);
}

#[test]
fn raiz_temporal_con_copia_de_paths_js() {
    let base = dir_temporal("rutas-raiz");
    std::fs::create_dir_all(base.join("src")).unwrap();
    std::fs::create_dir_all(base.join("bin").join("hondo")).unwrap();
    std::fs::write(
        base.join("package.json"),
        format!(r#"{{"name":"{NOMBRE_PAQUETE}"}}"#),
    )
    .unwrap();
    // Node ejecutó aquí una copia de `src/paths.js`; el fichero salió con Node (D-724) y el
    // oráculo guarda este texto en su lugar (el árbol viaja en la clave de la llamada).
    std::fs::write(base.join("src").join("paths.js"), PATHS_JS).unwrap();
    // Rust busca la raíz subiendo desde un subdirectorio, como lo haría un ejecutable en bin/.
    let rutas = Rutas::desde_ubicacion(&base.join("bin").join("hondo")).unwrap();
    comparar(&rutas, Arg::Arbol(&base), false);
    let _ = std::fs::remove_dir_all(&base);
}
