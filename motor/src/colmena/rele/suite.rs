//! Suites del relé cifrado: qué suites existen, cómo se escribe su nombre en el cable y cuál gana
//! en la negociación (2.8 de la especificación del relé).
//!
//! Es el ÚNICO dueño de esa decisión. Una suite fija a la vez el apretón, la firma de identidad y
//! los registros; el nombre viaja en cada trama (el algoritmo se identifica en cada mensaje propio)
//! y el iniciador ofrece su lista completa, en su orden de preferencia, dentro del prólogo del
//! apretón. Por eso:
//!
//! - Quien responde elige SIEMPRE la primera de la lista del iniciador que él admite y comprueba
//!   que es la que el iniciador ha usado: si no lo es, alguien (un bróker) ha forzado una suite
//!   peor y la sesión se aborta como degradación, no se negocia a la baja.
//! - Quien inicia, ante un rechazo por suite desconocida, reintenta con la mejor común según SU
//!   orden. Un rechazo inventado para degradar choca con la regla anterior, porque la lista va en
//!   el prólogo.
//!
//! Los nombres que llegan del cable son entrada no fiable: [`NombreDeSuite`] y [`ListaDeSuites`]
//! los validan una sola vez (ASCII imprimible, no vacíos, acotados) y de ahí en adelante se
//! pueden copiar tal cual al prólogo sin volver a comprobarlos.
//!
//! Es también el dueño de lo que la suite 1 fija para el apretón (2.2 y 2.4): las etiquetas de
//! dominio, el prólogo, el mensaje que firma cada extremo, el secreto de la pregunta con su
//! `ask_tag` y la huella del vector de la pregunta. Lo calculan los dos extremos por su cuenta y
//! tiene que salir idéntico bit a bit: por eso hay UNA sola función por regla y la sesión
//! (`super::sesion`) solo las llama.
//!
//! Puerta pública: [`Suite`], [`SUITES_ADMITIDAS`], [`NombreDeSuite`], [`ListaDeSuites`],
//! [`DecisionDelRespondedor`], [`decidir_como_respondedor`], [`suite_tras_el_rechazo`],
//! [`ErrorSuite`], las etiquetas ([`ETIQUETA_PROLOGO`], [`ETIQUETA_FIRMA_R`],
//! [`ETIQUETA_FIRMA_I`], [`ETIQUETA_PREGUNTA`], [`ETIQUETA_HELLO`]), [`prologo`], [`mensaje_de_firma`],
//! [`mensaje_de_prueba_de_posesion`],
//! [`SecretoDePregunta`], [`EtiquetaDePregunta`], [`etiqueta_de_pregunta`], [`HuellaDePregunta`]
//! y [`huella_de_pregunta`].

use std::fmt;

use super::trama::{AskId, SesionId};
use crate::cifra::{
    base64url_codificar, base64url_decodificar, comparar_tiempo_constante, sha256, RolNoise,
    Secreto, Sha256,
};
use crate::colmena::protocolo::{
    CARACTERES_DEL_ASK_TAG, MAX_ASK_ID, MAX_BYTES_DE_SUITE, MAX_SUITES_OFRECIDAS,
};

/// Nombre en el cable de la suite 1: patrón de apretón, algoritmo de cifrado de los registros y
/// algoritmo de la firma de identidad, en ese orden. Mide 55 bytes.
const IDENTIFICADOR_COLMENA_RELE_1: &str =
    "colmena-rele/1:Noise_XX_25519_ChaChaPoly_SHA256:Ed25519";

/// Las suites que este nodo sabe hablar. Un `enum` cerrado: añadir una no compila hasta que cada
/// `match` la atiende.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Suite {
    /// `Noise_XX_25519_ChaChaPoly_SHA256` con identidad Ed25519 sobre el `h` del apretón.
    ColmenaRele1,
}

/// Las suites que este nodo admite, en su orden de preferencia (la mejor primero). Fijada en
/// código: una variable de entorno permitiría degradar el nodo desde fuera.
pub const SUITES_ADMITIDAS: [Suite; 1] = [Suite::ColmenaRele1];

