//! Ningún programa que trae Windows se nombra fuera de su dueño (`motor/src/programas_sistema.rs`), y
//! ningún programa se lanza escribiendo su nombre en la llamada: lanzado así, Windows lo busca antes
//! junto al ejecutable que en su carpeta.
//!
//! Mira el código del producto (`motor/src` y `engram/src`) sin comentarios ni pruebas.

#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]

use std::path::{Path, PathBuf};

const DUENO: &str = "motor/src/programas_sistema.rs";

/// Programas de la carpeta de Windows que nadie más puede nombrar en un literal.
const DEL_SISTEMA: [&str; 22] = [
    "reg",
    "cmd",
    "rundll32",
    "wscript",
    "cscript",
    "powershell",
    "pwsh",
    "schtasks",
    "icacls",
    "tasklist",
    "taskkill",
    "where",
    "explorer",
    "attrib",
    "netstat",
    "net",
    "sc",
    "whoami",
    "wmic",
    "mshta",
    "certutil",
    "curl",
];

/// Literales iguales a un nombre de la lista que no son un programa, con su fichero.
const PERMITIDOS: [(&str, &str); 3] = [
    // Extensiones de fichero.
    ("motor/src/instalador/ejecutables.rs", "cmd"),
    ("motor/src/instalador/version_claude.rs", "cmd"),
    // La herramienta de Claude Code con ese nombre: se reconoce en un evento, no se lanza.
    ("motor/src/hooks/orden_git.rs", "powershell"),
];

/// Solo existen fuera de Windows, donde la búsqueda no mira la carpeta del ejecutable ni la actual.
const DE_UNIX: [&str; 3] = ["systemctl", "launchctl", "ps"];

/// Llamadas que lanzan el programa de su primer argumento.
const LANZADORES: [&str; 4] = ["Command::new(", "lanzar(", "lanzar_visible(", ".ejecutar("];

fn raiz() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

fn ficheros(carpeta: &Path, v: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(carpeta).unwrap() {
        let ruta = e.unwrap().path();
        if ruta.is_dir() {
            ficheros(&ruta, v);
        } else if ruta.extension().is_some_and(|x| x == "rs") {
            v.push(ruta);
        }
    }
}

/// El código del producto de `texto`: sin líneas de comentario ni elementos de pruebas del primer
/// nivel (`#[cfg(test)]`), que rustfmt cierra siempre con una llave en la primera columna.
fn producto(texto: &str) -> String {
    let (mut codigo, mut en_pruebas, mut espera) = (String::new(), false, false);
    for linea in texto.lines() {
        if linea == "#[cfg(test)]" || linea.starts_with("#[cfg(all(test") {
            espera = true;
        } else if espera {
            // Otro atributo del mismo elemento, un elemento de una línea o el comienzo de un bloque.
            espera = linea.starts_with("#[");
            en_pruebas = !espera && !linea.ends_with(';') && !linea.ends_with('}');
        } else if en_pruebas {
            en_pruebas = linea != "}";
        } else if !linea.trim_start().starts_with("//") {
            codigo.push_str(linea);
            codigo.push('\n');
        }
    }
    codigo
}

/// Los literales de `codigo` que nombran un programa del sistema.
fn nombrados(codigo: &str) -> Vec<String> {
    DEL_SISTEMA
        .iter()
        .flat_map(|p| [p.to_string(), format!("{p}.exe")])
        .filter(|p| codigo.to_ascii_lowercase().contains(&format!("\"{p}\"")))
        .collect()
}

/// Los programas que `codigo` lanza con su nombre escrito en la propia llamada.
fn lanzados_por_su_nombre(codigo: &str) -> Vec<String> {
    let mut v = Vec::new();
    for llamada in LANZADORES {
        for (i, _) in codigo.match_indices(llamada) {
            let argumento = codigo[i + llamada.len()..].trim_start();
            if let Some(resto) = argumento.strip_prefix('"') {
                let programa = resto.split('"').next().unwrap_or_default();
                // En mayúsculas es una sentencia de SQL, no un programa.
                let es_sql = programa
                    .split(' ')
                    .next()
                    .is_some_and(|p| !p.contains(|c: char| c.is_lowercase()));
                if !es_sql && !DE_UNIX.contains(&programa) {
                    v.push(format!("{llamada}\"{programa}\""));
                }
            }
        }
    }
    v
}

#[test]
fn ningun_programa_de_windows_se_nombra_ni_se_lanza_fuera_de_su_dueno() {
    let raiz = raiz();
    let mut todos = Vec::new();
    for c in ["motor/src", "engram/src"] {
        ficheros(&raiz.join(c), &mut todos);
    }
    assert!(todos.len() > 100, "solo se han visto {}", todos.len());
    let mut faltas = Vec::new();
    for ruta in todos {
        let relativa = ruta
            .strip_prefix(&raiz)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let nombre = relativa.rsplit('/').next().unwrap();
        // Módulos que solo existen en pruebas.
        if relativa == DUENO
            || nombre.starts_with("pruebas")
            || relativa == "motor/src/servicio/doble.rs"
        {
            continue;
        }
        let codigo = producto(&std::fs::read_to_string(&ruta).unwrap());
        for p in nombrados(&codigo) {
            if !PERMITIDOS.contains(&(relativa.as_str(), p.as_str())) {
                faltas.push(format!("{relativa}: nombra «{p}»"));
            }
        }
        for l in lanzados_por_su_nombre(&codigo) {
            faltas.push(format!("{relativa}: lanza {l}"));
        }
    }
    assert!(
        faltas.is_empty(),
        "pídeselos a {DUENO}:\n{}",
        faltas.join("\n")
    );
}

/// La propia vigilancia: ve lo que tiene que ver y no confunde comentarios, pruebas ni SQL.
#[test]
fn la_vigilancia_ve_los_lanzamientos_por_nombre() {
    let malo = "fn f() {\n    // Command::new(\"cmd\")\n    Command::new(\n        \"Taskkill.exe\",\n    );\n}\n#[cfg(test)]\nmod pruebas {\n    fn g() { Command::new(\"reg\"); }\n}\nfn h() { sistema.ejecutar(\"icacls\"); }\n";
    let codigo = producto(malo);
    assert_eq!(nombrados(&codigo), ["icacls", "taskkill.exe"]);
    assert_eq!(
        lanzados_por_su_nombre(&codigo),
        ["Command::new(\"Taskkill.exe\"", ".ejecutar(\"icacls\""]
    );
    assert!(lanzados_por_su_nombre("c.ejecutar(\"PRAGMA user_version = 4\")").is_empty());
}
