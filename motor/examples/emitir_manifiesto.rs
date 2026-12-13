//! Herramienta INTERNA de publicación (no la ve el usuario final: es un ejemplo del motor, no una
//! orden de `engram`), hermana de `firmar_release`: emite el `manifiesto.json` de una release a
//! partir de la carpeta con los ficheros ya construidos. La lógica vive en
//! `engram_motor::actualizador::emision`; aquí solo hay entrada y salida.
//!
//! Uso (desde la raíz del repositorio):
//!
//! `cargo run -p engram-motor --example emitir_manifiesto -- <carpeta> --version X.Y.Z
//!  [--esquema N] [--proto N] [--emitido-ms N]`
//!
//! La carpeta lleva, por cada objetivo que se publica, su ejecutable `engram-<versión>-<tripleta>`
//! y su VSIX `sugo-engram-<destino>-<versión>.vsix`, con esos nombres exactos (los fija
//! `actualizador::objetivo`). Escribe `<carpeta>/manifiesto.json` en forma canónica y de forma
//! atómica; después se firma con `firmar_release firmar <carpeta>/manifiesto.json`. Si falta un
//! fichero de un objetivo publicado, sobra uno que no es de la tabla o los datos no valen, no
//! escribe nada y dice por qué.
//!
//! Segundo modo, `--nombres`: no emite nada, solo CONTESTA la tabla de `actualizador::objetivo`
//! para que el empaquetado de la VSIX no la copie en JavaScript:
//!
//! `cargo run -q -p engram-motor --example emitir_manifiesto -- --nombres --version X.Y.Z
//!  [--objetivo <tripleta>]`
//!
//! Imprime cuatro líneas `clave=valor` (`objetivo`, `destino`, `vsix`, `ejecutable`) del objetivo
//! de ESTA máquina, o del que diga `--objetivo` (compilación cruzada). Un objetivo sin artefacto
//! es un error, nunca una línea vacía.
//!
//! `--version` es obligatoria: la versión sale del ejecutable construido (`engram --version`) y
//! pasarla a mano evita publicar con la del código de quien emite. `--esquema` y `--proto`
//! valen por defecto lo de ESTE código (`VERSION_MAXIMA` y `PROTO`), que es lo correcto cuando se
//! emite desde el mismo commit que se compiló; `--emitido-ms` vale la hora actual.

use engram_motor::actualizador::emision::{emitir, DatosDeRelease};
use engram_motor::actualizador::manifiesto::NOMBRE_MANIFIESTO;
use engram_motor::actualizador::{Objetivo, Version};
use engram_motor::almacen::esquema::VERSION_MAXIMA;
use engram_motor::compat_js::ahora_ms;
use engram_motor::demonio::PROTO;
use engram_motor::escritura_atomica;
use std::path::Path;
use std::process::ExitCode;

const USO: &str = "uso: emitir_manifiesto <carpeta> --version X.Y.Z [--esquema N] [--proto N] \
                   [--emitido-ms N]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match ejecutar(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(Fallo::Uso) => {
            eprintln!("{USO}");
            ExitCode::from(2)
        }
        Err(Fallo::Otro(e)) => {
            eprintln!("emitir_manifiesto: {e}");
            ExitCode::FAILURE
        }
    }
}

enum Fallo {
    Uso,
    Otro(String),
}

impl From<String> for Fallo {
    fn from(e: String) -> Self {
        Fallo::Otro(e)
    }
}

fn ejecutar(args: &[String]) -> Result<(), Fallo> {
    let (carpeta, resto) = args.split_first().ok_or(Fallo::Uso)?;
    if carpeta == "--nombres" {
        return nombres(resto);
    }
    let mut version: Option<Version> = None;
    let mut esquema = VERSION_MAXIMA;
    let mut proto = u32::try_from(PROTO).map_err(|e| e.to_string())?;
    let mut emitido_ms = ahora_ms();
    let mut resto = resto.iter();
    while let Some(opcion) = resto.next() {
        let valor = resto.next().ok_or(Fallo::Uso)?;
        match opcion.as_str() {
            "--version" => {
                version =
                    Some(Version::leer(valor).map_err(|e| format!("--version «{valor}»: {e}"))?);
            }
            "--esquema" => esquema = numero(opcion, valor)?,
            "--proto" => proto = numero(opcion, valor)?,
            "--emitido-ms" => {
                emitido_ms = valor
                    .parse()
                    .map_err(|_| format!("{opcion} «{valor}» no es un número entero"))?;
            }
            _ => return Err(Fallo::Uso),
        }
    }
    let version = version.ok_or(Fallo::Uso)?;
    let carpeta = Path::new(carpeta);
    let manifiesto = emitir(
        carpeta,
        &DatosDeRelease {
            version,
            esquema,
            proto,
            emitido_ms,
        },
    )
    .map_err(|e| e.to_string())?;
    let texto = manifiesto.a_texto().map_err(|e| e.to_string())?;
    let destino = carpeta.join(NOMBRE_MANIFIESTO);
    escritura_atomica::escribir(&destino, texto.as_bytes())
        .map_err(|e| format!("no se pudo escribir {}: {e}", destino.display()))?;
    println!(
        "Manifiesto de la {version} escrito en {} ({} ejecutables, {} extensiones).",
        destino.display(),
        manifiesto.activos().len(),
        manifiesto.extensiones().len()
    );
    Ok(())
}

fn numero(opcion: &str, valor: &str) -> Result<u32, String> {
    valor
        .parse()
        .map_err(|_| format!("{opcion} «{valor}» no es un entero de 32 bits sin signo"))
}

/// Modo `--nombres`: imprime destino y nombres canónicos del objetivo para una versión. La tabla
/// es de [`Objetivo`]; aquí solo se formatea, de modo que el empaquetado no la duplique.
fn nombres(args: &[String]) -> Result<(), Fallo> {
    let mut version: Option<Version> = None;
    let mut objetivo: Option<Objetivo> = None;
    let mut args = args.iter();
    while let Some(opcion) = args.next() {
        let valor = args.next().ok_or(Fallo::Uso)?;
        match opcion.as_str() {
            "--version" => {
                version =
                    Some(Version::leer(valor).map_err(|e| format!("--version «{valor}»: {e}"))?);
            }
            "--objetivo" => {
                objetivo =
                    Some(Objetivo::desde_tripleta(valor).ok_or_else(|| {
                        format!("--objetivo «{valor}» no es una tripleta conocida")
                    })?);
            }
            _ => return Err(Fallo::Uso),
        }
    }
    let version = version.ok_or(Fallo::Uso)?;
    let objetivo = objetivo.or_else(Objetivo::actual).ok_or_else(|| {
        "esta máquina no es ninguno de los cinco objetivos publicados; indica --objetivo".to_owned()
    })?;
    println!("objetivo={}", objetivo.tripleta());
    println!("destino={}", objetivo.destino_vsix());
    println!("vsix={}", objetivo.vsix(&version).como_texto());
    println!("ejecutable={}", objetivo.artefacto(&version).como_texto());
    Ok(())
}