impl Suite {
    /// El nombre de la suite en el cable.
    pub const fn identificador(self) -> &'static str {
        match self {
            Suite::ColmenaRele1 => IDENTIFICADOR_COLMENA_RELE_1,
        }
    }

    /// La suite con ese nombre exacto; `None` si no es una que este nodo conozca. Sin
    /// normalizar mayúsculas ni espacios: el prólogo compara bytes.
    pub fn desde_identificador(texto: &str) -> Option<Suite> {
        SUITES_ADMITIDAS
            .into_iter()
            .find(|s| s.identificador() == texto)
    }
}

/// Por qué un nombre o una lista de suites del cable no es válido.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorSuite {
    /// El nombre de la suite está vacío.
    NombreVacio,
    /// El nombre pasa de [`MAX_BYTES_DE_SUITE`] bytes.
    NombreDemasiadoLargo,
    /// El nombre tiene un byte que no es ASCII imprimible (el prólogo y el contrato son ASCII).
    NombreNoAscii,
    /// La lista de suites está vacía.
    ListaVacia,
    /// La lista pasa de [`MAX_SUITES_OFRECIDAS`] suites.
    ListaDemasiadoLarga,
    /// El `ask_tag` no es base64url canónico de 32 bytes (43 caracteres).
    EtiquetaDePreguntaInvalida,
    /// El `ask_id` no cabe en el prólogo (más de [`MAX_ASK_ID`] bytes).
    AskIdDemasiadoLargo,
}

impl fmt::Display for ErrorSuite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorSuite::NombreVacio => write!(f, "nombre de suite vacío"),
            ErrorSuite::NombreDemasiadoLargo => {
                write!(f, "nombre de suite de más de {MAX_BYTES_DE_SUITE} bytes")
            }
            ErrorSuite::NombreNoAscii => write!(f, "nombre de suite con bytes que no son ASCII"),
            ErrorSuite::ListaVacia => write!(f, "lista de suites vacía"),
            ErrorSuite::ListaDemasiadoLarga => {
                write!(f, "lista de más de {MAX_SUITES_OFRECIDAS} suites")
            }
            ErrorSuite::EtiquetaDePreguntaInvalida => write!(
                f,
                "ask_tag que no es base64url de 32 bytes ({CARACTERES_DEL_ASK_TAG} caracteres)"
            ),
            ErrorSuite::AskIdDemasiadoLargo => {
                write!(f, "ask_id de más de {MAX_ASK_ID} bytes en el prólogo")
            }
        }
    }
}

impl std::error::Error for ErrorSuite {}

/// El nombre de una suite tal como viaja: ASCII imprimible, de 1 a [`MAX_BYTES_DE_SUITE`] bytes.
/// Puede ser de una suite que este nodo NO conoce (la ofrece otro nodo más nuevo): se conserva
/// íntegro porque entra en el prólogo del apretón.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NombreDeSuite(String);

impl NombreDeSuite {
    /// Valida un nombre recibido del cable.
    ///
    /// # Errors
    /// [`ErrorSuite::NombreVacio`], [`ErrorSuite::NombreDemasiadoLargo`] o
    /// [`ErrorSuite::NombreNoAscii`].
    pub fn nuevo(texto: &str) -> Result<NombreDeSuite, ErrorSuite> {
        if texto.is_empty() {
            return Err(ErrorSuite::NombreVacio);
        }
        if texto.len() > MAX_BYTES_DE_SUITE {
            return Err(ErrorSuite::NombreDemasiadoLargo);
        }
        if !texto.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(ErrorSuite::NombreNoAscii);
        }
        Ok(NombreDeSuite(texto.to_owned()))
    }

    /// El nombre.
    pub fn como_texto(&self) -> &str {
        &self.0
    }
}

impl From<Suite> for NombreDeSuite {
    /// Los identificadores propios cumplen la validación por construcción (hay una prueba).
    fn from(suite: Suite) -> Self {
        NombreDeSuite(suite.identificador().to_owned())
    }
}

