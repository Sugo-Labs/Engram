//! Herramienta INTERNA de publicación (no la ve el usuario final: es un ejemplo del motor, no una
//! orden de `engram`): genera el par de claves de releases, enseña la línea que se pega en el
//! llavero y firma el manifiesto de una release. La lógica vive en
//! `engram_motor::actualizador::publicacion`; aquí solo hay entrada y salida.
//!
//! Uso (desde la raíz del repositorio):
//!
//! - `cargo run -p engram-motor --example firmar_release -- generar > <soporte>/semilla.txt`:
//!   par nuevo. La salida estándar lleva SOLO la semilla (64 hex y salto de línea), para
//!   redirigirla al soporte fuera de línea del dueño; la de errores, el identificador y la línea
//!   del llavero.
//! - `... -- publica < <soporte>/semilla.txt`: la línea del llavero de una semilla guardada.
//! - `... -- firmar <carpeta>/manifiesto.json < <soporte>/semilla.txt`: firma el manifiesto con el
//!   llavero de PRODUCCIÓN incrustado y escribe `manifiesto.sig` en la misma carpeta (de forma
//!   atómica). Si lo firmado no lo aceptaría un cliente (manifiesto no canónico o inválido, clave
//!   que no está en el llavero, llavero vacío), no escribe nada y dice por qué.
//!
//! La semilla entra por la variable `ENGRAM_SEMILLA_FIRMA` o, si no está, por la entrada estándar;
//! nunca por argumento. Nada de lo que imprime `publica` o `firmar` la contiene.

use engram_motor::actualizador::manifiesto::{NOMBRE_FIRMA, NOMBRE_MANIFIESTO, TOPE_MANIFIESTO};
use engram_motor::actualizador::publicacion::{
    firmar_manifiesto, leer_clave, linea_para_el_llavero, semilla_nueva, VARIABLE_SEMILLA,
};
use engram_motor::actualizador::{IdClave, Llavero};
use engram_motor::cifra::ClavePrivadaEd25519;
use engram_motor::escritura_atomica;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USO: &str = "uso: firmar_release generar | publica | firmar <carpeta>/manifiesto.json\n\
                   (la semilla, por ENGRAM_SEMILLA_FIRMA o por la entrada estándar)";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let resultado = match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["generar"] => generar(),
        ["publica"] => clave().map(|c| println!("{}", linea_para_el_llavero(c.publica()))),
        ["firmar", ruta] => firmar(Path::new(ruta)),
        _ => {
            eprintln!("{USO}");
            return ExitCode::from(2);
        }
    };
    match resultado {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("firmar_release: {e}");
            ExitCode::FAILURE
        }
    }
}

fn generar() -> Result<(), String> {
    let (semilla, publica) = semilla_nueva().map_err(|e| e.to_string())?;
    let mut salida = std::io::stdout().lock();
    salida
        .write_all(semilla.bytes())
        .and_then(|()| salida.write_all(b"\n"))
        .and_then(|()| salida.flush())
        .map_err(|e| format!("no se pudo escribir la semilla: {e}"))?;
    eprintln!(
        "Clave nueva {}. Guarda la semilla (salida estándar) FUERA DE LÍNEA y pega esta línea \
         en motor/src/actualizador/llavero.rs (VIGENTE o SIGUIENTE):\n{}",
        IdClave::de(&publica),
        linea_para_el_llavero(&publica)
    );
    Ok(())
}

fn clave() -> Result<ClavePrivadaEd25519, String> {
    leer_clave(
        std::env::var_os(VARIABLE_SEMILLA),
        &mut std::io::stdin().lock(),
    )
    .map_err(|e| e.to_string())
}

fn firmar(ruta: &Path) -> Result<(), String> {
    if ruta.file_name().and_then(|n| n.to_str()) != Some(NOMBRE_MANIFIESTO) {
        return Err(format!("el manifiesto debe llamarse {NOMBRE_MANIFIESTO}"));
    }
    let manifiesto = leer_manifiesto(ruta)?;
    let llavero = Llavero::produccion().map_err(|e| e.to_string())?;
    let clave = clave()?;
    let firma = firmar_manifiesto(&manifiesto, &clave, &llavero).map_err(|e| e.to_string())?;
    let destino: PathBuf = ruta.with_file_name(NOMBRE_FIRMA);
    escritura_atomica::escribir(&destino, firma.as_bytes())
        .map_err(|e| format!("no se pudo escribir {}: {e}", destino.display()))?;
    println!(
        "Firma escrita en {} (clave {}).",
        destino.display(),
        IdClave::de(clave.publica())
    );
    Ok(())
}

/// El manifiesto con tope: uno mayor que [`TOPE_MANIFIESTO`] lo rechazaría el cliente igual.
fn leer_manifiesto(ruta: &Path) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    File::open(ruta)
        .and_then(|f| f.take(TOPE_MANIFIESTO as u64 + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("no se pudo leer {}: {e}", ruta.display()))?;
    Ok(bytes)
}
