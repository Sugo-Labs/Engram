//! Herramienta SOLO de pruebas (ejemplo del ejecutable, no una orden de `engram`): firma el
//! manifiesto de una release LOCAL con la clave de pruebas que aceptan los ejecutables compilados
//! con la característica `canal-de-pruebas`. La usa la batería de punta a punta de la extensión de
//! VS Code (`extension/vscode/test/e2e`) para servir una release «de verdad» firmada contra el
//! canal local sin tocar el llavero de producción.
//!
//! Por qué es un ejemplo de `engram` y no de `engram-motor`: la característica `canal-de-pruebas`
//! solo la activa la dev-dependency del ejecutable (ver `engram/Cargo.toml`), y con el resolvedor 2
//! esa activación alcanza a los ejemplos de ESTE paquete. `firmar_release` (el de producción)
//! firma contra el llavero de producción, que rechaza esta clave por diseño.
//!
//! La semilla es fija y pública ([`SEMILLA`], la misma que usan las pruebas de proceso): no es un
//! secreto, solo vale contra un ejecutable de pruebas y jamás contra el producto.
//!
//! Uso:
//! - `firmar_release_pruebas publica`: imprime la clave pública en hexadecimal, que el ejecutable
//!   de pruebas espera en `ENGRAM_LLAVERO_PRUEBAS`.
//! - `firmar_release_pruebas firmar <carpeta>/manifiesto.json`: escribe `manifiesto.sig` al lado,
//!   solo si el manifiesto es canónico y lo acepta el llavero de pruebas.

use engram_motor::actualizador::manifiesto::{NOMBRE_FIRMA, NOMBRE_MANIFIESTO};
use engram_motor::actualizador::publicacion::firmar_manifiesto;
use engram_motor::actualizador::Llavero;
use engram_motor::cifra::{hex_codificar, ClavePrivadaEd25519};
use engram_motor::config::Config;
use engram_motor::escritura_atomica;
use std::path::Path;
use std::process::ExitCode;

/// Semilla de la clave de pruebas (la de `engram/tests/actualizar_flujo.rs`).
const SEMILLA: [u8; 32] = [7; 32];

const USO: &str = "uso: firmar_release_pruebas publica | firmar <carpeta>/manifiesto.json";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let resultado = match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["publica"] => {
            println!("{}", publica());
            Ok(())
        }
        ["firmar", ruta] => firmar(Path::new(ruta)),
        _ => {
            eprintln!("{USO}");
            return ExitCode::from(2);
        }
    };
    match resultado {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("firmar_release_pruebas: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Clave pública de pruebas en hexadecimal.
fn publica() -> String {
    hex_codificar(
        ClavePrivadaEd25519::desde_semilla(SEMILLA)
            .publica()
            .bytes(),
    )
}

fn firmar(ruta: &Path) -> Result<(), String> {
    if ruta.file_name().and_then(|n| n.to_str()) != Some(NOMBRE_MANIFIESTO) {
        return Err(format!("el manifiesto debe llamarse {NOMBRE_MANIFIESTO}"));
    }
    let manifiesto =
        std::fs::read(ruta).map_err(|e| format!("no se pudo leer {}: {e}", ruta.display()))?;
    let clave = ClavePrivadaEd25519::desde_semilla(SEMILLA);
    let hex = publica();
    let llavero = Llavero::del_proceso(&Config::desde_pares([(
        "ENGRAM_LLAVERO_PRUEBAS",
        hex.as_str(),
    )]))
    .map_err(|e| e.to_string())?;
    let firma = firmar_manifiesto(&manifiesto, &clave, &llavero).map_err(|e| e.to_string())?;
    let destino = ruta.with_file_name(NOMBRE_FIRMA);
    escritura_atomica::escribir(&destino, firma.as_bytes())
        .map_err(|e| format!("no se pudo escribir {}: {e}", destino.display()))?;
    println!("Firma de pruebas escrita en {}.", destino.display());
    Ok(())
}
