//! Los eventos de Antigravity que NECESITAN la base: la regla de «¿esta conversación ya se
//! sembró?» y la evidencia de turnos de una sesión, que en Node vivían dentro del proceso de cada
//! hook (`Sessions.lookup`/`turnCount` sobre una conexión propia). Con el demonio como único dueño
//! de la base (D-2) las cáscaras de `motor::hooks` piden estas dos respuestas por `hook.event`.
//!
//! No hay lógica de arranque propia: componer el bloque es de [`super::arranque`], anotar un cambio
//! de modelo de [`super::modelo`] y las reglas del payload de [`crate::hooks::antigravity`]. Aquí
//! solo se decide CUÁNDO sembrar.
//!
//! Contrato con la cáscara: lo que depende del entorno del proceso del hook (el modelo de
//! `ANTIGRAVITY_MODEL_NAME`, si el fichero de reglas ya trae la semilla, si la trayectoria se
//! recortó) lo resuelve la cáscara, que es quien lo ve, y viaja en el `payload` (`modelName`,
//! `engram_incluir_reflejos`, `engram_recortada`); la conversación viaja como `session_id`. El
//! demonio no deduce nada de su propio entorno.
//!
//! Puerta pública: [`sembrar_si_no_consta`], [`sembrar_si_toca`], [`hay_turnos`].

use super::arranque::{arrancar, Arranque, Origen};
use super::modelo::post_model_switch;
use super::{EntornoEvento, Entrada};
use crate::almacen::sesiones::{buscar, turnos_de};
use crate::herramientas::contexto::Base;
use crate::hooks::antigravity::{
    derivar_superficie, modelo_del_payload, workspace_del_payload, ID_CLIENTE,
};
use crate::json::{objeto, Valor};

/// La conversación: el `session_id` del canal (la cáscara ya lo normalizó), `default` si falta.
fn conversacion(entrada: &Entrada<'_>) -> String {
    match entrada.session_id {
        Some(Valor::Texto(t)) if !t.is_empty() => t.clone(),
        _ => "default".to_string(),
    }
}

/// Compone el arranque con los parámetros fijos del cliente: preferencias completas en el propio
/// mensaje (el `systemMessage` no tiene el tope del canal de Claude Code) y reflejos solo si el
/// fichero de reglas no los trae ya. Vacío si el arranque falló.
fn componer<B: Base>(
    e: &EntornoEvento<'_, B>,
    entrada: &Entrada<'_>,
    conversacion: &str,
    origen: &str,
) -> String {
    let nulo = Valor::Nulo;
    let payload = entrada.payload.unwrap_or(&nulo);
    let cwd = workspace_del_payload(payload);
    let modelo = modelo_del_payload(payload, None);
    let superficie = derivar_superficie(payload);
    let con_reflejos = entrada.campo("engram_incluir_reflejos") != Some(&Valor::Booleano(false));
    let r = arrancar(
        e,
        &Arranque {
            session_id: conversacion.to_string(),
            origen: Origen::InicioDeSesion,
            client_id: Some(ID_CLIENTE),
            client_surface: superficie.as_deref(),
            boot_source: Some(origen),
            cwd: cwd.as_deref(),
            modelo: modelo.as_deref(),
            prefs_inline: true,
            incluir_reflejos: con_reflejos,
        },
    );
    if r.exito {
        r.texto
    } else {
        String::new()
    }
}

/// `SessionStart` de Antigravity: siembra el arranque UNA vez por conversación.
///
/// La comprobación va ANTES de componer porque, con `session_start`, tocar la sesión da `BOOT`
/// también si ya existe (lo necesita el `resume` de Claude Code) y por sí solo nunca
/// deduplicaría: un arranque persistente repetido se quedaría para siempre en la conversación.
pub fn sembrar_si_no_consta<B: Base>(e: &EntornoEvento<'_, B>, entrada: &Entrada<'_>) -> String {
    let conv = conversacion(entrada);
    match e
        .base
        .con(|a| a.leer(|l| buscar(l, Some(ID_CLIENTE), Some(&conv))))
    {
        Ok(Some(_)) => String::new(),
        Ok(None) => componer(e, entrada, &conv, "startup"),
        Err(x) => {
            // Sin saber si consta no se siembra: mejor `{}` ahora y reintento en el siguiente turno.
            e.avisar(format!(
                "[antigravity-session hook] error: {}",
                x.mensaje_cliente()
            ));
            String::new()
        }
    }
}

