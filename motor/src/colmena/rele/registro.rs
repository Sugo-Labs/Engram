//! Los registros internos de la sesión del relé: el texto en claro que viaja cifrado dentro de
//! `datos` (3.4 de la especificación), su troceo y su reensamblado con topes.
//!
//! Es el ÚNICO dueño de codificar y decodificar esos registros. Los topes son de
//! [`crate::colmena::protocolo`]; aquí solo se aplican. Se lee DESPUÉS de descifrar, pero sigue
//! siendo entrada hostil (el otro nodo es un par no de confianza): nunca entra en pánico y falla
//! con [`ErrorRegistro`], que en la sesión se contesta con un `CIERRE(formato)` autenticado.
//!
//! Puerta pública: [`RegistroInterno`], [`CodigoDeCierreRele`], [`MotivoDeCierre`],
//! [`Reensamblado`], [`trocear`], [`BYTES_DE_DOCUMENTO_POR_TROZO`] y [`ErrorRegistro`].

use std::fmt;

use crate::colmena::protocolo::{
    MAX_BYTES_DE_MOTIVO, MAX_DOCUMENTO, MAX_REGISTRO, MAX_REGISTROS_POR_SENTIDO,
};

/// Por qué un registro interno (el texto en claro de una trama `datos`) no es válido.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorRegistro {
    /// El registro no tiene ni el byte de tipo.
    Vacio,
    /// El registro pasa de [`MAX_REGISTRO`] bytes.
    DemasiadoGrande,
    /// El primer byte no es un tipo de registro del contrato.
    TipoDesconocido(u8),
    /// Un `TROZO` sin su byte de fin.
    TrozoSinFin,
    /// El byte de fin de un `TROZO` no es 0 ni 1.
    FinInvalido(u8),
    /// Un `ACUSE` que no mide exactamente 5 bytes.
    AcuseMalFormado,
    /// Un `CIERRE` sin su byte de código.
    CierreSinCodigo,
    /// El código de un `CIERRE` no es uno del contrato.
    CodigoDeCierreDesconocido(u8),
    /// El motivo de un `CIERRE` no es UTF-8.
    MotivoNoUtf8,
    /// El motivo de un `CIERRE` pasa de [`MAX_BYTES_DE_MOTIVO`] bytes.
    MotivoDemasiadoLargo,
    /// El documento pasa de [`MAX_DOCUMENTO`] bytes.
    DocumentoDemasiadoGrande,
    /// Más de [`MAX_REGISTROS_POR_SENTIDO`] trozos para un solo documento.
    DemasiadosTrozos,
    /// Llegó un trozo después del que cerraba el documento.
    TrozoTrasElFin,
    /// El reensamblado ya falló antes y no se puede seguir usando.
    ReensambladoRoto,
}

impl fmt::Display for ErrorRegistro {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorRegistro::Vacio => write!(f, "registro vacío"),
            ErrorRegistro::DemasiadoGrande => {
                write!(f, "registro de más de {MAX_REGISTRO} bytes")
            }
            ErrorRegistro::TipoDesconocido(b) => {
                write!(f, "tipo de registro desconocido: {b:#04x}")
            }
            ErrorRegistro::TrozoSinFin => write!(f, "trozo sin byte de fin"),
            ErrorRegistro::FinInvalido(b) => write!(f, "byte de fin inválido: {b:#04x}"),
            ErrorRegistro::AcuseMalFormado => write!(f, "acuse que no mide 5 bytes"),
            ErrorRegistro::CierreSinCodigo => write!(f, "cierre sin código"),
            ErrorRegistro::CodigoDeCierreDesconocido(b) => {
                write!(f, "código de cierre desconocido: {b}")
            }
            ErrorRegistro::MotivoNoUtf8 => write!(f, "motivo de cierre que no es UTF-8"),
            ErrorRegistro::MotivoDemasiadoLargo => {
                write!(f, "motivo de cierre de más de {MAX_BYTES_DE_MOTIVO} bytes")
            }
            ErrorRegistro::DocumentoDemasiadoGrande => {
                write!(f, "documento de más de {MAX_DOCUMENTO} bytes")
            }
            ErrorRegistro::DemasiadosTrozos => {
                write!(
                    f,
                    "más de {MAX_REGISTROS_POR_SENTIDO} trozos en un documento"
                )
            }
            ErrorRegistro::TrozoTrasElFin => {
                write!(f, "trozo posterior al que cerraba el documento")
            }
            ErrorRegistro::ReensambladoRoto => write!(f, "reensamblado ya fallido"),
        }
    }
}

