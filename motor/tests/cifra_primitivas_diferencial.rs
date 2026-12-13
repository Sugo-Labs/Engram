#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Prueba DIFERENCIAL de las primitivas de `motor::cifra` contra `node:crypto` (OpenSSL), el
//! verificador que usan hoy el bróker y los nodos 4.x. Puente temporal (etapa 5).
//!
//! Patrón de la casa: un generador `.mjs` de semilla fija en `tests/datos/` guarda los casos y el
//! veredicto de Node en un JSON confirmado en git, y aquí se recorren. Todo sintético.

use engram_motor::cifra::{
    hex_codificar, hex_decodificar, hkdf_sha256, leer_reclamaciones_sin_verificar, sha512,
    verificar_jwt, ClaveChaCha20Poly1305, ClavePrivadaEd25519, ClavePrivadaX25519,
    ClavePublicaEd25519, ClavePublicaX25519, FirmaEd25519, Jwks, Sha512,
};
use engram_motor::error::ErrorJwt;
use engram_motor::json::{escribir, leer, Valor};
use std::collections::BTreeMap;
use std::path::Path;

fn referencia(nombre: &str) -> Valor {
    let ruta = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/datos")
        .join(nombre);
    let texto = std::fs::read_to_string(&ruta)
        .unwrap_or_else(|e| panic!("falta {} (ver su generador gen_*.mjs): {e}", ruta.display()));
    leer(&texto).unwrap()
}

fn casos<'a>(r: &'a Valor, seccion: &str) -> &'a [Valor] {
    r.campo(seccion).and_then(Valor::como_lista).unwrap()
}

fn texto<'a>(v: &'a Valor, campo: &str) -> &'a str {
    v.campo(campo)
        .and_then(Valor::como_texto)
        .unwrap_or_else(|| panic!("falta el campo {campo} en {v:?}"))
}

fn bytes(v: &Valor, campo: &str) -> Vec<u8> {
    hex_decodificar(texto(v, campo)).unwrap()
}

fn fijo<const N: usize>(v: &Valor, campo: &str) -> [u8; N] {
    bytes(v, campo).try_into().unwrap()
}

fn booleano(v: &Valor, campo: &str) -> bool {
    v.campo(campo).and_then(Valor::como_booleano).unwrap()
}

/// Cuenta aceptados y rechazados por categoría, para el informe de la prueba.
fn resumen(cuentas: &BTreeMap<String, (usize, usize)>) -> String {
    cuentas
        .iter()
        .map(|(c, (si, no))| format!("{c}: {si} aceptadas / {no} rechazadas"))
        .collect::<Vec<_>>()
        .join("; ")
}

#[test]
fn sha512_igual_a_node() {
    let r = referencia("cifra_sha512_node.json");
    let lista = casos(&r, "sha512");
    for (i, c) in lista.iter().enumerate() {
        let m = bytes(c, "m");
        assert_eq!(hex_codificar(&sha512(&m)), texto(c, "h"), "caso {i}");
        // La interfaz incremental, partida por la mitad, da lo mismo.
        let mut h = Sha512::new();
        let (a, b) = m.split_at(m.len() / 2);
        h.actualizar(a);
        h.actualizar(b);
        assert_eq!(hex_codificar(&h.finalizar()), texto(c, "h"), "caso {i}");
    }
    eprintln!("{} resúmenes SHA-512 iguales a Node", lista.len());
    assert!(lista.len() >= 400);
}

#[test]
fn ed25519_firma_igual_que_node() {
    let r = referencia("cifra_ed25519_node.json");
    let lista = casos(&r, "firmas");
    for (i, c) in lista.iter().enumerate() {
        let clave = ClavePrivadaEd25519::desde_semilla(fijo(c, "semilla"));
        assert_eq!(
            hex_codificar(clave.publica().bytes()),
            texto(c, "publica"),
            "caso {i}"
        );
        let m = bytes(c, "m");
        let firma = clave.firmar(&m);
        assert_eq!(hex_codificar(firma.bytes()), texto(c, "firma"), "caso {i}");
        assert_eq!(clave.publica().verificar(&m, &firma), Ok(()), "caso {i}");
    }
    eprintln!("{} firmas Ed25519 idénticas a las de Node", lista.len());
    assert!(lista.len() >= 300);
}

