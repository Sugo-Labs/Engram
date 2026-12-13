#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Prueba de PARIDAD del logaritmo adoptado de fdlibm (`ln_como_js`) contra `Math.log` de Node:
//! cada caso de `tests/datos/fdlibm_log_node.json` (lo genera `gen_fdlibm_log.mjs`) trae la
//! entrada y la salida de V8 como los 64 bits del `f64`. Se exige IGUALDAD DE BITS en el 100 % de
//! los casos, sin tolerancia alguna; solo los `NaN` se comparan como `NaN` (V8 devuelve un `NaN`
//! señalizante y Rust uno silencioso: son el mismo valor para JavaScript).
//!
//! Como contraste, también cuenta cuántas entradas difieren con el `ln_f64` propio del motor (la
//! razón de adoptar el de fdlibm); no es una condición, solo deja constancia en la salida.
//!
//! Puente temporal (ver `MIGRACION.md`): al salir Node el JSON queda como vector congelado.

use engram_motor::inferencia::matematicas::{ln_como_js, ln_f64};
use engram_motor::json::{leer, Valor};
use std::path::Path;

fn bits(hex: &str) -> u64 {
    u64::from_str_radix(hex, 16).unwrap()
}

#[test]
fn el_logaritmo_adoptado_da_los_mismos_bits_que_math_log_de_node() {
    let ruta = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/datos/fdlibm_log_node.json");
    let texto = std::fs::read_to_string(&ruta).unwrap_or_else(|e| {
        panic!(
            "falta {} (node motor/tests/datos/gen_fdlibm_log.mjs): {e}",
            ruta.display()
        )
    });
    let raiz = leer(&texto).unwrap();
    let casos = raiz.campo("casos").and_then(Valor::como_lista).unwrap();
    assert!(
        casos.len() >= 5000,
        "la referencia es demasiado pequeña: {}",
        casos.len()
    );

    let (mut distintos, mut distintos_propio) = (Vec::new(), 0_usize);
    for caso in casos {
        let par = caso.como_lista().unwrap();
        let entrada = f64::from_bits(bits(par[0].como_texto().unwrap()));
        let esperado = f64::from_bits(bits(par[1].como_texto().unwrap()));
        let obtenido = ln_como_js(entrada);
        let igual = if esperado.is_nan() {
            obtenido.is_nan()
        } else {
            obtenido.to_bits() == esperado.to_bits()
        };
        if !igual {
            distintos.push(format!(
                "ln({:016x}) Node {:016x}, Rust {:016x}",
                entrada.to_bits(),
                esperado.to_bits(),
                obtenido.to_bits()
            ));
        }
        let propio = ln_f64(entrada);
        if !(esperado.is_nan() && propio.is_nan()) && propio.to_bits() != esperado.to_bits() {
            distintos_propio += 1;
        }
    }
    eprintln!(
        "fdlibm adoptado: {}/{} idénticos al bit; el ln_f64 propio diferiría en {distintos_propio}",
        casos.len() - distintos.len(),
        casos.len()
    );
    assert!(
        distintos.is_empty(),
        "{} diferencias, la primera: {:?}",
        distintos.len(),
        &distintos[..distintos.len().min(10)]
    );
}
