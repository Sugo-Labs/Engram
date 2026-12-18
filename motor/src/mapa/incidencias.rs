//! Contadores visibles del mapa (reglas B.4: nada falla en silencio).
//!
//! Único dueño de lo que el mapa descarta o corrige por el camino y de su forma en la respuesta de
//! `admin.grafo`. Son totales del PROCESO (acumulados desde que arrancó el demonio), como
//! `incidencias_del_panel`: la respuesta es una foto, y quien quiera el ritmo compara dos fotos.
//! `Relaxed` basta: son contadores independientes que nadie usa para sincronizar.
//!
//! Puerta pública: [`incidencias`] y [`Incidencias`].

use std::sync::atomic::{AtomicU64, Ordering};

use crate::json::{objeto, Valor};

/// Valores guardados en `mapa_posiciones` que no pasaron la validación (corruptos, de otra versión
/// o demasiado grandes) y obligaron a colocar en frío.
static POSICIONES_DESCARTADAS: AtomicU64 = AtomicU64::new(0);
/// Guardados de posiciones que fallaron: el mapa se sirvió igual, pero se recolocará en la
/// petición siguiente.
static GUARDADOS_FALLIDOS: AtomicU64 = AtomicU64::new(0);
/// Nodos cuya posición dejó de ser finita durante la colocación y volvieron a su partida.
static NODOS_REINICIADOS: AtomicU64 = AtomicU64::new(0);
/// Rutas de carpeta que `encender` no atendió (tope de carpetas, de largo o no absolutas).
static RUTAS_IGNORADAS: AtomicU64 = AtomicU64::new(0);
/// Carpetas cuyo listado se cortó en el tope de entradas: pueden quedar subproyectos sin encender.
static LISTADOS_TRUNCADOS: AtomicU64 = AtomicU64::new(0);

/// Foto de los contadores del mapa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Incidencias {
    /// Valores guardados descartados por no validar.
    pub posiciones_descartadas: u64,
    /// Guardados de posiciones que fallaron.
    pub guardados_fallidos: u64,
    /// Nodos reiniciados por la colocación al dejar de ser finitos.
    pub nodos_reiniciados: u64,
    /// Rutas de carpeta ignoradas.
    pub rutas_ignoradas: u64,
    /// Listados de carpeta truncados.
    pub listados_truncados: u64,
}

impl Incidencias {
    /// La foto como objeto JSON, con las claves en el orden de los campos.
    pub fn a_json(&self) -> Valor {
        let n = |x: u64| Valor::Numero(x as f64);
        objeto([
            ("posiciones_descartadas", n(self.posiciones_descartadas)),
            ("guardados_fallidos", n(self.guardados_fallidos)),
            ("nodos_reiniciados", n(self.nodos_reiniciados)),
            ("rutas_ignoradas", n(self.rutas_ignoradas)),
            ("listados_truncados", n(self.listados_truncados)),
        ])
    }
}

/// Los contadores del mapa acumulados en este proceso.
pub fn incidencias() -> Incidencias {
    Incidencias {
        posiciones_descartadas: POSICIONES_DESCARTADAS.load(Ordering::Relaxed),
        guardados_fallidos: GUARDADOS_FALLIDOS.load(Ordering::Relaxed),
        nodos_reiniciados: NODOS_REINICIADOS.load(Ordering::Relaxed),
        rutas_ignoradas: RUTAS_IGNORADAS.load(Ordering::Relaxed),
        listados_truncados: LISTADOS_TRUNCADOS.load(Ordering::Relaxed),
    }
}

/// Suma `n` a un contador sin desbordar (un contador que se satura sigue diciendo «muchos»).
fn sumar(contador: &AtomicU64, n: usize) {
    let n = u64::try_from(n).unwrap_or(u64::MAX);
    // `try_update` con suma saturada: `fetch_add` daría la vuelta a cero y ocultaría la cifra.
    let _ = contador.try_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
        Some(v.saturating_add(n))
    });
}

/// Cuenta un valor guardado descartado.
pub(super) fn contar_posiciones_descartadas() {
    sumar(&POSICIONES_DESCARTADAS, 1);
}

/// Cuenta un guardado fallido.
pub(super) fn contar_guardado_fallido() {
    sumar(&GUARDADOS_FALLIDOS, 1);
}

/// Cuenta nodos reiniciados por la colocación.
pub(super) fn contar_nodos_reiniciados(n: usize) {
    sumar(&NODOS_REINICIADOS, n);
}

/// Cuenta rutas de carpeta ignoradas.
pub(super) fn contar_rutas_ignoradas(n: usize) {
    sumar(&RUTAS_IGNORADAS, n);
}

/// Cuenta listados de carpeta truncados.
pub(super) fn contar_listados_truncados(n: usize) {
    sumar(&LISTADOS_TRUNCADOS, n);
}
