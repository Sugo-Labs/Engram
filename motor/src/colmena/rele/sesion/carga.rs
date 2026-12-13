//! La carga cifrada de los mensajes 2 y 3 del apretón (2.4):
//! `{"carnet":"<JWT>","firma":"<base64url de 64>"}` y, en el 3, además
//! `"secreto_ask":"<base64url de 32>"`.
//!
//! Lectura ESTRICTA (pasos 1 y 2 de 2.5): tope de tamaño, UTF-8, JSON, objeto con exactamente
//! esas claves en ese orden y todas de texto, carnet de como mucho `LIMITE_JWT` bytes, firma de 64
//! bytes y secreto de 32. Además la carga ha de ser la serialización CANÓNICA de lo leído (la que
//! sale de `motor::json`, igual que `JSON.stringify`): así no hay claves repetidas (el lector se
//! quedaría con la última), espacios ni escapes alternativos que dos lectores pudieran entender
//! distinto. La ampliación futura va por suite nueva, no por campos tolerados.

use crate::cifra::{base64url_codificar, base64url_decodificar, FirmaEd25519, LIMITE_JWT};
use crate::colmena::protocolo::{campos, MAX_CARGA_APRETON};
use crate::colmena::rele::suite::SecretoDePregunta;
use crate::colmena::rele::ErrorRele;
use crate::json::{escribir, leer, Objeto, Valor};

/// Qué carga se espera: la del mensaje 2 (respondedor) o la del 3 (iniciador, con el secreto).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FormaDeCarga {
    DelRespondedor,
    DelIniciador,
}

impl FormaDeCarga {
    /// Las claves exactas, en su orden.
    fn claves(self) -> &'static [&'static str] {
        match self {
            FormaDeCarga::DelRespondedor => &[campos::CARNET, campos::FIRMA],
            FormaDeCarga::DelIniciador => &[campos::CARNET, campos::FIRMA, campos::SECRETO_ASK],
        }
    }
}

/// Una carga leída y con forma válida. Que el carnet y la firma valgan lo dice la verificación.
pub(super) struct CargaLeida {
    pub(super) carnet: String,
    pub(super) firma: FirmaEd25519,
    /// Solo en la del iniciador.
    pub(super) secreto: Option<SecretoDePregunta>,
}

const FORMA: &str = "la carga del apretón no tiene la forma del contrato";

/// La carga propia. `secreto` va solo en la del iniciador.
///
/// # Errors
/// [`ErrorRele::DemasiadoGrande`] si pasa de [`MAX_CARGA_APRETON`] (el otro extremo la
/// rechazaría); [`ErrorRele::Interno`] si el escritor JSON fallara.
pub(super) fn escribir_carga(
    carnet: &str,
    firma: &FirmaEd25519,
    secreto: Option<&SecretoDePregunta>,
) -> Result<Vec<u8>, ErrorRele> {
    let mut o = Objeto::new();
    o.insertar(campos::CARNET, Valor::Texto(carnet.to_owned()));
    o.insertar(
        campos::FIRMA,
        Valor::Texto(base64url_codificar(firma.bytes())),
    );
    if let Some(t) = secreto {
        o.insertar(
            campos::SECRETO_ASK,
            Valor::Texto(base64url_codificar(t.exponer())),
        );
    }
    let carga = escribir(&Valor::Objeto(o))
        .map_err(|_| ErrorRele::Interno("no se pudo escribir la carga del apretón"))?
        .into_bytes();
    if carga.len() > MAX_CARGA_APRETON {
        return Err(ErrorRele::DemasiadoGrande("carga propia del apretón"));
    }
    Ok(carga)
}

