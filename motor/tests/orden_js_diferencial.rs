//! Prueba DIFERENCIAL de `compat_js::orden_js` contra `Array.prototype.sort` de Node: la misma
//! permutación con comparadores coherentes (empates, estabilidad, tramos y galope) y, sobre todo,
//! con comparadores INCOHERENTES (claves `NaN`, infinitos y un comparador que no es un orden),
//! donde el resultado depende de qué pares compara el algoritmo.
//!
//! Oráculo CONGELADO: `tests/datos/orden_js_diferencial_node.json`, grabado el 2026-12-10 con
//! `congelar_llamadas.mjs` (Node 24) a partir de las entradas de esta misma prueba (semilla fija).
//! Ya no lanza `node`; tras borrarlo el JSON se mantiene como los vectores del instalador (D-369):
//! se edita a propósito revisando el diff. Plataforma: independiente.

mod comun;

const ORACULO: &str = "orden_js_diferencial_node.json";

use comun::congelado::evaluar_js;
use comun::Azar;
use engram_motor::compat_js::orden_js;
use engram_motor::json::{Objeto, Valor};

/// Clave de un elemento: número, `NaN` o infinito (en JSON: `null` y `"inf"`/`"-inf"`).
fn clave_json(x: f64) -> Valor {
    if x.is_nan() {
        Valor::Nulo
    } else if x.is_infinite() {
        Valor::Texto(if x > 0.0 { "inf" } else { "-inf" }.to_string())
    } else {
        Valor::Numero(x)
    }
}

/// Los comparadores, idénticos en los dos lados (índices `a`, `b` de la lista original).
fn comparar(modo: u32, k: &[f64], a: usize, b: usize) -> f64 {
    match modo {
        0 => k[b] - k[a],
        1 => k[a] - k[b],
        // Incoherente a propósito: no es antisimétrico ni transitivo.
        2 => ((a * 7919 + b * 104_729) % 11) as f64 - 5.0,
        // Bandas como el reordenado del recall: banda de `k` y, dentro, el índice al revés.
        _ => {
            let (ba, bb) = ((k[a] / 0.25).floor(), (k[b] / 0.25).floor());
            if ba != bb {
                bb - ba
            } else {
                b as f64 - a as f64
            }
        }
    }
}

const CUERPO: &str = "
    const k = caso.k.map((x) => x === null ? NaN : x === 'inf' ? Infinity : x === '-inf' ? -Infinity : x);
    const cmp = [
        (a, b) => k[b] - k[a],
        (a, b) => k[a] - k[b],
        (a, b) => ((a * 7919 + b * 104729) % 11) - 5,
        (a, b) => { const ba = Math.floor(k[a] / 0.25), bb = Math.floor(k[b] / 0.25); return ba !== bb ? bb - ba : b - a; },
    ][caso.modo];
    return k.map((_, i) => i).sort(cmp);
";

/// Claves al azar con la forma que se pida: pocas distintas (muchos empates), bloques ordenados
/// o invertidos (tramos largos y galope), reales sueltos, y `NaN`/infinitos salpicados.
fn claves(az: &mut Azar) -> Vec<f64> {
    let n = match az.hasta(10) {
        0 => az.hasta(3),
        1..=5 => az.hasta(80),
        6..=8 => 64 + az.hasta(600),
        _ => 600 + az.hasta(2500),
    };
    let forma = az.hasta(5);
    let bloque = 1 + az.hasta(200);
    let pct_nan = *az.elegir(&[0, 0, 1, 5, 30]);
    (0..n)
        .map(|i| {
            if az.chance(pct_nan) {
                return *az.elegir(&[f64::NAN, f64::NAN, f64::INFINITY, f64::NEG_INFINITY]);
            }
            match forma {
                0 => az.hasta(7) as f64,
                1 => ((i % bloque) as f64) + (i / bloque) as f64 * 0.001,
                2 => (bloque - i % bloque) as f64,
                3 => (az.siguiente() >> 11) as f64 / (1u64 << 53) as f64,
                _ => (i as f64) * if az.chance(90) { 1.0 } else { -1.0 },
            }
        })
        .collect()
}

#[test]
fn ordenacion_como_v8() {
    let mut az = Azar::new(0x0D_E2_5A_17);
    let casos: Vec<(u32, Vec<f64>)> = (0..1600).map(|i| (i % 4, claves(&mut az))).collect();
    let json = Valor::Lista(
        casos
            .iter()
            .map(|(modo, k)| {
                Valor::Objeto(Objeto::desde_pares(vec![
                    ("modo".to_string(), Valor::Numero(f64::from(*modo))),
                    (
                        "k".to_string(),
                        Valor::Lista(k.iter().map(|x| clave_json(*x)).collect()),
                    ),
                ]))
            })
            .collect(),
    );
    let node = evaluar_js(ORACULO, CUERPO, &json);
    let node = node.como_lista().unwrap();
    let mut distintos = 0;
    let mut con_nan = 0;
    for ((modo, k), esperado) in casos.iter().zip(node) {
        let esperado: Vec<usize> = esperado
            .como_lista()
            .unwrap()
            .iter()
            .map(|x| x.como_numero().unwrap() as usize)
            .collect();
        let indices: Vec<usize> = (0..k.len()).collect();
        let nuestro = orden_js(&indices, |a, b| comparar(*modo, k, *a, *b));
        if k.iter().any(|x| !x.is_finite()) {
            con_nan += 1;
        }
        if nuestro != esperado {
            distintos += 1;
            if distintos <= 3 {
                eprintln!("modo {modo}, n {}: distinto", k.len());
            }
        }
    }
    eprintln!(
        "casos {}, con no finitos {con_nan}, distintos {distintos}",
        casos.len()
    );
    assert_eq!(distintos, 0);
}
