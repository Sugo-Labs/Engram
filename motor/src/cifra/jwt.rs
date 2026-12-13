//! JWT firmados con EdDSA (Ed25519, RFC 8037) y el JWKS con sus claves públicas (RFC 7517).
//!
//! Lo que hace el `compactVerify` de `jose` con `algorithms: ['EdDSA']` y un JWKS local, más la
//! comprobación de que las reclamaciones son un objeto JSON (la de `jwtVerify`): parte el token,
//! valida la cabecera, busca la clave por `kid`, verifica la firma y DEVUELVE las reclamaciones.
//! No las juzga (emisor, audiencia, caducidad, inquilino): eso es regla de su dueño, el que sabe
//! qué carnet espera (`PeerAuth` en Node), y aquí no se duplica.
//!
//! Más estricto que `jose`, a propósito (ver MIGRACION.md):
//! - `alg` es EXACTAMENTE `EdDSA`. Ni `none`, ni HMAC (la confusión de algoritmos clásica: usar
//!   la pública como secreto de HMAC), ni el alias `Ed25519`.
//! - `kid` obligatorio: el emisor de la colmena siempre lo pone, y sin él habría que probar
//!   claves a ciegas.
//! - `crit` se rechaza siempre (`jose` reconoce `b64`, que cambia qué se firma; un JWT no lo usa).
//! - `base64url` canónico sin relleno, sin espacios y con los bits sobrantes a cero, en el token y
//!   en el `x` del JWKS (`atob` perdona todo eso): un token, una sola escritura.
//! - Tope de tamaño ([`LIMITE_JWT`]) antes de decodificar nada: el carnet llega de un par por la
//!   red y no tiene por qué medir más de un par de KiB.
//!
//! Puerta pública: [`Jwks`], [`verificar_jwt`], [`leer_reclamaciones_sin_verificar`],
//! [`LIMITE_JWT`].

use super::base64::base64url_decodificar;
use super::ed25519::{ClavePublicaEd25519, FirmaEd25519};
use crate::error::ErrorJwt;
use crate::json::{leer, Objeto, Valor};

/// El único `alg` que se acepta.
const ALG: &str = "EdDSA";

/// Tamaño máximo de un JWT, en bytes. Un carnet real mide en torno a 1 KiB; 16 KiB deja margen a
/// reclamaciones futuras y corta un token hostil antes de decodificarlo y hashearlo.
pub const LIMITE_JWT: usize = 16 * 1024;

/// Una clave del JWKS que sirve para EdDSA, con su `kid`. `clave` es `None` si la entrada pasa
/// los filtros pero su material no es una pública Ed25519 (con esa clave nada verifica, como en
/// `jose`, que falla al importarla).
#[derive(Debug, Clone)]
struct Candidata {
    kid: String,
    clave: Option<ClavePublicaEd25519>,
}

/// Conjunto de claves públicas (JWKS) para verificar JWT EdDSA.
///
/// Solo guarda las entradas que `jose` consideraría para EdDSA: `kty` `OKP`, `crv` `Ed25519`,
/// `kid` de texto, `use` ausente o `sig`, `alg` ausente o `EdDSA`, `key_ops` ausente o una lista
/// sin repetidos que incluye `verify`, `ext` ausente o booleano. Las demás se ignoran.
#[derive(Debug, Clone)]
pub struct Jwks {
    candidatas: Vec<Candidata>,
}

/// `Some(valor)` del campo `nombre` si es texto.
fn texto<'a>(jwk: &'a Objeto, nombre: &str) -> Option<&'a str> {
    jwk.obtener(nombre).and_then(Valor::como_texto)
}

/// Un campo ausente cumple; uno presente (`null` incluido, que en JS no es `undefined`) debe
/// cumplir `prueba`.
fn ausente_o(jwk: &Objeto, nombre: &str, prueba: impl Fn(&Valor) -> bool) -> bool {
    jwk.obtener(nombre).is_none_or(prueba)
}

/// `key_ops` válido para verificar: lista de textos sin repetidos que incluye `verify`.
fn operaciones_de_verificar(ops: &Valor) -> bool {
    let Some(ops) = ops.como_lista() else {
        return false;
    };
    let textos: Vec<&str> = ops.iter().filter_map(Valor::como_texto).collect();
    textos.len() == ops.len()
        && textos
            .iter()
            .enumerate()
            .all(|(i, op)| !textos[..i].contains(op))
        && textos.contains(&"verify")
}

