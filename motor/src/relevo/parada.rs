//! La parada de los demonios del relevo (el de la 4.x y el de la 5.0 del destino) y la vigilancia de
//! que el de la 4.x no vuelve. Dueño de cómo se para un demonio y de sus textos.
//!
//! Regla: a un demonio JAMÁS se le mata (tiene la base abierta). Se le pide el cierre limpio por su
//! tubería (`admin.shutdown`, la orden que usa el `service stop` de la 4.x) y se espera, con tope, a
//! que deje de responder. Después se vigila una ventana: un gestor de arranque o un cliente que lo
//! lanza a demanda lo relanzaría, y copiar con él vivo es lo que la parada existe para evitar.
//!
//! Puerta pública: [`Demonio`], [`Tiempos`], [`parar_node`], [`parar_destino`], [`vuelve_node`],
//! [`CIERRA_LAS_SESIONES`], [`parar_su_servicio`].

use super::hallazgo::InstalacionNode;
use crate::instalador::consola::{Consola, Nivel};
use crate::plazos::limite_tras;
use crate::servicio::{linux, macos};
use std::path::Path;
use std::time::{Duration, Instant};

/// Un demonio de Engram visto desde el relevo: el de la 4.x (Node) o el de la 5.0 de la instalación
/// nueva. Los dos hablan el mismo protocolo por la tubería que sale de la ruta de su base, así que
/// un solo cauce sirve para ambos. `raiz` y `base` dicen de qué instalación es.
pub trait Demonio {
    /// ¿Sigue vivo el demonio de esa instalación? Responder por su tubería o, si ya no responde
    /// pero se le conoce el PID, que ese proceso siga existiendo (cierra la base DESPUÉS de dejar
    /// de contestar). Solo lee: preguntar no lo arranca.
    fn sigue_vivo(&self, raiz: &Path, base: &Path) -> bool;

    /// Le pide el cierre limpio (`admin.shutdown`). `false` si no había nadie que lo oyera. Nunca
    /// mata nada: si no obedece, lo detecta [`Tiempos::parada`].
    fn pedir_cierre(&self, raiz: &Path, base: &Path) -> bool;
}

/// Plazos de la parada de Node.
#[derive(Debug, Clone, Copy)]
pub struct Tiempos {
    /// Cuánto se espera a que Node termine tras pedirle el cierre.
    pub parada: Duration,
    /// Intervalo de sondeo.
    pub sondeo: Duration,
    /// Ventana en la que se comprueba que no lo relanza un cliente que lo lanza a demanda.
    pub vigilancia: Duration,
    /// Ventana si Node tenía arranque automático: un supervisor con reintento tarda en relanzar
    /// (launchd espera unos diez segundos), así que mirar poco daría un falso «ya está parado».
    pub vigilancia_con_arranque: Duration,
}

impl Tiempos {
    /// Los plazos del producto.
    pub const REALES: Tiempos = Tiempos {
        parada: Duration::from_secs(30),
        sondeo: Duration::from_millis(200),
        vigilancia: Duration::from_secs(2),
        vigilancia_con_arranque: Duration::from_secs(12),
    };
}

/// Qué hacer cuando algo vuelve a arrancar el demonio de Node: la causa habitual son las sesiones
/// abiertas de los clientes que lo usan (cada una lo relanza a demanda). Una sola redacción para
/// todos los mensajes que lo aconsejan.
pub const CIERRA_LAS_SESIONES: &str = "Cierra las sesiones de los clientes que usan la 4.x (Claude Code, Antigravity, Cursor, VS Code…), o no las uses durante el traslado";

/// Cómo PARAR (no desinstalar) el servicio del sistema que relanza el demonio de la 4.x, con la orden
/// del propio sistema, que no necesita Node. Solo macOS lo relanza al morir (`KeepAlive` de launchd);
/// en Linux la unidad solo relanza tras un fallo, pero pararla es igual de inocuo. Parar y no
/// desinstalar: sin su entrada de arranque, la siguiente pasada del relevo creería que la 4.x no
/// tenía arranque automático y la 5.0 no registraría el suyo. Vacío donde no hay nada que parar.
pub fn parar_su_servicio() -> String {
    if cfg!(target_os = "macos") {
        format!(
            "; si lo relanza su servicio del sistema, páralo (sin desinstalarlo) con `launchctl bootout gui/$(id -u)/{}`",
            macos::ETIQUETA
        )
    } else if cfg!(target_os = "linux") {
        format!(
            "; si lo relanza su servicio del sistema, páralo (sin desinstalarlo) con `systemctl --user stop {}`",
            linux::UNIDAD
        )
    } else {
        String::new()
    }
}

