//! El documento de entrega del relé (3.4 de la especificación): lo que reensamblan los `TROZO`,
//! `{"sparks":[{"trigger","lesson","evidence","created_at","sim"}, ...]}` en UTF-8.
//!
//! Es el ÚNICO dueño de esa forma, en los dos sentidos: el respondedor la escribe con los Sparks
//! preparados y el iniciador la lee al completar el reensamblado. La forma de cada Spark que sale
//! es de [`crate::colmena::emparejar::SparkCompartido::a_json`] (sin `id` local) y la regla de qué
//! Spark recibido tiene forma válida es de [`crate::colmena::seccion::spark_con_forma_valida`]:
//! aquí solo se envuelven y se cuentan.
//!
//! Lectura estricta: un objeto con la clave `sparks` (una lista) y NINGUNA otra. La ampliación
//! futura va por suite nueva, no por campos tolerados (mismo criterio que las cargas del apretón).
//! Cada Spark se conserva como [`Valor`] sin validar: lo malformado lo descarta la sección del
//! recall, que es quien lo enseña.
//!
//! Puerta pública: [`escribir_documento`], [`leer_documento`], [`DocumentoRecibido`] y
//! [`ErrorDocumento`].

use std::fmt;

use crate::colmena::emparejar::SparkCompartido;
use crate::colmena::protocolo::{campos, MAX_DOCUMENTO, MAX_SPARKS_POR_ENTREGA};
use crate::colmena::seccion::spark_con_forma_valida;
use crate::json::{escribir, leer, Objeto, Valor};

/// Por qué un documento de entrega no se pudo escribir o leer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorDocumento {
    /// Pasa de [`MAX_DOCUMENTO`] bytes.
    DemasiadoGrande,
    /// No es UTF-8.
    NoUtf8,
    /// No es JSON.
    NoEsJson,
    /// Es JSON pero no `{"sparks":[...]}` y nada más.
    Forma,
}

impl fmt::Display for ErrorDocumento {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorDocumento::DemasiadoGrande => {
                write!(f, "documento de más de {MAX_DOCUMENTO} bytes")
            }
            ErrorDocumento::NoUtf8 => write!(f, "documento que no es UTF-8"),
            ErrorDocumento::NoEsJson => write!(f, "documento que no es JSON"),
            ErrorDocumento::Forma => write!(f, "documento sin la forma {{\"sparks\":[...]}}"),
        }
    }
}

impl std::error::Error for ErrorDocumento {}

/// El documento de entrega de estos Sparks. Una entrega vacía es `{"sparks":[]}`.
///
/// # Errors
/// [`ErrorDocumento::DemasiadoGrande`] si pasa de [`MAX_DOCUMENTO`] (quien lo recibe lo
/// rechazaría); [`ErrorDocumento::Forma`] si el escritor JSON fallara (solo por anidamiento, que
/// aquí no existe).
pub fn escribir_documento(sparks: &[SparkCompartido]) -> Result<Vec<u8>, ErrorDocumento> {
    let mut o = Objeto::new();
    o.insertar(
        campos::SPARKS,
        Valor::Lista(sparks.iter().map(SparkCompartido::a_json).collect()),
    );
    let texto = escribir(&Valor::Objeto(o)).map_err(|_| ErrorDocumento::Forma)?;
    if texto.len() > MAX_DOCUMENTO {
        return Err(ErrorDocumento::DemasiadoGrande);
    }
    Ok(texto.into_bytes())
}

/// Un documento de entrega recibido y leído.
#[derive(Debug, Clone, PartialEq)]
pub struct DocumentoRecibido {
    /// Los Sparks tal como llegaron, sin validar.
    pub sparks: Vec<Valor>,
    /// Cuántos tienen forma válida: el `n` del acuse y del `usage`.
    pub validos: u32,
}

