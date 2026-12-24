//! `engram colmena unir <clave> [--panel <url>]`: da de alta el nodo con una clave del panel
//! (`join` de `bin/hive.js`). La identidad la escribe ESTE proceso, no el demonio: así el alta
//! funciona con el demonio parado y la clave de canje y la clave privada nunca cruzan la tubería.
//! Después, si hay demonio vivo, se le pide una recarga ([`Mundo::avisar_al_demonio`]).

use std::io::Write;

use super::mundo::Mundo;
use crate::argumentos::{Gramatica, Leidos, Opcion};
use crate::colmena::alta::{dar_de_alta, SolicitudDeAlta};
use crate::colmena::{OCULTAR_NO_BORRA_COPIAS, QUIEN_PUEDE_LEERLOS};

/// Declaración de la suborden: de aquí salen la lectura de argumentos y la ayuda.
pub(super) static GRAMATICA: Gramatica =
    Gramatica::nueva("colmena unir", "da de alta el nodo con una clave del panel")
        .con_opciones(&[Opcion::valor(
            "panel",
            "url",
            "URL del panel (por defecto ENGRAM_HIVE_PANEL_URL).",
        )])
        .con_posicionales("clave", 1, Some(1), "Clave de alta que da el panel.");

/// Dice cuántos Sparks se ofrecen, quién los lee y cómo ocultarlos. Un recuento que falla no
/// deshace el alta (ya está hecha), pero el resto del aviso sale igual.
fn avisar_de_lo_que_se_ofrece(mundo: &Mundo<'_>, out: &mut dyn Write) {
    let cuantos = match (mundo.compartidas)() {
        Ok(c) => format!("ahora mismo ofreces {} de {}", c.team, c.total),
        Err(m) => format!("no se ha podido contar cuántos ofreces ({m})"),
    };
    let _ = writeln!(
        out,
        "[hive] tus Sparks nacen compartidos: {cuantos}; {QUIEN_PUEDE_LEERLOS}. Las preferencias y los Sparks sustituidos no se comparten nunca.
[hive] para ocultar los que quieras: `{ocultar}` (el id de cada uno sale en `{buscar}` y en el Panel). {OCULTAR_NO_BORRA_COPIAS}",
        ocultar = (mundo.orden)("colmena ocultar <id>…"),
        buscar = (mundo.orden)("buscar")
    );
}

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
                "\n[hive] nodo dado de alta (node_id {}). Ya puedes usar `{}`.",
                identidad.node_id(),
                (mundo.orden)("colmena preguntar")
            );
            // Antes de avisar al demonio: en cuanto conecte, esos Sparks se empiezan a servir.
            avisar_de_lo_que_se_ofrece(mundo, out);
            mundo.avisar_al_demonio(out, err);
            0
        }
        Err(e) => {
            let _ = writeln!(err, "[hive] error: {e}");
            1
        }
    }
}
