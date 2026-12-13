//! La trama `relay` del cable y el `relay_error` del bróker (3.2 y 3.3 de la especificación del
//! relé).
//!
//! Es el ÚNICO dueño de codificar y decodificar esas dos tramas: nadie más toca el base64url ni el
//! JSON del relé. Los nombres de campo y los topes son de [`crate::colmena::protocolo`]; aquí solo
//! se aplican. Lo que viaja cifrado DENTRO de `datos` (registros, troceo y reensamblado) es de
//! [`super::registro`].
//!
//! Todo lo que llega es entrada hostil (un bróker malicioso puede mandar lo que quiera), así que
//! decodificar NUNCA entra en pánico y siempre falla con una variante propia que dice qué campo o
//! qué límite se incumplió. Los límites se validan una sola vez, en el constructor de cada
//! *newtype*: de ahí en adelante un [`AskId`] o un [`DatosRele`] en la mano ya está acotado. Un
//! fallo de esta capa ([`ErrorTrama`]) aborta la sesión en claro.
//!
//! Puerta pública: [`TramaRele`], [`CuerpoRele`], [`FaseRele`], [`CodigoDeAborto`],
//! [`RelayError`], [`CodigoErrorRelay`] y los tipos acotados ([`SesionId`], [`AskId`],
//! [`IdDePar`], [`DatosRele`], [`MensajeDeFallo`]).

use std::fmt;

use super::suite::{ErrorSuite, ListaDeSuites, NombreDeSuite};
use crate::cifra::{base64url_codificar, base64url_decodificar};
use crate::colmena::protocolo::{
    campos, CodigoDeRechazo, Sobre, TipoMensaje, BYTES_DE_SESION, CARACTERES_DE_SESION, MAX_ASK_ID,
    MAX_BYTES_DE_MENSAJE, MAX_DATOS_RELE, MAX_ID_DE_PAR, MAX_SUITES_OFRECIDAS, MIN_ASK_ID,
    MIN_DATOS_RELE, TOPE_TRAMA_RELE,
};
use crate::error::ErrorJson;
use crate::json::{Objeto, Valor};

// ---------------------------------------------------------------------------------------------
// Errores
// ---------------------------------------------------------------------------------------------

