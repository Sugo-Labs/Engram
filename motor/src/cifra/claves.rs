//! Claves Ed25519 en los formatos del contrato de la colmena (RFC 8410): SPKI para la pública y
//! PKCS#8 v1 para la privada, en DER y en PEM.
//!
//! Son los formatos que escribe `KeyObject.export` de Node: el alta manda la pública en PEM SPKI,
//! el panel la normaliza con ese mismo `export` y la devuelve en el claim `cnf.pem` del carnet, y
//! el fichero de identidad guarda la privada en PEM PKCS#8. Se lee y se escribe EXACTAMENTE esa
//! forma: DER de 44 bytes (SPKI) o 48 (PKCS#8) con su prefijo fijo, y PEM con su cabecera, una
//! sola línea de base64 y su pie, terminado en salto de línea. Todo lo demás se rechaza, aunque
//! OpenSSL lo aceptaría (saltos `\r\n`, espacios, texto alrededor, PKCS#8 v2 con la pública
//! dentro, otras curvas): quien produce estas claves siempre usa la forma canónica, y un lector
//! estricto no deja que dos textos distintos signifiquen la misma clave.
//!
//! Puerta pública: los métodos `a_der`, `desde_der`, `a_pem` y `desde_pem` de
//! [`super::ClavePublicaEd25519`] y [`super::ClavePrivadaEd25519`].

use super::base64::{base64_codificar, base64_decodificar};
use super::ed25519::{ClavePrivadaEd25519, ClavePublicaEd25519};
use super::secreto::{MaterialPrivado, Secreto};
use crate::error::ErrorClave;

/// SEQUENCE { SEQUENCE { OID 1.3.101.112 (Ed25519) }, BIT STRING (0 bits sin usar, 32 bytes) }.
const PREFIJO_SPKI: [u8; 12] = [
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
];
/// SEQUENCE { INTEGER 0, SEQUENCE { OID 1.3.101.112 }, OCTET STRING { OCTET STRING (32 bytes) } }.
const PREFIJO_PKCS8: [u8; 16] = [
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
];

const CABECERA_PUBLICA: &str = "-----BEGIN PUBLIC KEY-----\n";
const PIE_PUBLICA: &str = "\n-----END PUBLIC KEY-----\n";
const CABECERA_PRIVADA: &str = "-----BEGIN PRIVATE KEY-----\n";
const PIE_PRIVADA: &str = "\n-----END PRIVATE KEY-----\n";

/// Los 32 bytes de la clave tras un prefijo DER fijo, si `der` es exactamente prefijo + 32.
fn tras_prefijo(der: &[u8], prefijo: &[u8]) -> Result<[u8; 32], ErrorClave> {
    let esperada = prefijo.len() + 32;
    if der.len() != esperada {
        return Err(ErrorClave::DerLongitud {
            longitud: der.len(),
            esperada,
        });
    }
    // El prefijo es estructura pública (tipo y longitudes), no secreto: se compara sin más.
    let (cabeza, clave) = der.split_at(prefijo.len());
    if cabeza != prefijo {
        return Err(ErrorClave::DerNoEd25519);
    }
    let mut bytes = [0u8; 32];
    bytes.copy_from_slice(clave);
    Ok(bytes)
}

/// El base64 de un PEM con la cabecera y el pie exactos.
fn cuerpo_pem<'a>(pem: &'a str, cabecera: &str, pie: &str) -> Result<&'a str, ErrorClave> {
    pem.strip_prefix(cabecera)
        .and_then(|resto| resto.strip_suffix(pie))
        .ok_or(ErrorClave::PemNoCanonico)
}

impl ClavePublicaEd25519 {
    /// SPKI en DER (44 bytes).
    pub fn a_der(&self) -> [u8; 44] {
        let mut der = [0u8; 44];
        der[..12].copy_from_slice(&PREFIJO_SPKI);
        der[12..].copy_from_slice(self.bytes());
        der
    }

    /// Lee un SPKI de Ed25519 en DER.
    ///
    /// # Errors
    /// [`ErrorClave::DerLongitud`] si no mide 44 bytes y [`ErrorClave::DerNoEd25519`] si el
    /// prefijo no es el de una clave pública Ed25519.
    pub fn desde_der(der: &[u8]) -> Result<ClavePublicaEd25519, ErrorClave> {
        Ok(ClavePublicaEd25519::desde_bytes(tras_prefijo(
            der,
            &PREFIJO_SPKI,
        )?))
    }

