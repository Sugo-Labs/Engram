//! Descarga de modelos por inactividad: la lógica del watchdog sobre [`Estado`].
//!
//! POR QUÉ EXISTE (en Node, 4.12.0): el demonio es un proceso residente que sobrevive a los IDEs
//! y sus modelos se quedan en memoria mientras vive; con todos los clientes cerrados nadie los va
//! a usar. Aquí solo se construye la DESCARGA: la recarga es perezosa por diseño (la siguiente
//! petición que lo necesite paga la carga). La acción es la de
//! [`super::opciones::ConfigDescarga::descargar`]: con los modelos reales,
//! [`super::modelos::Modelos::liberar`]; sin ellos, nada. La mecánica (armado, cancelación,
//! aplazamiento, tiempos reales) es observable en `admin.status.unload_idle`.
//!
//! Reglas (todas de `servidor.js`):
//!
//! - SE ARMA al terminar el arranque, en el cierre de cada conexión cuando no quedan clientes
//!   activos y cuando un oído pasa a pasivo siendo el único cliente. SE CANCELA al aceptar CADA
//!   conexión (antes del saludo: quien está saludando ya va a pedir algo) y al apagar.
//! - Los oídos no cuentan como clientes (ver [`super::conexiones`]).
//! - Armar es idempotente: sustituye el temporizador y NO reinicia `sin_clientes_desde` (la marca
//!   del primer instante sin clientes), para que el reintento por despachos en vuelo no falsee el
//!   «sin clientes desde hace N min» del registro.
//! - Al vencer: con clientes activos no hace nada; con despachos en vuelo se re-arma un reintento
//!   corto (disponer un modelo debajo de un cálculo en curso casca en nativo); si no, descarga.
//! - Un fallo de la descarga se registra y JAMÁS tumba al demonio: la memoria sin liberar es un
//!   coste, no una avería.
//!
//! Puerta pública: los métodos que añade a [`Estado`] (`armar_descarga`, `cancelar_descarga`,
//! `ejecutar_descarga`, `descarga_armada`).

use super::estado::Estado;
use crate::compat_js::ahora_ms;
use crate::panico;
use crate::sincro::bloquear;
use std::sync::atomic::Ordering;
use std::time::Duration;

impl Estado {
    /// Arma (o re-arma) la descarga para dentro de `espera` (por defecto, la gracia configurada).
    /// No hace nada con el watchdog apagado o con el demonio cerrándose. Devuelve si quedó armada.
    pub fn armar_descarga(&self, espera: Option<Duration>) -> bool {
        if !self.opciones.descarga.activa || self.apagando() {
            return false;
        }
        bloquear(&self.sin_clientes_desde).get_or_insert_with(ahora_ms);
        self.temporizador
            .armar(espera.unwrap_or(self.opciones.descarga.gracia));
        true
    }

    /// Cancela la descarga pendiente y reinicia el cronómetro de quiescencia (llega un cliente o
    /// el demonio se cierra). Devuelve si de verdad había una armada.
    pub fn cancelar_descarga(&self) -> bool {
        *bloquear(&self.sin_clientes_desde) = None;
        self.temporizador.cancelar()
    }

    /// ¿Hay una descarga armada ahora mismo? (`admin.status.unload_idle.armed`).
    pub fn descarga_armada(&self) -> bool {
        self.temporizador.armado()
    }

    /// Vencida la gracia: descarga si el motor está quiescente. Devuelve si la ejecutó.
    pub(super) fn ejecutar_descarga(&self) -> bool {
        if self.conexiones.activas() > 0 {
            return false;
        }
        if self.despachos_en_vuelo.load(Ordering::SeqCst) > 0 {
            self.armar_descarga(Some(self.opciones.descarga.reintento));
            return false;
        }
        // Minutos REALES de quiescencia, no los de la configuración: con reintentos por
        // despachos en vuelo la espera es más larga que la gracia y el registro no debe mentir.
        let desde = bloquear(&self.sin_clientes_desde).take();
        let ahora = ahora_ms();
        let minutos = ((ahora - desde.unwrap_or(ahora)) as f64 / 60_000.0 + 0.5).floor() as i64;
        self.log(&format!(
            "[engramd] sin clientes desde hace {minutos} min: modelos descargados de memoria (recarga lazy en la próxima petición)"
        ));
        let descargar = &self.opciones.descarga.descargar;
        if let Err(causa) = panico::capturar(|| descargar()) {
            self.log(&format!(
                "[engramd] la descarga de modelos falló (se sigue sirviendo con normalidad): pánico en la liberación: {causa}"
            ));
        }
        true
    }
}