/// El `kid` de la entrada si `jose` la tendría en cuenta para EdDSA (ver [`Jwks`]).
fn kid_si_candidata(jwk: &Objeto) -> Option<&str> {
    let usable = texto(jwk, "kty") == Some("OKP")
        && texto(jwk, "crv") == Some("Ed25519")
        && ausente_o(jwk, "use", |v| v.como_texto() == Some("sig"))
        && ausente_o(jwk, "alg", |v| v.como_texto() == Some(ALG))
        && ausente_o(jwk, "key_ops", operaciones_de_verificar)
        && ausente_o(jwk, "ext", |v| v.como_booleano().is_some());
    if usable {
        texto(jwk, "kid")
    } else {
        None
    }
}

/// La pública de una entrada candidata: `x` en `base64url` canónico de 32 bytes, sin `d` (una
/// privada no se publica) y sin más operación que `verify` (Node no importa una pública que
/// diga servir para firmar).
fn material(jwk: &Objeto) -> Option<ClavePublicaEd25519> {
    if jwk.obtener("d").is_some() {
        return None;
    }
    let solo_verificar = jwk
        .obtener("key_ops")
        .and_then(Valor::como_lista)
        .is_none_or(|ops| ops.len() == 1);
    if !solo_verificar {
        return None;
    }
    let bytes: [u8; 32] = base64url_decodificar(texto(jwk, "x")?)
        .ok()?
        .try_into()
        .ok()?;
    Some(ClavePublicaEd25519::desde_bytes(bytes))
}

impl Jwks {
    /// Lee un JWKS ya parseado (`{ "keys": [ ... ] }`).
    ///
    /// # Errors
    /// [`ErrorJwt::JwksInvalido`] si no es un objeto con una lista `keys` de objetos. Una entrada
    /// que no sirve para EdDSA no es error: se ignora.
    pub fn desde_valor(jwks: &Valor) -> Result<Jwks, ErrorJwt> {
        let entradas = jwks
            .como_objeto()
            .and_then(|o| o.obtener("keys"))
            .and_then(Valor::como_lista)
            .ok_or(ErrorJwt::JwksInvalido)?;
        let mut candidatas = Vec::new();
        for entrada in entradas {
            let jwk = entrada.como_objeto().ok_or(ErrorJwt::JwksInvalido)?;
            if let Some(kid) = kid_si_candidata(jwk) {
                candidatas.push(Candidata {
                    kid: kid.to_string(),
                    clave: material(jwk),
                });
            }
        }
        Ok(Jwks { candidatas })
    }

    /// La pública del `kid`.
    ///
    /// # Errors
    /// [`ErrorJwt::KidDesconocido`], [`ErrorJwt::KidAmbiguo`] (más de una entrada con ese `kid`)
    /// o [`ErrorJwt::ClaveInvalida`].
    fn clave(&self, kid: &str) -> Result<&ClavePublicaEd25519, ErrorJwt> {
        let mut con_kid = self.candidatas.iter().filter(|c| c.kid == kid);
        let candidata = con_kid.next().ok_or_else(|| ErrorJwt::KidDesconocido {
            kid: kid.to_string(),
        })?;
        if con_kid.next().is_some() {
            return Err(ErrorJwt::KidAmbiguo {
                kid: kid.to_string(),
            });
        }
        candidata
            .clave
            .as_ref()
            .ok_or_else(|| ErrorJwt::ClaveInvalida {
                kid: kid.to_string(),
            })
    }
}

/// Las tres partes del token, tras comprobar el tope de tamaño.
fn partir(token: &str) -> Result<[&str; 3], ErrorJwt> {
    if token.len() > LIMITE_JWT {
        return Err(ErrorJwt::DemasiadoLargo {
            longitud: token.len(),
            maximo: LIMITE_JWT,
        });
    }
    let partes: Vec<&str> = token.split('.').collect();
    <[&str; 3]>::try_from(partes).map_err(|p| ErrorJwt::Partes { partes: p.len() })
}

/// Decodifica una parte en `base64url` estricto.
fn decodificar(b64: &str, parte: &'static str) -> Result<Vec<u8>, ErrorJwt> {
    base64url_decodificar(b64).map_err(|error| ErrorJwt::Base64 { parte, error })
}

