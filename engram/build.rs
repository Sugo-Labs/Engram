//! Ajustes de enlace del ejecutable en Windows: las DLL de las que depende salen solo de la
//! carpeta del sistema y el manifiesto viaja dentro.
//!
//! Van aquí y no en `.cargo/config.toml` porque la variable `RUSTFLAGS` anula lo que diga ese
//! fichero: quien compilara con ella obtendría, sin aviso, un ejecutable sin protección.
//! `tests/dll_plantada.rs` comprueba el resultado sobre el ejecutable terminado.

use std::path::PathBuf;
use std::{env, fs, process};

/// Manifiesto mínimo. `asInvoker` y `uiAccess=false` son lo que Windows ya aplica a un ejecutable
/// de 64 bits sin manifiesto: no cambian permisos, consola, rutas largas ni página de códigos. Está
/// para que Windows no lea un `engram.exe.manifest` puesto al lado, que podría desviar DLL.
const MANIFIESTO: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
</assembly>
"#;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let es = |variable: &str, valor: &str| env::var(variable).as_deref() == Ok(valor);
    if !es("CARGO_CFG_TARGET_OS", "windows") || !es("CARGO_CFG_TARGET_ENV", "msvc") {
        return;
    }
    // 0x800 = LOAD_LIBRARY_SEARCH_SYSTEM32: el cargador resuelve las importaciones antes de
    // `main`, así que ninguna llamada del programa llega a tiempo de protegerlas.
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");

    let Some(salida) = env::var_os("OUT_DIR").map(PathBuf::from) else {
        fallar("falta OUT_DIR");
    };
    let recurso = salida.join("manifiesto.res");
    if let Err(e) = fs::write(&recurso, recurso_de_manifiesto(MANIFIESTO.as_bytes())) {
        fallar(&format!("no se pudo escribir {}: {e}", recurso.display()));
    }
    println!("cargo:rustc-link-arg-bins={}", recurso.display());
}

fn fallar(motivo: &str) -> ! {
    eprintln!("error: no se pudo preparar el enlace del ejecutable: {motivo}");
    process::exit(1);
}

/// Fichero de recursos (`.res`) con un único recurso: el manifiesto. Se escribe a mano porque el
/// enlazador lo acepta tal cual y así no hace falta `rc.exe` ni `mt.exe`.
///
/// Formato (`RESOURCEHEADER` de Windows): una entrada vacía que lo identifica como de 32 bits y
/// detrás cada recurso, con cabecera de 32 bytes y los datos rellenados a múltiplo de 4.
fn recurso_de_manifiesto(datos: &[u8]) -> Vec<u8> {
    const RT_MANIFEST: u16 = 24;
    const ID_DE_UN_EJECUTABLE: u16 = 1;
    const INGLES_EEUU: u16 = 0x0409;
    let mut res = entrada(0, 0, 0, &[]);
    res.extend(entrada(
        RT_MANIFEST,
        ID_DE_UN_EJECUTABLE,
        INGLES_EEUU,
        datos,
    ));
    res
}

fn entrada(tipo: u16, id: u16, idioma: u16, datos: &[u8]) -> Vec<u8> {
    const CABECERA: u32 = 32;
    // El manifiesto es una constante de pocos cientos de bytes: cabe de sobra.
    let longitud = datos.len() as u32;
    let mut v = Vec::new();
    v.extend(longitud.to_le_bytes());
    v.extend(CABECERA.to_le_bytes());
    // 0xFFFF delante indica que tipo y nombre son números y no texto.
    for n in [0xFFFF, tipo, 0xFFFF, id] {
        v.extend(n.to_le_bytes());
    }
    v.extend(0u32.to_le_bytes()); // versión de los datos
    v.extend(0u16.to_le_bytes()); // opciones de memoria, sin uso
    v.extend(idioma.to_le_bytes());
    v.extend([0; 8]); // versión y características
    v.extend(datos);
    v.resize(v.len().next_multiple_of(4), 0);
    v
}
