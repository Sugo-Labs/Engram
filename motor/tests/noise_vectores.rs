#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Vectores PÚBLICOS de `Noise_XX_25519_ChaChaPoly_SHA256` (cacophony y snow, sin PSK) contra
//! `cifra::noise`. Procedencia y licencias en el propio `tests/datos/noise_xx_vectores.json`.
//!
//! Cada vector fija las cuatro claves y el prólogo; se reproduce cada byte de los tres mensajes
//! del apretón con sus cargas, el `h` final (si el vector lo trae; los dos extremos lo comparten
//! siempre) y los mensajes de transporte, que alternan iniciador y respondedor como los del
//! apretón.

use engram_motor::cifra::{
    hex_codificar, hex_decodificar, ApretonXX, ClavePrivadaX25519, RolNoise,
};
use engram_motor::json::{leer, Valor};
use std::path::Path;

fn texto<'a>(v: &'a Valor, campo: &str) -> &'a str {
    v.campo(campo)
        .and_then(Valor::como_texto)
        .unwrap_or_else(|| panic!("falta el campo {campo}"))
}

fn bytes(v: &Valor, campo: &str) -> Vec<u8> {
    hex_decodificar(texto(v, campo)).unwrap()
}

fn privada(v: &Valor, campo: &str) -> ClavePrivadaX25519 {
    ClavePrivadaX25519::desde_bytes(bytes(v, campo).try_into().unwrap())
}

#[test]
fn vectores_publicos_de_noise_xx() {
    let ruta = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/datos/noise_xx_vectores.json");
    let documento = leer(&std::fs::read_to_string(&ruta).unwrap()).unwrap();
    let vectores = documento
        .campo("vectores")
        .and_then(Valor::como_lista)
        .unwrap();
    let mut fuentes = Vec::new();
    for v in vectores {
        let fuente = texto(v, "fuente");
        assert_eq!(
            texto(v, "protocol_name"),
            "Noise_XX_25519_ChaChaPoly_SHA256"
        );
        let mut ini = ApretonXX::nuevo(
            RolNoise::Iniciador,
            &bytes(v, "init_prologue"),
            privada(v, "init_static"),
            privada(v, "init_ephemeral"),
        );
        let mut resp = ApretonXX::nuevo(
            RolNoise::Respondedor,
            &bytes(v, "resp_prologue"),
            privada(v, "resp_static"),
            privada(v, "resp_ephemeral"),
        );
        let mensajes = v.campo("messages").and_then(Valor::como_lista).unwrap();
        assert!(mensajes.len() >= 4, "{fuente}: sin transporte");
        let (apreton, transporte) = mensajes.split_at(3);

        for (i, m) in apreton.iter().enumerate() {
            let carga = bytes(m, "payload");
            let (emisor, receptor) = if i % 2 == 0 {
                (&mut ini, &mut resp)
            } else {
                (&mut resp, &mut ini)
            };
            let cifrado = emisor.escribir(|_| carga.clone()).unwrap();
            assert_eq!(
                hex_codificar(&cifrado),
                texto(m, "ciphertext"),
                "{fuente}: mensaje {i}"
            );
            assert_eq!(
                receptor.leer(&cifrado).unwrap().carga,
                carga,
                "{fuente}: {i}"
            );
        }

        let (mut canal_i, h_i) = ini.terminar().unwrap();
        let (mut canal_r, h_r) = resp.terminar().unwrap();
        assert_eq!(h_i, h_r, "{fuente}: h final");
        if let Some(h) = v.campo("handshake_hash").and_then(Valor::como_texto) {
            assert_eq!(hex_codificar(&h_i), h, "{fuente}: h final");
        }

        for (j, m) in transporte.iter().enumerate() {
            let i = j + 3;
            let carga = bytes(m, "payload");
            let (emisor, receptor) = if i % 2 == 0 {
                (&mut canal_i, &mut canal_r)
            } else {
                (&mut canal_r, &mut canal_i)
            };
            let cifrado = emisor.cifrar(&carga).unwrap();
            assert_eq!(
                hex_codificar(&cifrado),
                texto(m, "ciphertext"),
                "{fuente}: mensaje {i}"
            );
            assert_eq!(
                receptor.descifrar(&cifrado).unwrap(),
                carga,
                "{fuente}: {i}"
            );
        }
        fuentes.push(format!("{fuente} ({} mensajes)", mensajes.len()));
    }
    eprintln!(
        "{} vectores públicos de Noise XX reproducidos: {}",
        fuentes.len(),
        fuentes.join(", ")
    );
    assert_eq!(fuentes.len(), 2);
}