/// Decodifica una parte que debe ser un objeto JSON en UTF-8 estricto.
fn objeto_json(b64: &str, parte: &'static str) -> Result<Objeto, ErrorJwt> {
    let texto = String::from_utf8(decodificar(b64, parte)?)
        .map_err(|_| ErrorJwt::NoEsObjetoJson { parte })?;
    match leer(&texto) {
        Ok(Valor::Objeto(o)) => Ok(o),
        _ => Err(ErrorJwt::NoEsObjetoJson { parte }),
    }
}

/// Verifica un JWT EdDSA con la clave de `jwks` que nombra su `kid` y devuelve las reclamaciones,
/// sin juzgarlas.
///
/// Orden: lo barato y estructural primero (tamaño, partes, cabecera, reclamaciones), la firma al
/// final. Nada de lo devuelto antes de verificar sale de aquí.
///
/// # Errors
/// [`ErrorJwt::DemasiadoLargo`], [`ErrorJwt::Partes`], [`ErrorJwt::Base64`],
/// [`ErrorJwt::NoEsObjetoJson`], [`ErrorJwt::ExtensionCritica`], [`ErrorJwt::AlgNoPermitido`],
/// [`ErrorJwt::SinKid`], los de la búsqueda de la clave ([`ErrorJwt::KidDesconocido`],
/// [`ErrorJwt::KidAmbiguo`], [`ErrorJwt::ClaveInvalida`]) y [`ErrorJwt::Firma`].
pub fn verificar_jwt(token: &str, jwks: &Jwks) -> Result<Objeto, ErrorJwt> {
    let [cabecera_b64, reclamaciones_b64, firma_b64] = partir(token)?;
    let cabecera = objeto_json(cabecera_b64, "cabecera")?;
    if cabecera.obtener("crit").is_some() {
        return Err(ErrorJwt::ExtensionCritica);
    }
    if cabecera.obtener("alg").and_then(Valor::como_texto) != Some(ALG) {
        return Err(ErrorJwt::AlgNoPermitido);
    }
    let kid = cabecera
        .obtener("kid")
        .and_then(Valor::como_texto)
        .ok_or(ErrorJwt::SinKid)?;
    let clave = jwks.clave(kid)?;
    let reclamaciones = objeto_json(reclamaciones_b64, "reclamaciones")?;
    let firma =
        FirmaEd25519::desde_slice(&decodificar(firma_b64, "firma")?).map_err(ErrorJwt::Firma)?;
    // Lo firmado es el texto tal cual llegó: `cabecera.reclamaciones`, sin el último punto.
    let firmado = &token[..cabecera_b64.len() + 1 + reclamaciones_b64.len()];
    clave
        .verificar(firmado.as_bytes(), &firma)
        .map_err(ErrorJwt::Firma)?;
    Ok(reclamaciones)
}

