//! El dispositivo de un [`super::Reranker`]: qué se eligió al cargar, por qué, y qué ha pasado
//! después (caídas al procesador a mitad de un recall y avería del proceso, G-7).
//!
//! No decide nada por su cuenta: la elección es de `dispositivo::elegir_con` al cargar y de
//! `Eleccion::vigente` en cada puntuación (el único dueño de «GPU o procesador»); aquí se guarda
//! el resultado, se sube la red si toca y se cuenta lo que falla, para que nada falle en silencio.
//!
//! Puerta (del módulo `reranker`): [`Dispositivo`].

use super::red::{Bert, Via};
use super::red_gpu::RedGpu;
use crate::error::ErrorGpu;
use crate::inferencia::dispositivo::{
    elegir_con, estado, Eleccion, EstadoDispositivo, Plataforma, Preferencia, Variante,
};
use crate::inferencia::gpu::{averiada, marcar_averiada, sondear};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

/// Estado del dispositivo de un reranker cargado.
pub(super) struct Dispositivo {
    preferencia: Preferencia,
    /// La elección al cargar, ya con el fallo de la subida si lo hubo.
    eleccion: Eleccion,
    /// Nombre de la gráfica en uso (del sondeo), para el estado.
    nombre: Option<String>,
    caidas: AtomicU64,
    ultima_caida: Mutex<Option<String>>,
}

impl Dispositivo {
    /// Elige con `preferencia` (sondeando la gráfica solo si la decisión depende de ella) y, si
    /// sale GPU, sube las capas de `bert` con `subir` y se las entrega. Si la subida falla, el
    /// reranker se queda en el procesador con el motivo en el estado (y la GPU averiada en el
    /// proceso si el error es pegajoso): cargar no falla por la GPU.
    pub(super) fn preparar(
        bert: &mut Bert,
        preferencia: Preferencia,
        subir: impl FnOnce(&Bert, i32, Variante) -> Result<RedGpu, ErrorGpu>,
    ) -> Dispositivo {
        let mut sondeo = None;
        let averia = averiada();
        let eleccion = elegir_con(
            &preferencia,
            Plataforma::actual(),
            averia.as_deref(),
            || {
                let s = sondear();
                sondeo = Some(s.clone());
                s
            },
        );
        let (eleccion, nombre) = match eleccion {
            Eleccion::Gpu { indice, variante } => match subir(bert, indice, variante) {
                Ok(red) => {
                    bert.usar_gpu(red);
                    let nombre = sondeo
                        .and_then(|s| s.dispositivos.into_iter().find(|d| d.indice == indice))
                        .map(|d| d.nombre);
                    (Eleccion::Gpu { indice, variante }, nombre)
                }
                Err(e) => {
                    if e.pegajoso() {
                        marcar_averiada(&e.to_string());
                    }
                    let motivo = format!("la GPU no se pudo preparar: {e}");
                    (Eleccion::Procesador { motivo }, None)
                }
            },
            otra => (otra, None),
        };
        Dispositivo {
            preferencia,
            eleccion,
            nombre,
            caidas: AtomicU64::new(0),
            ultima_caida: Mutex::new(None),
        }
    }

    /// La elección que vale ahora (la de la carga, o el procesador si la GPU se averió después).
    fn vigente(&self) -> Eleccion {
        self.eleccion.vigente(averiada().as_deref())
    }

    /// Vía de la próxima puntuación.
    pub(super) fn via(&self) -> Via {
        match self.vigente() {
            Eleccion::Gpu { .. } => Via::Gpu,
            Eleccion::Procesador { .. } => Via::Procesador,
        }
    }

    /// Anota un lote que falló en la GPU y se repite en el procesador, y marca la GPU averiada
    /// en el proceso si el error es pegajoso (G-7): desde ahí [`Dispositivo::via`] da procesador.
    pub(super) fn caida(&self, e: &ErrorGpu) {
        self.caidas.fetch_add(1, Ordering::Relaxed);
        // Un candado envenenado no deja estado a medias: guarda un `Option<String>`.
        *self
            .ultima_caida
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(e.to_string());
        if e.pegajoso() {
            marcar_averiada(&e.to_string());
        }
    }

    /// Estado del dispositivo del reranker cargado: lo consume `ProveedorReranker::obtener` para
    /// la línea de carga; `doctor` calcula el suyo desde la preferencia y no pasa por aquí.
    pub(super) fn estado(&self) -> EstadoDispositivo {
        let vigente = self.vigente();
        let nombre = match vigente {
            Eleccion::Gpu { .. } => self.nombre.as_deref(),
            Eleccion::Procesador { .. } => None,
        };
        let mut e = estado(&self.preferencia, &vigente, nombre);
        e.caidas = self.caidas.load(Ordering::Relaxed);
        e.ultima_caida = self
            .ultima_caida
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        e
    }
}
