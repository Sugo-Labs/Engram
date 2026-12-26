//! El retejido del grafo: cómo se recalculan sus aristas en el demonio y cuándo se hace en marcha.
//!
//! CÓMO: [`entidades`] y [`parecido`] son el único camino del demonio, también para el cierre
//! ([`super::cierre`]). El parecido se calcula sobre una copia, FUERA del cerrojo del almacén, que
//! solo se toma para copiar y para escribir: con miles de memorias el cálculo pasa del segundo y con
//! el cerrojo tomado pararía todas las búsquedas y los guardados.
//!
//! CUÁNDO: sin esto las memorias nuevas no tienen aristas hasta el siguiente cierre ordenado, que
//! puede tardar días. Un temporizador propio (HILO de papel fijo; dueño, el `Estado`; sin cola; lo
//! para el apagado) mira cada [`super::Limites::revision_del_grafo`] si las memorias han cambiado y
//! reteje cuando llevan una revisión entera quietas, para no repetir el trabajo en plena ráfaga. Si
//! no paran de cambiar, reteje igualmente a las [`REVISIONES_SIN_PAUSA`] revisiones.
//!
//! Al arrancar no se sabe si el cierre anterior llegó a retejer (un equipo que se apaga no lo hace),
//! así que la primera vez se reteje siempre. Un apagado interrumpe el cálculo sin escribir nada: lo
//! hace entero el cierre. Un fallo se registra, conserva las aristas que había y se reintenta.
//!
//! Puerta pública (del demonio): [`entidades`], [`parecido`], [`Seguimiento`] y los métodos que añade
//! a [`Estado`] (`armar_retejido`, `detener_retejido`).

use super::base_datos::BaseDelDemonio;
use super::estado::Estado;
use super::opciones::Opciones;
use crate::almacen::grafo::{
    calcular_aristas_semanticas, escribir_aristas_semanticas, refrescar_pmi, ResumenAristas,
    ResumenPmi, MAX_VECINOS_POR_NODO,
};
use crate::almacen::meta;
use crate::almacen::vivas::{CopiaDeVivas, HuellaDeVivas};
use crate::error::ErrorAlmacen;
use crate::recall::anclajes::umbral_de_aristas_sellado;
use crate::sincro::bloquear;
use std::time::Instant;

/// Revisiones seguidas con cambios tras las que se reteje aunque sigan llegando.
const REVISIONES_SIN_PAUSA: u32 = 15;

/// Recalcula las aristas por entidad compartida (PMI).
pub(super) fn entidades(base: &BaseDelDemonio) -> Result<ResumenPmi, ErrorAlmacen> {
    base.con(|a| {
        a.escribir(|t| {
            let ahora = t.lectura().ahora();
            refrescar_pmi(t, ahora)
        })
    })
}

/// Recalcula las aristas por parecido sin retener el almacén durante el cálculo. `None` si `seguir`
/// dice que no antes de escribir.
pub(super) fn parecido(
    base: &BaseDelDemonio,
    opciones: &Opciones,
    seguir: &dyn Fn() -> bool,
) -> Result<Option<ResumenAristas>, ErrorAlmacen> {
    let anclajes = crate::rutas::datos_de(&opciones.raiz);
    // El corte es el del backend SELLADO en el corpus (su dueño explica por qué).
    let (sellado, copia) = base.con(|a| {
        a.leer_coherente(|l| Ok((meta::leer(l, "embed_backend")?, CopiaDeVivas::de(l)?)))
    })?;
    let umbral = umbral_de_aristas_sellado(sellado.as_deref(), Some(&anclajes));
    let calculadas = calcular_aristas_semanticas(&copia, umbral, MAX_VECINOS_POR_NODO, seguir)?;
    let Some(calculadas) = calculadas else {
        return Ok(None);
    };
    base.con(|a| {
        a.escribir(|t| {
            let ahora = t.lectura().ahora();
            escribir_aristas_semanticas(t, &calculadas, ahora)
        })
    })
    .map(Some)
}