/// Por qué una trama `relay` o un `relay_error` no se pudo escribir o leer. Los campos se nombran
/// con la constante de [`campos`], que es también como se ve en el registro.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorTrama {
    /// El sobre no es de tipo `relay`.
    NoEsRelay,
    /// El sobre no es de tipo `relay_error`.
    NoEsRelayError,
    /// El texto recibido pasa de [`TOPE_TRAMA_RELE`] bytes.
    TramaDemasiadoGrande {
        /// Bytes del texto recibido.
        bytes: usize,
    },
    /// El `payload` no es un objeto.
    PayloadNoEsObjeto,
    /// Falta un campo obligatorio.
    FaltaCampo(&'static str),
    /// El campo existe pero no es del tipo JSON que toca (por ejemplo, un número donde va texto).
    CampoDeOtroTipo(&'static str),
    /// El campo está fuera de sus límites de longitud.
    CampoFueraDeRango(&'static str),
    /// El campo no es base64url sin relleno canónico.
    Base64(&'static str),
    /// El campo es texto válido pero no es un valor conocido (fase o código desconocidos).
    ValorDesconocido(&'static str),
    /// El campo es de otra fase: una trama de `datos` con `code`, un `aborto` con `datos`...
    CampoNoPermitido(&'static str),
    /// El nombre o la lista de suites no es válido.
    Suite(ErrorSuite),
    /// Fallo del escritor JSON (solo por anidamiento excesivo, imposible con estas tramas).
    Json(ErrorJson),
}

impl fmt::Display for ErrorTrama {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorTrama::NoEsRelay => write!(f, "el sobre no es de tipo relay"),
            ErrorTrama::NoEsRelayError => write!(f, "el sobre no es de tipo relay_error"),
            ErrorTrama::TramaDemasiadoGrande { bytes } => write!(
                f,
                "trama relay de {bytes} bytes (el tope es {TOPE_TRAMA_RELE})"
            ),
            ErrorTrama::PayloadNoEsObjeto => write!(f, "el payload no es un objeto"),
            ErrorTrama::FaltaCampo(c) => write!(f, "falta el campo {c}"),
            ErrorTrama::CampoDeOtroTipo(c) => write!(f, "el campo {c} no es del tipo esperado"),
            ErrorTrama::CampoFueraDeRango(c) => write!(f, "el campo {c} está fuera de sus límites"),
            ErrorTrama::Base64(c) => write!(f, "el campo {c} no es base64url canónico"),
            ErrorTrama::ValorDesconocido(c) => write!(f, "el campo {c} tiene un valor desconocido"),
            ErrorTrama::CampoNoPermitido(c) => {
                write!(f, "el campo {c} no corresponde a esta fase")
            }
            ErrorTrama::Suite(e) => write!(f, "suite no válida: {e}"),
            ErrorTrama::Json(e) => write!(f, "no se pudo escribir la trama: {e}"),
        }
    }
}

impl std::error::Error for ErrorTrama {}

impl From<ErrorSuite> for ErrorTrama {
    fn from(e: ErrorSuite) -> Self {
        ErrorTrama::Suite(e)
    }
}

// ---------------------------------------------------------------------------------------------
// Tipos acotados
// ---------------------------------------------------------------------------------------------

/// Valida que `texto` mida entre `minimo` y `maximo` bytes.
fn acotar_texto(
    texto: &str,
    minimo: usize,
    maximo: usize,
    campo: &'static str,
) -> Result<String, ErrorTrama> {
    if texto.len() < minimo || texto.len() > maximo {
        return Err(ErrorTrama::CampoFueraDeRango(campo));
    }
    Ok(texto.to_owned())
}

/// La sesión de una trama `relay`: 16 bytes aleatorios del iniciador. Su forma en el cable es
/// base64url sin relleno de EXACTAMENTE 22 caracteres, y solo hay una forma canónica por sesión.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SesionId([u8; BYTES_DE_SESION]);

impl SesionId {
    /// La sesión con esos 16 bytes.
    pub fn desde_bytes(bytes: [u8; BYTES_DE_SESION]) -> SesionId {
        SesionId(bytes)
    }

    /// Los 16 bytes crudos (los que entran en el prólogo del apretón).
    pub fn bytes(&self) -> &[u8; BYTES_DE_SESION] {
        &self.0
    }

    /// Lee la forma del cable.
    ///
    /// # Errors
    /// [`ErrorTrama::CampoFueraDeRango`] si no mide 22 caracteres o no decodifica a 16 bytes, y
    /// [`ErrorTrama::Base64`] si no es base64url canónico.
    pub fn desde_texto(texto: &str) -> Result<SesionId, ErrorTrama> {
        if texto.len() != CARACTERES_DE_SESION {
            return Err(ErrorTrama::CampoFueraDeRango(campos::SESION));
        }
        let crudo = base64url_decodificar(texto).map_err(|_| ErrorTrama::Base64(campos::SESION))?;
        let bytes: [u8; BYTES_DE_SESION] = crudo
            .try_into()
            .map_err(|_| ErrorTrama::CampoFueraDeRango(campos::SESION))?;
        Ok(SesionId(bytes))
    }

    /// La forma del cable.
    pub fn a_texto(&self) -> String {
        base64url_codificar(&self.0)
    }
}

/// El `ask_id` de una pregunta: de [`MIN_ASK_ID`] a [`MAX_ASK_ID`] bytes UTF-8.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskId(String);

impl AskId {
    /// Valida un `ask_id`.
    ///
    /// # Errors
    /// [`ErrorTrama::CampoFueraDeRango`] si mide menos de 1 o más de 128 bytes.
    pub fn nuevo(texto: &str) -> Result<AskId, ErrorTrama> {
        acotar_texto(texto, MIN_ASK_ID, MAX_ASK_ID, campos::ASK_ID).map(AskId)
    }

    /// El texto.
    pub fn como_texto(&self) -> &str {
        &self.0
    }
}

/// El identificador de conexión del otro extremo (`peer_id`), de 1 a [`MAX_ID_DE_PAR`] bytes. Es
/// palabra del bróker: sirve para direccionar, nunca para identificar a un nodo (eso lo hace el
/// carnet verificado en el apretón).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdDePar(String);

impl IdDePar {
    /// Valida un identificador de par.
    ///
    /// # Errors
    /// [`ErrorTrama::CampoFueraDeRango`] si mide menos de 1 o más de 128 bytes.
    pub fn nuevo(texto: &str) -> Result<IdDePar, ErrorTrama> {
        Self::de_campo(texto, campos::TO)
    }

    /// El mismo valor, pero con el campo del cable que lo trajo en el mensaje de error.
    fn de_campo(texto: &str, campo: &'static str) -> Result<IdDePar, ErrorTrama> {
        acotar_texto(texto, 1, MAX_ID_DE_PAR, campo).map(IdDePar)
    }

    /// El texto.
    pub fn como_texto(&self) -> &str {
        &self.0
    }
}

/// La carga de una trama `apreton` o `datos`: de [`MIN_DATOS_RELE`] a [`MAX_DATOS_RELE`] bytes ya
/// decodificados (un mensaje Noise o un registro cifrado).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatosRele(Vec<u8>);

impl DatosRele {
    /// Valida unos bytes.
    ///
    /// # Errors
    /// [`ErrorTrama::CampoFueraDeRango`] si hay 0 bytes o más de 65535.
    pub fn nuevo(bytes: Vec<u8>) -> Result<DatosRele, ErrorTrama> {
        if bytes.len() < MIN_DATOS_RELE || bytes.len() > MAX_DATOS_RELE {
            return Err(ErrorTrama::CampoFueraDeRango(campos::DATOS));
        }
        Ok(DatosRele(bytes))
    }

    /// Lee la forma del cable.
    ///
    /// # Errors
    /// [`ErrorTrama::Base64`] si no es base64url canónico y los de [`DatosRele::nuevo`].
    pub fn desde_texto(texto: &str) -> Result<DatosRele, ErrorTrama> {
        let bytes = base64url_decodificar(texto).map_err(|_| ErrorTrama::Base64(campos::DATOS))?;
        DatosRele::nuevo(bytes)
    }

    /// Los bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    /// Los bytes, entregados a quien los va a descifrar.
    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }

    /// La forma del cable.
    pub fn a_texto(&self) -> String {
        base64url_codificar(&self.0)
    }
}

/// El texto opcional de un `aborto` o `relay_error`: como mucho [`MAX_BYTES_DE_MENSAJE`] bytes. Es
/// solo para el registro; ninguna decisión depende de él.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MensajeDeFallo(String);

impl MensajeDeFallo {
    /// Valida un mensaje.
    ///
    /// # Errors
    /// [`ErrorTrama::CampoFueraDeRango`] si pasa de 200 bytes.
    pub fn nuevo(texto: &str) -> Result<MensajeDeFallo, ErrorTrama> {
        acotar_texto(texto, 0, MAX_BYTES_DE_MENSAJE, campos::MESSAGE).map(MensajeDeFallo)
    }

    /// El texto.
    pub fn como_texto(&self) -> &str {
        &self.0
    }
}

// ---------------------------------------------------------------------------------------------
// Fases y códigos de la trama
// ---------------------------------------------------------------------------------------------

/// La fase de una trama `relay`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaseRele {
    /// Uno de los tres mensajes del apretón.
    Apreton,
    /// Un registro de transporte cifrado.
    Datos,
    /// Aborto en CLARO, sin autenticar: solo puede terminar la sesión como fallo.
    Aborto,
}

impl FaseRele {
    /// Las tres fases.
    pub const TODAS: [FaseRele; 3] = [FaseRele::Apreton, FaseRele::Datos, FaseRele::Aborto];

    /// El nombre en el cable.
    pub fn como_texto(self) -> &'static str {
        match self {
            FaseRele::Apreton => "apreton",
            FaseRele::Datos => "datos",
            FaseRele::Aborto => "aborto",
        }
    }

    /// La fase con ese nombre.
    pub fn desde_texto(texto: &str) -> Option<FaseRele> {
        FaseRele::TODAS
            .into_iter()
            .find(|f| f.como_texto() == texto)
    }
}

