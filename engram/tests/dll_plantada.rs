//! Ficheros puestos junto a `engram.exe` con el nombre de una DLL de Windows (o de su manifiesto)
//! no entran en el proceso: el ejecutable arranca igual.
//!
//! Los señuelos son texto, no DLL: si Windows eligiera uno, el proceso moriría antes de `main` con
//! «imagen no válida». Los nombres salen del propio ejecutable, para que una importación nueva
//! quede vigilada sin tocar esta prueba.

#![cfg(windows)]

use std::collections::BTreeSet;

const EXE: &str = env!("CARGO_BIN_EXE_engram");

/// Nombres `algo.dll` que aparecen en los bytes del ejecutable: los que importa y los que pide en
/// marcha.
fn nombres_de_dll(bytes: &[u8]) -> BTreeSet<String> {
    let es_nombre = |b: u8| b.is_ascii_alphanumeric() || b"-_.".contains(&b);
    bytes
        .split(|b| !es_nombre(*b))
        .filter_map(|t| std::str::from_utf8(t).ok())
        .map(str::to_ascii_lowercase)
        .filter(|t| t.len() > 4 && t.ends_with(".dll"))
        .collect()
}

#[test]
fn el_ejecutable_arranca_rodeado_de_dll_falsas() {
    let bytes = std::fs::read(EXE).unwrap();
    let nombres = nombres_de_dll(&bytes);
    // Las que Windows buscaría primero al lado del programa, porque no están entre las que siempre
    // sirve ya cargadas. Si faltan, la lista se está sacando mal y la prueba no vigilaría nada.
    for esperada in [
        "bcrypt.dll",
        "bcryptprimitives.dll",
        "secur32.dll",
        "dbghelp.dll",
    ] {
        assert!(nombres.contains(esperada), "falta {esperada}: {nombres:?}");
    }

    let base = std::env::temp_dir().join(format!("engram-dll-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let copia = base.join("engram.exe");
    std::fs::write(&copia, &bytes).unwrap();
    let probar = |caso: &str| {
        let r = std::process::Command::new(&copia)
            .arg("--version")
            .current_dir(&base)
            .output();
        match r {
            Ok(s) if s.status.success() => None,
            otro => Some(format!("{caso}: {otro:?}")),
        }
    };

    let mut fallos: Vec<String> = probar("sin señuelos").into_iter().collect();
    for nombre in &nombres {
        let senuelo = base.join(nombre);
        std::fs::write(&senuelo, "no soy una DLL").unwrap();
        fallos.extend(probar(nombre));
        std::fs::remove_file(&senuelo).unwrap();
    }
    std::fs::write(
        base.join("engram.exe.manifest"),
        "<esto no es un manifiesto",
    )
    .unwrap();
    fallos.extend(probar("engram.exe.manifest"));

    let _ = std::fs::remove_dir_all(&base);
    assert!(fallos.is_empty(), "{}", fallos.join("\n"));
}

/// El límite a las bibliotecas que se piden ya en marcha es la primera instrucción del programa:
/// puesto después, lo que se cargara antes no estaría cubierto.
#[test]
fn lo_primero_del_programa_es_limitar_la_busqueda() {
    let fuente = include_str!("../src/main.rs");
    let cuerpo = fuente.split("fn main() {").nth(1).unwrap().trim_start();
    assert!(
        cuerpo.starts_with("if let Err(motivo) = engram_motor::limitar_bibliotecas_al_sistema()"),
        "{cuerpo}"
    );
}