#[test]
fn ed25519_acepta_y_rechaza_lo_mismo_que_node() {
    let r = referencia("cifra_ed25519_node.json");
    let lista = casos(&r, "verificaciones");
    let mut cuentas: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for (i, c) in lista.iter().enumerate() {
        let clave = ClavePublicaEd25519::desde_bytes(fijo(c, "publica"));
        let propio = FirmaEd25519::desde_slice(&bytes(c, "firma"))
            .and_then(|f| clave.verificar(&bytes(c, "m"), &f));
        let node = booleano(c, "ok");
        assert_eq!(
            propio.is_ok(),
            node,
            "caso {i} ({}): {propio:?}",
            texto(c, "cat")
        );
        let cuenta = cuentas.entry(texto(c, "cat").to_string()).or_default();
        if node {
            cuenta.0 += 1;
        } else {
            cuenta.1 += 1;
        }
    }
    eprintln!(
        "{} veredictos Ed25519 iguales a Node: {}",
        lista.len(),
        resumen(&cuentas)
    );
    assert!(lista.len() >= 1000);
}

#[test]
fn x25519_igual_que_node() {
    let r = referencia("cifra_x25519_node.json");
    let publicas = casos(&r, "publicas");
    for (i, c) in publicas.iter().enumerate() {
        let k = ClavePrivadaX25519::desde_bytes(fijo(c, "k"));
        assert_eq!(
            hex_codificar(k.publica().bytes()),
            texto(c, "publica"),
            "pública {i}"
        );
    }
    let acuerdos = casos(&r, "acuerdos");
    let mut cuentas: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for (i, c) in acuerdos.iter().enumerate() {
        let k = ClavePrivadaX25519::desde_bytes(fijo(c, "k"));
        let propio = k
            .acordar(&ClavePublicaX25519::desde_bytes(fijo(c, "u")))
            .map(|s| hex_codificar(s.exponer()));
        let node = c.campo("s").and_then(Valor::como_texto);
        assert_eq!(
            propio.as_deref().ok(),
            node,
            "acuerdo {i} ({})",
            texto(c, "cat")
        );
        let cuenta = cuentas.entry(texto(c, "cat").to_string()).or_default();
        if node.is_some() {
            cuenta.0 += 1;
        } else {
            cuenta.1 += 1;
        }
    }
    eprintln!(
        "{} públicas y {} acuerdos X25519 iguales a Node: {}",
        publicas.len(),
        acuerdos.len(),
        resumen(&cuentas)
    );
    assert!(acuerdos.len() >= 500);
}

#[test]
fn hkdf_igual_que_node() {
    let r = referencia("cifra_aead_node.json");
    let lista = casos(&r, "hkdf");
    for (i, c) in lista.iter().enumerate() {
        let n = c.campo("n").and_then(Valor::como_numero).unwrap() as usize;
        let mut salida = vec![0u8; n];
        let propio = hkdf_sha256(
            &bytes(c, "sal"),
            &bytes(c, "material"),
            &bytes(c, "info"),
            &mut salida,
        )
        .map(|()| hex_codificar(&salida));
        let node = c.campo("salida").and_then(Valor::como_texto);
        assert_eq!(propio.as_deref().ok(), node, "caso {i} (n = {n})");
    }
    eprintln!("{} derivaciones HKDF-SHA-256 iguales a Node", lista.len());
    assert!(lista.len() >= 300);
}