    /// SPKI en PEM, como `publicKey.export({ type: 'spki', format: 'pem' })`.
    pub fn a_pem(&self) -> String {
        format!(
            "{CABECERA_PUBLICA}{}{PIE_PUBLICA}",
            base64_codificar(&self.a_der())
        )
    }

    /// Lee un SPKI de Ed25519 en PEM (el `cnf.pem` del carnet).
    ///
    /// # Errors
    /// [`ErrorClave::PemNoCanonico`] si cabecera, pie o saltos no son los exactos,
    /// [`ErrorClave::Base64`] si el cuerpo no es base64 canónico y los de [`Self::desde_der`].
    pub fn desde_pem(pem: &str) -> Result<ClavePublicaEd25519, ErrorClave> {
        let cuerpo = cuerpo_pem(pem, CABECERA_PUBLICA, PIE_PUBLICA)?;
        let der = base64_decodificar(cuerpo).map_err(ErrorClave::Base64)?;
        ClavePublicaEd25519::desde_der(&der)
    }
}

impl ClavePrivadaEd25519 {
    /// PKCS#8 v1 en DER (48 bytes), como lo exporta Node. Es la clave entera: se guarda como un
    /// secreto.
    pub fn a_der(&self) -> MaterialPrivado {
        let mut der = Vec::with_capacity(48);
        der.extend_from_slice(&PREFIJO_PKCS8);
        der.extend_from_slice(self.semilla());
        MaterialPrivado::nuevo(der)
    }

    /// Lee un PKCS#8 v1 de Ed25519 en DER.
    ///
    /// # Errors
    /// [`ErrorClave::DerLongitud`] si no mide 48 bytes (un PKCS#8 v2 con la pública dentro
    /// incluido) y [`ErrorClave::DerNoEd25519`] si el prefijo no es el de una privada Ed25519.
    pub fn desde_der(der: &[u8]) -> Result<ClavePrivadaEd25519, ErrorClave> {
        let semilla = Secreto::nuevo(tras_prefijo(der, &PREFIJO_PKCS8)?);
        Ok(ClavePrivadaEd25519::desde_semilla(*semilla.exponer()))
    }

    /// PKCS#8 en PEM, como `privateKey.export({ type: 'pkcs8', format: 'pem' })`.
    pub fn a_pem(&self) -> MaterialPrivado {
        let der = self.a_der();
        let cuerpo = MaterialPrivado::nuevo(base64_codificar(der.bytes()).into_bytes());
        let mut pem = Vec::with_capacity(CABECERA_PRIVADA.len() + 64 + PIE_PRIVADA.len());
        pem.extend_from_slice(CABECERA_PRIVADA.as_bytes());
        pem.extend_from_slice(cuerpo.bytes());
        pem.extend_from_slice(PIE_PRIVADA.as_bytes());
        MaterialPrivado::nuevo(pem)
    }

