//! Contadores del freno y las guardas (rust.md B.4: nada falla en silencio).
//!
//! Dos, y los dos viven en el proceso que SIRVE las guardas, o sea el demonio: es el mismo
//! mecanismo que ya usan el resto de contadores internos (`salud::motor`), que los enseña en
//! `engram verificar` solo cuando dejan de ser cero. Un hook es un proceso que muere en cada llamada,
//! así que un contador suyo no se vería nunca.
//!
//! En las pruebas de este crate el almacén de cuentas es POR HILO y no del proceso: todas corren en
//! el mismo proceso y en paralelo, y las que comparan el informe de `health` con el de Node exigen
//! contadores a cero, que un fallo provocado a propósito en otra prueba rompería. Cada prueba corre
//! en su hilo, así que ve solo lo que ella misma cuenta. Fuera de las pruebas (y en las de
//! integración, que usan el crate compilado normal) son atómicos del proceso.
//!
//! Puerta pública: [`fallos_internos`], [`denegaciones`] y, para el dueño de las guardas,
//! [`contar_fallo`] y [`contar_denegacion`].

#[cfg(not(test))]
use std::sync::atomic::{AtomicU64, Ordering};

/// Veces que una guarda dejó pasar la herramienta por un error propio (base ilegible, límite de
/// pasos de un patrón, entrada malformada).
#[cfg(not(test))]
static FALLOS_INTERNOS: AtomicU64 = AtomicU64::new(0);
/// Veces que una guarda denegó una herramienta.
#[cfg(not(test))]
static DENEGACIONES: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
thread_local! {
    static FALLOS_INTERNOS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static DENEGACIONES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Fallos internos de las guardas desde que arrancó el proceso.
pub fn fallos_internos() -> u64 {
    #[cfg(not(test))]
    return FALLOS_INTERNOS.load(Ordering::Relaxed);
    #[cfg(test)]
    return FALLOS_INTERNOS.with(std::cell::Cell::get);
}

/// Denegaciones de las guardas (freno y guarda de turno) desde que arrancó el proceso.
pub fn denegaciones() -> u64 {
    #[cfg(not(test))]
    return DENEGACIONES.load(Ordering::Relaxed);
    #[cfg(test)]
    return DENEGACIONES.with(std::cell::Cell::get);
}

/// Anota un fallo interno. Saturante: un contador que da la vuelta mentiría.
pub(super) fn contar_fallo() {
    #[cfg(not(test))]
    sumar(&FALLOS_INTERNOS);
    #[cfg(test)]
    FALLOS_INTERNOS.with(|c| c.set(c.get().saturating_add(1)));
}

/// Anota una denegación.
pub(super) fn contar_denegacion() {
    #[cfg(not(test))]
    sumar(&DENEGACIONES);
    #[cfg(test)]
    DENEGACIONES.with(|c| c.set(c.get().saturating_add(1)));
}

#[cfg(not(test))]
fn sumar(contador: &AtomicU64) {
    // `try_update` con `checked_add`: al llegar al tope se queda ahí en vez de dar la vuelta.
    let _ = contador.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1));
}
