//! El toque de pendientes VENCIDAS del hook de turno (`Pending.dueReminders` de Node): una línea
//! por pendiente cuya hora ya pasó y de la que esta sesión aún no ha sido avisada.
//!
//! Reglas que conserva, con su porqué:
//! - Una señal de límite es de UNA sesión: otra que pase por aquí no la consume (se la quitaría a
//!   su destinataria).
//! - El candado «ya avisada» es el MISMO que usa el reloj de toques
//!   ([`ruta_aviso_de_pendiente`]): si el reloj ya despertó a la sesión con esta pendiente, el
//!   latido del prompt calla, y al revés.
//! - Una señal de límite es efímera y no se cierra con `pending done`: si el reloj no llegó a
//!   entregarla, se entrega aquí una vez y se borra, para no acumular señales caducadas.
//! - Una pendiente que despertaba ya llegó al usuario por este prompt: se le quita el despertar
//!   (sigue viva como pendiente normal) para que otra sesión del proyecto no sea despertada por
//!   algo que el usuario ya vio.
//! - Las que ya se le están diciendo en este mensaje no se repiten: se sellan y se les quita el
//!   despertar igual, pero sin línea.
//! - Fail-safe: un hook jamás cae por el toque en el hombro; un fallo corta la lista en silencio.
//!
//! Puerta pública: [`avisos_de_vencidas`].

use super::EntornoEvento;
use crate::almacen::memorias::borrar;
use crate::almacen::pendientes::{limpiar_despertar, pendientes_vencidas};
use crate::almacen::IdMemoria;
use crate::formato::agenda::render_vencida;
use crate::herramientas::contexto::Base;
use crate::hooks::cerrojo::{ruta_aviso_de_pendiente, sellar_cerrojo};

/// Origen de las señales efímeras del límite de uso.
const ORIGEN_LIMITE: &str = "limite";
/// Origen de una pendiente con despertar pedido por el usuario.
const ORIGEN_USUARIO: &str = "usuario";

/// Las líneas de aviso de las pendientes vencidas no avisadas aún en `sesion`. Con `sesion` ausente
/// el nombre del candado usa «undefined», como la interpolación de Node. `ya_dichas` son las que este
/// mismo mensaje ya le dice al usuario.
pub fn avisos_de_vencidas<B: Base>(
    e: &EntornoEvento<'_, B>,
    sesion: Option<&str>,
    ya_dichas: &[IdMemoria],
) -> Vec<String> {
    let mut salida = Vec::new();
    let Ok(vencidas) = e.base.con(|a| a.leer(|l| pendientes_vencidas(l, e.ahora))) else {
        return salida;
    };
    let cerrojos = e.hooks.carpeta_de_cerrojos();
    let nombre = sesion.unwrap_or("undefined");
    for fila in &vencidas {
        let origen = fila.wake_origin.as_deref();
        if origen == Some(ORIGEN_LIMITE) && fila.wake_session.as_deref() != sesion {
            continue;
        }
        let candado = ruta_aviso_de_pendiente(nombre, fila.id.valor(), &cerrojos);
        if candado.exists() {
            continue;
        }
        sellar_cerrojo(&candado, e.ahora);
        let Some(texto) = render_vencida(fila, e.zona_horaria()) else {
            break;
        };
        if !ya_dichas.contains(&fila.id) {
            salida.push(texto);
        }
        let limpio = match origen {
            Some(ORIGEN_LIMITE) => e.base.con(|a| a.escribir(|t| borrar(t, fila.id))).is_ok(),
            Some(ORIGEN_USUARIO) => e
                .base
                .con(|a| a.escribir(|t| limpiar_despertar(t, fila.id)))
                .is_ok(),
            _ => true,
        };
        if !limpio {
            break;
        }
    }
    salida
}
