//! El reloj de toques enchufado al demonio: su temporizador y cuándo se arma. La lógica (qué vence,
//! a quién se entrega, cuánto esperar) es de [`super::reloj_toques`]; aquí solo se decide CUÁNDO
//! se le llama, sobre el [`super::temporizador::Temporizador`] de siempre (un hilo con dueño, el
//! `Estado`, parado en el apagado; sin cola: cada armado sustituye al anterior).
//!
//! Cuándo (los de `bin/engramd.js` y `engram-app.js`):
//!
//! - Al ARRANCAR, armado a 0: se intenta lo que venció con el demonio parado y se rearma.
//! - Tras cada cambio de pendientes (`Efectos::rearmar_reloj` de una herramienta): rearmar.
//! - Tras el ALTA de un oído, armado a 0 DESPUÉS de enviar la respuesta de `oido.registrar`
//!   (`Peticion::pedir_toques`): el empuje no puede adelantarse a esa respuesta. El disparo
//!   reintenta también las aparcadas, que es para lo que sirve el alta.
//! - Al vencer: disparar y rearmar, en el hilo del temporizador.
//!
//! `ENGRAM_WAKE` apagada desactiva todo. Los fallos se registran y jamás tumban el demonio: el
//! reloj es un accesorio (las pendientes afloran igualmente por el latido del prompt).
//!
//! Puerta pública: los métodos que añade a [`Estado`] (`rearmar_toques`, `despertar_toques`,
//! `detener_toques`).

use super::estado::Estado;
use super::reloj_toques::{Entrega, OidosConLimite};
use crate::almacen::nombres_proyecto::{leer_nombres, NombresDeProyecto};
use crate::compat_js::{ahora_ms, ZonaHoraria};
use crate::tuberia::extremo::carpeta_de_los_hooks;
use crate::tuberia::ContextoRutas;
use std::time::Duration;

impl Estado {
    /// ¿Está encendido el toque en el hombro (`ENGRAM_WAKE`, encendido por defecto)?
    fn toques_activos(&self) -> bool {
        self.opciones.config.booleano("ENGRAM_WAKE", true) && !self.apagando()
    }

    /// Arma UN solo disparo a la próxima hora de despertar (o lo cancela si no hay ninguna).
    pub fn rearmar_toques(&self) {
        self.temporizador_toques.cancelar();
        if !self.toques_activos() {
            return;
        }
        match self.reloj.retardo(&self.base, ahora_ms()) {
            Ok(Some(ms)) => self
                .temporizador_toques
                .armar(Duration::from_millis(u64::try_from(ms).unwrap_or(0))),
            Ok(None) => {}
            Err(e) => self.log(&format!(
                "[reloj-toques] no pude rearmar (no crítico): {}",
                e.mensaje_cliente()
            )),
        }
    }

    /// Dispara ya (en el hilo del temporizador): arranque y alta de un oído.
    pub fn despertar_toques(&self) {
        if self.toques_activos() {
            self.temporizador_toques.armar(Duration::ZERO);
        }
    }

    /// Para el reloj (apagado). Idempotente.
    pub fn detener_toques(&self) {
        self.temporizador_toques.detener();
    }

    /// Los nombres de proyecto unidos. Si no se pueden leer se registra y se sigue sin ellos: el
    /// aviso aún llega a su sesión exacta y a quien use el mismo nombre.
    pub(super) fn nombres_de_proyecto(&self) -> NombresDeProyecto {
        self.base.con(|a| a.leer(leer_nombres)).unwrap_or_else(|e| {
            self.log(&format!(
                "[reloj-toques] no pude leer los nombres de proyecto unidos (no crítico): {}",
                e.mensaje_cliente()
            ));
            NombresDeProyecto::default()
        })
    }

    /// Vencido el temporizador: entrega lo vencido y rearma.
    pub(super) fn vencer_toques(&self) {
        if !self.toques_activos() {
            return;
        }
        let cerrojos = carpeta_de_los_hooks(
            &ContextoRutas::del_proceso(),
            &self.opciones.ruta_bd.to_string_lossy(),
        );
        let destinos = OidosConLimite {
            oidos: &self.oidos,
            nombres: self.nombres_de_proyecto(),
            limite: self.opciones.limites.tiempo_escritura,
        };
        let entrega = Entrega {
            cerrojos: &cerrojos,
            zona: ZonaHoraria::Sistema,
        };
        if let Err(e) = self
            .reloj
            .disparar(&self.base, &destinos, ahora_ms(), &entrega)
        {
            self.log(&format!(
                "[reloj-toques] fallo al disparar (no crítico): {}",
                e.mensaje_cliente()
            ));
        }
        self.rearmar_toques();
    }
}
