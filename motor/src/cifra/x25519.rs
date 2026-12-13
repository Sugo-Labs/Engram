//! Acuerdo de claves X25519 (RFC 7748 §5 y §6.1) sobre el mismo cuerpo que Ed25519.
//!
//! Escalera de Montgomery de tiempo constante: 255 vueltas fijas, intercambios condicionales con
//! máscara y ninguna rama ni índice que dependa del escalar. La u recibida se lee con el bit 255
//! descartado y sin rechazar valores >= p (RFC 7748 §5). Un secreto compartido nulo (la otra parte
//! mandó un punto de orden pequeño) se rechaza, como hace OpenSSL y por tanto `node:crypto`
//! (`diffieHellman` lanza): RFC 7748 §6.1 lo deja como «MAY» y aceptar un secreto que cualquiera
//! puede predecir no aporta nada.
//!
//! Puerta pública: [`ClavePrivadaX25519`], [`ClavePublicaX25519`], [`SecretoCompartido`].

use super::algoritmo::Algoritmo;
use super::curva25519::campo::Elemento;
use super::secreto::Secreto;
use crate::error::ErrorCifra;

/// (486662 - 2) / 4, la constante de la escalera (RFC 7748 §5).
const A24: Elemento = Elemento::pequeno(121665);

/// u = 9, el punto base de Curve25519.
const BASE: [u8; 32] = {
    let mut b = [0u8; 32];
    b[0] = 9;
    b
};

/// X25519(k, u): recorte del escalar y escalera de Montgomery (RFC 7748 §5).
fn x25519(escalar: &[u8; 32], u: &[u8; 32]) -> [u8; 32] {
    let k = {
        let mut recortado = *escalar;
        recortado[0] &= 248;
        recortado[31] &= 127;
        recortado[31] |= 64;
        Secreto::nuevo(recortado)
    };
    let k = k.exponer();

    let x1 = Elemento::desde_bytes(u);
    let mut x2 = Elemento::UNO;
    let mut z2 = Elemento::CERO;
    let mut x3 = x1;
    let mut z3 = Elemento::UNO;
    let mut intercambio = 0u64;
    for t in (0..255).rev() {
        let bit = u64::from((k[t / 8] >> (t % 8)) & 1);
        intercambio ^= bit;
        Elemento::intercambiar(&mut x2, &mut x3, intercambio);
        Elemento::intercambiar(&mut z2, &mut z3, intercambio);
        intercambio = bit;

        let a = x2.sumar(&z2);
        let aa = a.cuadrado();
        let b = x2.restar(&z2);
        let bb = b.cuadrado();
        let e = aa.restar(&bb);
        let c = x3.sumar(&z3);
        let d = x3.restar(&z3);
        let da = d.multiplicar(&a);
        let cb = c.multiplicar(&b);
        x3 = da.sumar(&cb).cuadrado();
        z3 = x1.multiplicar(&da.restar(&cb).cuadrado());
        x2 = aa.multiplicar(&bb);
        z2 = e.multiplicar(&aa.sumar(&A24.multiplicar(&e)));
    }
    Elemento::intercambiar(&mut x2, &mut x3, intercambio);
    Elemento::intercambiar(&mut z2, &mut z3, intercambio);
    x2.multiplicar(&z2.invertir()).a_bytes()
}

/// Clave privada X25519 (32 bytes; el recorte se aplica al usarla, como en RFC 7748). No se
/// enseña en `Debug` y se borra al soltarse.
#[derive(Debug)]
pub struct ClavePrivadaX25519(Secreto<32>);

impl ClavePrivadaX25519 {
    /// Algoritmo de la clave.
    pub const ALGORITMO: Algoritmo = Algoritmo::X25519;

    /// Clave nueva con 32 bytes del generador del sistema.
    ///
    /// # Errors
    /// [`ErrorCifra::Aleatorio`] si el sistema no puede dar bytes aleatorios.
    pub fn generar() -> Result<ClavePrivadaX25519, ErrorCifra> {
        Ok(ClavePrivadaX25519(Secreto::nuevo(
            super::aleatorio::bytes_aleatorios_fijos::<32>()?,
        )))
    }

    /// Clave a partir de sus 32 bytes.
    pub fn desde_bytes(bytes: [u8; 32]) -> ClavePrivadaX25519 {
        ClavePrivadaX25519(Secreto::nuevo(bytes))
    }

    /// La clave pública, X25519(k, 9).
    pub fn publica(&self) -> ClavePublicaX25519 {
        ClavePublicaX25519(x25519(self.0.exponer(), &BASE))
    }

    /// El secreto compartido con `otra`, X25519(k, u).
    ///
    /// # Errors
    /// [`ErrorCifra::SecretoCompartidoNulo`] si sale todo ceros: `otra` es un punto de orden
    /// pequeño y el resultado lo puede adivinar cualquiera.
    pub fn acordar(&self, otra: &ClavePublicaX25519) -> Result<SecretoCompartido, ErrorCifra> {
        let secreto = Secreto::nuevo(x25519(self.0.exponer(), &otra.0));
        // OR de todos los bytes: sin salida temprana que filtre cuántos bytes iniciales son cero.
        let acumulado = secreto.exponer().iter().fold(0u8, |acc, x| acc | x);
        if std::hint::black_box(acumulado) == 0 {
            return Err(ErrorCifra::SecretoCompartidoNulo);
        }
        Ok(SecretoCompartido(secreto))
    }
}

