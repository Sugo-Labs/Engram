//! Reparto del tiempo de una pasada de la vía GPU por tramos de trabajo (producto, cuantizar,
//! norma, atención, reunir, subida y bajada), para el banco de medidas (`examples/medida_gpu.rs`,
//! paso 17 de la especificación).
//!
//! Por qué tiempo de pared con espera tras cada lanzamiento y no eventos de la gráfica: el
//! controlador del motor no carga las funciones de eventos (§5.2) y para decidir qué optimizar
//! basta con saber qué tramo pesa; la espera añade unos microsegundos por lanzamiento, que el
//! banco declara. Medir no cambia ni un bit: la cola ya es una sola y en orden, la espera solo
//! quita el solape entre el anfitrión y la gráfica.
//!
//! Apagado (lo normal en producción) cuesta leer un atómico por lanzamiento: el cerrojo del reparto
//! solo se toma con la medida activa.

use crate::error::ErrorGpu;
use crate::inferencia::gpu::Contexto;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Tramo de trabajo de una pasada en la GPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tramo {
    /// Subida de la entrada, las tablas de parejas y la lista de filas CLS.
    Subida,
    /// Productos Q8_0 (q, k y v; salida de la atención; arriba con GELU; abajo).
    Producto,
    /// Cuantización de activaciones a Q8_0.
    Cuantizar,
    /// Suma del residuo y LayerNorm.
    Norma,
    /// Atención por parejas (con la exponencial en doble precisión).
    Atencion,
    /// Reunir las filas CLS en la última capa.
    Reunir,
    /// Bajada de las filas CLS.
    Bajada,
}

impl Tramo {
    /// Todos, en el orden en que se enseñan.
    pub const TODOS: [Tramo; 7] = [
        Tramo::Producto,
        Tramo::Cuantizar,
        Tramo::Norma,
        Tramo::Atencion,
        Tramo::Reunir,
        Tramo::Subida,
        Tramo::Bajada,
    ];

    /// Nombre para el informe.
    pub fn nombre(self) -> &'static str {
        match self {
            Tramo::Subida => "subida",
            Tramo::Producto => "producto",
            Tramo::Cuantizar => "cuantizar",
            Tramo::Norma => "norma",
            Tramo::Atencion => "atencion",
            Tramo::Reunir => "reunir",
            Tramo::Bajada => "bajada",
        }
    }
}

/// Tiempo y lanzamientos acumulados por tramo desde que se activó la medida.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Reparto {
    tiempos: [Duration; 7],
    veces: [u64; 7],
}

impl Reparto {
    /// Tiempo acumulado del tramo.
    pub fn tiempo(&self, tramo: Tramo) -> Duration {
        self.tiempos
            .get(tramo as usize)
            .copied()
            .unwrap_or_default()
    }

    /// Veces que se ejecutó el tramo.
    pub fn veces(&self, tramo: Tramo) -> u64 {
        self.veces.get(tramo as usize).copied().unwrap_or_default()
    }

    /// Suma de todos los tramos.
    pub fn total(&self) -> Duration {
        self.tiempos.iter().sum()
    }

    fn sumar(&mut self, tramo: Tramo, tiempo: Duration) {
        if let (Some(t), Some(v)) = (
            self.tiempos.get_mut(tramo as usize),
            self.veces.get_mut(tramo as usize),
        ) {
            *t += tiempo;
            *v += 1;
        }
    }
}

/// El cronómetro de una red en la GPU: apagado salvo que un banco lo active.
pub(super) struct Reloj {
    contexto: Arc<Contexto>,
    /// Espejo de «el reparto es `Some`»: el camino caliente (medida apagada) decide con esto sin
    /// tomar un cerrojo por lanzamiento. Solo lo escribe `activar`, después del reparto.
    activo: AtomicBool,
    reparto: Mutex<Option<Reparto>>,
}

impl Reloj {
    pub(super) fn nuevo(contexto: Arc<Contexto>) -> Reloj {
        Reloj {
            contexto,
            activo: AtomicBool::new(false),
            reparto: Mutex::new(None),
        }
    }

    /// Activa la medida con el reparto a cero, o la apaga.
    pub(super) fn activar(&self, activo: bool) {
        *self.reparto.lock().unwrap_or_else(PoisonError::into_inner) =
            activo.then(Reparto::default);
        self.activo.store(activo, Ordering::Release);
    }

    /// El reparto acumulado (`None` si la medida está apagada).
    pub(super) fn reparto(&self) -> Option<Reparto> {
        *self.reparto.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ejecuta `f`, un tramo de la pasada; con la medida activa espera a la gráfica y suma su
    /// tiempo al tramo.
    ///
    /// # Errors
    ///
    /// Los de `f` y, con la medida activa, los de la espera.
    pub(super) fn medir<T>(
        &self,
        tramo: Tramo,
        f: impl FnOnce() -> Result<T, ErrorGpu>,
    ) -> Result<T, ErrorGpu> {
        if !self.activo.load(Ordering::Acquire) {
            return f();
        }
        let inicio = Instant::now();
        let valor = f()?;
        self.contexto.sincronizar()?;
        let tiempo = inicio.elapsed();
        if let Some(r) = self
            .reparto
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
        {
            r.sumar(tramo, tiempo);
        }
        Ok(valor)
    }
}