/// Lo que se recuerda entre revisiones para decidir si toca retejer.
#[derive(Debug, Default)]
pub(super) struct Seguimiento {
    /// Huella con la que se tejió por última vez; `None` si este demonio aún no ha tejido.
    tejida: Option<HuellaDeVivas>,
    /// Huella de la revisión anterior.
    vista: Option<HuellaDeVivas>,
    con_cambios: u32,
}

impl Seguimiento {
    /// Anota la huella de esta revisión y dice si toca retejer.
    fn toca(&mut self, actual: HuellaDeVivas) -> bool {
        let quieta = self.vista.replace(actual) == Some(actual);
        if self.tejida == Some(actual) {
            self.con_cambios = 0;
            return false;
        }
        self.con_cambios = self.con_cambios.saturating_add(1);
        quieta || self.con_cambios >= REVISIONES_SIN_PAUSA
    }

    /// El grafo ya refleja `huella`.
    fn tejido(&mut self, huella: HuellaDeVivas) {
        self.tejida = Some(huella);
        self.con_cambios = 0;
    }

    /// No se pudo retejer: se vuelve a intentar tras otra revisión quieta, no en todas.
    fn fallido(&mut self) {
        self.vista = None;
        self.con_cambios = 0;
    }
}

impl Estado {
    /// Arma la siguiente revisión del grafo.
    pub(super) fn armar_retejido(&self) {
        if !self.apagando() {
            self.temporizador_grafo
                .armar(self.opciones.limites.revision_del_grafo);
        }
    }

    /// Para las revisiones (apagado) y espera a la que esté en marcha, que se interrumpe sola.
    pub(super) fn detener_retejido(&self) {
        self.temporizador_grafo.detener();
    }

    /// Vencido el temporizador: revisa si hay cambios y, si toca, reteje.
    pub(super) fn vencer_retejido(&self) {
        // Antes que nada, para que un pánico de esta revisión no deje al grafo sin las siguientes.
        self.armar_retejido();
        if let Err(e) = self.revisar_grafo() {
            bloquear(&self.grafo).fallido();
            // En pleno apagado el almacén puede estar ya cerrado: no es una avería.
            if !self.apagando() {
                self.log(&format!(
                    "[engram grafo] no se pudo retejer (se conserva el grafo anterior y se reintentará): {e}"
                ));
            }
        }
    }

