//! Errores del servicio de arranque (`engram servicio`).
//!
//! Familia propia: su texto es el que veía el usuario con `bin/service.js` y la consola lo
//! imprime tal cual, así que se mantiene aparte del resto.

use std::fmt;

/// Fallo de una orden del servicio de arranque (`engram servicio`).
///
/// El texto de cada variante es el que veía el usuario con `bin/service.js` (salvo los de V8 y
/// los comandos que ya no existen, D-5 y D-76): la consola lo imprime tal cual tras
/// `✗ <orden> falló:`. Guarda texto y no `io::Error` para poder compararse en pruebas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorServicio {
    /// El sistema operativo no tiene supervisor de usuario soportado (ni Windows, ni macOS, ni Linux).
    PlataformaNoSoportada {
        /// Nombre del sistema como lo da `std::env::consts::OS`.
        plataforma: String,
    },
    /// No se pudo deducir la raíz de instalación (de ella cuelgan el lanzador, los registros y el demonio).
    SinRaiz(String),
    /// No hay directorio personal (`HOME`) del que colgar la unidad o el agente.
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
    /// `start` en Windows sin el lanzador generado por `install`.
    SinLanzador {
        /// Ruta del `.vbs` que falta.
        ruta: String,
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
    /// `wscript` no pudo ejecutar el lanzador oculto.
    LanzadorFallido {
        /// Código de salida (`None`: sin código).
        codigo: Option<i32>,
        /// Su stderr o stdout.
        detalle: String,
    },
    /// `launchctl` rechazó cargar el agente por las dos vías (`bootstrap` y `load`).
    CargaLaunchd {
        /// stderr de `bootstrap`.
        primero: String,
        /// stderr de `load`.
        segundo: String,
    },
    /// `launchctl kickstart` falló (agente no instalado, normalmente).
    ArranqueLaunchd {
        /// stderr de `kickstart`.
        detalle: String,
    },
    /// Una ruta que va a escribirse en un artefacto de arranque no es texto UTF-8 válido.
    ///
    /// Causa raíz: pasarla por `to_string_lossy` habría grabado en la unidad, el plist o el
    /// lanzador una ruta con `U+FFFD` que no existe, y el servicio no arrancaría sin causa legible.
    RutaNoUtf8 {
        /// La ruta con los bytes inválidos sustituidos, solo para mostrarla.
        ruta: String,
    },
    /// Una ruta del servicio contiene `%`, que el lanzador de Windows expandiría como variable de
    /// entorno al ejecutarse (VBS `Run` y valor de `Run`), así que arrancaría otra ruta.
    RutaConPorcentaje {
        /// La ruta rechazada.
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
    /// La entrada de arranque registrada es de OTRA instalación (p. ej. la de Node): ni instalar ni
    /// desinstalar la tocan sin que el usuario lo decida expresamente.
    EntradaAjena {
        /// Raíz de la instalación a la que pertenece la entrada.
        ruta: String,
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
                "plataforma no soportada para el servicio: \"{plataforma}\". SUGO Engram instala el daemon como servicio en Windows, macOS y Linux. En otros SO, arranca el daemon a mano: engram demonio."
            ),
            ErrorServicio::SinRaiz(detalle) => {
                write!(f, "no se pudo deducir la raíz de instalación: {detalle}")
            }
            ErrorServicio::SinDirectorioPersonal => f.write_str(
                "no se pudo determinar el directorio personal (variable HOME) del que cuelga el servicio",
            ),
            ErrorServicio::SinUid => {
                f.write_str("launchctl requiere un UID POSIX: este comando solo corre en macOS.")
            }
            ErrorServicio::SinSystemd => f.write_str(
                "systemctl no está instalado: este SO no usa systemd (¿WSL sin systemd, o un init distinto?). Arranca el daemon a mano: engram demonio.",
            ),
            ErrorServicio::SinBusDeUsuario => f.write_str(
                "systemd de usuario no disponible («Failed to connect to bus»): habitual en WSL sin systemd. Actívalo (wsl.conf: systemd=true) o arranca el daemon a mano: engram demonio.",
            ),
            ErrorServicio::Escritura { ruta, detalle } => {
                write!(f, "no se pudo escribir {ruta}: {detalle}")
            }
            ErrorServicio::SinLanzador { ruta } => write!(
                f,
                "no existe el lanzador {ruta} — ¿instalaste el servicio? (engram servicio install)"
            ),
            ErrorServicio::Comando {
                orden,
                codigo: c,
                detalle,
            } => write!(f, "{orden} falló (código {}): {detalle}", codigo(c)),
            ErrorServicio::LanzadorFallido { codigo: c, detalle } => write!(
                f,
                "wscript no pudo lanzar el daemon (código {}): {detalle}",
                codigo(c)
            ),
            ErrorServicio::CargaLaunchd { primero, segundo } => {
                write!(f, "launchctl no pudo cargar el agente: {primero} / {segundo}")
            }
            ErrorServicio::ArranqueLaunchd { detalle } => write!(
                f,
                "launchctl kickstart falló: {detalle} — ¿instalaste el servicio? (engram servicio install)"
            ),
            ErrorServicio::RutaNoUtf8 { ruta } => write!(
                f,
                "la ruta «{ruta}» no es texto UTF-8 válido y no se puede escribir en el arranque del servicio: mueve la instalación a una carpeta con nombre normal."
            ),
            ErrorServicio::RutaConPorcentaje { ruta } => write!(
                f,
                "la ruta «{ruta}» contiene «%», que Windows expandiría como variable de entorno al arrancar el servicio y lanzaría otra ruta: instala Engram en una carpeta sin «%»."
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
            ErrorServicio::EntradaAjena { ruta } => write!(
                f,
                "la entrada de arranque registrada es de otra instalación (ruta {ruta}) y no se toca sin que lo decidas: si es la de Node, `engram relevo` la sustituye por la de esta instalación diciéndolo; si no, retírala con las herramientas de esa instalación."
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
