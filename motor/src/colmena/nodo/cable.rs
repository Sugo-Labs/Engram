//! El `payload` de los mensajes de control entre el nodo y el bróker (todos menos `relay`, que es
//! de `rele::trama`): único dueño de su forma, en los dos sentidos.
//!
//! Todo lo que llega es entrada hostil: cada lector devuelve el motivo (`&'static str`, para el
//! registro) y nunca entra en pánico. Los nombres de campo son de `protocolo::campos`.

use crate::cifra::{base64url_codificar, base64url_decodificar};
use crate::colmena::protocolo::{
    campos, Sobre, TipoMensaje, BYTES_DEL_RETO, BYTES_DE_LA_PRUEBA, CAPACIDAD_RELE, MAX_ASK_ID,
    MAX_DIMENSIONES_ASK, MAX_ID_DE_PAR,
};
use crate::colmena::rele::suite::EtiquetaDePregunta;
use crate::colmena::rele::trama::{AskId, IdDePar};
use crate::json::{objeto, Objeto, Valor};

fn texto<'a>(p: &'a Valor, campo: &str) -> Option<&'a str> {
    p.campo(campo).and_then(Valor::como_texto)
}

/// Tope en caracteres del `code` de un `error` del bróker (solo va al registro).
const MAX_CODIGO_DE_ERROR: usize = 64;
/// Tope en caracteres del `message` de un `error` del bróker (solo va al registro).
const MAX_MENSAJE_DE_ERROR: usize = 200;
/// Capacidades que se leen de una oferta: un par real declara un puñado.
const MAX_CAPACIDADES: usize = 32;
/// Bytes máximos de cada capacidad (`relay/1` ocupa 7).
const MAX_BYTES_DE_CAPACIDAD: usize = 64;

/// Un texto del cable, si cabe en `max` bytes. Todo lo que llega del bróker es entrada hostil y se
/// guarda en estructuras que viven más que el mensaje: sin tope, un campo de cientos de KiB
/// (dentro del tope de la trama) se retendría por cada par o pregunta.
fn acotado<'a>(p: &'a Valor, campo: &str, max: usize) -> Option<&'a str> {
    texto(p, campo).filter(|t| t.len() <= max)
}

/// Recorte a `max` caracteres (para registro: un fallo largo se corta, no se descarta).
fn recortado(t: &str, max: usize) -> String {
    t.chars().take(max).collect()
}

/// El reto (`nonce`) de un `challenge` o un `reauth`: base64url de exactamente 32 bytes.
pub(super) fn leer_reto(payload: &Valor) -> Result<[u8; BYTES_DEL_RETO], &'static str> {
    let t = texto(payload, campos::NONCE).ok_or("sin nonce")?;
    base64url_decodificar(t)
        .ok()
        .and_then(|b| <[u8; BYTES_DEL_RETO]>::try_from(b).ok())
        .ok_or("nonce que no es de 32 bytes")
}

/// Lo que el bróker dice de este nodo en el `welcome` (palabra del bróker: solo cosmética y
/// `usage.to`; ninguna decisión de seguridad se apoya en ello).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Welcome {
    pub(super) peer_id: String,
    pub(super) owner: String,
    pub(super) tenant: String,
}

pub(super) fn leer_welcome(payload: &Valor) -> Result<Welcome, &'static str> {
    let peer_id = acotado(payload, campos::PEER_ID, MAX_ID_DE_PAR).ok_or("peer_id inválido")?;
    // Presentes pero pasados de tope: se rechaza el `welcome` entero (ausentes siguen valiendo).
    let opcional = |campo: &str| match payload.campo(campo).and_then(Valor::como_texto) {
        None => Ok(String::new()),
        Some(t) if t.len() <= MAX_ID_DE_PAR => Ok(t.to_owned()),
        Some(_) => Err("owner o tenant demasiado largo"),
    };
    Ok(Welcome {
        peer_id: peer_id.to_owned(),
        owner: opcional(campos::OWNER)?,
        tenant: opcional(campos::TENANT)?,
    })
}

