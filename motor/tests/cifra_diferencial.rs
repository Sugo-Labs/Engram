//! Prueba DIFERENCIAL de `cifra` contra `node:crypto`: 500 entradas al azar (semilla
//! fija, con las longitudes de frontera del relleno y claves mayores que el bloque),
//! `sha256` y `hmac_sha256` iguales.
//!
//! Oráculo CONGELADO: `tests/datos/cifra_diferencial_node.json`, grabado el 2026-12-10 con
//! `congelar_llamadas.mjs` (Node 24) a partir de las entradas de esta misma prueba (semilla fija). Ya no
//! lanza `node`; tras borrarlo el JSON se mantiene como los vectores del instalador (D-369): se edita a
//! propósito revisando el diff. Plataforma: independiente.

mod comun;

use comun::congelado::{salida, Arg};
use comun::Azar;
use engram_motor::cifra::{hex_codificar, hmac_sha256, sha256};

#[test]
fn quinientas_entradas_sha256_y_hmac_iguales_a_node() {
    let mut r = Azar::new(0x5EED_0004);
    let fronteras = [0usize, 1, 55, 56, 57, 63, 64, 65, 119, 120, 127, 128, 129];
    let mut casos: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    for i in 0..500 {
        let largo_msg = if i < fronteras.len() {
            fronteras[i]
        } else {
            r.hasta(400)
        };
        let largo_clave = match i % 5 {
            0 => 0,
            1 => 64,
            2 => 65 + r.hasta(100),
            _ => r.hasta(64),
        };
        casos.push((r.bytes(largo_clave), r.bytes(largo_msg)));
    }
    let lineas: Vec<String> = casos
        .iter()
        .map(|(k, m)| format!("{}:{}", hex_codificar(k), hex_codificar(m)))
        .collect();
    let entrada = lineas.join("\n");
    let guion = r#"
const fs = require('fs'); const c = require('node:crypto');
const out = fs.readFileSync(process.argv[1], 'utf8').split('\n').map(l => {
  const [k, m] = l.split(':').map(h => Buffer.from(h, 'hex'));
  return c.createHash('sha256').update(m).digest('hex') + ':' + c.createHmac('sha256', k).update(m).digest('hex');
});
process.stdout.write(out.join('\n'));
"#;
    let de_node = salida(
        "cifra_diferencial_node.json",
        guion,
        &[Arg::Fichero(&entrada)],
    );
    let esperados: Vec<&str> = de_node.split('\n').collect();
    assert_eq!(esperados.len(), casos.len());
    for (i, ((clave, msg), esperado)) in casos.iter().zip(esperados).enumerate() {
        let propio = format!(
            "{}:{}",
            hex_codificar(&sha256(msg)),
            hex_codificar(&hmac_sha256(clave, msg))
        );
        assert_eq!(
            propio,
            esperado,
            "caso {i} (clave {} B, mensaje {} B)",
            clave.len(),
            msg.len()
        );
    }
}
