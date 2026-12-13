//! `programarLimite`: la señal de «sesión cortada por el límite de uso» que llega con el evento
//! `toque-limite` de los hooks. Es la mitad del reloj que escribe (la otra, [`super`], entrega lo
//! vencido): deja UNA fila efímera de origen `limite` por sesión y la hora a la que despertarla.
//!
//! Reglas que conserva de Node, con su porqué:
//! - Dos interruptores (`ENGRAM_WAKE` apaga todo el mecanismo; `ENGRAM_WAKE_ON_LIMIT` solo esta
//!   vía), los dos de «encendido salvo `0`/`false`».
//! - Una reposición a más de 24 h no es un límite de uso (es otra cosa): se ignora.
//! - Cuota por sesión: como mucho 3 programaciones NUEVAS por ventana móvil de 24 h. Corta el
//!   bucle corte-despertar-corte que, sin tope, mantendría despierta a una sesión que el usuario
//!   dejó parada. Mover la hora de una señal ya viva no cuenta (no es una señal nueva).
//! - La hora de despertar es la reposición (o ahora, si ya pasó) más un margen, para no llegar
//!   antes de que el límite se haya repuesto de verdad.
//! - El trigger se embebe (como cualquier pendiente) para no dejar filas sin vector que `health` y
//!   `repair` tengan que tratar como excepción; el embebido va FUERA del cerrojo del almacén.
//!
//! Puerta pública: [`Reloj::programar_limite`], [`SenalDeLimite`], [`Programacion`], [`Ignorada`].

use super::{Reloj, HORIZONTE_LIMITE_MS};
use crate::almacen::pendientes::{fijar_limite, limite_de_sesion, FijarLimite};
use crate::config::Config;
use crate::formato::agenda::MARGEN_REPOSICION_MS;
use crate::herramientas::contexto::{Base, FuenteDeDocumento};
use crate::sincro::bloquear;

/// Ventana móvil de la cuota (24 h).
const VENTANA_CUOTA_MS: i64 = 24 * 60 * 60 * 1000;
/// Programaciones nuevas por sesión y ventana.
const MAX_PROGRAMACIONES: usize = 3;
/// Trigger de las señales de límite (el aviso real lo compone el render, no este texto).
const ACCION_LIMITE: &str = "Retomar el trabajo cortado por el límite de uso";

/// Qué se pide programar.
#[derive(Debug, Clone, Copy)]
pub struct SenalDeLimite<'a> {
    /// Sesión cortada por el límite.
    pub sesion: &'a str,
    /// Instante de reposición en ms epoch (ya extraído del transcript por el adaptador). Un valor
    /// que no es finito se ignora.
    pub reposicion_ms: f64,
    /// Proyecto de la sesión, para la entrega por proyecto si su oído no está.
    pub ambito: Option<&'a str>,
}

/// Por qué no se programó nada.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ignorada {
    /// `ENGRAM_WAKE` apagado.
    RelojApagado,
    /// `ENGRAM_WAKE_ON_LIMIT` apagado.
    LimiteApagado,
    /// Sesión vacía o reposición no finita.
    ParametrosInvalidos,
    /// Reposición a más de 24 h.
    ReposicionLejana,
    /// Tercera señal nueva de la sesión en la ventana.
    CuotaExcedida,
}

/// Resultado de programar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Programacion {
    /// Quedó una fila (nueva o movida); hay que rearmar el temporizador.
    Programada {
        /// Hora de despertar (ms epoch).
        due_at: i64,
    },
    /// No se hizo nada.
    Ignorada(Ignorada),
}

impl Reloj {
    /// Programa el despertar de una sesión cortada por el límite de uso.
    ///
    /// # Errors
    /// El mensaje del fallo del almacén o del embebedor (el hook lo traga: es un accesorio).
    pub fn programar_limite<B: Base>(
        &self,
        base: &B,
        config: &Config,
        documentos: &dyn FuenteDeDocumento,
        senal: &SenalDeLimite<'_>,
        ahora: i64,
    ) -> Result<Programacion, String> {
        if !config.booleano("ENGRAM_WAKE", true) {
            return Ok(Programacion::Ignorada(Ignorada::RelojApagado));
        }
        if !config.booleano("ENGRAM_WAKE_ON_LIMIT", true) {
            return Ok(Programacion::Ignorada(Ignorada::LimiteApagado));
        }
        if senal.sesion.is_empty() || !senal.reposicion_ms.is_finite() {
            return Ok(Programacion::Ignorada(Ignorada::ParametrosInvalidos));
        }
        if senal.reposicion_ms > (ahora + HORIZONTE_LIMITE_MS) as f64 {
            return Ok(Programacion::Ignorada(Ignorada::ReposicionLejana));
        }
        let es_nueva = base
            .con(|a| a.leer(|l| limite_de_sesion(l, senal.sesion)))
            .map_err(|e| e.mensaje_cliente())?
            .is_none();
        let mut recientes: Vec<i64> = bloquear(&self.programaciones)
            .get(senal.sesion)
            .map(|v| {
                v.iter()
                    .copied()
                    .filter(|t| ahora - t < VENTANA_CUOTA_MS)
                    .collect()
            })
            .unwrap_or_default();
        if es_nueva && recientes.len() >= MAX_PROGRAMACIONES {
            bloquear(&self.programaciones).insert(senal.sesion.to_string(), recientes);
            return Ok(Programacion::Ignorada(Ignorada::CuotaExcedida));
        }
        // La reposición ya está acotada por el horizonte; el redondeo hacia abajo de un instante
        // en ms no cambia el despertar (el margen lo absorbe).
        let due_at = (senal.reposicion_ms.max(ahora as f64) as i64) + MARGEN_REPOSICION_MS;
        // Fuera del cerrojo: embeber tarda y bloquearía las demás herramientas.
        let vector = if es_nueva {
            Some(
                documentos
                    .vector_de_documento(ACCION_LIMITE)
                    .map_err(|e| e.to_string())?,
            )
        } else {
            None
        };
        base.con(|a| {
            a.escribir(|t| {
                fijar_limite(
                    t,
                    &FijarLimite {
                        sesion: senal.sesion,
                        due_at,
                        project_scope: senal.ambito,
                        accion: ACCION_LIMITE,
                        detalle: None,
                    },
                    vector.as_deref(),
                )
            })
        })
        .map_err(|e| e.mensaje_cliente())?;
        if es_nueva {
            recientes.push(ahora);
        }
        bloquear(&self.programaciones).insert(senal.sesion.to_string(), recientes);
        Ok(Programacion::Programada { due_at })
    }
}