/// `error {code, message}` del bróker, para el registro.
pub(super) fn leer_error(payload: &Valor) -> (String, String) {
    (
        recortado(
            texto(payload, campos::CODE).unwrap_or_default(),
            MAX_CODIGO_DE_ERROR,
        ),
        recortado(
            texto(payload, campos::MESSAGE).unwrap_or_default(),
            MAX_MENSAJE_DE_ERROR,
        ),
    )
}

/// Un `probe` leído: la pregunta que otro nodo hace a la audiencia.
#[derive(Debug)]
pub(super) struct Probe {
    pub(super) ask_id: AskId,
    /// El vector ya en `f32` (el mismo que se usa para emparejar y para la huella) y el `ask_tag`;
    /// o el motivo de que el resto del `probe` no valga (el `ask_id` sí: se contesta igualmente).
    pub(super) contenido: Result<ContenidoDelProbe, &'static str>,
}

/// El vector y el `ask_tag` de un `probe`.
#[derive(Debug)]
pub(super) struct ContenidoDelProbe {
    pub(super) vector: Vec<f32>,
    /// `None` si el `probe` no trae `ask_tag` (bróker anterior a 0.6.0 o que no lo reenvía).
    pub(super) etiqueta: Option<EtiquetaDePregunta>,
}

/// El vector de un `ask` o `probe` como `f32`. Acotado y finito: `f64` a `f32` redondea, pero el
/// emisor produjo ese `f64` desde un `f32`, así que el viaje es exacto.
fn leer_vector(v: &Valor) -> Result<Vec<f32>, &'static str> {
    let lista = v.como_lista().ok_or("q_embedding no es una lista")?;
    if lista.is_empty() || lista.len() > MAX_DIMENSIONES_ASK {
        return Err("q_embedding fuera de rango");
    }
    lista
        .iter()
        .map(|x| {
            x.como_numero()
                .map(|n| n as f32)
                .filter(|f| f.is_finite())
                .ok_or("coordenada no finita")
        })
        .collect()
}

/// Lee un `probe`. `Err` solo si ni el `ask_id` sirve (no hay a quién contestar).
pub(super) fn leer_probe(payload: &Valor) -> Result<Probe, &'static str> {
    let ask_id = texto(payload, campos::ASK_ID)
        .and_then(|t| AskId::nuevo(t).ok())
        .ok_or("ask_id inválido")?;
    let contenido = payload
        .campo(campos::Q_EMBEDDING)
        .ok_or("sin q_embedding")
        .and_then(leer_vector)
        .and_then(|vector| {
            let etiqueta = match payload.campo(campos::ASK_TAG) {
                None => None,
                Some(t) => Some(
                    t.como_texto()
                        .and_then(|t| EtiquetaDePregunta::desde_texto(t).ok())
                        .ok_or("ask_tag inválido")?,
                ),
            };
            Ok(ContenidoDelProbe { vector, etiqueta })
        });
    Ok(Probe { ask_id, contenido })
}

/// Una `offers`: un par con coincidencia (palabra del bróker: sirve para direccionar y para
/// comparar el `owner` con el del carnet, nunca como identidad).
#[derive(Debug)]
pub(super) struct Oferta {
    pub(super) ask_id: String,
    pub(super) peer_id: IdDePar,
    pub(super) owner: String,
    /// `None` si el bróker no anota capacidades.
    pub(super) capacidades: Option<Vec<String>>,
}