/// Lee las reclamaciones de un JWT SIN verificar la firma ni mirar la cabecera.
///
/// Solo para el token PROPIO que acaba de entregar su emisor por un canal de confianza, cuando
/// hace falta un dato suyo (el `exp`, para saber cuándo renovarlo): como `decodeJwtPayload` de
/// Node, pero con las reglas de estructura de [`verificar_jwt`]. Lo que llega de un tercero se
/// verifica siempre.
///
/// # Errors
/// [`ErrorJwt::DemasiadoLargo`], [`ErrorJwt::Partes`], [`ErrorJwt::Base64`] y
/// [`ErrorJwt::NoEsObjetoJson`] de las reclamaciones.
pub fn leer_reclamaciones_sin_verificar(token: &str) -> Result<Objeto, ErrorJwt> {
    let [_, reclamaciones_b64, _] = partir(token)?;
    objeto_json(reclamaciones_b64, "reclamaciones")
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::cifra::{base64url_codificar, ClavePrivadaEd25519};
    use crate::error::{ErrorCifra, ErrorFirma};
    use crate::json::escribir;

    fn privada() -> ClavePrivadaEd25519 {
        ClavePrivadaEd25519::desde_semilla([7; 32])
    }

    fn jwks_con(entradas: &str) -> Jwks {
        Jwks::desde_valor(&leer(&format!("{{\"keys\":[{entradas}]}}")).unwrap()).unwrap()
    }

    fn x() -> String {
        base64url_codificar(privada().publica().bytes())
    }

    fn jwks() -> Jwks {
        jwks_con(&format!(
            "{{\"kty\":\"OKP\",\"crv\":\"Ed25519\",\"x\":\"{}\",\"kid\":\"k1\",\"use\":\"sig\",\"alg\":\"EdDSA\"}}",
            x()
        ))
    }

    fn firmar(cabecera: &str, reclamaciones: &str) -> String {
        let entrada = format!(
            "{}.{}",
            base64url_codificar(cabecera.as_bytes()),
            base64url_codificar(reclamaciones.as_bytes())
        );
        let firma = privada().firmar(entrada.as_bytes());
        format!("{entrada}.{}", base64url_codificar(firma.bytes()))
    }

    /// RFC 8037 A.4 y A.5: firma y verificación de Ed25519 con la clave de A.1 (la misma semilla
    /// que el TEST 1 de RFC 8032). Vector oficial: sobrevive al oráculo de Node.
    #[test]
    fn vector_de_rfc_8037_a4_a5() {
        let semilla =
            crate::cifra::base64url_decodificar("nWGxne_9WmC6hEr0kuwsxERJxWl7MmkZcDusAxyuf2A")
                .unwrap();
        let semilla: [u8; 32] = semilla.try_into().unwrap();
        let clave = ClavePrivadaEd25519::desde_semilla(semilla);
        assert_eq!(
            base64url_codificar(clave.publica().bytes()),
            "11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo"
        );
        let entrada = "eyJhbGciOiJFZERTQSJ9.RXhhbXBsZSBvZiBFZDI1NTE5IHNpZ25pbmc";
        let firma = clave.firmar(entrada.as_bytes());
        assert_eq!(
            base64url_codificar(firma.bytes()),
            "hgyY0il_MGCjP0JzlnLWG1PPOt7-09PGcvMg3AIbQR6dWbhijcNR4ki4iylGjg5BhVsPt9g7sVvpAr_MuM0KAg"
        );
        assert!(clave
            .publica()
            .verificar(entrada.as_bytes(), &firma)
            .is_ok());
    }

    const CABECERA: &str = "{\"alg\":\"EdDSA\",\"kid\":\"k1\"}";

    #[test]
    fn verifica_y_devuelve_las_reclamaciones() {
        let token = firmar(CABECERA, "{\"sub\":\"nodo\",\"exp\":2000}");
        let reclamaciones = verificar_jwt(&token, &jwks()).unwrap();
        assert_eq!(
            escribir(&Valor::Objeto(reclamaciones)).unwrap(),
            "{\"sub\":\"nodo\",\"exp\":2000}"
        );
        let sin_verificar = leer_reclamaciones_sin_verificar(&token).unwrap();
        assert_eq!(
            sin_verificar.obtener("exp").and_then(Valor::como_numero),
            Some(2000.0)
        );
    }

    #[test]
    fn cabeceras_rechazadas() {
        let j = jwks();
        let rechazo = |cabecera: &str| verificar_jwt(&firmar(cabecera, "{}"), &j);
        assert_eq!(
            rechazo("{\"alg\":\"none\",\"kid\":\"k1\"}"),
            Err(ErrorJwt::AlgNoPermitido)
        );
        assert_eq!(
            rechazo("{\"alg\":\"HS256\",\"kid\":\"k1\"}"),
            Err(ErrorJwt::AlgNoPermitido)
        );
        assert_eq!(
            rechazo("{\"alg\":\"Ed25519\",\"kid\":\"k1\"}"),
            Err(ErrorJwt::AlgNoPermitido)
        );
        assert_eq!(rechazo("{\"kid\":\"k1\"}"), Err(ErrorJwt::AlgNoPermitido));
        assert_eq!(rechazo("{\"alg\":\"EdDSA\"}"), Err(ErrorJwt::SinKid));
        assert_eq!(
            rechazo("{\"alg\":\"EdDSA\",\"kid\":1}"),
            Err(ErrorJwt::SinKid)
        );
        assert_eq!(
            rechazo("{\"alg\":\"EdDSA\",\"kid\":\"k1\",\"crit\":[\"b64\"],\"b64\":true}"),
            Err(ErrorJwt::ExtensionCritica)
        );
        assert_eq!(
            rechazo("{\"alg\":\"EdDSA\",\"kid\":\"otro\"}"),
            Err(ErrorJwt::KidDesconocido {
                kid: "otro".to_string()
            })
        );
        assert_eq!(
            rechazo("[1]"),
            Err(ErrorJwt::NoEsObjetoJson { parte: "cabecera" })
        );
    }

    #[test]
    fn estructura_y_firma_rechazadas() {
        let j = jwks();
        let token = firmar(CABECERA, "{}");
        assert_eq!(
            verificar_jwt(&format!("{token}.x"), &j),
            Err(ErrorJwt::Partes { partes: 4 })
        );
        let (entrada, firma) = token.rsplit_once('.').unwrap();
        assert_eq!(
            verificar_jwt(entrada, &j),
            Err(ErrorJwt::Partes { partes: 2 })
        );
        assert_eq!(
            verificar_jwt(&format!("{entrada}.{firma}="), &j),
            Err(ErrorJwt::Base64 {
                parte: "firma",
                error: ErrorCifra::Base64Invalido { posicion: 86 }
            })
        );
        // Firma de otro mensaje con la misma clave.
        let otra = firmar(CABECERA, "{\"a\":1}");
        let (_, firma_otra) = otra.rsplit_once('.').unwrap();
        assert_eq!(
            verificar_jwt(&format!("{entrada}.{firma_otra}"), &j),
            Err(ErrorJwt::Firma(ErrorFirma::NoCoincide))
        );
        assert_eq!(
            verificar_jwt(&firmar(CABECERA, "[]"), &j),
            Err(ErrorJwt::NoEsObjetoJson {
                parte: "reclamaciones"
            })
        );
        let enorme = firmar(
            CABECERA,
            &format!("{{\"a\":\"{}\"}}", "x".repeat(LIMITE_JWT)),
        );
        assert!(matches!(
            verificar_jwt(&enorme, &j),
            Err(ErrorJwt::DemasiadoLargo { .. })
        ));
    }

    #[test]
    fn seleccion_de_claves_del_jwks() {
        let token = firmar(CABECERA, "{}");
        let base = format!(
            "\"kty\":\"OKP\",\"crv\":\"Ed25519\",\"kid\":\"k1\",\"x\":\"{}\"",
            x()
        );
        // Sin `use` ni `alg`, con `ext` y `key_ops` de verificar: sirve.
        let ok = jwks_con(&format!("{{{base},\"ext\":true,\"key_ops\":[\"verify\"]}}"));
        assert!(verificar_jwt(&token, &ok).is_ok());
        // Entradas que no sirven para EdDSA: se ignoran.
        for extra in [
            "\"use\":\"enc\"",
            "\"alg\":\"Ed25519\"",
            "\"key_ops\":[\"sign\"]",
            "\"key_ops\":[\"verify\",\"verify\"]",
            "\"ext\":null",
        ] {
            let j = jwks_con(&format!("{{{base},{extra}}}"));
            assert!(
                matches!(
                    verificar_jwt(&token, &j),
                    Err(ErrorJwt::KidDesconocido { .. })
                ),
                "{extra}"
            );
        }
        // Candidatas con material que no es una pública: clave inválida.
        for extra in ["\"d\":\"AAAA\"", "\"key_ops\":[\"verify\",\"sign\"]"] {
            let j = jwks_con(&format!("{{{base},{extra}}}"));
            assert!(
                matches!(
                    verificar_jwt(&token, &j),
                    Err(ErrorJwt::ClaveInvalida { .. })
                ),
                "{extra}"
            );
        }
        let corta = jwks_con("{\"kty\":\"OKP\",\"crv\":\"Ed25519\",\"kid\":\"k1\",\"x\":\"AAAA\"}");
        assert!(matches!(
            verificar_jwt(&token, &corta),
            Err(ErrorJwt::ClaveInvalida { .. })
        ));
        let doble = jwks_con(&format!("{{{base}}},{{{base}}}"));
        assert!(matches!(
            verificar_jwt(&token, &doble),
            Err(ErrorJwt::KidAmbiguo { .. })
        ));
        assert_eq!(
            Jwks::desde_valor(&leer("{\"keys\":[1]}").unwrap()).map(|_| ()),
            Err(ErrorJwt::JwksInvalido)
        );
        assert_eq!(
            Jwks::desde_valor(&leer("[]").unwrap()).map(|_| ()),
            Err(ErrorJwt::JwksInvalido)
        );
    }
}