/// Pide el cierre limpio a un demonio y espera, con tope, a que deje de estar vivo. `true` si paró.
/// Una sola espera para los dos demonios del relevo: misma regla, mismo cauce, nunca se mata.
fn pedir_y_esperar_parada(demonio: &dyn Demonio, raiz: &Path, base: &Path, t: Tiempos) -> bool {
    demonio.pedir_cierre(raiz, base);
    let limite = limite_tras(Instant::now(), t.parada);
    while demonio.sigue_vivo(raiz, base) {
        if Instant::now() >= limite {
            return false;
        }
        std::thread::sleep(t.sondeo);
    }
    true
}

/// ¿Vuelve a responder el demonio de Node durante la ventana de vigilancia? La ventana es más larga
/// si Node tenía arranque automático (ver [`Tiempos`]). La usan la parada y la comprobación final.
pub fn vuelve_node(
    demonio: &dyn Demonio,
    nodo: &InstalacionNode,
    t: Tiempos,
    tenia_arranque: bool,
) -> bool {
    let vigilar = if tenia_arranque {
        t.vigilancia_con_arranque
    } else {
        t.vigilancia
    };
    let base = nodo.base();
    let fin = limite_tras(Instant::now(), vigilar);
    loop {
        if demonio.sigue_vivo(nodo.raiz(), &base) {
            return true;
        }
        if Instant::now() >= fin {
            return false;
        }
        std::thread::sleep(t.sondeo);
    }
}

/// Pide a Node el cierre limpio y comprueba que termina y que nadie lo relanza. `Err(3)` (ya
/// explicado) si no para en plazo o vuelve a responder: en ambos casos no se ha copiado nada.
///
/// # Errors
/// `Err(3)`, ya explicado al usuario, si no para en plazo o vuelve a responder.
pub fn parar_node(
    demonio: &dyn Demonio,
    t: Tiempos,
    nodo: &InstalacionNode,
    tenia_arranque: bool,
    consola: &mut Consola,
) -> Result<(), i32> {
    consola.seccion("Parada del demonio de Node");
    consola.log(
        Nivel::Info,
        "Pido el cierre limpio al demonio de Node por su tubería (admin.shutdown).",
    );
    if !pedir_y_esperar_parada(demonio, nodo.raiz(), &nodo.base(), t) {
        // Lo que de verdad ocurre casi siempre: el demonio obedece, pero una sesión abierta de un
        // cliente lo vuelve a arrancar a demanda antes de que venza el plazo, y la consulta ve al
        // nuevo. Decir solo «sigue en marcha» mandaba a pararlo a mano, que no sirve de nada.
        consola.log(
            Nivel::Error,
            &format!(
                "El demonio de Node sigue respondiendo {} s después de pedirle el cierre: o no lo ha atendido o, lo más habitual, una sesión abierta de un cliente lo ha vuelto a arrancar al verlo parado. Tiene el corpus abierto y no lo mato. {CIERRA_LAS_SESIONES}{}, y repite este comando. No se ha copiado nada.",
                t.parada.as_secs(),
                parar_su_servicio()
            ),
        );
        return Err(3);
    }
    if vuelve_node(demonio, nodo, t, tenia_arranque) {
        consola.log(
            Nivel::Error,
            &format!(
                "El demonio de Node ha vuelto a arrancar tras pararlo (lo relanza su gestor de arranque o una sesión abierta de un cliente que lo usa): copiar el corpus con él vivo lo dejaría desfasado. {CIERRA_LAS_SESIONES}{}, y repite este comando. No se ha copiado nada.",
                parar_su_servicio()
            ),
        );
        return Err(3);
    }
    consola.log(Nivel::Exito, "Demonio de Node parado.");
    Ok(())
}

/// Para el demonio de la 5.0 de la instalación nueva, cuyo corpus vacío se va a sustituir: con él
/// vivo, apartar la base le quitaría el fichero que tiene abierto. `Err(3)` (ya explicado) si no
/// para en plazo; entonces no se ha tocado nada.
///
/// # Errors
/// `Err(3)`, ya explicado al usuario, si no para en plazo.
pub fn parar_destino(
    demonio: &dyn Demonio,
    t: Tiempos,
    destino: &Path,
    base: &Path,
    consola: &mut Consola,
) -> Result<(), i32> {
    consola.seccion("Parada del demonio de la instalación nueva");
    consola.log(
        Nivel::Info,
        "Pido el cierre limpio al demonio de Engram 5.0 de la instalación nueva por su tubería (admin.shutdown): su corpus está vacío y se va a sustituir por el tuyo.",
    );
    if !pedir_y_esperar_parada(demonio, destino, base, t) {
        consola.log(
            Nivel::Error,
            &format!(
                "El demonio de la instalación nueva sigue en marcha tras {} s: no lo mato. Cierra los clientes que lo usan (Claude Code, tu editor) y repite este comando. No se ha tocado nada.",
                t.parada.as_secs()
            ),
        );
        return Err(3);
    }
    consola.log(Nivel::Exito, "Demonio de la instalación nueva parado.");
    Ok(())
}