/// Clave pública X25519: la coordenada u en 32 bytes, tal cual se recibe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClavePublicaX25519([u8; 32]);

impl ClavePublicaX25519 {
    /// Algoritmo de la clave.
    pub const ALGORITMO: Algoritmo = Algoritmo::X25519;

    /// Clave a partir de sus 32 bytes (cualquier valor: RFC 7748 §5 manda aceptarlos todos).
    pub fn desde_bytes(bytes: [u8; 32]) -> ClavePublicaX25519 {
        ClavePublicaX25519(bytes)
    }

    /// Los 32 bytes de la clave.
    pub fn bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

/// Secreto compartido de un acuerdo X25519. Material para una derivación (HKDF), nunca una clave
/// directa. No se enseña en `Debug` y se borra al soltarse.
#[derive(Debug)]
pub struct SecretoCompartido(Secreto<32>);

impl SecretoCompartido {
    /// Los 32 bytes, prestados para la derivación.
    pub fn exponer(&self) -> &[u8; 32] {
        self.0.exponer()
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::cifra::{hex_codificar, hex_decodificar};

    fn b(h: &str) -> [u8; 32] {
        hex_decodificar(h).unwrap().try_into().unwrap()
    }

    // RFC 7748 §5.2, primer tipo: dos pares (escalar, u) con su salida.
    #[test]
    fn vectores_rfc_7748_5_2() {
        assert_eq!(
            hex_codificar(&x25519(
                &b("a546e36bf0527c9d3b16154b82465edd62144c0ac1fc5a18506a2244ba449ac4"),
                &b("e6db6867583030db3594c1a424b15f7c726624ec26b3353b10a903a6d0ab1c4c")
            )),
            "c3da55379de9c6908e94ea4df28d084f32eccf03491c71f754b4075577a28552"
        );
        // Esta u tiene el bit 255 puesto: se descarta.
        assert_eq!(
            hex_codificar(&x25519(
                &b("4b66e9d4d1b4673c5ad22691957d6af5c11b6421e0ea01d42ca4169e7918ba0d"),
                &b("e5210f12786811d3f4b7959d0538ae2c31dbe7106fc03c3efc4cd549c715a493")
            )),
            "95cbde9476e8907d7aade45cb4b873f88b595a68799fa152e6f8f7647aac7957"
        );
    }

    // RFC 7748 §5.2, segundo tipo: k = u = 9 y, en cada vuelta, k = X25519(k, u), u = k anterior.
    #[test]
    fn iteracion_rfc_7748_uno_y_mil() {
        let mut k = BASE;
        let mut u = BASE;
        for vuelta in 1..=1000 {
            let nuevo = x25519(&k, &u);
            u = k;
            k = nuevo;
            if vuelta == 1 {
                assert_eq!(
                    hex_codificar(&k),
                    "422c8e7a6227d7bca1350b3e2bb7279f7897b87bb6854b783c60e80311ae3079"
                );
            }
        }
        assert_eq!(
            hex_codificar(&k),
            "684cf59ba83309552800ef566f2f4d3c1c3887c49360e3875f2eb94d99532c51"
        );
    }

    // RFC 7748 §6.1: el intercambio de Alice y Bob.
    #[test]
    fn diffie_hellman_rfc_7748_6_1() {
        let alicia = ClavePrivadaX25519::desde_bytes(b(
            "77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a",
        ));
        let roberto = ClavePrivadaX25519::desde_bytes(b(
            "5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb",
        ));
        assert_eq!(
            hex_codificar(alicia.publica().bytes()),
            "8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a"
        );
        assert_eq!(
            hex_codificar(roberto.publica().bytes()),
            "de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f"
        );
        let k = "4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742";
        assert_eq!(
            hex_codificar(alicia.acordar(&roberto.publica()).unwrap().exponer()),
            k
        );
        assert_eq!(
            hex_codificar(roberto.acordar(&alicia.publica()).unwrap().exponer()),
            k
        );
    }

    #[test]
    fn orden_pequeno_rechazado_y_sin_debug_del_secreto() {
        let k = ClavePrivadaX25519::desde_bytes([7; 32]);
        for u in [[0u8; 32], {
            let mut uno = [0u8; 32];
            uno[0] = 1;
            uno
        }] {
            assert_eq!(
                k.acordar(&ClavePublicaX25519::desde_bytes(u)).map(|_| ()),
                Err(ErrorCifra::SecretoCompartidoNulo)
            );
        }
        assert!(!format!("{k:?}").contains("7, 7"));
        let s = k
            .acordar(&ClavePrivadaX25519::generar().unwrap().publica())
            .unwrap();
        assert!(format!("{s:?}").contains("oculto"));
    }
}
