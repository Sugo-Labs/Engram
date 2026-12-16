//! Frontera con POSIX de las utilidades de proceso: `kill(2)` para preguntar si un PID existe y para
//! enviarle una señal. FFI directa a la biblioteca C del sistema (que `std` ya enlaza), sin crates.
//!
//! Por qué una llamada nativa y no la orden `kill`: la vigilancia de los ancestros del oído pregunta
//! cada segundo durante horas, y lanzar un proceso por pregunta sería un gasto absurdo.

#![expect(
    unsafe_code,
    reason = "frontera con el sistema operativo: kill(2) de la biblioteca C"
)]

/// Sin permiso (otro usuario).
const EPERM: i32 = 1;
/// No existe ese proceso.
const ESRCH: i32 = 3;
/// Petición de terminar (se puede atender con limpieza).
pub(super) const SIGTERM: i32 = 15;
/// Terminación forzosa.
pub(super) const SIGKILL: i32 = 9;

extern "C" {
    fn kill(pid: i32, senal: i32) -> i32;
}

/// Qué sabe `kill(pid, 0)` de un PID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Presencia {
    /// Existe y es de este usuario (también un zombi: sigue en la tabla).
    Propio,
    /// Existe, pero es de otro usuario.
    Ajeno,
    /// No existe.
    Ausente,
}

/// Pregunta al sistema por `pid` sin enviarle nada. `None` si el PID no cabe o el sistema da otro
/// error. Un PID 0 o negativo no se consulta jamás: `kill` los interpreta como grupos de procesos.
pub(super) fn presencia(pid: u32) -> Option<Presencia> {
    let pid = i32::try_from(pid).ok().filter(|p| *p > 0)?;
    // SAFETY: llamada sin punteros; la señal 0 solo comprueba existencia y permisos.
    if unsafe { kill(pid, 0) } == 0 {
        return Some(Presencia::Propio);
    }
    match std::io::Error::last_os_error().raw_os_error() {
        Some(ESRCH) => Some(Presencia::Ausente),
        Some(EPERM) => Some(Presencia::Ajeno),
        _ => None,
    }
}

/// Envía `senal` a `pid`. `false` si no se pudo (ya no existe, sin permiso). Mismo veto de PID 0
/// o negativo que [`presencia`]: una señal a un grupo mataría procesos que nadie pidió.
pub(super) fn senalar(pid: u32, senal: i32) -> bool {
    let Some(pid) = i32::try_from(pid).ok().filter(|p| *p > 0) else {
        return false;
    };
    // SAFETY: llamada sin punteros a un PID positivo concreto (nunca un grupo).
    unsafe { kill(pid, senal) == 0 }
}
