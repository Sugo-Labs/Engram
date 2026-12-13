//! Pruebas internas del núcleo Noise (plan de verificación 7.1, punto 2). Los vectores públicos y
//! el oráculo de Node están en `motor/tests/` (`noise_vectores.rs` y
//! `colmena_rele_diferencial.rs`).

use super::simetrico::{nonce, EstadoCifrado};
use super::*;
use crate::cifra::{hex_codificar, sha256, ClavePrivadaX25519};
use crate::error::ErrorNoise;

const PROLOGO: &[u8] = b"prologo de las pruebas internas";

fn clave(byte: u8) -> ClavePrivadaX25519 {
    ClavePrivadaX25519::desde_bytes([byte; 32])
}

fn pareja() -> (ApretonXX, ApretonXX) {
    (
        ApretonXX::nuevo(RolNoise::Iniciador, PROLOGO, clave(0x11), clave(0x10)),
        ApretonXX::nuevo(RolNoise::Respondedor, PROLOGO, clave(0x21), clave(0x20)),
    )
}

/// Los tres mensajes de un apretón completo con cargas fijas.
fn tres_mensajes(ini: &mut ApretonXX, resp: &mut ApretonXX) -> [Vec<u8>; 3] {
    let m1 = ini.escribir(|_| Vec::new()).unwrap();
    resp.leer(&m1).unwrap();
    let m2 = resp
        .escribir(|_| b"carga del respondedor".to_vec())
        .unwrap();
    ini.leer(&m2).unwrap();
    let m3 = ini.escribir(|_| b"carga del iniciador".to_vec()).unwrap();
    resp.leer(&m3).unwrap();
    [m1, m2, m3]
}

fn canales() -> (CanalNoise, CanalNoise) {
    let (mut ini, mut resp) = pareja();
    tres_mensajes(&mut ini, &mut resp);
    let (canal_i, h_i) = ini.terminar().unwrap();
    let (canal_r, h_r) = resp.terminar().unwrap();
    assert_eq!(h_i, h_r);
    (canal_i, canal_r)
}

// El registro n = 1 usa el nonce 00000000 01000000 00000000 (little endian).
#[test]
fn nonce_en_little_endian() {
    assert_eq!(hex_codificar(&nonce(0)), "000000000000000000000000");
    assert_eq!(hex_codificar(&nonce(1)), "000000000100000000000000");
    assert_eq!(
        hex_codificar(&nonce(0x0102_0304_0506_0708)),
        "000000000807060504030201"
    );
}

#[test]
fn apreton_completo_y_transporte_en_los_dos_sentidos() {
    let (mut ini, mut resp) = pareja();
    let m1 = ini.escribir(|_| Vec::new()).unwrap();
    assert_eq!(m1.len(), 32);
    assert!(resp.leer(&m1).unwrap().carga.is_empty());

    let mut h2_firmado = [0u8; 32];
    let m2 = resp
        .escribir(|h| {
            h2_firmado = *h;
            b"carga R".to_vec()
        })
        .unwrap();
    assert_eq!(m2.len(), 32 + 48 + 7 + 16);
    let leido = ini.leer(&m2).unwrap();
    assert_eq!(leido.carga, b"carga R");
    assert_eq!(leido.hash_previo, h2_firmado);

    let mut h3_firmado = [0u8; 32];
    let m3 = ini
        .escribir(|h| {
            h3_firmado = *h;
            b"carga I".to_vec()
        })
        .unwrap();
    assert_eq!(m3.len(), 48 + 7 + 16);
    let leido = resp.leer(&m3).unwrap();
    assert_eq!(leido.carga, b"carga I");
    assert_eq!(leido.hash_previo, h3_firmado);
    assert_ne!(h2_firmado, h3_firmado);

    let (mut canal_i, h_i) = ini.terminar().unwrap();
    let (mut canal_r, h_r) = resp.terminar().unwrap();
    assert_eq!(h_i, h_r);
    for vuelta in 0..3u8 {
        let ida = canal_i.cifrar(&[vuelta; 5]).unwrap();
        assert_eq!(canal_r.descifrar(&ida).unwrap(), [vuelta; 5]);
        let vuelta_cifrada = canal_r.cifrar(b"").unwrap();
        assert_eq!(vuelta_cifrada.len(), 16);
        assert_eq!(canal_i.descifrar(&vuelta_cifrada).unwrap(), b"");
    }
}

