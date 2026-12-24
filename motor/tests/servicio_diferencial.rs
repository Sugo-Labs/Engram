#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]

//! Prueba DIFERENCIAL del informe de `status` contra Node: `formatearBytes` y `formatearUptime`.
//!
//! Oráculo CONGELADO: `tests/datos/servicio_diferencial_node.json`. No lanza `node`; se mantiene como
//! los vectores del instalador: se edita a propósito revisando el diff.

// Solo Windows: el oráculo lo grabó Node en Windows.
#![cfg(windows)]

mod comun;

use comun::congelado::{entrada_marcada, salida, Arg};
use engram_motor::formato::formatear_bytes;
use engram_motor::json::{leer, objeto, Valor};
use engram_motor::servicio::informe::formatear_uptime;

fn t(s: &str) -> Valor {
    Valor::Texto(s.to_string())
}

fn n(x: f64) -> Valor {
    Valor::Numero(x)
}

/// Oráculo congelado de esta prueba.
const ORACULO: &str = "servicio_diferencial_node.json";

/// Guion con que se grabó: carga `servicio_oraculo.mjs` del repositorio (primer argumento) sobre el
/// fichero de casos (segundo). El hueco que se abre en `argv` le deja los argumentos donde los lee el
/// oráculo, que se escribió para lanzarse como fichero y no con `-e`. Es parte de la CLAVE de lo
/// congelado: si cambia, hay que regrabar.
const GUION: &str = "process.argv.splice(1, 0, '');\n\
import(require('url').pathToFileURL(require('path').join(process.argv[2], 'motor', 'tests', 'datos', 'servicio_oraculo.mjs')).href);";

/// Lo que respondió Node a `casos` (un resultado por caso).
fn oraculo(casos: Vec<Valor>) -> Vec<Valor> {
    let entrada = entrada_marcada(&Valor::Lista(casos), None);
    let args = [Arg::Raiz, Arg::Fichero(&entrada)];
    leer(&salida(ORACULO, GUION, &args))
        .unwrap()
        .como_lista()
        .unwrap()
        .to_vec()
}

fn campo<'a>(v: &'a Valor, nombre: &str) -> &'a Valor {
    v.campo(nombre)
        .unwrap_or_else(|| panic!("falta `{nombre}` en {v:?}"))
}

#[test]
fn formatear_bytes_y_uptime_coinciden_con_node() {
    let bytes = [
        0.0,
        1.0,
        812.0,
        999.0,
        1000.0,
        1049.0,
        1050.0,
        1234.0,
        17_400.0,
        17_450.0,
        999_949.0,
        999_950.0,
        999_999.0,
        1_000_000.0,
        5_000_000.0,
        12_345_678.0,
        999_999_999.0,
        1e9,
        1.5e12,
        1e15,
        7e18,
        -1.0,
    ];
    let uptimes: Vec<Valor> = vec![
        n(0.0),
        n(999.0),
        n(1000.0),
        n(45_000.0),
        n(59_999.0),
        n(60_000.0),
        n(125_000.0),
        n(3_599_999.0),
        n(3_600_000.0),
        n(3_660_000.0),
        n(86_399_000.0),
        n(86_400_000.0),
        n(90_061_000.0),
        n(1e12),
        n(1e20),
        n(-5.0),
        n(1500.7),
        t("x"),
        Valor::Nulo,
        Valor::Booleano(true),
    ];
    let c = objeto([
        ("tipo", t("formato")),
        ("bytes", Valor::Lista(bytes.iter().map(|b| n(*b)).collect())),
        ("uptime", Valor::Lista(uptimes.clone())),
    ]);
    let r = oraculo(vec![c]);
    let node_bytes = campo(&r[0], "bytes").como_lista().unwrap();
    for (b, esperado) in bytes.iter().zip(node_bytes) {
        assert_eq!(
            formatear_bytes(*b),
            esperado.como_texto().unwrap(),
            "bytes {b}"
        );
    }
    let node_uptime = campo(&r[0], "uptime").como_lista().unwrap();
    for (u, esperado) in uptimes.iter().zip(node_uptime) {
        assert_eq!(
            formatear_uptime(Some(u)),
            esperado.como_texto().unwrap(),
            "uptime {u:?}"
        );
    }
}