#[test]
fn chacha20poly1305_igual_que_node() {
    let r = referencia("cifra_aead_node.json");
    let lista = casos(&r, "aead");
    for (i, c) in lista.iter().enumerate() {
        let k = ClaveChaCha20Poly1305::desde_bytes(fijo(c, "k"));
        let nonce: [u8; 12] = fijo(c, "nonce");
        let cifrado = k
            .cifrar(&nonce, &bytes(c, "aad"), &bytes(c, "texto"))
            .unwrap();
        assert_eq!(hex_codificar(&cifrado), texto(c, "cifrado"), "caso {i}");
        assert_eq!(
            k.descifrar(&nonce, &bytes(c, "aad"), &cifrado).unwrap(),
            bytes(c, "texto"),
            "caso {i}"
        );
    }
    let alterados = casos(&r, "alterados");
    let mut cuentas: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for (i, c) in alterados.iter().enumerate() {
        let k = ClaveChaCha20Poly1305::desde_bytes(fijo(c, "k"));
        let propio = k
            .descifrar(&fijo(c, "nonce"), &bytes(c, "aad"), &bytes(c, "cifrado"))
            .map(|t| hex_codificar(&t));
        let node = c.campo("texto").and_then(Valor::como_texto);
        assert_eq!(
            propio.as_deref().ok(),
            node,
            "alterado {i} ({})",
            texto(c, "cat")
        );
        let cuenta = cuentas.entry(texto(c, "cat").to_string()).or_default();
        if node.is_some() {
            cuenta.0 += 1;
        } else {
            cuenta.1 += 1;
        }
    }
    eprintln!(
        "{} cifrados y {} veredictos ChaCha20-Poly1305 iguales a Node: {}",
        lista.len(),
        alterados.len(),
        resumen(&cuentas)
    );
    assert!(lista.len() >= 300);
}

/// Categorías donde OpenSSL acepta una forma NO canónica y Rust la rechaza a propósito (lector
/// estricto de `cifra::claves`, divergencia anotada en MIGRACION.md): ahí solo se exige que Rust
/// rechace.
const CLAVES_MAS_ESTRICTO: [&str; 8] = [
    "sin_salto_final",
    "crlf",
    "texto_alrededor",
    "linea_partida",
    "der_con_byte_de_mas",
    "byte_de_mas",
    "bit_en_prefijo",
    "pkcs8_v2",
];

#[test]
fn claves_der_y_pem_como_node() {
    let r = referencia("cifra_claves_node.json");
    let exportadas = casos(&r, "exportadas");
    for (i, c) in exportadas.iter().enumerate() {
        let privada = ClavePrivadaEd25519::desde_semilla(fijo(c, "semilla"));
        let publica = privada.publica();
        assert_eq!(
            hex_codificar(&publica.a_der()),
            texto(c, "spki_der"),
            "caso {i}"
        );
        assert_eq!(publica.a_pem(), texto(c, "spki_pem"), "caso {i}");
        assert_eq!(
            hex_codificar(privada.a_der().bytes()),
            texto(c, "pkcs8_der"),
            "caso {i}"
        );
        assert_eq!(
            privada.a_pem().como_texto(),
            Some(texto(c, "pkcs8_pem")),
            "caso {i}"
        );
    }
    let lecturas = casos(&r, "lecturas");
    let mut cuentas: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut divergencias = 0usize;
    for (i, c) in lecturas.iter().enumerate() {
        let cat = texto(c, "cat");
        let entrada = texto(c, "entrada");
        let es_pem = texto(c, "formato") == "pem";
        let propio = match (texto(c, "clase"), es_pem) {
            ("publica", true) => ClavePublicaEd25519::desde_pem(entrada).map(|k| *k.bytes()),
            ("publica", false) => {
                ClavePublicaEd25519::desde_der(&hex_decodificar(entrada).unwrap())
                    .map(|k| *k.bytes())
            }
            ("privada", true) => {
                ClavePrivadaEd25519::desde_pem(entrada).map(|k| *k.publica().bytes())
            }
            _ => ClavePrivadaEd25519::desde_der(&hex_decodificar(entrada).unwrap())
                .map(|k| *k.publica().bytes()),
        }
        .map(|b| hex_codificar(&b));
        let node = c.campo("node").and_then(Valor::como_texto);
        match (propio.as_deref(), node) {
            (Ok(p), Some(n)) => assert_eq!(p, n, "lectura {i} ({cat})"),
            (Ok(p), None) => panic!("lectura {i} ({cat}): Rust acepta {p} y Node rechaza"),
            (Err(_), Some(_)) => {
                assert!(
                    CLAVES_MAS_ESTRICTO.contains(&cat),
                    "lectura {i} ({cat}): Rust rechaza ({propio:?}) lo que Node acepta"
                );
                divergencias += 1;
            }
            (Err(_), None) => {}
        }
        if cat == "canonico" {
            assert!(
                propio.is_ok(),
                "lectura {i}: la forma canónica tiene que leerse"
            );
        }
        let clave = format!("{}/{}/{cat}", texto(c, "clase"), texto(c, "formato"));
        let cuenta = cuentas.entry(clave).or_default();
        if propio.is_ok() {
            cuenta.0 += 1;
        } else {
            cuenta.1 += 1;
        }
    }
    eprintln!(
        "{} claves exportadas idénticas y {} lecturas coherentes con Node ({} rechazos más estrictos que OpenSSL); Rust: {}",
        exportadas.len(),
        lecturas.len(),
        divergencias,
        resumen(&cuentas)
    );
    assert!(lecturas.len() >= 1000);
}