// La carga vacía del mensaje 1 también se mezcla: h1 = SHA-256(SHA-256(SHA-256(nombre ||
// prólogo) || e.pub) || "").
#[test]
fn el_mensaje_1_mezcla_la_carga_vacia() {
    let (mut ini, mut resp) = pareja();
    let m1 = ini.escribir(|_| Vec::new()).unwrap();
    let h0 = sha256(&[NOMBRE_NOISE_XX.as_slice(), PROLOGO].concat());
    let tras_e = sha256(&[h0.as_slice(), &m1].concat());
    let esperado = sha256(&tras_e);
    assert_eq!(ini.hash_vigente(), esperado);
    resp.leer(&m1).unwrap();
    assert_eq!(resp.hash_vigente(), esperado);
}

#[test]
fn fuera_de_turno_e_inservible_despues() {
    let (mut ini, mut resp) = pareja();
    // El iniciador no lee primero; tras el error, ni siquiera puede escribir.
    assert_eq!(ini.leer(&[0; 32]).unwrap_err(), ErrorNoise::FueraDeTurno);
    assert_eq!(
        ini.escribir(|_| Vec::new()).unwrap_err(),
        ErrorNoise::FueraDeTurno
    );
    assert_eq!(
        resp.escribir(|_| Vec::new()).unwrap_err(),
        ErrorNoise::FueraDeTurno
    );
    assert_eq!(resp.terminar().unwrap_err(), ErrorNoise::FueraDeTurno);

    // Un cuarto mensaje tras el apretón es fuera de turno y deja el apretón sin canal.
    let (mut ini, mut resp) = pareja();
    tres_mensajes(&mut ini, &mut resp);
    assert_eq!(
        ini.escribir(|_| Vec::new()).unwrap_err(),
        ErrorNoise::FueraDeTurno
    );
    assert_eq!(ini.terminar().unwrap_err(), ErrorNoise::FueraDeTurno);

    // Antes del tercer mensaje no hay canal.
    let (mut ini, mut resp) = pareja();
    let m1 = ini.escribir(|_| Vec::new()).unwrap();
    resp.leer(&m1).unwrap();
    assert_eq!(resp.terminar().unwrap_err(), ErrorNoise::FueraDeTurno);
}

#[test]
fn mensaje_alterado_rompe_el_apreton() {
    let (mut ini, mut resp) = pareja();
    let m1 = ini.escribir(|_| Vec::new()).unwrap();
    resp.leer(&m1).unwrap();
    let m2 = resp.escribir(|_| b"x".to_vec()).unwrap();
    let mut alterado = m2.clone();
    if let Some(ultimo) = alterado.last_mut() {
        *ultimo ^= 1;
    }
    assert_eq!(ini.leer(&alterado).unwrap_err(), ErrorNoise::Etiqueta);
    // El bueno ya no sirve: el apretón quedó roto.
    assert_eq!(ini.leer(&m2).unwrap_err(), ErrorNoise::FueraDeTurno);
}

// Un prólogo distinto en un solo bit hace que el mensaje 2 no descifre.
#[test]
fn prologo_distinto_no_descifra() {
    let mut ini = ApretonXX::nuevo(RolNoise::Iniciador, b"prologoA", clave(1), clave(2));
    let mut resp = ApretonXX::nuevo(RolNoise::Respondedor, b"prologoB", clave(3), clave(4));
    let m1 = ini.escribir(|_| Vec::new()).unwrap();
    resp.leer(&m1).unwrap();
    let m2 = resp.escribir(|_| Vec::new()).unwrap();
    assert_eq!(ini.leer(&m2).unwrap_err(), ErrorNoise::Etiqueta);
}

