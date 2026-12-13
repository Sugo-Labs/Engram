//! Firma publicada del manifiesto de una release: dueño del FORMATO del fichero de firma, de QUÉ
//! bytes se firman exactamente y de la comprobación de una firma contra el [`Llavero`].
//!
//! La firma va APARTE, en su propio fichero junto al manifiesto (nunca dentro del ejecutable: en
//! macOS tocar un byte del binario rompe su firma de código). Los nombres de los dos ficheros los
//! fija [`super::manifiesto`].
//!
//! Formato: UNA línea de texto ASCII, de longitud fija ([`LONGITUD_FICHERO_FIRMA`] = 162 bytes):
//!
//! ```text
//! engram-firma-v1 <identificador: 16 hex> <firma Ed25519: 128 hex>\n
//! ```
//!
//! Hexadecimal solo en minúscula, un espacio entre campos y un único `\n` final (sin `\r`, sin
//! espacios de más, sin BOM). Por qué una línea fija y no JSON: cada par (clave, firma) tiene UNA
//! sola forma escrita, así que no hace falta forma canónica ni lector de JSON para la firma; el
//! tamaño exacto es a la vez el tope de lectura. La etiqueta con versión permite cambiar el formato
//! (otro algoritmo) sin ambigüedad: un `v2` que este ejecutable no conoce se rechaza.
//!
//! Qué se firma: `CONTEXTO || bytes exactos del manifiesto`, con `CONTEXTO` =
//! `engram-manifiesto-v1` seguido de un byte 0. Separa los dominios: aunque la clave de releases
//! solo debe firmar manifiestos, una firma suya sobre cualquier otra cosa nunca valdría como
//! manifiesto. Quien verifique fuera de este ejecutable (la extensión, la CI) antepone lo
//! mismo.
//!
//! La verificación es la ESTRICTA de Ed25519 ([`ClavePublicaEd25519::verificar_estricta`](crate::cifra::ClavePublicaEd25519::verificar_estricta)).
//!
//! Puerta pública: [`FirmaPublicada`] (leer, escribir, firmar), [`ErrorFirmaPublicada`],
//! [`LONGITUD_FICHERO_FIRMA`]. Dentro del crate: la comprobación contra el llavero, que solo
//! llama [`super::manifiesto::Manifiesto::verificar`].

use super::llavero::{ErrorLlavero, Hueco, IdClave, Llavero, LARGO_ID};
use crate::cifra::{
    hex_canonico_en, hex_codificar, ClavePrivadaEd25519, ErrorHexCanonico, FirmaEd25519,
};
use crate::error::ErrorFirma;
use std::fmt;

/// Etiqueta de formato con que empieza el fichero.
const ETIQUETA: &str = "engram-firma-v1";

/// Prefijo de separación de dominio de lo firmado.
const CONTEXTO: &[u8] = b"engram-manifiesto-v1\0";

/// Bytes de una firma Ed25519.
const LARGO_FIRMA: usize = 64;

/// Longitud EXACTA del fichero de firma: etiqueta, espacio, identificador, espacio, firma y `\n`.
/// Es también el tope de lectura: quien lo baje no necesita leer ni un byte más (uno más basta
/// para saber que sobra).
pub const LONGITUD_FICHERO_FIRMA: usize =
    ETIQUETA.len() + 1 + 2 * LARGO_ID + 1 + 2 * LARGO_FIRMA + 1;

/// Por qué una firma publicada no se acepta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorFirmaPublicada {
    /// El fichero no mide [`LONGITUD_FICHERO_FIRMA`] bytes.
    Longitud {
        /// Bytes recibidos.
        encontrada: usize,
    },
    /// El fichero no tiene la forma exacta (etiqueta, separadores, hexadecimal en minúscula o
    /// final de línea).
    Formato {
        /// Posición del primer byte que no cuadra.
        posicion: usize,
    },
    /// El llavero no da la clave (vacío o clave no listada).
    Llavero(ErrorLlavero),
    /// La firma no vale para estos bytes con esa clave.
    NoValida(ErrorFirma),
}

impl fmt::Display for ErrorFirmaPublicada {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Longitud { encontrada } => write!(
                f,
                "el fichero de firma mide {encontrada} bytes y debe medir {LONGITUD_FICHERO_FIRMA}"
            ),
            Self::Formato { posicion } => write!(
                f,
                "el fichero de firma no tiene el formato esperado (posición {posicion})"
            ),
            Self::Llavero(e) => write!(f, "{e}"),
            Self::NoValida(e) => write!(f, "la firma del manifiesto no es válida: {e}"),
        }
    }
}

impl std::error::Error for ErrorFirmaPublicada {}

/// El contenido de un fichero de firma: con qué clave y qué firma.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FirmaPublicada {
    id: IdClave,
    firma: FirmaEd25519,
}