/// Lee una carga del otro extremo con la forma `forma`.
///
/// # Errors
/// [`ErrorRele::DemasiadoGrande`] si pasa del tope y [`ErrorRele::Formato`] si no tiene
/// exactamente la forma del contrato; nunca entra en pánico.
pub(super) fn leer_carga(bytes: &[u8], forma: FormaDeCarga) -> Result<CargaLeida, ErrorRele> {
    if bytes.len() > MAX_CARGA_APRETON {
        return Err(ErrorRele::DemasiadoGrande("carga del apretón"));
    }
    let texto = std::str::from_utf8(bytes).map_err(|_| ErrorRele::Formato(FORMA))?;
    let valor = leer(texto).map_err(|_| ErrorRele::Formato(FORMA))?;
    if escribir(&valor).ok().as_deref() != Some(texto) {
        return Err(ErrorRele::Formato(
            "la carga del apretón no es JSON canónico (claves repetidas, espacios o escapes)",
        ));
    }
    let Valor::Objeto(o) = valor else {
        return Err(ErrorRele::Formato(FORMA));
    };
    if !o.iter().map(|(k, _)| k).eq(forma.claves().iter().copied()) {
        return Err(ErrorRele::Formato(
            "la carga del apretón no trae exactamente las claves del contrato",
        ));
    }
    let carnet = texto_de(&o, campos::CARNET)?;
    if carnet.len() > LIMITE_JWT {
        return Err(ErrorRele::Formato("carnet de la carga por encima del tope"));
    }
    let firma = base64url_decodificar(texto_de(&o, campos::FIRMA)?)
        .ok()
        .and_then(|b| FirmaEd25519::desde_slice(&b).ok())
        .ok_or(ErrorRele::Formato(
            "firma de la carga que no es base64url de 64 bytes",
        ))?;
    let secreto = match forma {
        FormaDeCarga::DelRespondedor => None,
        FormaDeCarga::DelIniciador => Some(secreto_de(texto_de(&o, campos::SECRETO_ASK)?)?),
    };
    Ok(CargaLeida {
        carnet: carnet.to_owned(),
        firma,
        secreto,
    })
}

fn texto_de<'a>(o: &'a Objeto, campo: &str) -> Result<&'a str, ErrorRele> {
    o.obtener(campo)
        .and_then(Valor::como_texto)
        .ok_or(ErrorRele::Formato(FORMA))
}