    fn revisar_grafo(&self) -> Result<(), ErrorAlmacen> {
        // La huella se lee ANTES que los datos: lo que cambie entremedias se ve en la siguiente
        // revisión; al revés se daría por tejido sin estarlo.
        let huella = self.base.con(|a| a.leer(HuellaDeVivas::de))?;
        if !bloquear(&self.grafo).toca(huella) {
            return Ok(());
        }
        let inicio = Instant::now();
        let seguir = || !self.apagando();
        let pmi = entidades(&self.base)?;
        let Some(aristas) = parecido(&self.base, &self.opciones, &seguir)? else {
            return Ok(());
        };
        bloquear(&self.grafo).tejido(huella);
        self.log(&format!(
            "[engram grafo] retejido en marcha: {} aristas semánticas sobre {} nodos y {} PMI, en {} ms",
            aristas.aristas,
            aristas.nodos,
            pmi.creadas + pmi.actualizadas,
            inicio.elapsed().as_millis()
        ));
        Ok(())
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::memorias::{alta, NuevaMemoria};
    use crate::almacen::pruebas_comunes::{almacen_vacio, vector_de_semilla, Carpeta};
    use crate::almacen::PERFIL_POR_DEFECTO;
    use crate::config::Config;
    use crate::demonio::registro::Registro;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::channel;
    use std::time::Duration;

    fn memoria(trigger: &str, semilla: i64) -> NuevaMemoria {
        NuevaMemoria {
            trigger: trigger.into(),
            lesson: format!("Lección de {trigger}"),
            vector: vector_de_semilla(semilla, PERFIL_POR_DEFECTO.dimension),
            ..NuevaMemoria::default()
        }
    }

    /// Tantas huellas distintas como memorias se piden, en orden.
    fn huellas(n: i64) -> Vec<HuellaDeVivas> {
        let carpeta = Carpeta::nueva();
        let mut a = almacen_vacio(&carpeta);
        (1..=n)
            .map(|i| {
                a.escribir(|t| alta(t, &memoria(&format!("m{i}"), i)))
                    .unwrap();
                a.leer(HuellaDeVivas::de).unwrap()
            })
            .collect()
    }

    #[test]
    fn reteje_tras_una_revision_quieta_y_no_repite_sin_cambios() {
        let h = huellas(3);
        let mut s = Seguimiento::default();
        // Recién arrancado: la primera revisión solo mira.
        assert!(!s.toca(h[0]));
        assert!(s.toca(h[0]));
        s.tejido(h[0]);
        for _ in 0..REVISIONES_SIN_PAUSA * 2 {
            assert!(!s.toca(h[0]));
        }
        // Mientras sigan llegando cambios se espera; al parar, se reteje.
        assert!(!s.toca(h[1]));
        assert!(!s.toca(h[2]));
        assert!(s.toca(h[2]));
    }

    #[test]
    fn sin_una_pausa_reteje_al_llegar_al_tope() {
        let h = huellas(i64::from(REVISIONES_SIN_PAUSA) + 1);
        let mut s = Seguimiento::default();
        let tocas: Vec<bool> = h.iter().map(|x| s.toca(*x)).collect();
        let primera = tocas.iter().position(|t| *t);
        assert_eq!(primera, Some(REVISIONES_SIN_PAUSA as usize - 1));
    }

    #[test]
    fn tras_un_fallo_se_reintenta_con_una_revision_de_por_medio() {
        let h = huellas(1);
        let mut s = Seguimiento::default();
        assert!(!s.toca(h[0]));
        assert!(s.toca(h[0]));
        s.fallido();
        assert!(!s.toca(h[0]));
        assert!(s.toca(h[0]));
    }

    /// Base de demonio con `n` memorias del mismo vector: todas son vecinas entre sí.
    fn base_con_gemelas(carpeta: &Carpeta, n: i64) -> (BaseDelDemonio, Opciones) {
        let opciones = Opciones::nuevas(
            carpeta.fichero("m.db"),
            carpeta.ruta(),
            Config::desde_pares(Vec::<(String, String)>::new()),
        );
        let registro = Registro::nuevo(carpeta.fichero("daemon.log"), false);
        let base = BaseDelDemonio::abrir(&opciones, &registro).unwrap();
        for i in 1..=n {
            base.con(|a| a.escribir(|t| alta(t, &memoria(&format!("m{i}"), 7))))
                .unwrap();
        }
        (base, opciones)
    }

    /// El cálculo no retiene el almacén: otro hilo entra en él en cada nodo. Con el cerrojo tomado
    /// no entraría y vencería la espera.
    #[test]
    fn el_almacen_queda_libre_durante_el_calculo() {
        let carpeta = Carpeta::nueva();
        let (base, opciones) = base_con_gemelas(&carpeta, 3);
        let entradas = AtomicUsize::new(0);
        std::thread::scope(|s| {
            let resumen = parecido(&base, &opciones, &|| {
                let (tx, rx) = channel();
                let base = &base;
                s.spawn(move || {
                    let _ = tx.send(base.con(|a| a.leer(HuellaDeVivas::de)).is_ok());
                });
                let entro = rx.recv_timeout(Duration::from_secs(5)) == Ok(true);
                entradas.fetch_add(usize::from(entro), Ordering::SeqCst);
                entro
            })
            .unwrap()
            .expect("el almacén estaba retenido durante el cálculo");
            assert_eq!((resumen.nodos, resumen.aristas), (3, 3));
        });
        assert_eq!(entradas.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn interrumpido_no_escribe_nada() {
        let carpeta = Carpeta::nueva();
        let (base, opciones) = base_con_gemelas(&carpeta, 2);
        assert!(parecido(&base, &opciones, &|| false).unwrap().is_none());
        let resumen = parecido(&base, &opciones, &|| true).unwrap().unwrap();
        assert_eq!(resumen.aristas, 1);
    }
}