impl FirmaPublicada {
    /// Lee el fichero de firma con la forma exacta de la cabecera del módulo.
    ///
    /// # Errors
    /// [`ErrorFirmaPublicada::Longitud`] o [`ErrorFirmaPublicada::Formato`].
    pub fn leer(bytes: &[u8]) -> Result<FirmaPublicada, ErrorFirmaPublicada> {
        if bytes.len() != LONGITUD_FICHERO_FIRMA {
            return Err(ErrorFirmaPublicada::Longitud {
                encontrada: bytes.len(),
            });
        }
        let mut lector = Lector { bytes, posicion: 0 };
        lector.literal(ETIQUETA.as_bytes())?;
        lector.literal(b" ")?;
        let mut id = [0u8; LARGO_ID];
        lector.hex(&mut id)?;
        lector.literal(b" ")?;
        let mut firma = [0u8; LARGO_FIRMA];
        lector.hex(&mut firma)?;
        lector.literal(b"\n")?;
        Ok(FirmaPublicada {
            id: IdClave::desde_bytes(id),
            firma: FirmaEd25519::desde_bytes(firma),
        })
    }

    /// El fichero de firma, en su forma exacta.
    pub fn a_texto(&self) -> String {
        format!(
            "{ETIQUETA} {} {}\n",
            self.id,
            hex_codificar(self.firma.bytes())
        )
    }

    /// Identificador de la clave con que dice estar hecha.
    pub fn id(&self) -> IdClave {
        self.id
    }

    /// Firma `manifiesto` (sus bytes exactos) con `clave`: el lado del publicador. No comprueba
    /// que el manifiesto sea válido ni que la clave esté en el llavero; para publicar, la
    /// herramienta lo hace con [`super::publicacion::firmar_manifiesto`], que verifica lo firmado.
    pub fn firmar(manifiesto: &[u8], clave: &ClavePrivadaEd25519) -> FirmaPublicada {
        FirmaPublicada {
            id: IdClave::de(clave.publica()),
            firma: clave.firmar(&mensaje(manifiesto)),
        }
    }

    /// Comprueba la firma sobre los bytes EXACTOS de `manifiesto` con la clave del llavero que
    /// nombra. Devuelve el hueco de la clave que la hizo.
    ///
    /// # Errors
    /// [`ErrorFirmaPublicada::Llavero`] si el llavero está vacío o no tiene la clave;
    /// [`ErrorFirmaPublicada::NoValida`] si la firma no vale.
    pub(crate) fn comprobar(
        &self,
        manifiesto: &[u8],
        llavero: &Llavero,
    ) -> Result<Hueco, ErrorFirmaPublicada> {
        let (publica, hueco) = llavero
            .clave(&self.id)
            .map_err(ErrorFirmaPublicada::Llavero)?;
        publica
            .verificar_estricta(&mensaje(manifiesto), &self.firma)
            .map_err(ErrorFirmaPublicada::NoValida)?;
        Ok(hueco)
    }
}

/// Lo que se firma: el contexto y los bytes exactos del manifiesto.
fn mensaje(manifiesto: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(CONTEXTO.len() + manifiesto.len());
    m.extend_from_slice(CONTEXTO);
    m.extend_from_slice(manifiesto);
    m
}

/// Recorrido del fichero de firma, campo a campo; cada error dice la posición absoluta.
struct Lector<'a> {
    bytes: &'a [u8],
    posicion: usize,
}

impl Lector<'_> {
    fn trozo(&mut self, largo: usize) -> Result<&[u8], ErrorFirmaPublicada> {
        let fin = self.posicion + largo;
        self.bytes
            .get(self.posicion..fin)
            .ok_or(ErrorFirmaPublicada::Formato {
                posicion: self.posicion,
            })
    }

    fn literal(&mut self, esperado: &[u8]) -> Result<(), ErrorFirmaPublicada> {
        let inicio = self.posicion;
        let t = self.trozo(esperado.len())?;
        if let Some(i) = t.iter().zip(esperado).position(|(a, b)| a != b) {
            return Err(ErrorFirmaPublicada::Formato {
                posicion: inicio + i,
            });
        }
        self.posicion += esperado.len();
        Ok(())
    }

    fn hex(&mut self, destino: &mut [u8]) -> Result<(), ErrorFirmaPublicada> {
        let inicio = self.posicion;
        let t = self.trozo(2 * destino.len())?;
        hex_canonico_en(t, destino).map_err(|e| ErrorFirmaPublicada::Formato {
            posicion: inicio
                + match e {
                    ErrorHexCanonico::Caracter { posicion } => posicion,
                    // `trozo` ya dio exactamente el doble de bytes: no ocurre.
                    ErrorHexCanonico::Longitud { .. } => 0,
                },
        })?;
        self.posicion += 2 * destino.len();
        Ok(())
    }
}
