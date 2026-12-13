//! Compara los vecinos del índice de vectores propio contra los de sqlite-vec desde Node sobre un
//! DUPLICADO del corpus real, y mide carga y búsqueda. Es la comprobación sobre datos de verdad
//! del paso 5 del almacén (especificación §10), fuera de `cargo test`.
//!
//! Uso (siempre sobre un duplicado, nunca sobre el corpus vivo; solo imprime cifras):
//!
//! ```text
//! node motor/tests/datos/vecinos_real.mjs <duplicado/memories.db> <referencia.json>
//! cargo run --release --example comparar_vecinos -- <duplicado/memories.db> <referencia.json>
//! ```
//!
//! Hace dos pasadas sobre el mismo fichero: (1) SIN migrar, en solo lectura, cargando los
//! vectores desde las `vec0` con el decodificador de la migración; (2) tras migrar el duplicado
//! (la migración escribe en él y crea su carpeta `pre-5.0.0/`), cargando desde las tablas nuevas.
//! En cada una: tiempo de carga, memoria del índice, y para las 100 consultas del estudio y
//! k = 10, 50 y 2.000, cuántas coinciden con sqlite-vec en ids, orden y distancias al bit, y los
//! tiempos de búsqueda (mejor de 7 pasadas por consulta, como el estudio; mínimo, mediana, p95).

use engram_motor::almacen::{Almacen, Espacio, IdMemoria, ModoAlmacen, Opciones, Vecino};
use engram_motor::json::{self, Valor};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

const PASADAS: usize = 7;

/// Referencia de Node para una consulta y un `k`: pares `(id, bits de la distancia)`.
fn pares(v: &Valor, k: usize) -> Vec<(i64, u32)> {
    let plano: Vec<f64> = v
        .campo(&k.to_string())
        .and_then(Valor::como_lista)
        .map(|l| l.iter().filter_map(Valor::como_numero).collect())
        .unwrap_or_default();
    plano
        .chunks(2)
        .map(|p| (p[0] as i64, p[1] as u32))
        .collect()
}

fn percentil(ordenados: &[f64], p: f64) -> f64 {
    ordenados[((ordenados.len() as f64 - 1.0) * p).round() as usize]
}

fn resumen(mut ms: Vec<f64>) -> String {
    ms.sort_by(f64::total_cmp);
    format!(
        "min {:.3} ms, mediana {:.3} ms, p95 {:.3} ms",
        ms[0],
        percentil(&ms, 0.5),
        percentil(&ms, 0.95)
    )
}