/// Códigos de un `aborto` en claro (3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodigoDeAborto {
    /// La suite no la admite el respondedor; la trama lleva su lista de suites.
    SuiteDesconocida,
    /// Alguien forzó una suite peor que la mejor común.
    Degradacion,
    /// El carnet del otro extremo caducó. Su nombre es el de [`CodigoDeRechazo`].
    CarnetCaducado,
    /// Rechazo por un motivo de admisión: genérico a propósito, sin oráculo sobre la política.
    Abortado,
    /// El respondedor no admite más sesiones.
    Ocupado,
    /// No hay candidatos preparados para ese `ask_id`.
    Caducada,
    /// La trama o el apretón no tienen la forma del contrato.
    Formato,
}

impl CodigoDeAborto {
    /// Los siete códigos.
    pub const TODOS: [CodigoDeAborto; 7] = [
        CodigoDeAborto::SuiteDesconocida,
        CodigoDeAborto::Degradacion,
        CodigoDeAborto::CarnetCaducado,
        CodigoDeAborto::Abortado,
        CodigoDeAborto::Ocupado,
        CodigoDeAborto::Caducada,
        CodigoDeAborto::Formato,
    ];

    /// El nombre en el cable. El del carnet caducado lo da [`CodigoDeRechazo`] para que el
    /// contrato tenga un solo dueño de ese texto.
    pub fn como_texto(self) -> &'static str {
        match self {
            CodigoDeAborto::SuiteDesconocida => "suite_desconocida",
            CodigoDeAborto::Degradacion => "degradacion",
            CodigoDeAborto::CarnetCaducado => CodigoDeRechazo::CarnetCaducado.como_texto(),
            CodigoDeAborto::Abortado => "abortado",
            CodigoDeAborto::Ocupado => "ocupado",
            CodigoDeAborto::Caducada => "caducada",
            CodigoDeAborto::Formato => "formato",
        }
    }

    /// El código con ese nombre.
    pub fn desde_texto(texto: &str) -> Option<CodigoDeAborto> {
        CodigoDeAborto::TODOS
            .into_iter()
            .find(|c| c.como_texto() == texto)
    }
}