/// Lee un documento de entrega completo (ya reensamblado).
///
/// # Errors
/// Cualquier variante de [`ErrorDocumento`]; nunca entra en pánico.
pub fn leer_documento(bytes: &[u8]) -> Result<DocumentoRecibido, ErrorDocumento> {
    if bytes.len() > MAX_DOCUMENTO {
        return Err(ErrorDocumento::DemasiadoGrande);
    }
    let texto = std::str::from_utf8(bytes).map_err(|_| ErrorDocumento::NoUtf8)?;
    let valor = leer(texto).map_err(|_| ErrorDocumento::NoEsJson)?;
    let Valor::Objeto(mut o) = valor else {
        return Err(ErrorDocumento::Forma);
    };
    if o.len() != 1 {
        return Err(ErrorDocumento::Forma);
    }
    let Some(Valor::Lista(mut sparks)) = o.eliminar(campos::SPARKS) else {
        return Err(ErrorDocumento::Forma);
    };
    // Tope de Sparks aquí, en el dueño del formato y antes de contar: así `validos` (el `n` del
    // acuse) describe lo que de verdad se retiene y nadie aguas abajo acumula miles de `{}`.
    sparks.truncate(MAX_SPARKS_POR_ENTREGA);
    // Más de `u32::MAX` Sparks no caben en 256 KiB; saturar es la lectura segura igualmente.
    let validos = u32::try_from(sparks.iter().filter(|s| spark_con_forma_valida(s)).count())
        .unwrap_or(u32::MAX);
    Ok(DocumentoRecibido { sparks, validos })
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::id::IdMemoria;

    fn spark(trigger: &str, evidence: Option<&str>) -> SparkCompartido {
        SparkCompartido {
            id: IdMemoria::nuevo(7).unwrap(),
            trigger: trigger.into(),
            lesson: "l".into(),
            evidence: evidence.map(str::to_string),
            created_at: 1_780_000_000_000,
            sim: 0.75,
        }
    }

    #[test]
    fn escribe_la_forma_de_la_especificacion_sin_id() {
        let doc = escribir_documento(&[spark("t", None), spark("u", Some("e"))]).unwrap();
        assert_eq!(
            std::str::from_utf8(&doc).unwrap(),
            r#"{"sparks":[{"trigger":"t","lesson":"l","evidence":null,"created_at":1780000000000,"sim":0.75},{"trigger":"u","lesson":"l","evidence":"e","created_at":1780000000000,"sim":0.75}]}"#
        );
        assert_eq!(escribir_documento(&[]).unwrap(), br#"{"sparks":[]}"#);
    }

    #[test]
    fn lee_lo_que_escribe_y_cuenta_los_validos() {
        let doc = escribir_documento(&[spark("t", None), spark("u", Some("e"))]).unwrap();
        let leido = leer_documento(&doc).unwrap();
        assert_eq!((leido.sparks.len(), leido.validos), (2, 2));
        let raro = br#"{"sparks":[{"trigger":"t","lesson":"l"},{"trigger":3,"lesson":"l"},null,{"lesson":"l"}]}"#;
        let leido = leer_documento(raro).unwrap();
        assert_eq!((leido.sparks.len(), leido.validos), (4, 1));
    }

    #[test]
    fn un_documento_con_diez_mil_vacios_se_acota_y_el_acuse_es_coherente() {
        let mut doc = String::from(r#"{"sparks":["#);
        for _ in 0..10_000 {
            doc.push_str("{},");
        }
        doc.push_str(r#"{"trigger":"t","lesson":"l"}]}"#);
        let leido = leer_documento(doc.as_bytes()).unwrap();
        assert_eq!(leido.sparks.len(), MAX_SPARKS_POR_ENTREGA);
        assert_eq!(leido.validos, 0);
        let validos = format!(
            r#"{{"sparks":[{}]}}"#,
            vec![r#"{"trigger":"t","lesson":"l"}"#; 40].join(",")
        );
        let leido = leer_documento(validos.as_bytes()).unwrap();
        assert_eq!(leido.validos as usize, MAX_SPARKS_POR_ENTREGA);
    }

    #[test]
    fn rechaza_lo_que_no_es_exactamente_la_forma() {
        let casos: [(&[u8], ErrorDocumento); 8] = [
            (b"\xff", ErrorDocumento::NoUtf8),
            (b"{", ErrorDocumento::NoEsJson),
            (b"[]", ErrorDocumento::Forma),
            (b"{}", ErrorDocumento::Forma),
            (br#"{"sparks":{}}"#, ErrorDocumento::Forma),
            (br#"{"sparks":[],"otra":1}"#, ErrorDocumento::Forma),
            (br#"{"Sparks":[]}"#, ErrorDocumento::Forma),
            (br#"{"sparks":null}"#, ErrorDocumento::Forma),
        ];
        for (bytes, error) in casos {
            assert_eq!(leer_documento(bytes), Err(error), "{bytes:?}");
        }
    }

    #[test]
    fn el_tope_es_exacto_en_los_dos_sentidos() {
        // `{"sparks":[]}` mide 13 bytes; se rellena con espacios (JSON válido) hasta el borde.
        let mut justo = br#"{"sparks":[]}"#.to_vec();
        justo.resize(MAX_DOCUMENTO, b' ');
        assert!(leer_documento(&justo).is_ok());
        justo.push(b' ');
        assert_eq!(leer_documento(&justo), Err(ErrorDocumento::DemasiadoGrande));
        let enorme = "x".repeat(MAX_DOCUMENTO);
        assert_eq!(
            escribir_documento(&[spark("t", Some(&enorme))]),
            Err(ErrorDocumento::DemasiadoGrande)
        );
    }
}
