//! Identidad de un proceso y la pregunta «¿sigue vivo?»: dueño ÚNICO de las dos.
//!
//! Un PID solo no identifica a un proceso: el sistema lo reutiliza en cuanto el proceso muere. La
//! identidad es el PID más su instante de arranque ([`Proceso`]); quien vigila o termina procesos
//! la captura una vez y desde entonces pregunta por ESE proceso, no por el número. Así un PID
//! reutilizado se ve como «el vigilado murió» y nunca se termina a un desconocido.
//!
//! El instante es opaco y propio de cada sistema: en Windows el tiempo de creación (centenas de ns
//! desde 1601), en Linux el `starttime` de `/proc/<pid>/stat` (tics desde el arranque); en macOS no
//! hay forma barata sin dependencias y va vacío (vale solo el PID). Solo se compara con otro
//! instante sacado del mismo sistema.

#[cfg(unix)]
use super::sistema_unix::{presencia, Presencia};
#[cfg(windows)]
use super::sistema_windows::{abrir, Apertura, Uso};

/// ¿Son `a` y `b` el instante de arranque del mismo proceso? Todas las fuentes de un sistema son la
/// misma (en Windows `GetProcessTimes`, también la del listado; en Linux `/proc`), así que coincide
/// exacto. Una fuente con otra precisión (como lo era WMI) obligaría a volver a admitir margen.
#[cfg(any(windows, target_os = "linux", test))]
fn mismo_instante(a: u64, b: u64) -> bool {
    a == b
}

/// Un proceso concreto: su PID y, si el sistema lo da, su instante de arranque.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Proceso {
    /// Número del proceso.
    pub pid: u32,
    /// Instante de arranque (opaco, del sistema); `None` si no se conoce.
    pub arranque: Option<u64>,
}

// Solo donde hay instante de arranque que comparar (en macOS va siempre vacío).
#[cfg(any(windows, target_os = "linux", test))]
impl Proceso {
    /// ¿Es `actual` (el instante de quien tiene ahora este PID) el de este proceso? Sin uno de los
    /// dos no se puede descartar, y se da por bueno: solo queda la comprobación por PID.
    pub(super) fn coincide(&self, actual: Option<u64>) -> bool {
        match (self.arranque, actual) {
            (Some(a), Some(b)) => mismo_instante(a, b),
            _ => true,
        }
    }
}

/// El proceso que tiene ahora el PID `pid`, con su instante de arranque si el sistema lo da.
/// `None` si no existe.
pub fn identificar(pid: u32) -> Option<Proceso> {
    #[cfg(windows)]
    {
        match abrir(pid, Uso::Vigilar) {
            Apertura::Abierto(m) => match m.terminado() {
                Some(true) => None,
                _ => Some(Proceso {
                    pid,
                    arranque: m.creacion(),
                }),
            },
            Apertura::NoExiste => None,
            Apertura::SinPermiso | Apertura::Fallo => Some(Proceso {
                pid,
                arranque: None,
            }),
        }
    }
    #[cfg(target_os = "linux")]
    {
        match leer_stat(pid) {
            Some(st) if !st.muerto() => Some(Proceso {
                pid,
                arranque: Some(st.arranque),
            }),
            Some(_) => None,
            // Sin `/proc` legible se queda en lo que diga `kill`.
            None => (presencia(pid)? != Presencia::Ausente).then_some(Proceso {
                pid,
                arranque: None,
            }),
        }
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        (presencia(pid)? != Presencia::Ausente).then_some(Proceso {
            pid,
            arranque: None,
        })
    }
}

