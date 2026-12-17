//! Quitar de los ajustes de Claude Code de un proyecto los hooks que arrancan la 4.x trasladada.
//!
//! Por qué: la 4.x instalada con ámbito de proyecto dejó sus hooks (`node <raíz4x>/bin/hook-*.js`)
//! en el `settings.json` de esa carpeta. Tras el traslado, la 5.0 pone los suyos a nivel de usuario;
//! con los dos juegos, cada evento correría dos veces y la mitad seguiría guardando en la base
//! vieja. Solo se llega aquí si los de la 5.0 están a nivel de usuario (lo decide
//! `politica_node`): nunca se deja un proyecto sin hooks.
//!
//! Se quitan SOLO las órdenes del origen (por su carpeta `bin/`: [`retirar_hooks`], la misma regla
//! que la desinstalación); un hook del usuario o de otra instalación se queda. La línea de estado
//! del origen se pasa a la 5.0 ([`migrar_status_line`]), porque es una preferencia del usuario y
//! quitarla le dejaría sin ella. El fichero no se crea; copia previa solo si algo cambia.
//!
//! Puerta pública (del instalador): [`aplicar`].

use super::consola::Nivel;
use super::contexto::Contexto;
use super::error::ErrorInstalador;
use super::hooks_claude::{migrar_status_line, retirar_hooks};
use super::ordenes_propias::es_orden_de_la_instalacion;
use super::respaldo::{escribir_json_con_formato, examinar_json, Examen};
use crate::json::Valor;

/// Quita de `ruta` los hooks del origen cuyo `bin/` es `bin_origen` y pasa su línea de estado a la
/// 5.0.
///
/// # Errors
///
/// [`ErrorInstalador`] si el fichero existe y no es UTF-8, no es JSON válido o su raíz no es un
/// objeto (no se escribe nada), si `hooks` no es un objeto, o si falla la escritura.
pub(super) fn aplicar(
    cx: &mut Contexto,
    ruta: &str,
    bin_origen: &str,
) -> Result<(), ErrorInstalador> {
    let Examen::Objeto(mut ajustes, formato) = examinar_json(ruta)? else {
        return Ok(());
    };
    let quitados = retirar_hooks(ruta, &mut ajustes, bin_origen)?;
    let linea_del_origen = ajustes
        .obtener("statusLine")
        .and_then(|l| l.campo("command"))
        .and_then(Valor::como_texto)
        .is_some_and(|c| es_orden_de_la_instalacion(c, bin_origen));
    let linea = if linea_del_origen {
        migrar_status_line(cx.entorno, &mut ajustes)
    } else {
        0
    };
    if quitados + linea == 0 {
        return Ok(());
    }
    escribir_json_con_formato(
        cx.entorno,
        ruta,
        &Valor::Objeto(ajustes),
        formato.para_instalar(),
    )?;
    cx.consola.log(
        Nivel::Info,
        &format!("Hooks de la 4.x quitados de {ruta} (los de la 5.0 están a nivel de usuario)."),
    );
    Ok(())
}