impl std::error::Error for ErrorRegistro {}

// ---------------------------------------------------------------------------------------------
// Registros internos
// ---------------------------------------------------------------------------------------------

/// Primer byte de un registro `TROZO`.
const TIPO_TROZO: u8 = 0x01;
/// Primer byte de un registro `ACUSE`.
const TIPO_ACUSE: u8 = 0x02;
/// Primer byte de un registro `CIERRE`.
const TIPO_CIERRE: u8 = 0x03;

/// Bytes de un `ACUSE`: el tipo y un `u32` en big endian.
const BYTES_DE_ACUSE: usize = 5;

/// Bytes de documento que caben en un `TROZO`: el registro entero menos el byte de tipo y el de
/// fin.
pub const BYTES_DE_DOCUMENTO_POR_TROZO: usize = MAX_REGISTRO - 2;

/// Códigos de un `CIERRE` autenticado (3.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodigoDeCierreRele {
    /// Fin normal.
    Normal,
    /// El carnet del otro extremo caducó durante la sesión.
    CarnetCaducado,
    /// Se superó el tamaño de documento.
    DemasiadoGrande,
    /// Un registro no tiene la forma del contrato.
    Formato,
    /// Se agotó el plazo de la sesión.
    Plazo,
    /// Se llegó al tope de registros por sentido.
    Agotado,
    /// Fallo interno de quien cierra.
    Interno,
}

impl CodigoDeCierreRele {
    /// Los siete códigos, en el orden numérico del contrato (0 a 6).
    pub const TODOS: [CodigoDeCierreRele; 7] = [
        CodigoDeCierreRele::Normal,
        CodigoDeCierreRele::CarnetCaducado,
        CodigoDeCierreRele::DemasiadoGrande,
        CodigoDeCierreRele::Formato,
        CodigoDeCierreRele::Plazo,
        CodigoDeCierreRele::Agotado,
        CodigoDeCierreRele::Interno,
    ];

    /// El byte del cable.
    pub fn como_byte(self) -> u8 {
        match self {
            CodigoDeCierreRele::Normal => 0,
            CodigoDeCierreRele::CarnetCaducado => 1,
            CodigoDeCierreRele::DemasiadoGrande => 2,
            CodigoDeCierreRele::Formato => 3,
            CodigoDeCierreRele::Plazo => 4,
            CodigoDeCierreRele::Agotado => 5,
            CodigoDeCierreRele::Interno => 6,
        }
    }

    /// El código con ese byte.
    pub fn desde_byte(byte: u8) -> Option<CodigoDeCierreRele> {
        CodigoDeCierreRele::TODOS
            .into_iter()
            .find(|c| c.como_byte() == byte)
    }
}

/// El motivo de un `CIERRE`: UTF-8 de como mucho [`MAX_BYTES_DE_MOTIVO`] bytes. Puede estar
/// vacío.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MotivoDeCierre(String);

impl MotivoDeCierre {
    /// Valida un motivo.
    ///
    /// # Errors
    /// [`ErrorRegistro::MotivoDemasiadoLargo`] si pasa de 123 bytes.
    pub fn nuevo(texto: &str) -> Result<MotivoDeCierre, ErrorRegistro> {
        if texto.len() > MAX_BYTES_DE_MOTIVO {
            return Err(ErrorRegistro::MotivoDemasiadoLargo);
        }
        Ok(MotivoDeCierre(texto.to_owned()))
    }

    /// El texto.
    pub fn como_texto(&self) -> &str {
        &self.0
    }
}