/// ¿Sigue vivo ESE proceso (mismo PID y mismo arranque)? `None` si no se pudo saber. Un PID que ya
/// tiene otro proceso cuenta como muerto; un proceso de otro usuario, como vivo (existe).
pub(super) fn vive(p: Proceso) -> Option<bool> {
    #[cfg(windows)]
    {
        match abrir(p.pid, Uso::Vigilar) {
            Apertura::Abierto(m) => m.terminado().map(|t| !t && p.coincide(m.creacion())),
            Apertura::NoExiste => Some(false),
            // Existe, pero no se puede abrir ni comprobar su arranque: queda el PID.
            Apertura::SinPermiso => Some(true),
            Apertura::Fallo => None,
        }
    }
    #[cfg(unix)]
    {
        match presencia(p.pid)? {
            Presencia::Ausente => Some(false),
            Presencia::Propio | Presencia::Ajeno => Some(vive_segun_proc(p)),
        }
    }
}

/// Con el PID presente, lo que añade `/proc`: un zombi o un arranque distinto es un proceso muerto.
#[cfg(target_os = "linux")]
fn vive_segun_proc(p: Proceso) -> bool {
    match leer_stat(p.pid) {
        Some(st) => !st.muerto() && p.coincide(Some(st.arranque)),
        // Murió entre las dos consultas, o no hay `/proc`: vale lo que dijo `kill`.
        None => true,
    }
}

/// Sin `/proc` (macOS y otros POSIX) vale lo que dijo `kill`.
#[cfg(all(unix, not(target_os = "linux")))]
fn vive_segun_proc(_p: Proceso) -> bool {
    true
}

/// ¿Sigue vivo el proceso `pid`? `None` si no se pudo saber. Se pregunta al sistema directamente
/// (antes se lanzaba `tasklist` o `kill -0`: un proceso por pregunta).
///
/// En POSIX un proceso vivo de OTRO usuario cuenta como terminado: quien pregunta aquí pregunta por
/// un demonio propio, y un PID que ahora es de otro usuario ya no es el suyo (la semántica de
/// siempre de `kill -0`). En Windows cuenta como vivo, como con `tasklist`.
///
/// En Linux, además, un proceso zombi (`Z`) o muerto (`X`) cuenta como TERMINADO: `kill` tiene
/// éxito con un zombi (su entrada sigue en la tabla hasta que alguien le hace `wait`) y un demonio
/// desacoplado cuyo padre ya no está lo deja zombi cuando el proceso 1 no recoge huérfanos (visto en
/// contenedores de CI); sin esto, quien espera su fin agotaba el tope. En macOS no hace falta: el
/// sistema recoge a los huérfanos.
pub fn sigue_vivo(pid: u32) -> Option<bool> {
    sigue_vivo_proceso(Proceso {
        pid,
        arranque: None,
    })
}

/// Como [`sigue_vivo`], pero preguntando por ESE proceso: un PID que ya tiene otro arranque cuenta
/// como terminado. Sin instante de arranque (macOS) solo vale el PID.
pub fn sigue_vivo_proceso(p: Proceso) -> Option<bool> {
    #[cfg(unix)]
    if presencia(p.pid)? == Presencia::Ajeno {
        return Some(false);
    }
    vive(p)
}

/// Lo que se usa de `/proc/<pid>/stat`.
#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Stat {
    /// Letra de estado (`R`, `S`, `Z`, `X`...).
    pub estado: char,
    /// PID del padre.
    pub padre: u32,
    /// Instante de arranque en tics desde el arranque del sistema.
    pub arranque: u64,
}

#[cfg(any(target_os = "linux", test))]
impl Stat {
    /// Zombi (`Z`) o muerto (`X`): ya no es un proceso vivo aunque siga en la tabla.
    pub(super) fn muerto(&self) -> bool {
        matches!(self.estado, 'Z' | 'X')
    }
}

/// Analiza un `/proc/<pid>/stat`. El nombre del proceso va entre paréntesis y puede llevar espacios
/// y paréntesis, así que los campos se cuentan desde el ÚLTIMO `)`: tras él van el estado (campo 3
/// de `proc(5)`), el padre (4) y, en la posición 22, el instante de arranque.
#[cfg(any(target_os = "linux", test))]
pub(super) fn analizar_stat(texto: &str) -> Option<Stat> {
    let resto = texto.get(texto.rfind(')')? + 1..)?;
    let campos: Vec<&str> = resto.split_whitespace().collect();
    Some(Stat {
        estado: campos.first()?.chars().next()?,
        padre: campos.get(1)?.parse().ok()?,
        arranque: campos.get(19)?.parse().ok()?,
    })
}