/// La lista de suites de una trama, en el orden de quien la manda: de 1 a
/// [`MAX_SUITES_OFRECIDAS`] nombres.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListaDeSuites(Vec<NombreDeSuite>);

impl ListaDeSuites {
    /// Valida una lista recibida del cable (o armada para enviar).
    ///
    /// # Errors
    /// [`ErrorSuite::ListaVacia`] o [`ErrorSuite::ListaDemasiadoLarga`].
    pub fn nueva(nombres: Vec<NombreDeSuite>) -> Result<ListaDeSuites, ErrorSuite> {
        if nombres.is_empty() {
            return Err(ErrorSuite::ListaVacia);
        }
        if nombres.len() > MAX_SUITES_OFRECIDAS {
            return Err(ErrorSuite::ListaDemasiadoLarga);
        }
        Ok(ListaDeSuites(nombres))
    }

    /// Las suites que este nodo admite, en su orden de preferencia: lo que ofrece un iniciador y
    /// lo que contesta quien rechaza una suite desconocida.
    pub fn admitidas() -> ListaDeSuites {
        // `SUITES_ADMITIDAS` no está vacía ni pasa del tope (hay una prueba que lo exige).
        ListaDeSuites(
            SUITES_ADMITIDAS
                .into_iter()
                .map(NombreDeSuite::from)
                .collect(),
        )
    }

    /// Los nombres, en el orden de quien los manda.
    pub fn nombres(&self) -> &[NombreDeSuite] {
        &self.0
    }

    fn contiene(&self, texto: &str) -> bool {
        self.0.iter().any(|n| n.como_texto() == texto)
    }
}

/// ¿Admite este nodo la suite con ese nombre?
fn admite(nombre: &str) -> bool {
    Suite::desde_identificador(nombre).is_some_and(|s| SUITES_ADMITIDAS.contains(&s))
}

/// La primera suite, EN EL ORDEN DEL INICIADOR, que además cumple `acepta`. El orden lo manda
/// siempre quien inicia: una elección «la mejor según quien responde» abriría la puerta a que un
/// intermediario reordene la lista para arrastrar la sesión a la suite que prefiera.
fn primera_comun(
    orden_del_iniciador: &[NombreDeSuite],
    acepta: impl Fn(&str) -> bool,
) -> Option<&NombreDeSuite> {
    orden_del_iniciador.iter().find(|n| acepta(n.como_texto()))
}

/// Qué hace quien responde ante el primer mensaje de una sesión.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecisionDelRespondedor {
    /// La suite usada es la mejor común: se sigue con el apretón.
    Continuar(Suite),
    /// La suite usada no es una que este nodo admita: `aborto suite_desconocida` con la lista de
    /// [`ListaDeSuites::admitidas`] y nada más.
    SuiteDesconocida,
    /// La suite es conocida pero no es la mejor común según la lista del iniciador: alguien forzó
    /// una suite peor. `aborto degradacion`.
    Degradacion,
}

/// Decide qué hacer con el primer mensaje de una sesión (2.8, respondedor): `suite` es la que
/// trae la trama y `ofrecidas`, la lista completa del iniciador.
///
/// Una lista que no incluye la suite usada, o que no incluye ninguna admitida, es degradación: es
/// la lectura conservadora de una trama incoherente.
pub fn decidir_como_respondedor(
    suite: &NombreDeSuite,
    ofrecidas: &ListaDeSuites,
) -> DecisionDelRespondedor {
    let Some(usada) =
        Suite::desde_identificador(suite.como_texto()).filter(|_| admite(suite.como_texto()))
    else {
        return DecisionDelRespondedor::SuiteDesconocida;
    };
    match primera_comun(ofrecidas.nombres(), admite) {
        Some(mejor) if mejor.como_texto() == suite.como_texto() => {
            DecisionDelRespondedor::Continuar(usada)
        }
        Some(_) | None => DecisionDelRespondedor::Degradacion,
    }
}