pub(super) fn leer_oferta(payload: &Valor) -> Result<Oferta, &'static str> {
    let ask_id = acotado(payload, campos::ASK_ID, MAX_ASK_ID).ok_or("sin ask_id")?;
    let peer_id = texto(payload, campos::PEER_ID)
        .and_then(|t| IdDePar::nuevo(t).ok())
        .ok_or("peer_id inválido")?;
    let owner = acotado(payload, campos::OWNER, MAX_ID_DE_PAR).ok_or("sin owner")?;
    let capacidades = payload
        .campo(campos::CAPACIDADES)
        .and_then(Valor::como_lista)
        .map(|l| {
            l.iter()
                .filter_map(|c| c.como_texto().filter(|t| t.len() <= MAX_BYTES_DE_CAPACIDAD))
                .take(MAX_CAPACIDADES)
                .map(str::to_owned)
                .collect()
        });
    Ok(Oferta {
        ask_id: ask_id.to_owned(),
        peer_id,
        owner: owner.to_owned(),
        capacidades,
    })
}

/// ¿Declara este par el relé? Sin capacidades anotadas no se sabe y se le da el beneficio de la
/// duda (el bróker ya filtra la audiencia por transporte); si las anota y falta `relay/1`, no.
pub(super) fn declara_rele(capacidades: Option<&[String]>) -> bool {
    capacidades.is_none_or(|c| c.iter().any(|x| x == CAPACIDAD_RELE))
}

/// `ask_ack`: el tamaño de la audiencia. Uno malformado cuenta como AUSENTE (`None`), jamás como
/// «audiencia 0», que cerraría la pregunta en el acto sin escuchar a nadie.
pub(super) fn leer_ask_ack(payload: &Valor) -> (Option<String>, Option<u32>) {
    let ask_id = texto(payload, campos::ASK_ID).map(str::to_owned);
    let audiencia = payload
        .campo(campos::AUDIENCIA)
        .and_then(Valor::como_numero)
        .filter(|n| n.is_finite() && n.fract() == 0.0 && *n >= 0.0 && *n <= f64::from(u32::MAX))
        .map(|n| n as u32);
    (ask_id, audiencia)
}

/// `no_offer`: el `ask_id` y el par que ya no va a ofertar.
///
/// El par pasa por [`IdDePar::nuevo`], igual que en [`leer_oferta`] (auditoría 09/12, M2-01): sin
/// acotar, un bróker hostil metía `peer_id` de hasta el tope del cable en un conjunto que admite
/// miles de entradas por pregunta. Uno que no vale es `None`.
pub(super) fn leer_no_offer(payload: &Valor) -> (Option<String>, Option<IdDePar>) {
    (
        texto(payload, campos::ASK_ID).map(str::to_owned),
        texto(payload, campos::PEER_ID).and_then(|t| IdDePar::nuevo(t).ok()),
    )
}

/// `reauth`: el reto nuevo (`None` si falta o no vale) y el plazo que da el bróker.
pub(super) fn leer_reauth(
    payload: &Valor,
) -> (Result<[u8; BYTES_DEL_RETO], &'static str>, Option<f64>) {
    (
        leer_reto(payload),
        payload.campo(campos::PLAZO_MS).and_then(Valor::como_numero),
    )
}

// ---------------------------------------------------------------------------------------------
// Lo que el nodo escribe
// ---------------------------------------------------------------------------------------------

/// El `hello` (y el re-`hello` de una re-autenticación) con la prueba de posesión de 3.8.
pub(super) fn hello(
    id_token: &str,
    embedder_id: &str,
    engram_version: Option<&str>,
    firma: &[u8; BYTES_DE_LA_PRUEBA],
) -> Sobre {
    let mut p = Objeto::new();
    p.insertar(campos::ID_TOKEN, Valor::Texto(id_token.to_owned()));
    p.insertar(campos::EMBEDDER_ID, Valor::Texto(embedder_id.to_owned()));
    if let Some(v) = engram_version {
        p.insertar(campos::ENGRAM_VERSION, Valor::Texto(v.to_owned()));
    }
    p.insertar(
        campos::CAPACIDADES,
        Valor::Lista(vec![Valor::Texto(CAPACIDAD_RELE.to_owned())]),
    );
    p.insertar(
        campos::PRUEBA,
        objeto([(campos::FIRMA, Valor::Texto(base64url_codificar(firma)))]),
    );
    Sobre::nuevo(TipoMensaje::Hello, Valor::Objeto(p), None)
}

