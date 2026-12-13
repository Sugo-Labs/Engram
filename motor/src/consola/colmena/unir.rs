//! `engram colmena unir <clave> [--panel <url>]`: da de alta el nodo con una clave del panel
//! (`join` de `bin/hive.js`). La identidad la escribe ESTE proceso, no el demonio: así el alta
//! funciona con el demonio parado y la clave de canje y la clave privada nunca cruzan la tubería.
//! Después, si hay demonio vivo, se le pide una recarga ([`Mundo::avisar_al_demonio`]).

use std::io::Write;

use super::mundo::Mundo;
use crate::argumentos::{Gramatica, Leidos, Opcion};
use crate::colmena::alta::{dar_de_alta, SolicitudDeAlta};

/// Declaración de la suborden: de aquí salen la lectura de argumentos y la ayuda.
pub(super) static GRAMATICA: Gramatica =
    Gramatica::nueva("colmena unir", "da de alta el nodo con una clave del panel")
        .con_opciones(&[Opcion::valor(
            "panel",
            "url",
            "URL del panel (por defecto ENGRAM_HIVE_PANEL_URL).",
        )])
        .con_posicionales("clave", 1, Some(1), "Clave de alta que da el panel.");

/// Ejecuta la orden con lo ya leído de `unir`.
pub(super) fn ejecutar(
    l: &Leidos,
    mundo: &Mundo<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let clave = l.posicionales().first().map_or("", String::as_str);
    let panel = l.valor("panel");
    // El flag manda sobre el entorno (como en Node); sin ninguno, `dar_de_alta` dice que falta.
    let panel_url = panel
        .or_else(|| mundo.config.definida("ENGRAM_HIVE_PANEL_URL"))
        .unwrap_or("");
    let solicitud = SolicitudDeAlta {
        clave,
        panel_url,
        nombre_dispositivo: mundo.dispositivo.as_deref(),
    };
    match dar_de_alta(&solicitud, &mundo.ruta_identidad, (mundo.ahora_ms)()) {
        Ok(identidad) => {
            let _ = writeln!(
                out,
                "\n[hive] nodo dado de alta (node_id {}). Ya puedes usar `engram colmena preguntar`.",
                identidad.node_id()
            );
            mundo.avisar_al_demonio(out, err);
            0
        }
        Err(e) => {
            let _ = writeln!(err, "[hive] error: {e}");
            1
        }
    }
}