/// `/proc/<pid>/stat` ya analizado; `None` si no existe o no se entiende.
#[cfg(target_os = "linux")]
pub(super) fn leer_stat(pid: u32) -> Option<Stat> {
    analizar_stat(&std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;
    use std::process::{Command, Stdio};

    /// Línea real de `proc(5)` con 22 campos o más: el arranque es el campo 22.
    const STAT: &str = "42 (engram) S 7 42 42 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 123456 1 2";

    #[test]
    fn el_stat_se_lee_tras_el_ultimo_parentesis() {
        let st = analizar_stat(STAT).unwrap();
        assert_eq!((st.estado, st.padre, st.arranque), ('S', 7, 123456));
        let raro = STAT.replace("(engram)", "(a b) ) (c)");
        assert_eq!(analizar_stat(&raro), Some(st));
        assert!(analizar_stat(&STAT.replace(" S ", " Z ")).unwrap().muerto());
        assert!(analizar_stat(&STAT.replace(" S ", " X ")).unwrap().muerto());
        assert_eq!(analizar_stat("42 (sin cierre"), None);
        assert_eq!(analizar_stat("42 (corto) S 1 2"), None);
    }

    #[test]
    fn la_identidad_descarta_un_arranque_distinto_y_admite_uno_desconocido() {
        let p = Proceso {
            pid: 5,
            arranque: Some(1_000_000),
        };
        assert!(p.coincide(Some(1_000_000)));
        assert!(!p.coincide(Some(9_000_000)));
        assert!(p.coincide(None));
        assert!(Proceso {
            pid: 5,
            arranque: None
        }
        .coincide(Some(3)));
    }

    /// Este proceso vive; un hijo ya recogido, no; y su identidad tampoco vive.
    #[test]
    fn sigue_vivo_distingue_un_proceso_vivo_de_uno_terminado() {
        assert_eq!(sigue_vivo(std::process::id()), Some(true));
        let yo = identificar(std::process::id()).unwrap();
        assert_eq!(vive(yo), Some(true));
        let c = Carpeta::nueva();
        let mut hijo = Command::new(std::env::current_exe().unwrap())
            .args(["--list"])
            .current_dir(c.ruta())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let pid = hijo.id();
        let identidad = identificar(pid);
        hijo.wait().unwrap();
        assert_eq!(sigue_vivo(pid), Some(false));
        if let Some(p) = identidad {
            assert_eq!(vive(p), Some(false));
        }
    }

    /// Un PID que ahora tiene otro arranque es otro proceso: el vigilado ya no vive.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn un_arranque_distinto_cuenta_como_muerto() {
        let mut yo = identificar(std::process::id()).unwrap();
        let real = yo.arranque.unwrap();
        yo.arranque = Some(real.wrapping_add(50_000_000));
        assert_eq!(vive(yo), Some(false));
    }

    /// Un hijo que terminó y no se ha recogido es zombi: no vive. Tras recogerlo, tampoco.
    #[cfg(target_os = "linux")]
    #[test]
    fn un_zombi_no_cuenta_como_vivo() {
        use std::time::{Duration, Instant};
        let mut hijo = Command::new("true").spawn().unwrap();
        let pid = hijo.id();
        // Sin `wait`: el hijo queda zombi en cuanto termina; se espera ese instante con tope.
        let inicio = Instant::now();
        let mut vivo = sigue_vivo(pid);
        while vivo == Some(true) && inicio.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(10));
            vivo = sigue_vivo(pid);
        }
        let zombi = leer_stat(pid).is_some_and(|s| s.muerto());
        hijo.wait().unwrap();
        assert!(zombi, "el hijo sin recoger debía verse como zombi");
        assert_eq!(vivo, Some(false));
        assert_eq!(sigue_vivo(pid), Some(false));
    }
}
