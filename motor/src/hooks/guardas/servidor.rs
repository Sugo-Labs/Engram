//! Lado del demonio de las guardas: lee y escribe las marcas, consulta el registro de capas y
//! decide si la herramienta pasa.
//!
//! Por qué en el demonio y no en el proceso del hook: el hook es un proceso que muere en cada
//! llamada y abrir el almacén (con su índice de vectores) en cada `Write` costaría mucho más que
//! los 50 ms del criterio 19; el demonio ya lo tiene abierto, y las marcas y los contadores tienen
//! así un solo escritor. Las marcas y el registro se le piden a sus dueños (`almacen::marcas`,
//! `almacen::capas`); aquí solo se ORDENAN esos pasos.
//!
//! Fallo abierto (spec, apartado 8): cualquier error interno (base ilegible, límite de pasos de un
//! patrón, entrada malformada) deja pasar la herramienta, suma al contador de fallos y deja su causa
//! en la respuesta para el registro del demonio. Un Engram roto no bloquea el trabajo.
//!
//! Puerta pública: [`atender`], [`al_empezar_sesion`], [`Respuesta`].

use super::contadores::{contar_denegacion, contar_fallo};
use super::contexto::{contexto_de, marca_de_capa, turno_de, MARCA_TURNO};
use super::herramientas::{clasificar, ruta_de, Clase, Fase, Malformada};
use super::{freno_activo, puede_denegar, texto};
use crate::almacen::capas::{capas_que_delata, leer_capa, NombreDeCapa};
use crate::almacen::marcas::{self, Agente, ContextoDeMarcas, IdDePeon};
use crate::config::Config;
use crate::error::ErrorAlmacen;
use crate::herramientas::contexto::Base;
use crate::json::Valor;
use crate::pendientes::sesion::PREFIJO as PREFIJO_DE_PENDIENTES;

/// Cliente que se presume cuando la petición no declara ninguno (el único con hooks de
/// herramienta que pueden denegar).
const CLIENTE_POR_DEFECTO: &str = "claude-code";

/// Orígenes de `SessionStart` tras los que el contexto del modelo ya no es el que cargó las capas:
/// compactar lo resume y limpiar lo vacía.
const ORIGENES_QUE_OLVIDAN: [&str; 2] = ["compact", "clear"];

/// Lo que devuelve una guarda al hook.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Respuesta {
    /// Salida del hook: vacía = no hay nada que decir (la herramienta pasa); si no, la denegación.
    pub texto: String,
    /// Causa del fallo interno, para el registro del demonio.
    pub aviso: Option<String>,
}

impl Respuesta {
    fn pasa() -> Respuesta {
        Respuesta::default()
    }

    fn deniega(motivo: &str) -> Respuesta {
        Respuesta {
            texto: texto::denegacion(motivo),
            aviso: None,
        }
    }
}

/// Por qué una guarda no pudo decidir.
#[derive(Debug)]
enum Fallo {
    Entrada(Malformada),
    Almacen(ErrorAlmacen),
}

impl From<Malformada> for Fallo {
    fn from(m: Malformada) -> Self {
        Fallo::Entrada(m)
    }
}

impl From<ErrorAlmacen> for Fallo {
    fn from(e: ErrorAlmacen) -> Self {
        Fallo::Almacen(e)
    }
}

impl std::fmt::Display for Fallo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fallo::Entrada(m) => write!(f, "entrada malformada: {m}"),
            Fallo::Almacen(e) => write!(f, "{e}"),
        }
    }
}

/// Atiende un evento de herramienta o de cierre de peón. `cliente` es el que declara el relé;
/// `entrada` es el evento del hook tal cual lo envió Claude Code (con su `hook_event_name`).
///
/// Nunca falla hacia el hook: un error o un pánico internos dejan pasar la herramienta (ver la
/// cabecera del módulo).
pub fn atender<B: Base>(
    base: &B,
    config: &Config,
    cliente: Option<&str>,
    entrada: &Valor,
) -> Respuesta {
    let cliente = cliente.unwrap_or(CLIENTE_POR_DEFECTO);
    let resultado = crate::panico::capturar(|| despachar(base, config, cliente, entrada));
    match resultado {
        Ok(Ok(respuesta)) => respuesta,
        Ok(Err(fallo)) => fallo_abierto(&fallo.to_string()),
        Err(causa) => fallo_abierto(&format!("pánico: {causa}")),
    }
}

