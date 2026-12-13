//! Hilo de aceptación: recibe las conexiones del transporte y lanza un hilo por cada una.
//!
//! Hilos del demonio (todos los que existen, con su porqué): este de aceptación (el `accept` es
//! bloqueante), uno por conexión ([`super::conexion`]: lecturas bloqueantes, acotado por el tope
//! de conexiones) y el del temporizador de descarga ([`super::temporizador`]). Nada más.
//!
//! Qué se decide al aceptar, antes de gastar un hilo:
//!
//! - Con un apagado en curso la conexión se destruye sin saludo.
//! - Por encima del tope de conexiones simultáneas se destruye en el acto, sin saludo y con una
//!   línea en el registro: un atacante local no puede agotar descriptores ni hilos abriendo
//!   conexiones sin fin.
//! - Aceptar CANCELA la descarga de modelos pendiente, antes del saludo: un cliente que aún está
//!   saludando ya va a pedir algo, y quedarse sin modelos entre su saludo y su primera petición
//!   solo le añadiría la latencia de la recarga.
//!
//! Un fallo de `accept` (por ejemplo sin descriptores libres) o un pánico de la vuelta no pueden
//! tumbar la escucha ni llenar el registro: se espera con el `Freno` (retroceso exponencial de
//! 50 ms a 1 s) y se reintenta, y de los fallos de `accept` solo se escribe la primera línea de cada racha.
//!
//! Puerta pública: `lanzar`.

use super::conexion::servir;
use super::estado::Estado;
use crate::panico;
use crate::red::freno::Freno;
use crate::tuberia::transporte::{Conexion, Escucha};
use std::sync::Arc;
use std::thread::JoinHandle;

/// Lanza el hilo de aceptación sobre `escucha`. Termina cuando [`Escucha::detener`] lo despierta.
///
/// # Errors
///
/// El error de E/S del sistema si no puede crear el hilo.
pub(super) fn lanzar(
    estado: Arc<Estado>,
    escucha: Arc<Escucha>,
) -> std::io::Result<JoinHandle<()>> {
    // La marca del hilo se toma ANTES de lanzarlo: el apagado cuenta hilos y no debe ver cero
    // con uno a punto de nacer.
    let guarda = estado.conexiones.nuevo_hilo();
    std::thread::Builder::new()
        .name("engram-demonio-aceptador".to_string())
        .spawn(move || {
            let _guarda = guarda;
            bucle(&estado, &escucha);
        })
}

/// Bucle del hilo. Cada vuelta va dentro de [`panico::capturar`]: un pánico en `admitir` o en
/// `aceptar` mataba el hilo y dejaba al demonio vivo pero sordo (D-710). Ahora se registra y se
/// sigue aceptando; si se repite sin pausa, el [`Freno`] impide girar en vacío.
fn bucle(estado: &Arc<Estado>, escucha: &Escucha) {
    let mut freno = Freno::nuevo();
    loop {
        match panico::capturar(|| una_vuelta(estado, escucha, &mut freno)) {
            Ok(true) => {}
            Ok(false) => return,
            Err(causa) => {
                if estado.apagando() {
                    return;
                }
                estado.log(&format!(
                    "[engramd] pánico en el hilo de aceptación (se sigue aceptando): {causa}"
                ));
                std::thread::sleep(freno.fallar());
            }
        }
    }
}

/// Una aceptación. `false` = el transporte se cerró y el hilo debe terminar. El freno solo se
/// reinicia TRAS admitir: si `admitir` entra en pánico con cada conexión, la racha crece.
fn una_vuelta(estado: &Arc<Estado>, escucha: &Escucha, freno: &mut Freno) -> bool {
    match escucha.aceptar() {
        Ok(Some(conexion)) => {
            admitir(estado, conexion);
            freno.reiniciar();
            true
        }
        Ok(None) => false,
        Err(e) => {
            if estado.apagando() {
                return false;
            }
            if freno.es_primero() {
                estado.log(&format!(
                    "[engramd] fallo al aceptar una conexión (se reintenta): {e}"
                ));
            }
            std::thread::sleep(freno.fallar());
            true
        }
    }
}

fn admitir(estado: &Arc<Estado>, conexion: Conexion) {
    if estado.apagando() {
        conexion.cerrar();
        return;
    }
    let conexion = Arc::new(conexion);
    let maximo = estado.opciones.limites.max_conexiones;
    let Some(id) = estado.conexiones.admitir(Arc::clone(&conexion), maximo) else {
        estado.log(&format!(
            "[engramd] conexión rechazada: tope de {maximo} conexiones concurrentes alcanzado"
        ));
        conexion.cerrar();
        return;
    };
    estado.cancelar_descarga();
    let guarda = estado.conexiones.nuevo_hilo();
    let para_hilo = (Arc::clone(estado), Arc::clone(&conexion));
    let lanzado = std::thread::Builder::new()
        .name("engram-demonio-conexion".to_string())
        .spawn(move || {
            let _guarda = guarda;
            servir(&para_hilo.0, id, &para_hilo.1);
        });
    if let Err(e) = lanzado {
        estado.log(&format!(
            "[engramd] no se pudo crear el hilo de una conexión (se descarta): {e}"
        ));
        estado.conexiones.quitar(id);
        conexion.cerrar();
    }
}