/// El texto en claro de UNA trama `datos`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistroInterno {
    /// Un trozo del documento de entrega. `fin` marca el último.
    Trozo {
        /// `true` en el último trozo del documento.
        fin: bool,
        /// Bytes del documento.
        bytes: Vec<u8>,
    },
    /// El iniciador confirma la entrega: cuántos Sparks de la entrega tenían forma válida.
    Acuse {
        /// Sparks válidos recibidos.
        sparks_validos: u32,
    },
    /// Fin autenticado de la sesión.
    Cierre {
        /// Por qué se cierra.
        codigo: CodigoDeCierreRele,
        /// Texto opcional.
        motivo: MotivoDeCierre,
    },
}

impl RegistroInterno {
    /// Los bytes del registro, listos para cifrar con el canal.
    ///
    /// # Errors
    /// [`ErrorRegistro::DemasiadoGrande`] si un trozo no cabe en [`MAX_REGISTRO`].
    pub fn codificar(&self) -> Result<Vec<u8>, ErrorRegistro> {
        match self {
            RegistroInterno::Trozo { fin, bytes } => {
                if bytes.len() > BYTES_DE_DOCUMENTO_POR_TROZO {
                    return Err(ErrorRegistro::DemasiadoGrande);
                }
                let mut v = Vec::with_capacity(bytes.len() + 2);
                v.push(TIPO_TROZO);
                v.push(u8::from(*fin));
                v.extend_from_slice(bytes);
                Ok(v)
            }
            RegistroInterno::Acuse { sparks_validos } => {
                let mut v = Vec::with_capacity(BYTES_DE_ACUSE);
                v.push(TIPO_ACUSE);
                v.extend_from_slice(&sparks_validos.to_be_bytes());
                Ok(v)
            }
            RegistroInterno::Cierre { codigo, motivo } => {
                let mut v = Vec::with_capacity(2 + motivo.como_texto().len());
                v.push(TIPO_CIERRE);
                v.push(codigo.como_byte());
                v.extend_from_slice(motivo.como_texto().as_bytes());
                Ok(v)
            }
        }
    }

    /// Lee un registro ya descifrado. Es entrada hostil aunque haya pasado la autenticación: el
    /// otro extremo puede ser un nodo legítimo con un fallo, o malicioso.
    ///
    /// # Errors
    /// Cualquier variante de [`ErrorRegistro`] salvo las del reensamblado; nunca entra en pánico.
    pub fn decodificar(bytes: &[u8]) -> Result<RegistroInterno, ErrorRegistro> {
        if bytes.len() > MAX_REGISTRO {
            return Err(ErrorRegistro::DemasiadoGrande);
        }
        let Some((&tipo, resto)) = bytes.split_first() else {
            return Err(ErrorRegistro::Vacio);
        };
        match tipo {
            TIPO_TROZO => {
                let Some((&fin, documento)) = resto.split_first() else {
                    return Err(ErrorRegistro::TrozoSinFin);
                };
                let fin = match fin {
                    0 => false,
                    1 => true,
                    otro => return Err(ErrorRegistro::FinInvalido(otro)),
                };
                Ok(RegistroInterno::Trozo {
                    fin,
                    bytes: documento.to_vec(),
                })
            }
            TIPO_ACUSE => {
                let cuatro: [u8; 4] = resto
                    .try_into()
                    .map_err(|_| ErrorRegistro::AcuseMalFormado)?;
                Ok(RegistroInterno::Acuse {
                    sparks_validos: u32::from_be_bytes(cuatro),
                })
            }
            TIPO_CIERRE => {
                let Some((&codigo, motivo)) = resto.split_first() else {
                    return Err(ErrorRegistro::CierreSinCodigo);
                };
                let codigo = CodigoDeCierreRele::desde_byte(codigo)
                    .ok_or(ErrorRegistro::CodigoDeCierreDesconocido(codigo))?;
                // El tope de longitud lo aplica `MotivoDeCierre::nuevo` (único dueño de la regla).
                let motivo =
                    std::str::from_utf8(motivo).map_err(|_| ErrorRegistro::MotivoNoUtf8)?;
                Ok(RegistroInterno::Cierre {
                    codigo,
                    motivo: MotivoDeCierre::nuevo(motivo)?,
                })
            }
            otro => Err(ErrorRegistro::TipoDesconocido(otro)),
        }
    }
}