/// La suite con la que reintenta quien inicia tras un `aborto suite_desconocida` (2.8,
/// iniciador): la mejor común según SU orden entre las propias y las `admitidas_por_el_otro`.
/// `None` si no hay ninguna común: la entrega falla con `suite_incompatible`.
pub fn suite_tras_el_rechazo(admitidas_por_el_otro: &ListaDeSuites) -> Option<Suite> {
    let propias = ListaDeSuites::admitidas();
    primera_comun(propias.nombres(), |n| admitidas_por_el_otro.contiene(n))
        .and_then(|n| Suite::desde_identificador(n.como_texto()))
}

// ---------------------------------------------------------------------------------------------
// Lo que la suite 1 fija para el apretón (2.2 y 2.4)
// ---------------------------------------------------------------------------------------------

/// Etiqueta de dominio del prólogo: `colmena-rele/1 prologo` y un byte `0x00`.
pub const ETIQUETA_PROLOGO: &[u8] = b"colmena-rele/1 prologo\0";

/// Etiqueta de dominio de la firma del respondedor (mensaje 2).
pub const ETIQUETA_FIRMA_R: &[u8] = b"colmena-rele/1 firma respondedor\0";

/// Etiqueta de dominio de la firma del iniciador (mensaje 3). Distinta de la del respondedor: una
/// firma de un rol jamás vale como la del otro (reflexión de un mensaje sobre su autor).
pub const ETIQUETA_FIRMA_I: &[u8] = b"colmena-rele/1 firma iniciador\0";

/// Etiqueta de dominio del `ask_tag`: `SHA-256(ETIQUETA_PREGUNTA || t)`.
pub const ETIQUETA_PREGUNTA: &[u8] = b"colmena-rele/1 ask\0";

/// Etiqueta de dominio de la prueba de posesión del `hello` (3.8): distinta de las del relé, para
/// que una firma de un uso jamás valga como la de otro con la misma clave.
pub const ETIQUETA_HELLO: &[u8] = b"colmena-hello/1\0";

/// Bytes del secreto de la pregunta y de las huellas (SHA-256).
const BYTES_DE_HUELLA: usize = 32;

/// Añade `bytes` precedidos de su longitud en un byte. Los nombres de suite ya vienen acotados a
/// 255 por [`NombreDeSuite`]; el error solo existe para que una suite futura mal escrita no
/// produzca un prólogo truncado en silencio.
fn con_longitud_u8(destino: &mut Vec<u8>, bytes: &[u8]) -> Result<(), ErrorSuite> {
    let largo = u8::try_from(bytes.len()).map_err(|_| ErrorSuite::NombreDemasiadoLargo)?;
    destino.push(largo);
    destino.extend_from_slice(bytes);
    Ok(())
}

/// El prólogo del apretón (2.4), que cada extremo calcula por su cuenta: si difiere en un solo
/// bit, el mensaje 2 no descifra.
///
/// ```text
/// ETIQUETA_PROLOGO || u8(len(suite)) || suite || u8(N) || N × (u8(len) || suite_i)
///                  || sesion (16) || u16be(len(ask_id)) || ask_id || huella_pregunta (32)
/// ```
///
/// `suite` es la de la sesión y `ofrecidas`, la lista COMPLETA del iniciador en su orden: así la
/// lista queda autenticada por el apretón y un rechazo inventado para degradar no puede casar
/// (2.8). La huella liga la sesión a la pregunta: si el bróker altera el vector del `probe`, el
/// respondedor calcula otra y el iniciador no recibe respuestas a otra pregunta.
///
/// # Errors
/// [`ErrorSuite::NombreDemasiadoLargo`], [`ErrorSuite::ListaDemasiadoLarga`] o
/// [`ErrorSuite::AskIdDemasiadoLargo`] si algo no cabe en su campo de longitud (imposible con
/// tipos ya validados; se comprueba igualmente en vez de truncar).
pub fn prologo(
    suite: Suite,
    ofrecidas: &ListaDeSuites,
    sesion: &SesionId,
    ask_id: &AskId,
    huella: &HuellaDePregunta,
) -> Result<Vec<u8>, ErrorSuite> {
    let mut p = Vec::with_capacity(512);
    p.extend_from_slice(ETIQUETA_PROLOGO);
    con_longitud_u8(&mut p, suite.identificador().as_bytes())?;
    let cuantas = u8::try_from(ofrecidas.nombres().len())
        .ok()
        .filter(|&n| usize::from(n) <= MAX_SUITES_OFRECIDAS)
        .ok_or(ErrorSuite::ListaDemasiadoLarga)?;
    p.push(cuantas);
    for nombre in ofrecidas.nombres() {
        con_longitud_u8(&mut p, nombre.como_texto().as_bytes())?;
    }
    p.extend_from_slice(sesion.bytes());
    let ask = ask_id.como_texto().as_bytes();
    let largo = u16::try_from(ask.len())
        .ok()
        .filter(|&n| usize::from(n) <= MAX_ASK_ID)
        .ok_or(ErrorSuite::AskIdDemasiadoLargo)?;
    p.extend_from_slice(&largo.to_be_bytes());
    p.extend_from_slice(ask);
    p.extend_from_slice(huella.bytes());
    Ok(p)
}

