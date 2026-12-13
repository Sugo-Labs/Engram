//! Las dos vueltas del flujo (especificación 3.4 paso 10 y 3.8), como estados de la misma
//! `Pasada`:
//! - AUTOMÁTICA (`Pasada::volver`): algo falló desde «colocar». Demonio parado, decisión de
//!   [`restauracion::evaluar`] en modo automático, restauración de la copia si toca, el
//!   ejecutable anterior a su sitio y su demonio arrancado. Código 1; 2 si no se completa.
//! - MANUAL (`Pasada::volver_a_mano`, `--volver`): al conservado más alto. La decisión se toma
//!   ANTES de parar nada: si exige restaurar la copia (perder lo escrito desde entonces) y el
//!   usuario no lo ha confirmado, se niega sin dejarle sin demonio.
//!
//! Ni una ni otra deciden nada de la base: la decisión es de [`crate::actualizador::vuelta`], la
//! restauración de [`restauracion`] y los movimientos de `bin/` del intercambio.

use super::maquina::{Estado, Pasada, Salida};
use super::puertos::{Corte, Hito};
use super::Desenlace;
use crate::actualizador::diario::Operacion;
use crate::actualizador::intercambio::{self, ErrorIntercambio, Politica, Vuelta};
use crate::actualizador::restauracion::{self, Pedida};
use crate::actualizador::vuelta::Decision;
use crate::cifra::Huella;
use std::path::Path;

/// Lo que queda de [`Decision`] en una vuelta manual una vez descartada la negativa.
#[derive(Clone, Copy)]
enum AccionManual {
    SinTocarBase,
    RestaurarCopia,
}

