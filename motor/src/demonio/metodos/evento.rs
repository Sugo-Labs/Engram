//! `hook.event`: despacho de un evento de hook por nombre.
//!
//! Los eventos son un `enum` cerrado ([`Evento`]): cada uno recibe
//! `{payload, session_id, client_id, client_surface, client_scope}` y devuelve `{output, exitCode}`.
//! Para añadir uno basta una variante y su función; el compilador exige tratarla en el despacho.
//!
//! Orden de las comprobaciones (el de Node): `params.hook` de texto no vacío (`bad_request`),
//! evento registrado (`unknown_hook`), sesión resuelta (la del `session_id` si es texto no vacío;
//! si no, el registro de reserva), despacho.
//!
//! Este fichero solo ARMA el entorno del evento desde el estado del demonio (almacén, modelos,
//! configuración, instante y zona leídos UNA vez) y vuelca a su registro lo que el evento anotó; la
//! lógica de cada evento, y sus ramas de «nada que hacer» (entrada insuficiente, interruptor,
//! reloj apagado), es de [`crate::demonio::eventos`], para que el demonio y el diferencial corran
//! el mismo código.
//!
//! Puerta pública: [`hook_event`].

use super::herramienta::entorno_de_herramientas;
use super::texto_recortado;
use crate::actualizador::comprobar_del_proceso;
use crate::compat_js::ahora_ms;
use crate::demonio::base_datos::BaseDelDemonio;
use crate::demonio::estado::Estado;
use crate::demonio::eventos::canario_turno::{registrar_turno, MedidaDeTurno};
use crate::demonio::eventos::zona::zona_del_usuario;
use crate::demonio::eventos::{EntornoEvento, Entrada, Evento};
use crate::demonio::reparto::{Peticion, Resultado};
use crate::error::ErrorTuberia;
use crate::json::{objeto, Valor};
use crate::rutas::Rutas;
use crate::tuberia::arranque::lanzar_desligado;
use std::process::{Command, Stdio};

/// Lanza el afinador de la profundidad automática (`engram afinar`) como proceso independiente
/// contra la MISMA base del demonio. Mejor esfuerzo: si no se puede lanzar, el siguiente turno tras
/// el plazo ya lo habrá marcado y no lo reintenta; el lazo es una autorregulación, no un servicio.
fn lanzar_afinador(estado: &Estado) {
    let opciones = &estado.opciones;
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let mut orden = Command::new(exe);
    orden
        .arg("afinar")
        .current_dir(&opciones.raiz)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env("MCP_MEMORY_DB", &opciones.ruta_bd);
    if let Err(e) = lanzar_desligado(&mut orden) {
        estado.log(&format!("[engram hook] autodepth-tune omitido: {e}"));
    }
}

/// Lanza la comprobación de versión en un hilo propio del demonio: el aviso de arranque ha visto
/// la caché rancia y no puede esperar a la red. La exclusión del actualizador impide dos consultas
/// a la vez aunque lleguen varios arranques seguidos; el resultado ya queda en la caché, así que el
/// hilo se suelta (nadie lo espera); un pánico suyo se captura y deja su causa en el registro. Si no se puede crear el hilo se anota y se sigue: es un aviso,
/// no un servicio.
fn lanzar_comprobacion(estado: &Estado) {
    let opciones = &estado.opciones;
    let config = opciones.config.clone();
    let ruta = Rutas::desde_raiz(&opciones.raiz).cache_de_actualizacion();
    let registro = std::sync::Arc::clone(&estado.registro);
    let hilo = std::thread::Builder::new()
        .name("engram-comprobar-version".to_string())
        .spawn(move || {
            // Auditoría 09/12, M3-20: la cima del hilo captura (rust.md B.6) y registra la causa;
            // antes moría en silencio salvo por el gancho genérico. La `Exclusion` del actualizador
            // se libera al desenrollar, así que un pánico no bloquea la siguiente comprobación.
            if let Err(causa) = crate::panico::capturar(|| comprobar_del_proceso(&config, &ruta)) {
                registro.escribir(&format!(
                    "[engram hook] comprobación de versión falló: pánico: {causa}"
                ));
            }
        });
    if let Err(e) = hilo {
        estado.log(&format!(
            "[engram hook] comprobación de versión omitida: {e}"
        ));
    }
}