/// Una pasada completa: abre, carga, compara y mide.
fn pasada(nombre: &str, ruta: &PathBuf, referencia: &Valor) -> Result<(), String> {
    let opciones = Opciones {
        modo: ModoAlmacen::SoloLectura,
        ..Opciones::nuevas(ruta)
    };
    // Carga: 5 aperturas (la primera calienta la caché del sistema), se cuentan todas.
    let mut cargas = Vec::new();
    let mut ultimo = None;
    for _ in 0..5 {
        let inicio = Instant::now();
        let (a, informe) = Almacen::abrir(opciones.clone()).map_err(|e| e.to_string())?;
        cargas.push(inicio.elapsed().as_secs_f64() * 1000.0);
        ultimo = Some((a, informe));
    }
    let (almacen, informe) = ultimo.ok_or("sin apertura")?;
    println!("== {nombre} ==");
    println!(
        "origen {:?}; trigger: cargados {}, ajenos {}, malformados {}; lesson: cargados {}, ajenos {}, malformados {}",
        informe.indice.origen,
        informe.indice.trigger.cargados,
        informe.indice.trigger.ajenos,
        informe.indice.trigger.malformados,
        informe.indice.lesson.cargados,
        informe.indice.lesson.ajenos,
        informe.indice.lesson.malformados
    );
    println!(
        "apertura completa (5 veces): {}; carga del índice de la última: {} ms; memoria del índice: {:.1} MiB",
        resumen(cargas),
        informe.indice.milisegundos,
        almacen.indice().bytes() as f64 / (1024.0 * 1024.0)
    );

    let consultas = referencia
        .campo("consultas")
        .and_then(Valor::como_lista)
        .ok_or("referencia sin consultas")?;
    for k in [10_usize, 50, 2000] {
        let (mut iguales, mut mismos_bits, mut iguales_sin_empates, mut solo_frontera) =
            (0, 0, 0, 0);
        let mut tiempos = Vec::new();
        for c in consultas {
            let id = c
                .campo("id")
                .and_then(Valor::como_numero)
                .ok_or("sin id")
                .and_then(|n| IdMemoria::desde_js(n).map_err(|_| "id no válido"))?;
            let consulta = almacen
                .indice()
                .vector(Espacio::Trigger, id, &[])
                .ok_or_else(|| format!("el id {id} no tiene vector"))?;
            let mut mejor = f64::INFINITY;
            let mut vecinos: Vec<Vecino> = Vec::new();
            for _ in 0..PASADAS {
                let inicio = Instant::now();
                vecinos = almacen
                    .indice()
                    .vecinos(Espacio::Trigger, &consulta, k, None, &[])
                    .map_err(|e| e.to_string())?;
                mejor = mejor.min(inicio.elapsed().as_secs_f64() * 1000.0);
            }
            tiempos.push(mejor);
            let nuestros: Vec<(i64, u32)> = vecinos
                .iter()
                .map(|v| (v.id.valor(), v.distancia.to_bits()))
                .collect();
            let mut node = pares(c, k);
            if nuestros == node {
                iguales += 1;
            }
            let bits_n: Vec<u32> = nuestros.iter().map(|p| p.1).collect();
            let bits_r: Vec<u32> = node.iter().map(|p| p.1).collect();
            if bits_n == bits_r {
                mismos_bits += 1;
            }
            // Tras normalizar los empates exactos (DA-1: por id ascendente), que es el único
            // orden que sqlite-vec no fija.
            node.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0)));
            if nuestros == node {
                iguales_sin_empates += 1;
            } else if bits_n == bits_r {
                // Mismas distancias pero algún id distinto: es aceptable (DA-1) solo si lo que
                // difiere está en el ÚLTIMO grupo de distancia igual, el que `k` corta por la
                // mitad (sqlite-vec se queda con los de otros huecos).
                let ultima = bits_n.last().copied();
                let fuera_de_frontera = nuestros
                    .iter()
                    .zip(&node)
                    .any(|(a, b)| a.0 != b.0 && Some(a.1) != ultima);
                if !fuera_de_frontera {
                    solo_frontera += 1;
                }
            }
        }
        println!(
            "k={k}: {} consultas; ids, orden y bits idénticos {iguales}; secuencia de bits idéntica {mismos_bits}; idénticos tras ordenar empates por id {iguales_sin_empates}; distintos SOLO en el empate cortado por k {solo_frontera}; búsqueda {}",
            consultas.len(),
            resumen(tiempos)
        );
    }
    Ok(())
}

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let (Some(ruta), Some(referencia)) = (args.next().map(PathBuf::from), args.next()) else {
        eprintln!("uso: comparar_vecinos <duplicado/memories.db> <referencia.json>");
        return ExitCode::from(2);
    };
    let referencia = match std::fs::read_to_string(&referencia)
        .map_err(|e| e.to_string())
        .and_then(|t| json::leer(&t).map_err(|e| e.to_string()))
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("referencia ilegible: {e}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(e) = pasada("sin migrar (vec0, solo lectura)", &ruta, &referencia) {
        eprintln!("error: {e}");
        return ExitCode::FAILURE;
    }
    // Migrar el duplicado: la apertura en modo mantenimiento hace la copia previa, migra y carga.
    let inicio = Instant::now();
    let migracion = Almacen::abrir(Opciones {
        modo: ModoAlmacen::Mantenimiento,
        ..Opciones::nuevas(&ruta)
    });
    match migracion {
        Ok((_, informe)) => println!(
            "migración del duplicado: {} ms (abrir completo); vectores cargados trigger {}, lesson {}",
            inicio.elapsed().as_millis(),
            informe.indice.trigger.cargados,
            informe.indice.lesson.cargados
        ),
        Err(e) => {
            eprintln!("error al migrar: {e}");
            return ExitCode::FAILURE;
        }
    }
    if let Err(e) = pasada("tras migrar (tablas, solo lectura)", &ruta, &referencia) {
        eprintln!("error: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