/// Códigos de un `relay_error` del bróker (3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodigoErrorRelay {
    /// El destino no está conectado.
    NoPeer,
    /// No hay relación de pregunta entre emisor y destino.
    NoAutorizado,
    /// La trama no abre sesión y la sesión no existe.
    SesionDesconocida,
    /// La trama pasa del tope del bróker.
    DemasiadoGrande,
    /// Se superó un tope de ritmo o de sesión.
    Cuota,
    /// El destino no da abasto (contrapresión).
    Saturado,
    /// El otro extremo de una sesión abierta se desconectó.
    ParDesconectado,
    /// La trama no tiene la forma del contrato.
    MalFormado,
}

impl CodigoErrorRelay {
    /// Los ocho códigos.
    pub const TODOS: [CodigoErrorRelay; 8] = [
        CodigoErrorRelay::NoPeer,
        CodigoErrorRelay::NoAutorizado,
        CodigoErrorRelay::SesionDesconocida,
        CodigoErrorRelay::DemasiadoGrande,
        CodigoErrorRelay::Cuota,
        CodigoErrorRelay::Saturado,
        CodigoErrorRelay::ParDesconectado,
        CodigoErrorRelay::MalFormado,
    ];

    /// El nombre en el cable.
    pub fn como_texto(self) -> &'static str {
        match self {
            CodigoErrorRelay::NoPeer => "no_peer",
            CodigoErrorRelay::NoAutorizado => "no_autorizado",
            CodigoErrorRelay::SesionDesconocida => "sesion_desconocida",
            CodigoErrorRelay::DemasiadoGrande => "demasiado_grande",
            CodigoErrorRelay::Cuota => "cuota",
            CodigoErrorRelay::Saturado => "saturado",
            CodigoErrorRelay::ParDesconectado => "par_desconectado",
            CodigoErrorRelay::MalFormado => "mal_formado",
        }
    }

    /// El código con ese nombre.
    pub fn desde_texto(texto: &str) -> Option<CodigoErrorRelay> {
        CodigoErrorRelay::TODOS
            .into_iter()
            .find(|c| c.como_texto() == texto)
    }
}

// ---------------------------------------------------------------------------------------------
// Ayudas de lectura del payload
// ---------------------------------------------------------------------------------------------

/// Campo de texto obligatorio.
fn texto_de<'a>(o: &'a Objeto, campo: &'static str) -> Result<&'a str, ErrorTrama> {
    match o.obtener(campo) {
        None => Err(ErrorTrama::FaltaCampo(campo)),
        Some(v) => v.como_texto().ok_or(ErrorTrama::CampoDeOtroTipo(campo)),
    }
}

