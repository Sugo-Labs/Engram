//! Evento `guardas` de `hook.event`: el freno de escritura, la guarda de turno y el marcado de las
//! capas cargadas. Solo ADAPTA: la lógica es de [`crate::hooks::guardas::servidor`] y aquí se le
//! entrega el almacén, la configuración del demonio y el evento, y se vuelca al registro del demonio
//! la causa de un fallo interno.
//!
//! Puerta pública: [`guardas`].

use super::{EntornoEvento, Entrada};
use crate::herramientas::contexto::Base;
use crate::hooks::guardas::servidor::atender;

/// Atiende un evento de las guardas y devuelve el texto del hook (vacío = la herramienta pasa).
pub fn guardas<B: Base>(e: &EntornoEvento<'_, B>, entrada: &Entrada<'_>) -> String {
    let Some(payload) = entrada.payload else {
        // Sin payload no hay herramienta de la que hablar.
        return String::new();
    };
    let respuesta = atender(e.base, e.config, entrada.client_id, payload);
    if let Some(aviso) = respuesta.aviso {
        e.avisar(aviso);
    }
    respuesta.texto
}
