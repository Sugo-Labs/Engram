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

/// El PID como número de `kill`, o `None` si no puede ser un proceso. `pid_t` es `i32`: un número
/// mayor que `i32::MAX` desbordaría a negativo y `kill` lo leería como un grupo de procesos, y el
/// 0 también es un grupo. Ninguno de los dos es un proceso, así que nunca llegan a `kill`.
fn pid_de_kill(pid: u32) -> Option<i32> {
    i32::try_from(pid).ok().filter(|p| *p > 0)
}

/// Pregunta al sistema por `pid` sin enviarle nada. `None` si el sistema da un error distinto de
/// «no existe» y «sin permiso».
///
/// Un número que no puede ser un PID (0 o mayor que `i32::MAX`) es [`Presencia::Ausente`], igual
/// que uno libre: responde «no existe» sin consultar a `kill`, que lo leería como un grupo de
/// procesos. Responder `None` («no se pudo saber») hacía que quien pregunta por un PID inventado
/// no pudiera concluir que no hay nadie.
pub(super) fn presencia(pid: u32) -> Option<Presencia> {
    let Some(pid) = pid_de_kill(pid) else {
        return Some(Presencia::Ausente);
    };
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

/// Envía `senal` a `pid`. `false` si no se pudo (ya no existe, sin permiso). Mismo veto que
/// [`presencia`] (por [`pid_de_kill`]): una señal a un grupo mataría procesos que nadie pidió.
pub(super) fn senalar(pid: u32, senal: i32) -> bool {
    let Some(pid) = pid_de_kill(pid) else {
        return false;
    };
    // SAFETY: llamada sin punteros a un PID positivo concreto (nunca un grupo).
    unsafe { kill(pid, senal) == 0 }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// Los números que desbordarían a negativo o son 0 no llegan a `kill` (señalarían un grupo):
    /// se ven como ausentes y no se les envía nada.
    #[test]
    fn un_numero_que_no_puede_ser_un_pid_no_existe_y_no_se_senala() {
        for pid in [
            0,
            u32::try_from(i32::MAX).unwrap() + 1,
            u32::MAX - 7,
            u32::MAX,
        ] {
            assert_eq!(pid_de_kill(pid), None);
            assert_eq!(presencia(pid), Some(Presencia::Ausente));
            assert!(!senalar(pid, SIGTERM));
        }
        assert_eq!(pid_de_kill(1), Some(1));
        assert_eq!(presencia(std::process::id()), Some(Presencia::Propio));
    }
}