/// Campo de texto opcional: ausente es `None`; presente con otro tipo (también `null`) es error.
fn texto_opcional<'a>(o: &'a Objeto, campo: &'static str) -> Result<Option<&'a str>, ErrorTrama> {
    match o.obtener(campo) {
        None => Ok(None),
        Some(v) => v
            .como_texto()
            .map(Some)
            .ok_or(ErrorTrama::CampoDeOtroTipo(campo)),
    }
}

/// Exige que el campo NO esté: pertenece a otra fase.
fn prohibido(o: &Objeto, campo: &'static str) -> Result<(), ErrorTrama> {
    if o.obtener(campo).is_some() {
        return Err(ErrorTrama::CampoNoPermitido(campo));
    }
    Ok(())
}

/// El `payload` de un sobre como objeto.
fn objeto_de(sobre: &Sobre) -> Result<&Objeto, ErrorTrama> {
    sobre
        .payload
        .como_objeto()
        .ok_or(ErrorTrama::PayloadNoEsObjeto)
}

/// La lista `suites`, validada. El tope se comprueba ANTES de convertir cada nombre: una lista
/// enorme no cuesta más que su longitud.
fn lista_de_suites(valor: &Valor) -> Result<ListaDeSuites, ErrorTrama> {
    let elementos = valor
        .como_lista()
        .ok_or(ErrorTrama::CampoDeOtroTipo(campos::SUITES))?;
    if elementos.len() > MAX_SUITES_OFRECIDAS {
        return Err(ErrorSuite::ListaDemasiadoLarga.into());
    }
    let mut nombres = Vec::with_capacity(elementos.len());
    for e in elementos {
        let texto = e
            .como_texto()
            .ok_or(ErrorTrama::CampoDeOtroTipo(campos::SUITES))?;
        nombres.push(NombreDeSuite::nuevo(texto)?);
    }
    Ok(ListaDeSuites::nueva(nombres)?)
}

fn lista_a_valor(lista: &ListaDeSuites) -> Valor {
    Valor::Lista(
        lista
            .nombres()
            .iter()
            .map(|n| Valor::Texto(n.como_texto().to_owned()))
            .collect(),
    )
}

// ---------------------------------------------------------------------------------------------
// La trama `relay`
// ---------------------------------------------------------------------------------------------

/// Lo que cambia según la fase de una trama `relay`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CuerpoRele {
    /// Un mensaje del apretón. `suites` solo viaja en el primero de la sesión (el del iniciador);
    /// que sea el primero lo juzga la sesión, no la trama.
    Apreton {
        /// Suites que ofrece el iniciador, en su orden de preferencia.
        suites: Option<ListaDeSuites>,
        /// El mensaje Noise.
        datos: DatosRele,
    },
    /// Un registro de transporte cifrado.
    Datos {
        /// El registro cifrado.
        datos: DatosRele,
    },
    /// Aborto en claro. `suites` va si y solo si el código es
    /// [`CodigoDeAborto::SuiteDesconocida`]: es la lista que admite quien rechaza.
    Aborto {
        /// Por qué se aborta.
        codigo: CodigoDeAborto,
        /// Las suites que admite quien rechaza una suite desconocida.
        suites: Option<ListaDeSuites>,
        /// Texto opcional para el registro.
        mensaje: Option<MensajeDeFallo>,
    },
}

/// Una trama `relay`. Nodo a bróker lleva el destino en `to`; bróker a nodo lleva el emisor en
/// `from`, puesto por el bróker. Aquí los dos son [`TramaRele::par`]: al escribir es el destino y
/// al leer es el emisor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TramaRele {
    /// El otro extremo (destino al escribir, emisor al leer).
    pub par: IdDePar,
    /// La pregunta a la que pertenece la sesión.
    pub ask_id: AskId,
    /// La sesión.
    pub sesion: SesionId,
    /// La suite de la sesión, tal como la trae la trama: puede ser una que este nodo no conozca.
    pub suite: NombreDeSuite,
    /// Lo propio de la fase.
    pub cuerpo: CuerpoRele,
}

impl TramaRele {
    /// La fase de esta trama.
    pub fn fase(&self) -> FaseRele {
        match self.cuerpo {
            CuerpoRele::Apreton { .. } => FaseRele::Apreton,
            CuerpoRele::Datos { .. } => FaseRele::Datos,
            CuerpoRele::Aborto { .. } => FaseRele::Aborto,
        }
    }