/// Arma el entorno de un evento ocurrido en `ahora`, ejecuta `f` y vuelca al registro del demonio lo
/// que anotó.
fn con_entorno<R>(
    estado: &Estado,
    ahora: i64,
    f: impl FnOnce(&EntornoEvento<'_, BaseDelDemonio>) -> R,
) -> R {
    let opciones = &estado.opciones;
    let herramientas = entorno_de_herramientas(opciones, false);
    let afinador = || lanzar_afinador(estado);
    let refrescador = || lanzar_comprobacion(estado);
    let modelo_cargado = || {
        opciones
            .modelos
            .as_ref()
            .is_some_and(|m| m.embebedor_cargado())
    };
    let medidor = |medida| estado.medidas.encolar(medida, estado.despacho());
    let entorno = EntornoEvento::nuevo(
        &estado.base,
        &herramientas,
        &opciones.config,
        &opciones.raiz,
        &opciones.ruta_bd,
        opciones.documentos.0.as_ref(),
        opciones.consultas.0.as_ref(),
        ahora,
        zona_del_usuario(&opciones.config, ahora),
    )
    .con_afinador(&afinador)
    .con_refrescador(&refrescador)
    .con_medidor(&medidor)
    .con_modelo(&modelo_cargado);
    let r = f(&entorno);
    for linea in entorno.registro() {
        estado.log(&linea);
    }
    r
}

/// Hace la medida de un turno ya contestado, con el instante de ese turno. La llama el hilo de
/// [`crate::demonio::medidas`].
///
/// # Errors
///
/// La causa por la que el turno se queda sin su línea en el registro del canario.
pub(in crate::demonio) fn medir_turno(
    estado: &Estado,
    medida: &MedidaDeTurno,
    puede_escribir: &dyn Fn() -> bool,
) -> Result<(), String> {
    con_entorno(estado, medida.ahora, |e| {
        registrar_turno(e, &medida.prompt, puede_escribir)
    })
}

/// `hook.event`.
///
/// # Errors
///
/// [`ErrorTuberia::BadRequest`] si falta `params.hook`; [`ErrorTuberia::UnknownHook`] si el hook no
/// está registrado. Un fallo dentro del evento no es error: el cliente recibe siempre código de
/// salida 0.
pub fn hook_event(p: &Peticion) -> Resultado {
    let hook = match p.params.campo("hook") {
        Some(Valor::Texto(h)) if !h.is_empty() => h.as_str(),
        _ => return Err(ErrorTuberia::BadRequest("falta params.hook".to_string())),
    };
    let Some(evento) = Evento::desde_nombre(hook) else {
        return Err(ErrorTuberia::UnknownHook(format!(
            "hook no registrado: {hook}"
        )));
    };
    let session_id = p.params.campo("session_id");
    match session_id {
        Some(Valor::Texto(s)) if !s.is_empty() => p.estado.sesiones.resolver(s, |_| {}),
        _ => p.estado.sesiones.con_reserva(|_| {}),
    }
    let client_id = texto_recortado(p.params.campo("client_id"));
    let client_surface = texto_recortado(p.params.campo("client_surface"));
    let client_scope = p
        .params
        .campo("client_scope")
        .map(|v| texto_recortado(Some(v)));
    let entrada = Entrada {
        payload: p.params.campo("payload"),
        session_id,
        client_id: client_id.as_deref(),
        client_surface: client_surface.as_deref(),
        client_scope: client_scope.as_ref().map(Option::as_deref),
    };
    // Un evento cuenta como despacho en vuelo para la descarga de modelos, igual que una
    // herramienta; la medida del turno lleva su propia marca desde que se encola.
    let _despacho = p.estado.despacho();
    let salida = con_entorno(p.estado, ahora_ms(), |e| {
        evento.ejecutar(e, &p.estado.reloj, &entrada)
    });
    // Reprogramar el temporizador solo si el evento dejó una fila nueva en el reloj.
    if salida.rearmar_toques {
        p.estado.rearmar_toques();
    }
    // Los hooks del demonio nunca fallan hacia el cliente: el código de salida es siempre 0.
    Ok(objeto([
        ("output", Valor::Texto(salida.texto)),
        ("exitCode", Valor::Numero(0.0)),
    ]))
}
