//! Migra un fichero `memories.db` al esquema de Rust (migración 2, vectores propios) y cuenta lo
//! que hizo. Es el ejecutable de apoyo del paso 4 del almacén (especificación §10), con dos usos:
//!
//! - el generador de pruebas `tests/datos/gen_vec0.mjs` lo llama para obtener, de la
//!   implementación REAL, la base «migrada por Rust» sobre la que un Node 4.x vuelve a escribir
//!   (el ciclo Node 4.x → Rust → Node 4.x → Rust);
//! - la comprobación sobre una COPIA de datos de verdad, fuera de `cargo test`.
//!
//! Uso: `cargo run --example migrar_almacen -- <ruta/memories.db>`. Escribe en el fichero que se
//! le dé (y su carpeta `pre-5.0.0/`): se usa SIEMPRE sobre duplicados, nunca sobre el corpus
//! vivo. Solo imprime cifras (ningún texto del corpus).

use engram_motor::almacen::esquema::preparar;
use engram_motor::almacen::sqlite::{Conexion, ModoApertura, Sincronizacion};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

fn main() -> ExitCode {
    let Some(ruta) = std::env::args_os().nth(1).map(PathBuf::from) else {
        eprintln!("uso: migrar_almacen <ruta/memories.db>");
        return ExitCode::from(2);
    };
    let inicio = Instant::now();
    let resultado = Conexion::abrir(
        &ruta,
        ModoApertura::LecturaEscritura,
        Sincronizacion::Completa,
    )
    .and_then(|c| preparar(&c));
    match resultado {
        Ok(i) => {
            println!(
                "version {} -> {}, {} migraciones, total {} ms",
                i.version_inicial,
                i.version_final,
                i.migraciones.len(),
                inicio.elapsed().as_millis()
            );
            for (n, nombre, m) in &i.migraciones {
                println!(
                    "migracion {n} «{nombre}»: filas tocadas {}",
                    m.filas_tocadas
                );
                if let Some(v) = &m.vectores {
                    for e in &v.espacios {
                        println!(
                            "  {}: declarada {}, leidos {}, copiados {}, huerfanos {}, no embebibles {}, invalidos {}, omitido {:?}",
                            e.espacio.etiqueta(), e.declarada, e.leidos, e.copiados, e.huerfanos,
                            e.no_embebibles, e.invalidos, e.omitido
                        );
                    }
                    println!(
                        "  vec0 retiradas {}, sombras retiradas {}, perfil incompatible {:?}",
                        v.vec0_retiradas, v.sombras_retiradas, v.perfil_incompatible
                    );
                    println!("  arreglos {:?}", v.arreglos);
                }
            }
            if let Some(c) = &i.copia_previa {
                println!(
                    "copia previa: {} bytes, origen {} bytes, {} ms",
                    c.bytes, c.bytes_origen, c.milisegundos
                );
            }
            if let Some(c) = &i.cierre {
                println!(
                    "cierre: {} bytes tras VACUUM, claves ajenas violadas {}, huella de entidades igual {}, avisos {:?}, {} ms",
                    c.bytes_despues, c.claves_ajenas_violadas, c.huella_entidades_igual, c.avisos, c.milisegundos
                );
            }
            if let Some(a) = &i.absorcion {
                for e in &a.espacios {
                    println!(
                        "absorcion {}: leidos {}, copiados {}, huerfanos {}",
                        e.espacio.etiqueta(),
                        e.leidos,
                        e.copiados,
                        e.huerfanos
                    );
                }
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