/// Primera llamada de un turno (`PreInvocation`): decide si (re)sembrar y anota el cambio de modelo.
///
/// - Sin sesión: plan B, siembra con origen `startup` (crea la sesión como arranque declarado, así
///   que el bloque de turno posterior no lo repite).
/// - Con sesión y la trayectoria recortada: re-siembra con origen `compact`, el análogo del
///   `compact` de Claude Code (el host resumió y el mensaje persistente pudo perderse con ella).
/// - Con sesión intacta: nada.
///
/// El cambio de modelo se anota en el MISMO acto (Antigravity no tiene `PostModelSwitch` pero manda
/// el modelo en cada turno) con el evento que ya sirve al nativo.
pub fn sembrar_si_toca<B: Base>(e: &EntornoEvento<'_, B>, entrada: &Entrada<'_>) -> String {
    let conv = conversacion(entrada);
    let fila = match e
        .base
        .con(|a| a.leer(|l| buscar(l, Some(ID_CLIENTE), Some(&conv))))
    {
        Ok(f) => f,
        Err(x) => {
            // Sin tocar la base no se siembra ni se anota nada; el siguiente turno reintenta.
            e.avisar(format!(
                "[antigravity-pre hook] error: {}",
                x.mensaje_cliente()
            ));
            return String::new();
        }
    };
    let recortada = entrada.campo("engram_recortada") == Some(&Valor::Booleano(true));
    if let Some(f) = &fila {
        anotar_cambio_de_modelo(e, entrada, &conv, f.model.as_deref());
    }
    let origen = match (&fila, recortada) {
        (None, _) => Some("startup"),
        (Some(_), true) => Some("compact"),
        (Some(_), false) => None,
    };
    origen.map_or_else(String::new, |o| componer(e, entrada, &conv, o))
}

/// Anota `sessions.model` si el payload trae un modelo distinto del registrado. Sin modelo no toca
/// nada: un evento sin dato no debe borrar el dato bueno.
fn anotar_cambio_de_modelo<B: Base>(
    e: &EntornoEvento<'_, B>,
    entrada: &Entrada<'_>,
    conversacion: &str,
    registrado: Option<&str>,
) {
    let nulo = Valor::Nulo;
    let payload = entrada.payload.unwrap_or(&nulo);
    let Some(modelo) = modelo_del_payload(payload, None) else {
        return;
    };
    if Some(modelo.as_str()) == registrado {
        return;
    }
    let cambio = objeto([
        ("session_id", Valor::Texto(conversacion.to_string())),
        (
            "from_model",
            registrado
                .filter(|m| !m.is_empty())
                .map_or(Valor::Nulo, |m| Valor::Texto(m.to_string())),
        ),
        ("to_model", Valor::Texto(modelo)),
    ]);
    let sesion = Valor::Texto(conversacion.to_string());
    post_model_switch(
        e,
        &Entrada {
            payload: Some(&cambio),
            session_id: Some(&sesion),
            client_id: Some(ID_CLIENTE),
            client_surface: None,
            client_scope: None,
        },
    );
}

/// Evidencia de sesión para el `Stop`: `"true"` si la conversación sirvió memoria por turno,
/// `"false"` si consta sin turnos y vacío si no consta o no se pudo leer (la cáscara conserva
/// entonces el fail-safe histórico de asumir materia). El `BOOT` no cuenta como turno.
pub fn hay_turnos<B: Base>(e: &EntornoEvento<'_, B>, entrada: &Entrada<'_>) -> String {
    let conv = conversacion(entrada);
    match e
        .base
        .con(|a| a.leer(|l| turnos_de(l, Some(ID_CLIENTE), Some(&conv))))
    {
        Ok(Some(n)) => (n > 0).to_string(),
        Ok(None) | Err(_) => String::new(),
    }
}