#[test]
fn mensajes_cortos() {
    let (mut _ini, mut resp) = pareja();
    assert_eq!(resp.leer(&[7; 31]).unwrap_err(), ErrorNoise::MensajeCorto);

    // Mensaje 2 cortado en la estática cifrada y en la etiqueta de la carga.
    for corte in [32 + 47, 32 + 48 + 15] {
        let (mut ini, mut resp) = pareja();
        let m1 = ini.escribir(|_| Vec::new()).unwrap();
        resp.leer(&m1).unwrap();
        let m2 = resp.escribir(|_| Vec::new()).unwrap();
        assert_eq!(
            ini.leer(&m2[..corte]).unwrap_err(),
            ErrorNoise::MensajeCorto,
            "corte {corte}"
        );
    }

    let (_, mut canal_r) = canales();
    assert_eq!(
        canal_r.descifrar(&[0; 15]).unwrap_err(),
        ErrorNoise::MensajeCorto
    );
}

#[test]
fn mensajes_largos() {
    let (_, mut resp) = pareja();
    assert_eq!(
        resp.leer(&vec![0; MAX_MENSAJE_NOISE + 1]).unwrap_err(),
        ErrorNoise::MensajeLargo
    );
    // El mensaje 1 sin clave: 32 de la efímera + la carga en claro.
    let (mut ini, _) = pareja();
    assert_eq!(
        ini.escribir(|_| vec![0; MAX_MENSAJE_NOISE - 31])
            .unwrap_err(),
        ErrorNoise::MensajeLargo
    );
    let (mut ini, mut resp) = pareja();
    let m1 = ini.escribir(|_| vec![0; MAX_MENSAJE_NOISE - 32]).unwrap();
    assert_eq!(m1.len(), MAX_MENSAJE_NOISE);
    assert_eq!(resp.leer(&m1).unwrap().carga.len(), MAX_MENSAJE_NOISE - 32);

    let (mut canal_i, mut canal_r) = canales();
    let justo = canal_i.cifrar(&vec![1; MAX_MENSAJE_NOISE - 16]).unwrap();
    assert_eq!(justo.len(), MAX_MENSAJE_NOISE);
    assert_eq!(
        canal_r.descifrar(&justo).unwrap().len(),
        MAX_MENSAJE_NOISE - 16
    );
    assert_eq!(
        canal_i
            .cifrar(&vec![1; MAX_MENSAJE_NOISE - 15])
            .unwrap_err(),
        ErrorNoise::MensajeLargo
    );
    assert_eq!(
        canal_r
            .descifrar(&vec![1; MAX_MENSAJE_NOISE + 1])
            .unwrap_err(),
        ErrorNoise::MensajeLargo
    );
}

// n = 2^64 - 1 está reservado: el mensaje con n = 2^64 - 2 es el último de cada sentido.
#[test]
fn nonces_agotados() {
    let k = [9u8; 32];
    let mut emisor = CanalNoise::de_prueba((k, u64::MAX - 1), ([0; 32], 0));
    let mut receptor = CanalNoise::de_prueba(([0; 32], 0), (k, u64::MAX - 1));
    let ultimo = emisor.cifrar(b"ultimo").unwrap();
    assert_eq!(receptor.descifrar(&ultimo).unwrap(), b"ultimo");
    assert_eq!(
        emisor.cifrar(b"otro").unwrap_err(),
        ErrorNoise::NoncesAgotados
    );
    assert_eq!(
        emisor.cifrar(b"otro").unwrap_err(),
        ErrorNoise::FueraDeTurno
    );
    assert_eq!(
        receptor.descifrar(&ultimo).unwrap_err(),
        ErrorNoise::NoncesAgotados
    );
}