    /// El sobre de un `relay` nodo a bróker, con las claves en el orden del contrato.
    ///
    /// # Errors
    /// [`ErrorTrama::CampoNoPermitido`] si un `aborto` lleva `suites` sin ser de suite
    /// desconocida, o no las lleva siendo de suite desconocida (no se escriben tramas que el otro
    /// extremo rechazaría).
    pub fn a_sobre(&self) -> Result<Sobre, ErrorTrama> {
        let mut p = Objeto::new();
        p.insertar(campos::TO, Valor::Texto(self.par.como_texto().to_owned()));
        p.insertar(
            campos::ASK_ID,
            Valor::Texto(self.ask_id.como_texto().to_owned()),
        );
        p.insertar(campos::SESION, Valor::Texto(self.sesion.a_texto()));
        p.insertar(
            campos::FASE,
            Valor::Texto(self.fase().como_texto().to_owned()),
        );
        p.insertar(
            campos::SUITE,
            Valor::Texto(self.suite.como_texto().to_owned()),
        );
        match &self.cuerpo {
            CuerpoRele::Apreton { suites, datos } => {
                if let Some(s) = suites {
                    p.insertar(campos::SUITES, lista_a_valor(s));
                }
                p.insertar(campos::DATOS, Valor::Texto(datos.a_texto()));
            }
            CuerpoRele::Datos { datos } => {
                p.insertar(campos::DATOS, Valor::Texto(datos.a_texto()));
            }
            CuerpoRele::Aborto {
                codigo,
                suites,
                mensaje,
            } => {
                let lleva = matches!(codigo, CodigoDeAborto::SuiteDesconocida);
                if lleva != suites.is_some() {
                    return Err(ErrorTrama::CampoNoPermitido(campos::SUITES));
                }
                if let Some(s) = suites {
                    p.insertar(campos::SUITES, lista_a_valor(s));
                }
                p.insertar(campos::CODE, Valor::Texto(codigo.como_texto().to_owned()));
                if let Some(m) = mensaje {
                    p.insertar(campos::MESSAGE, Valor::Texto(m.como_texto().to_owned()));
                }
            }
        }
        Ok(Sobre::nuevo(TipoMensaje::Relay, Valor::Objeto(p), None))
    }

    /// El texto de la trama, listo para el WebSocket.
    ///
    /// # Errors
    /// Los de [`TramaRele::a_sobre`], [`ErrorTrama::Json`] y [`ErrorTrama::TramaDemasiadoGrande`]
    /// si el texto pasa del tope (el bróker la rechazaría y no la reenviaría).
    pub fn codificar(&self) -> Result<String, ErrorTrama> {
        let texto = self.a_sobre()?.codificar().map_err(ErrorTrama::Json)?;
        if texto.len() > TOPE_TRAMA_RELE {
            return Err(ErrorTrama::TramaDemasiadoGrande { bytes: texto.len() });
        }
        Ok(texto)
    }