fn fallo_abierto(causa: &str) -> Respuesta {
    contar_fallo();
    Respuesta {
        texto: String::new(),
        aviso: Some(format!(
            "[engram guardas] fallo interno, la herramienta pasa: {causa}"
        )),
    }
}

/// Reparte por `hook_event_name`. Los demás eventos no son de las guardas.
fn despachar<B: Base>(
    base: &B,
    config: &Config,
    cliente: &str,
    entrada: &Valor,
) -> Result<Respuesta, Fallo> {
    let nombre = entrada.campo("hook_event_name").and_then(Valor::como_texto);
    match nombre {
        Some("PreToolUse") => antes(base, config, cliente, entrada),
        Some("PostToolUse") => despues(base, entrada),
        Some("SubagentStop") => cierra_peon(base, entrada),
        _ => Ok(Respuesta::pasa()),
    }
}

/// `PreToolUse`: el freno de escritura y la guarda de turno.
fn antes<B: Base>(
    base: &B,
    config: &Config,
    cliente: &str,
    entrada: &Valor,
) -> Result<Respuesta, Fallo> {
    // El interruptor y el perfil mandan antes de mirar nada: apagado, o un cliente que no admite
    // denegar en PreToolUse, no gastan ni una lectura de la base.
    if !freno_activo(config) || !puede_denegar(cliente) {
        return Ok(Respuesta::pasa());
    }
    let herramienta = entrada.campo("tool_name").and_then(Valor::como_texto);
    match herramienta.and_then(|h| clasificar(Fase::Antes, h)) {
        Some(Clase::Escritura(campo)) => freno(base, campo, entrada),
        Some(Clase::ProponeOConfirma) => turno(base, entrada),
        Some(Clase::CargaCapa) | None => Ok(Respuesta::pasa()),
    }
}

/// Freno: deniega la escritura si el fichero delata alguna capa que este contexto no ha cargado.
fn freno<B: Base>(base: &B, campo: &'static str, entrada: &Valor) -> Result<Respuesta, Fallo> {
    let ruta = ruta_de(campo, entrada.campo("tool_input"))?;
    // Primero el registro y solo después el contexto: sin capas delatadas (registro vacío o ruta
    // ajena a todos los patrones, el caso de casi todas las escrituras) no se exige un
    // `session_id` utilizable ni se toca ninguna marca.
    let delatadas = base.con(|a| a.leer(|l| capas_que_delata(l, ruta)))?;
    if delatadas.is_empty() {
        return Ok(Respuesta::pasa());
    }
    let contexto = contexto_de(entrada)?;
    let faltan = base.con(|a| {
        a.leer(|l| {
            let mut faltan = Vec::new();
            for capa in &delatadas {
                if marcas::leer(l, &contexto, &marca_de_capa(capa))?.is_none() {
                    faltan.push(capa.clone());
                }
            }
            Ok(faltan)
        })
    })?;
    if faltan.is_empty() {
        return Ok(Respuesta::pasa());
    }
    contar_denegacion();
    Ok(Respuesta::deniega(&texto::frenazo(ruta, &faltan)))
}