    /// Lee un PKCS#8 de Ed25519 en PEM (el `privkey_pem` del fichero de identidad).
    ///
    /// # Errors
    /// [`ErrorClave::PemNoCanonico`], [`ErrorClave::Base64`] y los de [`Self::desde_der`].
    pub fn desde_pem(pem: &str) -> Result<ClavePrivadaEd25519, ErrorClave> {
        let cuerpo = cuerpo_pem(pem, CABECERA_PRIVADA, PIE_PRIVADA)?;
        let der = MaterialPrivado::nuevo(base64_decodificar(cuerpo).map_err(ErrorClave::Base64)?);
        ClavePrivadaEd25519::desde_der(der.bytes())
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::error::ErrorCifra;

    // Clave del TEST 1 de RFC 8032 §7.1 y sus formas exportadas por Node 24 (`createPrivateKey`
    // con el PKCS#8 de esa semilla y `export`).
    const PEM_PRIVADO: &str = "-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIJ1hsZ3v/VpguoRK9JLsLMREScVpezJpGXA7rAMcrn9g\n-----END PRIVATE KEY-----\n";
    const PEM_PUBLICO: &str = "-----BEGIN PUBLIC KEY-----\nMCowBQYDK2VwAyEA11qYAYKxCrfVS/7TyWQHOg7hcvPapiMlrwIaaPcHURo=\n-----END PUBLIC KEY-----\n";

    #[test]
    fn ida_y_vuelta_con_la_forma_de_node() {
        let privada = ClavePrivadaEd25519::desde_pem(PEM_PRIVADO).unwrap();
        assert_eq!(privada.a_pem().como_texto(), Some(PEM_PRIVADO));
        let publica = ClavePublicaEd25519::desde_pem(PEM_PUBLICO).unwrap();
        assert_eq!(&publica, privada.publica());
        assert_eq!(publica.a_pem(), PEM_PUBLICO);
        assert_eq!(
            ClavePublicaEd25519::desde_der(&publica.a_der()).unwrap(),
            publica
        );
        let der = privada.a_der();
        assert_eq!(der.bytes().len(), 48);
        assert_eq!(
            ClavePrivadaEd25519::desde_der(der.bytes())
                .unwrap()
                .publica(),
            &publica
        );
    }

    // Ejemplo de RFC 8410 §10.3 (privada) y su pública (§10.1): vectores oficiales, independientes
    // de lo que exporte Node, que fijan el formato cuando el oráculo de Node deje de existir.
    const PEM_PRIVADO_8410: &str = "-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEINTuctv5E1hK1bbY8fdp+K06/nwoy/HU++CXqI9EdVhC\n-----END PRIVATE KEY-----\n";
    const PEM_PUBLICO_8410: &str = "-----BEGIN PUBLIC KEY-----\nMCowBQYDK2VwAyEAGb9ECWmEzf6FQbrBZ9w7lshQhqowtrbLDFw4rXAxZuE=\n-----END PUBLIC KEY-----\n";

    #[test]
    fn vectores_de_rfc_8410() {
        let privada = ClavePrivadaEd25519::desde_pem(PEM_PRIVADO_8410).unwrap();
        assert_eq!(privada.a_pem().como_texto(), Some(PEM_PRIVADO_8410));
        let publica = ClavePublicaEd25519::desde_pem(PEM_PUBLICO_8410).unwrap();
        assert_eq!(&publica, privada.publica());
        assert_eq!(publica.a_pem(), PEM_PUBLICO_8410);
    }

    #[test]
    fn rechazos() {
        let sin_salto = PEM_PUBLICO.trim_end();
        assert_eq!(
            ClavePublicaEd25519::desde_pem(sin_salto),
            Err(ErrorClave::PemNoCanonico)
        );
        assert_eq!(
            ClavePublicaEd25519::desde_pem(&PEM_PUBLICO.replace('\n', "\r\n")),
            Err(ErrorClave::PemNoCanonico)
        );
        assert_eq!(
            ClavePublicaEd25519::desde_pem(&PEM_PUBLICO.replace("MCow", "MC ow")),
            Err(ErrorClave::Base64(ErrorCifra::Base64Longitud {
                longitud: 61
            }))
        );
        // Una privada no es una pública, ni al revés.
        assert!(ClavePublicaEd25519::desde_pem(PEM_PRIVADO).is_err());
        assert!(ClavePrivadaEd25519::desde_pem(PEM_PUBLICO).is_err());
        // SPKI de X25519 (OID 1.3.101.110): mismo tamaño, otra curva.
        let mut x25519 = ClavePrivadaEd25519::desde_pem(PEM_PRIVADO)
            .unwrap()
            .publica()
            .a_der();
        x25519[8] = 0x6e;
        assert_eq!(
            ClavePublicaEd25519::desde_der(&x25519),
            Err(ErrorClave::DerNoEd25519)
        );
        assert_eq!(
            ClavePublicaEd25519::desde_der(&[0u8; 45]),
            Err(ErrorClave::DerLongitud {
                longitud: 45,
                esperada: 44
            })
        );
        assert!(format!(
            "{:?}",
            ClavePrivadaEd25519::desde_pem(PEM_PRIVADO).unwrap().a_pem()
        )
        .contains("oculto"));
    }
}