/// El mensaje que firma con la clave de su carnet el extremo de rol `firmante` (2.4):
/// `ETIQUETA_FIRMA_x || h || SHA-256(carnet)`, con `h` el hash del apretón tras las fichas y
/// ANTES de cifrar la carga, y `carnet` los bytes ASCII del JWT compacto PROPIO.
///
/// Por qué cada pieza: `h` cubre el prólogo y las dos efímeras (una transcripción repetida no
/// casa); la huella del carnet ata la firma a la identidad que la acompaña (ataque de identidad
/// cruzada); la etiqueta separa los dos roles entre sí y de cualquier otro uso de la clave.
pub fn mensaje_de_firma(firmante: RolNoise, h: &[u8; 32], carnet: &str) -> Vec<u8> {
    let etiqueta = match firmante {
        RolNoise::Iniciador => ETIQUETA_FIRMA_I,
        RolNoise::Respondedor => ETIQUETA_FIRMA_R,
    };
    let mut m = Vec::with_capacity(etiqueta.len() + 2 * BYTES_DE_HUELLA);
    m.extend_from_slice(etiqueta);
    m.extend_from_slice(h);
    m.extend_from_slice(&sha256(carnet.as_bytes()));
    m
}

/// Lo que firma el nodo para probar al bróker que posee la clave de su carnet (3.8):
/// `ETIQUETA_HELLO || nonce || SHA-256(id_token)`. El `nonce` es el reto del bróker (los 32 bytes
/// crudos) y `id_token` el carnet tal cual va en el `hello`: la prueba queda atada a ESTA
/// conexión, ESTE reto y ESTE carnet.
pub fn mensaje_de_prueba_de_posesion(nonce: &[u8; 32], id_token: &str) -> Vec<u8> {
    let mut m = Vec::with_capacity(ETIQUETA_HELLO.len() + 2 * BYTES_DE_HUELLA);
    m.extend_from_slice(ETIQUETA_HELLO);
    m.extend_from_slice(nonce);
    m.extend_from_slice(&sha256(id_token.as_bytes()));
    m
}

/// El secreto `t` de una pregunta: 32 bytes aleatorios del *asker* que solo viajan cifrados en el
/// mensaje 3. Quien lo presenta demuestra ser quien preguntó (cierra el robo de la entrega por otro
/// miembro de la audiencia que conoce el `ask_id`). No se enseña en `Debug` y se borra al soltarse.
pub struct SecretoDePregunta(Secreto<BYTES_DE_HUELLA>);

impl SecretoDePregunta {
    /// El secreto con esos bytes (en producción, del generador del sistema).
    pub fn desde_bytes(bytes: [u8; BYTES_DE_HUELLA]) -> SecretoDePregunta {
        SecretoDePregunta(Secreto::nuevo(bytes))
    }

