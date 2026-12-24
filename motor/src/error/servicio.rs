//! Errores de `engram servicio` y de la entrada de arranque heredada.
//!
//! Familia propia: la consola imprime su texto tal cual, así que se mantiene aparte del resto.

use std::fmt;

/// Fallo de una orden del servicio (`engram servicio`) o al quitar la entrada de arranque.
///
/// La consola imprime su texto tal cual tras `✗ <orden> falló:`. Guarda texto y no `io::Error` para
/// poder compararse en pruebas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorServicio {
    /// El sistema operativo no es Windows, macOS ni Linux.
    PlataformaNoSoportada {
        /// Nombre del sistema como lo da `std::env::consts::OS`.
        plataforma: String,
    },
    /// No se pudo deducir la raíz de instalación (de ella cuelgan los registros y el demonio).
    SinRaiz(String),
    /// No hay directorio personal (`HOME`) del que cuelgue la unidad o el agente.
    SinDirectorioPersonal,
    /// `launchctl` pide un UID de Unix y el proceso no tiene (Windows).
    SinUid,
    /// `systemctl` no existe: el sistema no usa systemd.
    SinSystemd,
    /// `systemctl --user` no puede hablar con el bus de usuario (habitual en WSL sin systemd).
    SinBusDeUsuario,
    /// No se pudo escribir un fichero o crear su carpeta.
    Escritura {
        /// Ruta afectada.
        ruta: String,
        /// Causa, en texto.
        detalle: String,
    },
    /// Un programa del sistema (`reg`, `systemctl`) terminó con error.
    Comando {
        /// Orden tal como se pinta (`reg add`, `systemctl --user enable --now`).
        orden: String,
        /// Código de salida; `None` si no terminó con código (señal, tiempo agotado).
        codigo: Option<i32>,
        /// Su stderr o, si estaba vacío, su stdout.
        detalle: String,
    },
    /// Una ruta de la instalación no es texto UTF-8 válido: no se puede comparar con la que cita
    /// una entrada de arranque sin cambiarla por otra.
    RutaNoUtf8 {
        /// La ruta con los bytes inválidos sustituidos, solo para mostrarla.
        ruta: String,
    },
    /// No se pudo leer el registro de Windows al quitar la entrada de arranque: no se sabe si la
    /// entrada existe ni de quién es, así que no se toca.
    RegistroSinLeer {
        /// Causa legible de la lectura fallida.
        causa: String,
        /// Clave `Run` donde está (o no) el valor.
        clave: String,
        /// Nombre del valor.
        valor: String,
    },
    /// Se ordenó borrar la entrada de arranque pero la relectura no confirma que haya desaparecido
    /// (sigue ahí o no se pudo volver a leer): el lanzador se conserva para no dejar un valor de
    /// `Run` apuntando a un fichero inexistente.
    BajaSinConfirmar {
        /// Qué dijo la relectura, en una frase legible.
        motivo: String,
        /// Clave `Run` donde está (o estaba) el valor.
        clave: String,
        /// Nombre del valor.
        valor: String,
    },
    /// El demonio aceptó el cierre pero su proceso no terminó en el plazo (aún cierra la base).
    /// La espera no le mata (solo se termina por PID al que ni acepta el cierre, y antes de esperar):
    /// con él vivo no se lanza otro ni se da la parada por hecha.
    DemonioNoSalio {
        /// Plazo esperado, en segundos.
        segundos: u64,
    },
    /// El demonio no se pudo lanzar por la tubería (o murió al arrancar).
    SinArrancar {
        /// Motivo legible.
        detalle: String,
    },
    /// Se lanzó el demonio pero no responde por su tubería dentro del plazo.
    DemonioNoResponde {
        /// Plazo esperado, en segundos.
        segundos: u64,
    },
}

impl fmt::Display for ErrorServicio {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // `null` y no «ninguno»: es lo que imprimía Node al interpolar `r.status` sin código.
        let codigo = |c: &Option<i32>| c.map_or("null".to_string(), |n| n.to_string());
        match self {
            ErrorServicio::PlataformaNoSoportada { plataforma } => write!(
                f,
                "plataforma no soportada para el servicio: \"{plataforma}\". SUGO Engram funciona en Windows, macOS y Linux. En otros SO, arranca el daemon a mano: engram demonio."
            ),
            ErrorServicio::SinRaiz(detalle) => {
                write!(f, "no se pudo deducir la raíz de instalación: {detalle}")
            }
            ErrorServicio::SinDirectorioPersonal => f.write_str(
                "no se pudo determinar el directorio personal (variable HOME) del que cuelga la entrada de arranque",
            ),
            ErrorServicio::SinUid => {
                f.write_str("launchctl requiere un UID POSIX: este comando solo corre en macOS.")
            }
            ErrorServicio::SinSystemd => f.write_str(
                "systemctl no está instalado: este SO no usa systemd (¿WSL sin systemd, o un init distinto?).",
            ),
            ErrorServicio::SinBusDeUsuario => f.write_str(
                "systemd de usuario no disponible («Failed to connect to bus»): habitual en WSL sin systemd (se activa en wsl.conf con systemd=true).",
            ),
            ErrorServicio::Escritura { ruta, detalle } => {
                write!(f, "no se pudo escribir {ruta}: {detalle}")
            }
            ErrorServicio::Comando {
                orden,
                codigo: c,
                detalle,
            } => write!(f, "{orden} falló (código {}): {detalle}", codigo(c)),
            ErrorServicio::RutaNoUtf8 { ruta } => write!(
                f,
                "la ruta «{ruta}» no es texto UTF-8 válido: mueve la instalación a una carpeta con nombre normal."
            ),
            ErrorServicio::RegistroSinLeer {
                causa,
                clave,
                valor,
            } => write!(
                f,
                "No se pudo leer el registro de Windows ({causa}): no se ha tocado la entrada de arranque. Compruébala a mano: {clave}, valor «{valor}»."
            ),
            ErrorServicio::BajaSinConfirmar {
                motivo,
                clave,
                valor,
            } => write!(
                f,
                "No se pudo confirmar que la entrada de arranque se haya borrado ({motivo}): se conserva el lanzador para no dejarla apuntando a un fichero inexistente. Compruébala a mano: {clave}, valor «{valor}»."
            ),
            ErrorServicio::DemonioNoSalio { segundos } => write!(
                f,
                "el daemon no ha terminado en {segundos} s tras pedirle el cierre: no se toca nada con él en marcha (no se mata, tiene la base abierta). Cierra los clientes que lo usan (Claude Code, tu editor) y repite la orden."
            ),
            ErrorServicio::SinArrancar { detalle } => {
                write!(f, "no se pudo arrancar el daemon: {detalle}")
            }
            ErrorServicio::DemonioNoResponde { segundos } => write!(
                f,
                "el daemon se lanzó pero no responde tras {segundos} s: mira su registro con `engram servicio status`."
            ),
        }
    }
}

impl std::error::Error for ErrorServicio {}
