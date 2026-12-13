//! Precalentamiento de los modelos al arrancar el demonio (porte del final de `bin/engramd.js`).
//!
//! Qué hace, en el orden de Node: con `ENGRAM_WARMUP` carga el embebedor; DESPUÉS (para no competir
//! por el procesador en el arranque), con `ENGRAM_RERANKER`, el reranker, haya ido bien o mal lo
//! primero. Cada fallo deja una línea «no crítico» en el registro y nada más: la petición que
//! necesite el modelo lo reintentará (la carga única no memoriza fallos). Las líneas son las de
//! Node.
//!
//! Novedad frente a Node (D-570): antes de precargar el reranker se baja su GGUF si falta (Node lo
//! bajaba dentro del primer recall; aquí ese recall no espera y degrada al orden denso). Va en
//! este hilo, y no en uno nuevo, porque ya es el hilo de vida corta de «preparar los modelos».
//!
//! Novedad frente a Node (D-108): si la política G-1 sabe sin el modelo que el reranker no
//! reordenará nunca (procesador sin GPU y `ENGRAM_RERANK_CPU_MS=0`), no se carga: serían 650 MB
//! para nada. Lo decide el dueño (`ProveedorReranker::precalentar`), no este módulo.
//!
//! HILO (uno, de papel fijo y vida corta): dueño, [`Precalentamiento`]; no lee ni escribe colas (no
//! hay nada que repartir: dos cargas seguidas); se le ordena parar con una bandera que mira entre
//! carga y carga (una carga en curso no se puede interrumpir); el apagado lo espera con tope y, si
//! sigue cargando, lo abandona y sigue cerrando. Un pánico en una carga se captura en la cima del hilo
//! y se registra con su causa; la carga única deja su ranura vacía y la siguiente petición la
//! reintenta: no se pierde nada más.
//!
//! Puerta pública (del módulo padre): `Precalentamiento`.

use super::{bajar_reranker_ausente, Modelos};
use crate::demonio::estado::Estado;
use crate::panico;
use crate::plazos::limite_tras;
use crate::red::http::Opciones as OpcionesRed;
use crate::sincro::bloquear;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Cada cuánto mira el apagado si el hilo terminó.
const SONDEO: Duration = Duration::from_millis(5);

/// El hilo del precalentamiento y su orden de parar.
#[derive(Default)]
pub(super) struct Precalentamiento {
    parar: Arc<AtomicBool>,
    hilo: Mutex<Option<JoinHandle<()>>>,
}

impl Precalentamiento {
    /// Lanza el hilo si la configuración pide precargar algo; si no, no hace nada.
    pub(super) fn lanzar(&self, modelos: &Modelos, estado: &Arc<Estado>) {
        if !modelos.precargar_embebedor && !modelos.precargar_reranker {
            return;
        }
        let embebedor = modelos
            .precargar_embebedor
            .then(|| Arc::clone(&modelos.embebedor));
        let reranker = modelos
            .precargar_reranker
            .then(|| Arc::clone(&modelos.reranker));
        let presupuesto = modelos.presupuesto;
        let config = modelos.config.clone();
        let raiz = modelos.raiz.clone();
        let parar = Arc::clone(&self.parar);
        let demonio = Arc::downgrade(estado);
        let lanzado = std::thread::Builder::new()
            .name("engram-demonio-precalentamiento".to_string())
            .spawn(move || {
                let log = |linea: &str| {
                    if let Some(e) = demonio.upgrade() {
                        e.log(linea);
                    }
                };
                // Auditoría 09/12, M1-02: la cima del hilo captura (rust.md B.6) y deja la causa en
                // el registro; sin ello un pánico en la carga del embebedor mataba el hilo y el
                // reranker ni se bajaba ni se precargaba, con solo la línea genérica del gancho.
                let resultado = panico::capturar(|| {
                    if let Some(p) = embebedor {
                        match p.obtener() {
                            Ok(_) => log("[engramd] embebedor precargado (ENGRAM_WARMUP)"),
                            Err(e) => log(&format!("[engramd] warmup falló (no crítico): {e}")),
                        }
                    }
                    if parar.load(Ordering::SeqCst) {
                        return;
                    }
                    if let Some(p) = reranker {
                        // Antes de cargar: si el GGUF falta se baja aquí, en segundo plano (D-570).
                        bajar_reranker_ausente(&p, presupuesto, &config, &raiz, &OpcionesRed::default(), &log);
                        if parar.load(Ordering::SeqCst) {
                            return;
                        }
                        match p.precalentar(presupuesto) {
                            Ok(true) => log("[engramd] reranker precargado (ENGRAM_RERANKER)"),
                            Ok(false) => log(
                                "[engramd] reranker sin precargar: con ENGRAM_RERANK_CPU_MS=0 y sin GPU no reordena nunca (se cargaría para nada)",
                            ),
                            Err(e) => log(&format!(
                                "[engramd] warmup del reranker falló (no crítico): {e}"
                            )),
                        }
                    }
                });
                if let Err(causa) = resultado {
                    log(&format!("[engramd] warmup falló (no crítico): pánico: {causa}"));
                }
            });
        match lanzado {
            Ok(h) => *bloquear(&self.hilo) = Some(h),
            // Sin hilo no hay precalentamiento: la carga será perezosa, como sin la variable.
            Err(e) => estado.log(&format!(
                "[engramd] warmup falló (no crítico): no se pudo crear su hilo: {e}"
            )),
        }
    }

    /// Ordena parar y espera al hilo como mucho `tope`; si sigue cargando, lo abandona con un
    /// aviso (el proceso termina igual y, dentro de un proceso que sigue, la carga acaba sola).
    pub(super) fn detener(&self, estado: &Estado, tope: Duration) {
        self.parar.store(true, Ordering::SeqCst);
        let Some(hilo) = bloquear(&self.hilo).take() else {
            return;
        };
        let limite = limite_tras(Instant::now(), tope);
        while !hilo.is_finished() && Instant::now() < limite {
            std::thread::sleep(SONDEO);
        }
        if hilo.is_finished() {
            // El cuerpo del hilo captura sus pánicos: un `join` fallido sería un fallo del propio
            // sistema, y el cierre sigue igual.
            if hilo.join().is_err() {
                estado.log("[engramd] aviso: el hilo del precalentamiento terminó con error");
            }
        } else {
            estado.log(
                "[engramd] aviso: el precalentamiento de los modelos sigue cargando; se cierra igualmente",
            );
        }
    }
}
