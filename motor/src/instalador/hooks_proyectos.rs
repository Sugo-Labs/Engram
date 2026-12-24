//! Quitar de los ajustes de Claude Code de un proyecto los hooks que arrancan la 4.x trasladada.
//!
//! Por qué: la 4.x instalada con ámbito de proyecto dejó sus hooks (`node <raíz4x>/bin/hook-*.js`)
//! en el `settings.json` de esa carpeta. Tras el traslado, la 5.0 pone los suyos a nivel de usuario;
//! con los dos juegos, cada evento correría dos veces y la mitad seguiría guardando en la base
//! vieja. Solo se planifica si los de la 5.0 están (o van a estar) a nivel de usuario (lo decide
//! `politica_node`), y al aplicar se comprueba que de verdad están: nunca se deja un proyecto sin
//! hooks.
//!
//! Se quitan SOLO las órdenes del origen (por su carpeta `bin/`: [`retirar_hooks_de_origen`], la
//! misma regla que la desinstalación pero en todos los eventos donde el inventario puede verlas);
//! un hook del usuario o de otra instalación se queda. Si no se puede quitar ninguna, la acción
//! falla con la instrucción manual: repetir la orden no lo arreglaría. La línea de estado
//! del origen se pasa a la 5.0 ([`migrar_status_line`]), porque es una preferencia del usuario y
//! quitarla le dejaría sin ella. El fichero no se crea; copia previa solo si algo cambia.
//!
//! Puerta pública (del instalador): [`aplicar`].

use super::consola::Nivel;
use super::contexto::Contexto;
use super::entradas::Ambito;
use super::error::ErrorInstalador;
use super::hooks_claude::{
    hooks_de_usuario_puestos, migrar_status_line, retirar_hooks_de_origen, ruta_settings,
};
use super::orden_en_path::orden;
use super::origen::Origen;
use super::respaldo::{escribir_json_con_formato, examinar_json, Examen};
use crate::json::Valor;

/// Quita de `ruta` los hooks que arrancan la 4.x `origen` y pasa su línea de estado a la 5.0.
///
/// # Errors
///
/// [`ErrorInstalador`] si el fichero existe y no es UTF-8, no es JSON válido o su raíz no es un
/// objeto (no se escribe nada), si `hooks` no es un objeto, o si falla la escritura.
/// [`ErrorInstalador::Manual`] si no se puede quitar ninguna orden del origen.
pub(super) fn aplicar(
    cx: &mut Contexto,
    ruta: &str,
    origen: &Origen,
) -> Result<(), ErrorInstalador> {
    let Examen::Objeto(mut ajustes, formato) = examinar_json(ruta)? else {
        return Ok(());
    };
    // Causa raíz (2): el plan decide quitar estos hooks contando con que el paso global los pondrá;
    // si ese paso falló, quitarlos dejaba el proyecto sin ninguno. Se comprueba el disco AHORA
    // (puestos en esta pasada o ya presentes) y, si no están, se retienen y se dice.
    if !hooks_de_usuario_puestos(cx.entorno) {
        return Err(ErrorInstalador::Manual(format!(
            "no se quitan los hooks de la 4.x de {ruta}: los de la 5.0 no están en tus ajustes de usuario ({}) y el proyecto se quedaría sin ninguno. Corrige el paso de los hooks de Claude Code y repite {}.",
            ruta_settings(cx.entorno, Ambito::Global, ""),
            orden(cx.entorno, "instalar --apply")
        )));
    }
    let quitados = retirar_hooks_de_origen(ruta, &mut ajustes, origen)?;
    let linea_del_origen = ajustes
        .obtener("statusLine")
        .and_then(|l| l.campo("command"))
        .and_then(Valor::como_texto)
        .is_some_and(|c| origen.es_su_orden(c));
    let linea = if linea_del_origen {
        migrar_status_line(cx.entorno, &mut ajustes)
    } else {
        0
    };
    if quitados + linea == 0 {
        // El plan vio aquí órdenes del origen y no se ha podido quitar ninguna: repetir la orden
        // daría lo mismo, así que se dice qué quitar a mano (regla general de 11).
        return Err(ErrorInstalador::Manual(format!(
            "no se ha podido quitar solo ningún hook de la 4.x de {ruta}: quita a mano los hooks y la línea de estado cuya orden contiene \"{}\".",
            origen.bin(cx.entorno.plataforma)
        )));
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