/// Guarda de turno. `plan` anota el turno de la propuesta; `confirmar` se deniega si es el mismo
/// turno. Es una red, no una prueba de que contestó una persona: solo garantiza que proponer y
/// confirmar no ocurren en el mismo turno. Dentro de un peón el turno es el del principal que lo
/// lanzó, así que proponer y confirmar dentro del mismo peón se deniega siempre.
fn turno<B: Base>(base: &B, entrada: &Valor) -> Result<Respuesta, Fallo> {
    let pedido = entrada.campo("tool_input");
    let tiene = |campo: &str| pedido.and_then(|p| p.campo(campo)).is_some();
    let confirma = tiene("confirmar");
    if !confirma && !tiene("plan") {
        // La llamada antigua `{trigger, lesson}` no escribe nada: no hay turno que guardar.
        return Ok(Respuesta::pasa());
    }
    let contexto = contexto_de(entrada)?;
    let turno_actual = turno_de(entrada)?;
    if confirma {
        let previo = base.con(|a| a.leer(|l| marcas::leer(l, &contexto, MARCA_TURNO)))?;
        if previo.as_deref() == Some(turno_actual) {
            contar_denegacion();
            return Ok(Respuesta::deniega(&texto::turno_repetido()));
        }
        return Ok(Respuesta::pasa());
    }
    base.con(|a| a.escribir(|t| marcas::poner(t, &contexto, MARCA_TURNO, turno_actual)))?;
    Ok(Respuesta::pasa())
}

/// `PostToolUse`: tras `get_preferences(capa: "<n>")` anota la capa como cargada para el contexto.
/// `base` o sin `capa` no anota nada; un nombre que no es de capa o que no está en el registro
/// tampoco (la propia herramienta lo habrá rechazado): no es un fallo.
fn despues<B: Base>(base: &B, entrada: &Valor) -> Result<Respuesta, Fallo> {
    let herramienta = entrada.campo("tool_name").and_then(Valor::como_texto);
    if herramienta.and_then(|h| clasificar(Fase::Despues, h)) != Some(Clase::CargaCapa) {
        return Ok(Respuesta::pasa());
    }
    let Some(pedida) = entrada
        .campo("tool_input")
        .and_then(|p| p.campo("capa"))
        .and_then(Valor::como_texto)
    else {
        return Ok(Respuesta::pasa());
    };
    let Ok(capa) = NombreDeCapa::nuevo(pedida) else {
        return Ok(Respuesta::pasa());
    };
    let contexto = contexto_de(entrada)?;
    let existe = base.con(|a| a.leer(|l| leer_capa(l, &capa)))?.is_some();
    if existe {
        base.con(|a| a.escribir(|t| marcas::poner(t, &contexto, &marca_de_capa(&capa), "1")))?;
    }
    Ok(Respuesta::pasa())
}

/// `SubagentStop`: borra las marcas de ese peón y solo las suyas.
fn cierra_peon<B: Base>(base: &B, entrada: &Valor) -> Result<Respuesta, Fallo> {
    let sesion = entrada
        .campo("session_id")
        .and_then(Valor::como_texto)
        .ok_or(Malformada::Contexto("session_id"))?;
    let peon = entrada
        .campo("agent_id")
        .and_then(Valor::como_texto)
        .ok_or(Malformada::Contexto("agent_id"))?;
    let peon = IdDePeon::nuevo(peon).map_err(|_| Malformada::Contexto("agent_id"))?;
    let contexto = ContextoDeMarcas::nuevo(sesion, Agente::Peon(peon))
        .map_err(|_| Malformada::Contexto("session_id"))?;
    base.con(|a| a.escribir(|t| marcas::borrar_agente(t, &contexto)))?;
    Ok(Respuesta::pasa())
}

/// `SessionStart`: tras `compact` o `clear` el modelo ha olvidado lo que cargó, así que se borran
/// las marcas de la sesión ENTERA (principal y peones) menos las de los pendientes, que tienen su
/// propio criterio (`pendientes::sesion`). Otro origen no toca nada. Devuelve la causa
/// del fallo interno, si lo hubo, para el registro; el arranque sigue.
pub fn al_empezar_sesion<B: Base>(base: &B, sesion: &str, origen: Option<&str>) -> Option<String> {
    if !origen.is_some_and(|o| ORIGENES_QUE_OLVIDAN.contains(&o)) {
        return None;
    }
    match base.con(|a| a.escribir(|t| marcas::borrar_sesion(t, sesion, PREFIJO_DE_PENDIENTES))) {
        Ok(_) => None,
        Err(e) => {
            contar_fallo();
            Some(format!(
                "[engram guardas] fallo interno al borrar las marcas de la sesión: {e}"
            ))
        }
    }
}
