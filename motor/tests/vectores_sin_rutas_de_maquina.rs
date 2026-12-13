//! Ningún oráculo versionado lleva datos de la máquina de quien lo generó.
//!
//! Por qué: los vectores (`motor/tests/datos`, `engram/tests/vectores*`) y la plantilla de hooks
//! viajan a terceros con el repositorio. Una ruta personal o temporal dentro de ellos filtra el
//! nombre de usuario y hace que la prueba que los compara solo pase en un sistema con la misma
//! forma de ruta. Los generadores los sustituyen por marcadores al escribir (`comun_rutas.mjs`);
//! esta prueba cierra el círculo: recorre los ficheros de datos y cae si encuentra el hogar, la
//! carpeta temporal o el slug de cualquiera de los dos de QUIEN LA EJECUTA. Si un generador nuevo
//! escribe una ruta sin pasarla por el marcador, la prueba lo delata en la máquina que lo genera.

use std::path::{Path, PathBuf};

/// Mínimo de caracteres de una ruta prohibida: `/` o `C:` serían falsos positivos en cualquier texto.
const LARGO_MINIMO: usize = 5;

/// Las formas prohibidas de una ruta: tal cual, escapada para JSON, con barras normales y su
/// slug de Claude Code.
fn formas(ruta: &str) -> Vec<String> {
    let slug: String = ruta
        .chars()
        .map(|c| {
            if matches!(c, '\\' | '/' | ':' | '.') {
                '-'
            } else {
                c
            }
        })
        .collect();
    let mut v = vec![
        ruta.to_owned(),
        ruta.replace('\\', "\\\\"),
        ruta.replace('\\', "/"),
        slug,
    ];
    v.retain(|f| f.len() >= LARGO_MINIMO);
    v.sort();
    v.dedup();
    v
}

/// El hogar y la carpeta temporal reales de quien ejecuta la prueba, sin barra final.
fn rutas_de_la_maquina() -> Vec<String> {
    let mut rutas: Vec<PathBuf> = vec![std::env::temp_dir()];
    for variable in ["USERPROFILE", "HOME"] {
        if let Some(h) = std::env::var_os(variable) {
            rutas.push(PathBuf::from(h));
        }
    }
    rutas
        .iter()
        .map(|r| {
            r.display()
                .to_string()
                .trim_end_matches(['\\', '/'])
                .to_owned()
        })
        .collect()
}

/// Las rutas de la máquina en todas sus formas.
fn prohibidas() -> Vec<String> {
    rutas_de_la_maquina()
        .iter()
        .flat_map(|r| formas(r))
        .collect()
}

/// Las formas prohibidas que aparecen en `texto`.
fn hallazgos(texto: &str, prohibidas: &[String]) -> Vec<String> {
    prohibidas
        .iter()
        .filter(|p| texto.contains(p.as_str()))
        .cloned()
        .collect()
}

/// Ficheros de datos versionados bajo `dir` (JSON y JSONL, recursivo).
fn ficheros_de_datos(dir: &Path, salida: &mut Vec<PathBuf>) {
    let Ok(entradas) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entradas.flatten() {
        let ruta = e.path();
        if ruta.is_dir() {
            ficheros_de_datos(&ruta, salida);
        } else if ruta
            .extension()
            .is_some_and(|x| x == "json" || x == "jsonl")
        {
            salida.push(ruta);
        }
    }
}

#[test]
fn ningun_vector_lleva_rutas_de_la_maquina() {
    let raiz = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut ficheros = Vec::new();
    for dir in [
        raiz.join("motor/tests/datos"),
        raiz.join("engram/tests"),
        raiz.join("extensions"),
        raiz.join("extension/core/test"),
    ] {
        ficheros_de_datos(&dir, &mut ficheros);
    }
    assert!(
        ficheros.len() > 50,
        "se esperaban decenas de ficheros de datos, hay {}",
        ficheros.len()
    );
    let prohibidas = prohibidas();
    assert!(
        !prohibidas.is_empty(),
        "sin hogar ni temporal no hay nada que comprobar"
    );
    let mut fallos = Vec::new();
    for f in &ficheros {
        let texto = String::from_utf8_lossy(&std::fs::read(f).unwrap()).into_owned();
        let malas = hallazgos(&texto, &prohibidas);
        if !malas.is_empty() {
            fallos.push(format!("{}: {malas:?}", f.display()));
        }
    }
    assert!(
        fallos.is_empty(),
        "oráculos con rutas de esta máquina (el generador debe pasarlas por `comun_rutas.mjs`):\n{}",
        fallos.join("\n")
    );
}

/// Fallo inyectado (b): el detector ve el hogar y la temporal reales, escritos de cualquier forma.
#[test]
fn el_detector_ve_el_hogar_y_la_temporal_en_todas_sus_formas() {
    let prohibidas = prohibidas();
    // `/tmp` (4 caracteres) no cuenta como ruta prohibida: daría falsos positivos en cualquier texto.
    let largas: Vec<String> = rutas_de_la_maquina()
        .into_iter()
        .filter(|r| r.len() >= LARGO_MINIMO)
        .collect();
    assert!(
        !largas.is_empty(),
        "ni el hogar ni la temporal son comprobables"
    );
    for ruta in largas {
        for texto in [
            ruta.clone(),
            ruta.replace('\\', "\\\\"),
            ruta.replace('\\', "/"),
            format!("x\"{ruta}\\\\dir-caso\"y"),
        ] {
            assert!(
                !hallazgos(&texto, &prohibidas).is_empty(),
                "no detecta: {texto}"
            );
        }
    }
    // Un texto con marcadores es limpio.
    assert!(hallazgos("@@raiz/bin/engram y @@dir/hogar @@slug", &prohibidas).is_empty());
}