    /// Otra copia, para otra sesión de la MISMA pregunta (cada oferta abre la suya). Sin `Clone` a
    /// propósito: cada copia es otro secreto que borrar y debe pedirse a sabiendas.
    pub fn duplicar(&self) -> SecretoDePregunta {
        SecretoDePregunta(Secreto::nuevo(*self.0.exponer()))
    }

    /// Los bytes, prestados (para la carga cifrada del mensaje 3).
    pub(crate) fn exponer(&self) -> &[u8; BYTES_DE_HUELLA] {
        self.0.exponer()
    }
}

impl fmt::Debug for SecretoDePregunta {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SecretoDePregunta(oculto)")
    }
}

/// El `ask_tag` de una pregunta: `SHA-256(ETIQUETA_PREGUNTA || t)`. Es público (viaja en el `ask`
/// y en cada `probe`); sin `PartialEq` a propósito: compararlo con un secreto presentado se hace
/// SOLO con [`EtiquetaDePregunta::corresponde_a`], en tiempo constante.
#[derive(Debug, Clone, Copy)]
pub struct EtiquetaDePregunta([u8; BYTES_DE_HUELLA]);

impl EtiquetaDePregunta {
    /// Lee el `ask_tag` del cable: base64url sin relleno de exactamente 43 caracteres.
    ///
    /// # Errors
    /// [`ErrorSuite::EtiquetaDePreguntaInvalida`] si no mide 43 caracteres o no es base64url
    /// canónico de 32 bytes.
    pub fn desde_texto(texto: &str) -> Result<EtiquetaDePregunta, ErrorSuite> {
        if texto.len() != CARACTERES_DEL_ASK_TAG {
            return Err(ErrorSuite::EtiquetaDePreguntaInvalida);
        }
        let bytes: [u8; BYTES_DE_HUELLA] = base64url_decodificar(texto)
            .ok()
            .and_then(|v| v.try_into().ok())
            .ok_or(ErrorSuite::EtiquetaDePreguntaInvalida)?;
        Ok(EtiquetaDePregunta(bytes))
    }

    /// La forma del cable (43 caracteres).
    pub fn a_texto(&self) -> String {
        base64url_codificar(&self.0)
    }

    /// Los 32 bytes.
    pub fn bytes(&self) -> &[u8; BYTES_DE_HUELLA] {
        &self.0
    }

    /// ¿Es `t` el secreto de esta etiqueta? Comparación en tiempo constante: el paso 7 de 2.5 no
    /// debe filtrar por tiempos cuántos bytes acertó quien presenta un secreto falso.
    pub fn corresponde_a(&self, t: &SecretoDePregunta) -> bool {
        comparar_tiempo_constante(&etiqueta_de_pregunta(t).0, &self.0)
    }
}

/// El `ask_tag` del secreto `t` de una pregunta.
pub fn etiqueta_de_pregunta(t: &SecretoDePregunta) -> EtiquetaDePregunta {
    let mut h = Sha256::new();
    h.actualizar(ETIQUETA_PREGUNTA);
    h.actualizar(t.exponer());
    EtiquetaDePregunta(h.finalizar())
}

/// La huella del vector de una pregunta: SHA-256 de sus coordenadas como `f32` LITTLE ENDIAN, 4
/// bytes por coordenada. Entra en el prólogo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HuellaDePregunta([u8; BYTES_DE_HUELLA]);

impl HuellaDePregunta {
    /// Los 32 bytes.
    pub fn bytes(&self) -> &[u8; BYTES_DE_HUELLA] {
        &self.0
    }
}

/// La huella de `vector`. El iniciador la calcula sobre su consulta y el respondedor sobre el
/// vector del `probe` convertido a `f32` (el mismo que usó para emparejar): `f32` a `f64` a texto
/// JSON a `f64` a `f32` es exacto, así que coinciden si nadie altera la pregunta.
pub fn huella_de_pregunta(vector: &[f32]) -> HuellaDePregunta {
    let mut h = Sha256::new();
    for x in vector {
        h.actualizar(&x.to_le_bytes());
    }
    HuellaDePregunta(h.finalizar())
}

#[cfg(test)]
mod pruebas;