impl Pasada<'_> {
    /// La vuelta automática tras un fallo desde «colocar» por `motivo`.
    pub(super) fn volver(&mut self, motivo: String) -> Result<Estado, Corte> {
        // El nuevo puede haber arrancado su demonio antes de fallar: restaurar la base o
        // retirar el ejecutable con él vivo no es seguro.
        if !self.demonio_parado {
            if let Err(e) = self.puertos.parar_demonio() {
                return Ok(self.salir_manual(format!(
                    "{motivo}; y para volver hay que parar el demonio, que no paró: {e}"
                )));
            }
            self.demonio_parado = true;
        }
        self.puertos.hito(Hito::VueltaParado)?;
        let ev = match restauracion::evaluar(&self.diario, &self.inst.base, Pedida::DeLaColocada) {
            Ok(ev) => ev,
            Err(e) => {
                return Ok(self.salir_manual(format!("{motivo}; y la vuelta no es posible: {e}")))
            }
        };
        let vuelta = match ev.decision {
            Decision::SinTocarBase => Vuelta::DeLaColocada,
            Decision::RestaurarCopia => {
                if let Err(e) = restauracion::restaurar(
                    self.cerrojo,
                    &mut self.diario,
                    &self.ruta_diario,
                    &self.inst.base,
                    Pedida::DeLaColocada,
                ) {
                    return Ok(self.salir_manual(format!(
                        "{motivo}; y no se pudo restaurar la copia de la base: {e}"
                    )));
                }
                self.puertos.hito(Hito::BaseRestaurada)?;
                Vuelta::TrasRestaurar
            }
            Decision::Negarse(n) => {
                return Ok(self.salir_manual(format!("{motivo}; y no se puede volver solo: {n}")))
            }
        };
        if let Err(e) = self.volver_bin(vuelta) {
            return Ok(self.salir_manual(format!(
                "{motivo}; y no se pudo devolver el ejecutable anterior: {e}"
            )));
        }
        self.puertos.hito(Hito::Vuelto)?;
        let mut avisos = self.arrancar_anterior(None);
        self.puertos.hito(Hito::DemonioAnteriorArrancado)?;
        avisos.extend(self.limpiar(Politica::SoloBasura));
        Ok(Estado::Salir(Salida::Fin(Desenlace::Vuelta {
            motivo,
            avisos,
        })))
    }

    /// `--volver`: vuelta a mano al conservado de versión más alta.
    pub(super) fn volver_a_mano(&mut self, confirmada: bool) -> Result<Estado, Corte> {
        let actual = self.inst.actual;
        let Some(conservado) = self
            .diario
            .conservados()
            .iter()
            .max_by_key(|c| c.version)
            .cloned()
        else {
            return Ok(fin(Desenlace::SinTocar(
                "no hay ninguna versión anterior conservada a la que volver".to_string(),
            )));
        };
        let destino = conservado.version;
        let op = Huella::de_fichero(self.inst.bin.ejecutable())
            .map_err(|e| format!("no se pudo leer bin/engram: {e}"))
            .and_then(|h| {
                Operacion::nueva(destino, conservado.huella, actual, h).map_err(|e| e.to_string())
            });
        let op = match op {
            Ok(op) => op,
            Err(e) => return Ok(fin(Desenlace::SinTocar(e))),
        };
        let pedida = Pedida::Manual { op, confirmada };
        // Primero la decisión, sin tocar nada.
        if let Err(motivo) = self.decision_manual(pedida) {
            return Ok(fin(Desenlace::SinTocar(motivo)));
        }
        let pregunta = format!(
            "Se va a parar el demonio de Engram para volver de la v{actual} a la v{destino}. ¿Seguir?"
        );
        if let Err(motivo) = self.parar_con_confirmacion(&pregunta) {
            return Ok(fin(Desenlace::SinTocar(motivo)));
        }
        self.puertos.hito(Hito::VueltaParado)?;
        // Otra vez con el demonio parado: lo que se decide es sobre la base que ya no cambia.
        let vuelta = match self.decision_manual(pedida) {
            Err(motivo) => return Ok(self.salir_abandonando(&motivo)),
            Ok(AccionManual::RestaurarCopia) => {
                if let Err(e) = restauracion::restaurar(
                    self.cerrojo,
                    &mut self.diario,
                    &self.ruta_diario,
                    &self.inst.base,
                    pedida,
                ) {
                    return Ok(
                        self.salir_manual(format!("no se pudo restaurar la copia de la base: {e}"))
                    );
                }
                self.puertos.hito(Hito::BaseRestaurada)?;
                Vuelta::TrasRestaurar
            }
            Ok(AccionManual::SinTocarBase) => Vuelta::AConservado { destino, actual },
        };
        if let Err(e) = self.volver_bin(vuelta) {
            return Ok(self.salir_manual(format!(
                "no se pudo poner el ejecutable de la v{destino}: {e}"
            )));
        }
        self.puertos.hito(Hito::Vuelto)?;
        let mut avisos = self.arrancar_anterior(Some(destino));
        self.puertos.hito(Hito::DemonioAnteriorArrancado)?;
        avisos.extend(self.limpiar(Politica::SoloBasura));
        Ok(fin(Desenlace::VueltaManual {
            desde: actual,
            a: destino,
            avisos,
        }))
    }

    /// La decisión de una vuelta manual, con la negativa ya como motivo legible. Devuelve un tipo
    /// SIN `Negarse` para que quien la usa no escriba un brazo inalcanzable (la negativa ya es el
    /// `Err`).
    fn decision_manual(&self, pedida: Pedida) -> Result<AccionManual, String> {
        let ev = restauracion::evaluar(&self.diario, &self.inst.base, pedida)
            .map_err(|e| e.to_string())?;
        match ev.decision {
            Decision::Negarse(n) => Err(n.to_string()),
            Decision::SinTocarBase => Ok(AccionManual::SinTocarBase),
            Decision::RestaurarCopia => Ok(AccionManual::RestaurarCopia),
        }
    }

    /// Mueve `bin/` con el intercambio.
    fn volver_bin(&mut self, vuelta: Vuelta) -> Result<(), ErrorIntercambio> {
        let p = &*self.puertos;
        let comprobar = |r: &Path| p.version_de(r);
        intercambio::volver(
            self.cerrojo,
            &self.inst.bin,
            &mut self.diario,
            &self.ruta_diario,
            vuelta,
            &comprobar,
        )
    }

    /// Arranca el demonio con el ejecutable devuelto. No deshace nada si falla: el ejecutable
    /// anterior ya está en su sitio y el demonio arrancará con el siguiente uso; se avisa.
    fn arrancar_anterior(
        &mut self,
        esperada: Option<crate::actualizador::version::Version>,
    ) -> Vec<String> {
        match self.puertos.arrancar_demonio() {
            Ok(v) if esperada.is_none_or(|e| e == v) => {
                self.demonio_parado = false;
                Vec::new()
            }
            Ok(v) => vec![format!(
                "el demonio arrancó con la v{v}, que no es la esperada"
            )],
            Err(e) => vec![format!(
                "el demonio no arrancó ({e}); se arrancará con el siguiente uso"
            )],
        }
    }
}

fn fin(d: Desenlace) -> Estado {
    Estado::Salir(Salida::Fin(d))
}