// Un mensaje alterado no desincroniza al receptor: el contador solo avanza tras descifrar.
#[test]
fn el_contador_de_recepcion_no_avanza_tras_un_fallo() {
    let k = [5u8; 32];
    let mut emisor = EstadoCifrado::de_prueba(k, 7);
    let mut receptor = EstadoCifrado::de_prueba(k, 7);
    let bueno = emisor.cifrar(b"ad", b"texto").unwrap();
    let mut malo = bueno.clone();
    malo[0] ^= 0x80;
    assert_eq!(
        receptor.descifrar(b"ad", &malo).unwrap_err(),
        ErrorNoise::Etiqueta
    );
    assert_eq!(receptor.contador(), 7);
    assert_eq!(
        receptor.descifrar(b"ad", &bueno[..17]).unwrap_err(),
        ErrorNoise::Etiqueta
    );
    assert_eq!(
        receptor.descifrar(b"ad", &bueno[..3]).unwrap_err(),
        ErrorNoise::MensajeCorto
    );
    assert_eq!(receptor.contador(), 7);
    assert_eq!(receptor.descifrar(b"ad", &bueno).unwrap(), b"texto");
    assert_eq!(receptor.contador(), 8);
    assert_eq!(emisor.contador(), 8);
}

#[test]
fn canal_inservible_tras_un_error() {
    let (mut canal_i, mut canal_r) = canales();
    let bueno = canal_i.cifrar(b"hola").unwrap();
    let mut malo = bueno.clone();
    malo[1] ^= 1;
    assert_eq!(canal_r.descifrar(&malo).unwrap_err(), ErrorNoise::Etiqueta);
    assert_eq!(
        canal_r.descifrar(&bueno).unwrap_err(),
        ErrorNoise::FueraDeTurno
    );
    assert_eq!(canal_r.cifrar(b"x").unwrap_err(), ErrorNoise::FueraDeTurno);
}

// Un mensaje fuera de orden o repetido no descifra.
#[test]
fn transporte_fuera_de_orden_o_repetido() {
    let (mut canal_i, mut canal_r) = canales();
    let primero = canal_i.cifrar(b"1").unwrap();
    let segundo = canal_i.cifrar(b"2").unwrap();
    assert_eq!(
        canal_r.descifrar(&segundo).unwrap_err(),
        ErrorNoise::Etiqueta
    );

    let (mut canal_i, mut canal_r) = canales();
    let primero_bis = canal_i.cifrar(b"1").unwrap();
    assert_eq!(primero_bis, primero);
    assert_eq!(canal_r.descifrar(&primero_bis).unwrap(), b"1");
    assert_eq!(
        canal_r.descifrar(&primero_bis).unwrap_err(),
        ErrorNoise::Etiqueta
    );
}

// Una efímera de orden pequeño (u = 0 o u = 1) da el secreto nulo en el primer acuerdo.
#[test]
fn punto_de_orden_pequeno_es_secreto_nulo() {
    let mut uno = [0u8; 32];
    uno[0] = 1;
    for u in [[0u8; 32], uno] {
        // El respondedor recibe la efímera mala en el mensaje 1 y falla al escribir el 2 (`ee`).
        let (_, mut resp) = pareja();
        resp.leer(&u).unwrap();
        assert_eq!(
            resp.escribir(|_| Vec::new()).unwrap_err(),
            ErrorNoise::SecretoNulo
        );
        // El iniciador recibe la efímera mala en el mensaje 2.
        let (mut ini, _) = pareja();
        ini.escribir(|_| Vec::new()).unwrap();
        let mut m2 = u.to_vec();
        m2.extend_from_slice(&[0; 48 + 16]);
        assert_eq!(ini.leer(&m2).unwrap_err(), ErrorNoise::SecretoNulo);
    }
}

#[test]
fn debug_sin_secretos() {
    let (mut ini, mut resp) = pareja();
    let m1 = ini.escribir(|_| Vec::new()).unwrap();
    let leido = resp.leer(&m1).unwrap();
    assert_eq!(format!("{leido:?}"), "LeidoDelApreton(0 bytes de carga)");
    assert_eq!(format!("{ini:?}"), "ApretonXX(Iniciador, Mensaje(1))");
    let (canal, _) = canales();
    assert_eq!(format!("{canal:?}"), "CanalNoise(roto: false)");
}
