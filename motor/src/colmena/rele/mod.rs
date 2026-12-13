//! Relé cifrado de extremo a extremo de la Colmena (contrato 0.6.0): lo que dos nodos se dicen a
//! través del bróker sin que este vea el contenido.
//!
//! Un dueño por cometido (el nombre de tipo, de campo y los topes del cable son de
//! [`super::protocolo`]):
//!
//! - [`suite`]: qué suites existen, cuál gana en la negociación y cómo se escribe su nombre; y lo
//!   que la suite fija para el apretón (etiquetas, prólogo, mensaje firmado, `ask_tag`, huella).
//! - [`trama`]: codificar y decodificar la trama `relay` y el `relay_error`, con sus límites.
//!   Nadie más toca el base64url ni el JSON de la trama.
//! - [`registro`]: los registros internos cifrados dentro de `datos`, su troceo y su reensamblado.
//! - [`documento`]: el documento de entrega que viaja troceado (`{"sparks":[...]}`).
//! - [`sesion`]: la máquina de UNA sesión en cualquiera de los dos roles: el estado y el orden
//!   de las comprobaciones, y nada más.
//!
//! Puerta pública: los submódulos, [`ErrorRele`] y [`PasoDeAdmision`].

use std::fmt;

pub mod documento;
pub mod registro;
pub mod sesion;
pub mod suite;
pub mod trama;

/// En qué paso de la verificación del par (2.5 de la especificación) se le negó la admisión.
/// Todos se contestan con el mismo `aborto abortado` (sin oráculo sobre la política); el paso
/// solo sirve al registro y a los contadores locales.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasoDeAdmision {
    /// Paso 4: el tenant del carnet del par no es el del carnet propio.
    Tenant,
    /// Paso 5: el par es este mismo nodo (reflexión).
    Reflexion,
    /// Paso 6: la firma del apretón no verifica con la clave del carnet del par.
    Firma,
    /// Paso 7 (solo el respondedor): el secreto de la pregunta no es el del `ask_tag`.
    SecretoAsk,
    /// Paso 8 (solo el iniciador): el dueño del carnet no es el que anunció el bróker en `offers`
    /// (línea de registro `owner_no_coincide`: el bróker miente).
    Owner,
}

impl PasoDeAdmision {
    /// Nombre para el registro y los contadores.
    pub fn como_texto(self) -> &'static str {
        match self {
            PasoDeAdmision::Tenant => "tenant",
            PasoDeAdmision::Reflexion => "reflexion",
            PasoDeAdmision::Firma => "firma",
            PasoDeAdmision::SecretoAsk => "secreto_ask",
            PasoDeAdmision::Owner => "owner_no_coincide",
        }
    }
}

/// Por qué ESTE extremo dio por fallida una sesión del relé. Es local (no viaja): al otro extremo
/// solo le llega el código de aborto o de cierre que le corresponde, que la sesión elige. Ninguna
/// variante lleva secretos (claves, `secreto_ask`, material del apretón).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorRele {
    /// La trama, un mensaje del apretón, una carga o un registro no tienen la forma del contrato
    /// (incluidos los pasos 1 y 2 de 2.5 y un registro que no descifra). El texto dice qué.
    Formato(&'static str),
    /// Algo pasa de su tope: carga del apretón, registro o documento. El texto dice qué.
    DemasiadoGrande(&'static str),
    /// Respondedor: la suite del primer mensaje no la admite este nodo.
    SuiteDesconocida,
    /// Respondedor: la suite usada no es la mejor común de la lista del iniciador.
    Degradacion,
    /// Paso 3: el carnet del par está caducado (descontada la tolerancia de reloj).
    CarnetCaducado,
    /// Paso 3: el carnet del par no vale por otro motivo (texto de `pares`, para el registro).
    CarnetRechazado(String),
    /// Pasos 4 a 8: admisión denegada.
    Admision(PasoDeAdmision),
    /// Venció un plazo: el del apretón, el del acuse o la vida de la sesión.
    Plazo,
    /// La sesión llegó a la caducidad del carnet del par.
    CarnetDelParVencido,
    /// Se llegó al tope de registros por sentido.
    Agotado,
    /// No se pudo obtener el carnet propio para firmar (motivo del renovador).
    CarnetPropio(String),
    /// Un fallo propio que no debería ocurrir (cifrar, escribir JSON): el texto dice dónde.
    Interno(&'static str),
}

impl fmt::Display for ErrorRele {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorRele::Formato(que) => write!(f, "formato: {que}"),
            ErrorRele::DemasiadoGrande(que) => write!(f, "demasiado grande: {que}"),
            ErrorRele::SuiteDesconocida => write!(f, "suite desconocida"),
            ErrorRele::Degradacion => write!(f, "degradación de suite"),
            ErrorRele::CarnetCaducado => write!(f, "carnet del par caducado"),
            ErrorRele::CarnetRechazado(motivo) => write!(f, "carnet del par rechazado: {motivo}"),
            ErrorRele::Admision(paso) => write!(f, "admisión denegada ({})", paso.como_texto()),
            ErrorRele::Plazo => write!(f, "plazo vencido"),
            ErrorRele::CarnetDelParVencido => {
                write!(f, "la sesión llegó a la caducidad del carnet del par")
            }
            ErrorRele::Agotado => write!(f, "tope de registros por sentido"),
            ErrorRele::CarnetPropio(motivo) => {
                write!(f, "no se pudo obtener el carnet propio: {motivo}")
            }
            ErrorRele::Interno(que) => write!(f, "fallo interno: {que}"),
        }
    }
}

impl std::error::Error for ErrorRele {}