/// El `ask`: el vector viaja como números (cero-texto por el cable).
pub(super) fn ask(
    ask_id: &str,
    vector: &[f32],
    embedder_id: &str,
    etiqueta: &EtiquetaDePregunta,
) -> Sobre {
    let q = Valor::Lista(
        vector
            .iter()
            .map(|x| Valor::Numero(f64::from(*x)))
            .collect(),
    );
    Sobre::nuevo(
        TipoMensaje::Ask,
        objeto([
            (campos::ASK_ID, Valor::Texto(ask_id.to_owned())),
            (campos::Q_EMBEDDING, q),
            (campos::EMBEDDER_ID, Valor::Texto(embedder_id.to_owned())),
            (campos::ASK_TAG, Valor::Texto(etiqueta.a_texto())),
        ]),
        None,
    )
}

/// El `match` cero-contenido: solo cuántos y con qué confianza, jamás texto de un Spark.
pub(super) fn coincidencia(ask_id: &str, tengo: bool, n: usize, mejor_sim: f64) -> Sobre {
    Sobre::nuevo(
        TipoMensaje::Match,
        objeto([
            (campos::ASK_ID, Valor::Texto(ask_id.to_owned())),
            (campos::TENGO, Valor::Booleano(tengo)),
            (campos::N, Valor::Numero(n as f64)),
            (
                campos::BEST_SIM,
                Valor::Numero(if tengo { mejor_sim } else { 0.0 }),
            ),
        ]),
        None,
    )
}

/// El recibo de consumo `usage`: `desde` da los Sparks y `hacia` los consume.
pub(super) fn consumo(ask_id: &str, desde: &str, hacia: &str, n: u32, avalado: bool) -> Sobre {
    Sobre::nuevo(
        TipoMensaje::Usage,
        objeto([
            (campos::ASK_ID, Valor::Texto(ask_id.to_owned())),
            (campos::FROM, Valor::Texto(desde.to_owned())),
            (campos::TO, Valor::Texto(hacia.to_owned())),
            (campos::N, Valor::Numero(f64::from(n))),
            (campos::ENDORSED, Valor::Booleano(avalado)),
        ]),
        None,
    )
}

#[cfg(test)]
mod pruebas_de_tope {
    use super::*;
    use crate::json::leer;

    #[test]
    fn un_welcome_con_campos_pasados_de_tope_se_rechaza() {
        let largo = "x".repeat(MAX_ID_DE_PAR + 1);
        for campo in ["peer_id", "owner", "tenant"] {
            let doc = r#"{"peer_id":"p","owner":"o","tenant":"t"}"#.replace(
                &format!("\"{campo}\":\""),
                &format!("\"{campo}\":\"{largo}"),
            );
            assert!(leer_welcome(&leer(&doc).unwrap()).is_err(), "{campo}");
        }
        let bueno = leer(r#"{"peer_id":"p","owner":"o"}"#).unwrap();
        assert!(leer_welcome(&bueno).is_ok());
    }

    #[test]
    fn el_error_del_broker_se_recorta_y_las_capacidades_se_acotan() {
        let largo = "y".repeat(10_000);
        let e = leer(&format!(r#"{{"code":"{largo}","message":"{largo}"}}"#)).unwrap();
        let (c, m) = leer_error(&e);
        assert_eq!(
            (c.len(), m.len()),
            (MAX_CODIGO_DE_ERROR, MAX_MENSAJE_DE_ERROR)
        );
        let caps: Vec<String> = (0..100).map(|i| format!("\"c{i}\"")).collect();
        let o = leer(&format!(
            r#"{{"ask_id":"a","peer_id":"p","owner":"o","capacidades":[{}]}}"#,
            caps.join(",")
        ))
        .unwrap();
        assert_eq!(
            leer_oferta(&o).unwrap().capacidades.unwrap().len(),
            MAX_CAPACIDADES
        );
    }
}