/// Categorías del JWT en las que Rust es más estricto que `jose` A PROPÓSITO (ver
/// `motor::cifra::jwt` y MIGRACION.md): ahí `jose` acepta y Rust tiene que rechazar.
const JWT_MAS_ESTRICTO: [&str; 13] = [
    "sin_kid_una_clave",
    "crit_b64_true",
    "cabecera_con_relleno",
    "reclamaciones_con_relleno",
    "firma_con_relleno",
    "firma_bits_sobrantes",
    "firma_con_espacio",
    "cabecera_con_bom",
    "reclamaciones_con_bom",
    "demasiado_largo",
    "jwks_x_con_relleno",
    "jwks_x_con_espacio",
    "jwks_x_bits_sobrantes",
];

#[test]
fn jwt_y_jwks_como_jose() {
    let r = referencia("cifra_jwt_node.json");
    let conjuntos: Vec<Result<Jwks, ErrorJwt>> =
        casos(&r, "jwks").iter().map(Jwks::desde_valor).collect();
    let tokens = casos(&r, "tokens");
    let mut cuentas: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut divergencias = 0usize;
    for (i, c) in tokens.iter().enumerate() {
        let cat = texto(c, "cat");
        let j = c.campo("j").and_then(Valor::como_numero).unwrap() as usize;
        let propio = conjuntos[j]
            .clone()
            .and_then(|jwks| verificar_jwt(texto(c, "token"), &jwks));
        let jose = c.campo("reclamaciones").and_then(Valor::como_texto);
        let codigo = c.campo("codigo").and_then(Valor::como_texto);
        match (&propio, jose) {
            (Ok(o), Some(n)) => assert_eq!(
                escribir(&Valor::Objeto(o.clone())).unwrap(),
                n,
                "token {i} ({cat})"
            ),
            (Ok(_), None) => panic!("token {i} ({cat}): Rust acepta y jose rechaza ({codigo:?})"),
            (Err(e), Some(_)) => {
                assert!(
                    JWT_MAS_ESTRICTO.contains(&cat),
                    "token {i} ({cat}): Rust rechaza ({e}) lo que jose acepta"
                );
                divergencias += 1;
            }
            (Err(_), None) => {}
        }
        // `PeerAuth` pide un JWKS fresco SOLO ante un kid desconocido: la causa tiene que casar.
        if matches!(propio, Err(ErrorJwt::KidDesconocido { .. })) {
            assert_eq!(
                codigo,
                Some("ERR_JWKS_NO_MATCHING_KEY"),
                "token {i} ({cat})"
            );
        }
        if codigo == Some("ERR_JWKS_NO_MATCHING_KEY") && !JWT_MAS_ESTRICTO.contains(&cat) {
            assert!(
                matches!(
                    propio,
                    Err(ErrorJwt::KidDesconocido { .. } | ErrorJwt::SinKid)
                ),
                "token {i} ({cat}): jose no encuentra clave y Rust dice {propio:?}"
            );
        }
        let cuenta = cuentas.entry(cat.to_string()).or_default();
        if propio.is_ok() {
            cuenta.0 += 1;
        } else {
            cuenta.1 += 1;
        }
    }
    // Las reclamaciones sin verificar son las mismas que tras verificar.
    for c in tokens.iter().filter(|c| texto(c, "cat") == "valida") {
        let token = texto(c, "token");
        assert_eq!(
            escribir(&Valor::Objeto(
                leer_reclamaciones_sin_verificar(token).unwrap()
            ))
            .unwrap(),
            texto(c, "reclamaciones")
        );
    }
    eprintln!(
        "{} tokens coherentes con jose ({} rechazos más estrictos); Rust: {}",
        tokens.len(),
        divergencias,
        resumen(&cuentas)
    );
    assert!(tokens.len() >= 500);
}