/// Parte un documento de entrega en registros `TROZO` de como mucho [`MAX_REGISTRO`] bytes, el
/// último con fin. Un documento vacío sale como un solo trozo vacío con fin: siempre hay un
/// registro que cierra.
///
/// # Errors
/// [`ErrorRegistro::DocumentoDemasiadoGrande`] si pasa de [`MAX_DOCUMENTO`]: quien lo recibe lo
/// rechazaría con `CIERRE(demasiado_grande)`.
pub fn trocear(documento: &[u8]) -> Result<Vec<RegistroInterno>, ErrorRegistro> {
    if documento.len() > MAX_DOCUMENTO {
        return Err(ErrorRegistro::DocumentoDemasiadoGrande);
    }
    if documento.is_empty() {
        return Ok(vec![RegistroInterno::Trozo {
            fin: true,
            bytes: Vec::new(),
        }]);
    }
    let trozos = documento.chunks(BYTES_DE_DOCUMENTO_POR_TROZO);
    let total = trozos.len();
    Ok(trozos
        .enumerate()
        .map(|(i, trozo)| RegistroInterno::Trozo {
            fin: i + 1 == total,
            bytes: trozo.to_vec(),
        })
        .collect())
}

/// Estado del reensamblado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EstadoReensamblado {
    Abierto,
    Terminado,
    Roto,
}

/// Reensamblador del documento de entrega a partir de los `TROZO` que llegan. Nada se entrega
/// hasta tener el trozo con fin: un truncado final no produce un documento parcial.
///
/// Los topes se aplican ANTES de acumular: un documento de [`MAX_DOCUMENTO`] bytes exactos se
/// acepta y de uno más se rechaza sin haberlo guardado. Tras cualquier error queda inservible
/// (nada de lo que ya acumuló se adopta).
#[derive(Debug)]
pub struct Reensamblado {
    acumulado: Vec<u8>,
    trozos: usize,
    estado: EstadoReensamblado,
}

impl Default for Reensamblado {
    fn default() -> Self {
        Self::nuevo()
    }
}

impl Reensamblado {
    /// Un reensamblador vacío.
    pub fn nuevo() -> Reensamblado {
        Reensamblado {
            acumulado: Vec::new(),
            trozos: 0,
            estado: EstadoReensamblado::Abierto,
        }
    }

    /// Añade un trozo. Devuelve `Some(documento)` con el último trozo y `None` mientras falten.
    ///
    /// # Errors
    /// [`ErrorRegistro::DocumentoDemasiadoGrande`], [`ErrorRegistro::DemasiadosTrozos`],
    /// [`ErrorRegistro::TrozoTrasElFin`] o [`ErrorRegistro::ReensambladoRoto`]; tras el primero
    /// de ellos todas las llamadas devuelven [`ErrorRegistro::ReensambladoRoto`].
    pub fn anadir(&mut self, fin: bool, bytes: &[u8]) -> Result<Option<Vec<u8>>, ErrorRegistro> {
        match self.estado {
            EstadoReensamblado::Roto => return Err(ErrorRegistro::ReensambladoRoto),
            EstadoReensamblado::Terminado => return Err(self.romper(ErrorRegistro::TrozoTrasElFin)),
            EstadoReensamblado::Abierto => {}
        }
        if self.trozos >= MAX_REGISTROS_POR_SENTIDO {
            return Err(self.romper(ErrorRegistro::DemasiadosTrozos));
        }
        if self.acumulado.len().saturating_add(bytes.len()) > MAX_DOCUMENTO {
            return Err(self.romper(ErrorRegistro::DocumentoDemasiadoGrande));
        }
        self.trozos += 1;
        self.acumulado.extend_from_slice(bytes);
        if fin {
            self.estado = EstadoReensamblado::Terminado;
            return Ok(Some(std::mem::take(&mut self.acumulado)));
        }
        Ok(None)
    }

    /// Deja el reensamblador inservible y suelta lo acumulado.
    fn romper(&mut self, motivo: ErrorRegistro) -> ErrorRegistro {
        self.estado = EstadoReensamblado::Roto;
        self.acumulado = Vec::new();
        motivo
    }
}

#[cfg(test)]
mod pruebas;