    /// Lee una trama `relay` bróker a nodo. `bytes_recibidos` es lo que midió el mensaje de
    /// WebSocket tal cual llegó: el tope se aplica a esa cifra y no a la reserialización del
    /// sobre, que podría medir otra cosa.
    ///
    /// Un campo desconocido se ignora (el contrato es aditivo); un campo CONOCIDO de otra fase,
    /// no. `to` se ignora siempre: el receptor se sabe quién es.
    ///
    /// # Errors
    /// Cualquier variante de [`ErrorTrama`]; nunca entra en pánico.
    pub fn desde_sobre(sobre: &Sobre, bytes_recibidos: usize) -> Result<TramaRele, ErrorTrama> {
        if sobre.tipo != TipoMensaje::Relay {
            return Err(ErrorTrama::NoEsRelay);
        }
        if bytes_recibidos > TOPE_TRAMA_RELE {
            return Err(ErrorTrama::TramaDemasiadoGrande {
                bytes: bytes_recibidos,
            });
        }
        let o = objeto_de(sobre)?;
        let par = IdDePar::de_campo(texto_de(o, campos::FROM)?, campos::FROM)?;
        let ask_id = AskId::nuevo(texto_de(o, campos::ASK_ID)?)?;
        let sesion = SesionId::desde_texto(texto_de(o, campos::SESION)?)?;
        let fase = FaseRele::desde_texto(texto_de(o, campos::FASE)?)
            .ok_or(ErrorTrama::ValorDesconocido(campos::FASE))?;
        let suite = NombreDeSuite::nuevo(texto_de(o, campos::SUITE)?)?;
        let cuerpo = match fase {
            FaseRele::Apreton => {
                prohibido(o, campos::CODE)?;
                prohibido(o, campos::MESSAGE)?;
                let suites = o.obtener(campos::SUITES).map(lista_de_suites).transpose()?;
                let datos = DatosRele::desde_texto(texto_de(o, campos::DATOS)?)?;
                CuerpoRele::Apreton { suites, datos }
            }
            FaseRele::Datos => {
                prohibido(o, campos::SUITES)?;
                prohibido(o, campos::CODE)?;
                prohibido(o, campos::MESSAGE)?;
                let datos = DatosRele::desde_texto(texto_de(o, campos::DATOS)?)?;
                CuerpoRele::Datos { datos }
            }
            FaseRele::Aborto => {
                prohibido(o, campos::DATOS)?;
                let codigo = CodigoDeAborto::desde_texto(texto_de(o, campos::CODE)?)
                    .ok_or(ErrorTrama::ValorDesconocido(campos::CODE))?;
                let suites = match (codigo, o.obtener(campos::SUITES)) {
                    (CodigoDeAborto::SuiteDesconocida, Some(v)) => Some(lista_de_suites(v)?),
                    (CodigoDeAborto::SuiteDesconocida, None) => {
                        return Err(ErrorTrama::FaltaCampo(campos::SUITES))
                    }
                    (
                        CodigoDeAborto::Degradacion
                        | CodigoDeAborto::CarnetCaducado
                        | CodigoDeAborto::Abortado
                        | CodigoDeAborto::Ocupado
                        | CodigoDeAborto::Caducada
                        | CodigoDeAborto::Formato,
                        None,
                    ) => None,
                    (
                        CodigoDeAborto::Degradacion
                        | CodigoDeAborto::CarnetCaducado
                        | CodigoDeAborto::Abortado
                        | CodigoDeAborto::Ocupado
                        | CodigoDeAborto::Caducada
                        | CodigoDeAborto::Formato,
                        Some(_),
                    ) => return Err(ErrorTrama::CampoNoPermitido(campos::SUITES)),
                };
                let mensaje = texto_opcional(o, campos::MESSAGE)?
                    .map(MensajeDeFallo::nuevo)
                    .transpose()?;
                CuerpoRele::Aborto {
                    codigo,
                    suites,
                    mensaje,
                }
            }
        };
        Ok(TramaRele {
            par,
            ask_id,
            sesion,
            suite,
            cuerpo,
        })
    }
}

/// Un `relay_error` recibido del bróker: el relé no pudo aceptar o entregar una trama de esa
/// sesión. El nodo lo trata como fallo de la sesión.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayError {
    /// La sesión afectada.
    pub sesion: SesionId,
    /// Qué pasó.
    pub codigo: CodigoErrorRelay,
    /// Texto opcional para el registro.
    pub mensaje: Option<MensajeDeFallo>,
}

impl RelayError {
    /// Lee un `relay_error`. `to` se ignora: la sesión basta para encontrar de qué se trata.
    ///
    /// # Errors
    /// Cualquier variante de [`ErrorTrama`]; nunca entra en pánico.
    pub fn desde_sobre(sobre: &Sobre) -> Result<RelayError, ErrorTrama> {
        if sobre.tipo != TipoMensaje::RelayError {
            return Err(ErrorTrama::NoEsRelayError);
        }
        let o = objeto_de(sobre)?;
        let sesion = SesionId::desde_texto(texto_de(o, campos::SESION)?)?;
        let codigo = CodigoErrorRelay::desde_texto(texto_de(o, campos::CODE)?)
            .ok_or(ErrorTrama::ValorDesconocido(campos::CODE))?;
        let mensaje = texto_opcional(o, campos::MESSAGE)?
            .map(MensajeDeFallo::nuevo)
            .transpose()?;
        Ok(RelayError {
            sesion,
            codigo,
            mensaje,
        })
    }
}

#[cfg(test)]
mod pruebas;