/// El secreto de la pregunta: base64url de exactamente 32 bytes. La copia decodificada se borra
/// en cuanto se pasa al tipo que la guarda (lo mejor posible sin `unsafe`, D-243).
fn secreto_de(texto: &str) -> Result<SecretoDePregunta, ErrorRele> {
    let mut crudo = base64url_decodificar(texto)
        .map_err(|_| ErrorRele::Formato("secreto_ask que no es base64url"))?;
    let resultado = <[u8; 32]>::try_from(crudo.as_slice())
        .map(SecretoDePregunta::desde_bytes)
        .map_err(|_| ErrorRele::Formato("secreto_ask que no mide 32 bytes"));
    crudo.fill(0);
    std::hint::black_box(&mut crudo);
    resultado
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::cifra::ClavePrivadaEd25519;

    fn firma() -> FirmaEd25519 {
        ClavePrivadaEd25519::desde_semilla([3; 32]).firmar(b"x")
    }

    #[test]
    fn la_carga_propia_es_la_forma_exacta_y_se_lee_de_vuelta() {
        let t = SecretoDePregunta::desde_bytes([0x5a; 32]);
        let c = escribir_carga("a.b.c", &firma(), Some(&t)).unwrap();
        let texto = String::from_utf8(c.clone()).unwrap();
        assert!(
            texto.starts_with(r#"{"carnet":"a.b.c","firma":""#),
            "{texto}"
        );
        assert!(texto.ends_with(&format!(
            r#"","secreto_ask":"{}"}}"#,
            base64url_codificar(&[0x5a; 32])
        )));
        let leida = leer_carga(&c, FormaDeCarga::DelIniciador).unwrap();
        assert_eq!(leida.carnet, "a.b.c");
        assert_eq!(leida.firma, firma());
        assert_eq!(leida.secreto.unwrap().exponer(), &[0x5a; 32]);
        let sin = escribir_carga("a.b.c", &firma(), None).unwrap();
        assert!(leer_carga(&sin, FormaDeCarga::DelRespondedor)
            .unwrap()
            .secreto
            .is_none());
        // La de un rol no vale como la del otro.
        assert!(leer_carga(&sin, FormaDeCarga::DelIniciador).is_err());
        assert!(leer_carga(&c, FormaDeCarga::DelRespondedor).is_err());
    }

    #[test]
    fn cualquier_desvio_de_la_forma_es_formato() {
        let f = base64url_codificar(firma().bytes());
        let t = base64url_codificar(&[1; 32]);
        let malas = [
            "no es json".to_string(),
            "[]".to_string(),
            format!(r#"{{"firma":"{f}","carnet":"a"}}"#),
            format!(r#"{{"carnet":"a","firma":"{f}","otra":"x"}}"#),
            r#"{"carnet":"a"}"#.to_string(),
            format!(r#"{{"carnet":1,"firma":"{f}"}}"#),
            format!(r#"{{"carnet":"a","firma":"{}"}}"#, &f[..80]),
            format!(r#"{{"carnet":"a","firma":"{f}=="}}"#),
            format!(r#"{{"carnet": "a","firma":"{f}"}}"#),
            format!(r#"{{"carnet":"a","carnet":"a","firma":"{f}"}}"#),
            // Escape alternativo de la misma letra: dos lectores podrían discrepar.
            format!(r#"{{"carnet":"{}u0061","firma":"{f}"}}"#, char::from(92)),
            format!(
                r#"{{"carnet":"{}","firma":"{f}"}}"#,
                "a".repeat(LIMITE_JWT + 1)
            ),
        ];
        for mala in &malas {
            assert!(
                matches!(
                    leer_carga(mala.as_bytes(), FormaDeCarga::DelRespondedor),
                    Err(ErrorRele::Formato(_))
                ),
                "{mala}"
            );
        }
        let secretos_malos = [
            format!(
                r#"{{"carnet":"a","firma":"{f}","secreto_ask":"{}"}}"#,
                &t[..40]
            ),
            format!(r#"{{"carnet":"a","firma":"{f}","secreto_ask":3}}"#),
            format!(r#"{{"carnet":"a","firma":"{f}","secreto_ask":"{t}A"}}"#),
        ];
        for malo in &secretos_malos {
            assert!(
                matches!(
                    leer_carga(malo.as_bytes(), FormaDeCarga::DelIniciador),
                    Err(ErrorRele::Formato(_))
                ),
                "{malo}"
            );
        }
        // El carnet en su tope exacto aún es forma válida.
        let justo = format!(r#"{{"carnet":"{}","firma":"{f}"}}"#, "a".repeat(LIMITE_JWT));
        assert!(leer_carga(justo.as_bytes(), FormaDeCarga::DelRespondedor).is_ok());
    }

    #[test]
    fn el_tope_de_la_carga_es_exacto() {
        // N bytes pasan el tope (y fallan después por la forma); N + 1 no llegan a leerse.
        let justo = vec![b' '; MAX_CARGA_APRETON];
        assert!(matches!(
            leer_carga(&justo, FormaDeCarga::DelRespondedor),
            Err(ErrorRele::Formato(_))
        ));
        let largo = vec![b' '; MAX_CARGA_APRETON + 1];
        assert!(matches!(
            leer_carga(&largo, FormaDeCarga::DelRespondedor),
            Err(ErrorRele::DemasiadoGrande(_))
        ));
        let enorme = "a".repeat(MAX_CARGA_APRETON);
        assert!(matches!(
            escribir_carga(&enorme, &firma(), None),
            Err(ErrorRele::DemasiadoGrande(_))
        ));
    }
}
