//! Lado servidor del transporte de Unix: el socket de dominio Unix del demonio.
//!
//! Permisos (según la especificación del demonio, 0600 el socket y 0700 su carpeta; la
//! carpeta la deja lista `tuberia::extremo`, a petición de [`Escucha::abrir`]):
//!
//! - Lo que protege el socket desde el primer instante es su CARPETA privada (0700, del usuario):
//!   nadie más puede llegar a la ruta mientras se enlaza. Tras `bind` se le fijan 0600 al socket y,
//!   si no se puede, se retira y la escucha falla (nunca queda un socket más abierto de la cuenta).
//!   CAUSA RAÍZ (rareza R-12 de la especificación): Node enlazaba con el `umask` del proceso y
//!   restringía después; la versión anterior apretaba `umask(0o177)` alrededor de `bind`, pero el
//!   `umask` es de TODO el proceso y cualquier hilo que creara algo en esa ventana lo hacía con
//!   permisos de socket (carpetas `drw-------` en las pruebas de `demonio_rest` en paralelo). Nada
//!   de este módulo toca estado global del proceso.
//!
//! Parada: se espera a la vez al socket y a un par de sockets sin nombre ([`Escucha::detener`] cierra
//! su extremo). Un `accept` bloqueante no se puede despertar desde otro hilo en todos los sistemas
//! (`shutdown` sobre un socket en escucha no vale en macOS) y conectarse a uno mismo depende de que la
//! ruta siga ahí: con la carpeta borrada, el demonio no terminaba nunca.
//!
//! Puerta pública: [`Escucha`], [`ErrorEscucha`], [`nadie_escucha`].

use super::Conexion;
use crate::carpeta_privada::unix::no_admitido;
use crate::error::ErrorTuberia;
use crate::red::espera::esperar_a_alguno;
use crate::tuberia::extremo::{crear_carpeta_del_socket, en_otro_disco};
use std::io::ErrorKind;
use std::net::Shutdown;
use std::os::fd::AsFd;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicBool, Ordering};

/// Por qué no se pudo abrir la escucha.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorEscucha {
    /// La ruta ya está en uso (`EADDRINUSE`) o no es accesible (`EACCES`): como en Node, ambos
    /// se tratan como «extremo ocupado» y quien llama sondea al ocupante.
    Ocupado(String),
    /// Cualquier otro fallo.
    Otro(String),
}

/// Punto de conexión en escucha.
pub struct Escucha {
    listener: UnixListener,
    extremo: String,
    /// (dispositivo, inodo) del socket que creamos: lo que permite no borrar el de otro demonio.
    identidad: Option<(u64, u64)>,
    parada: AtomicBool,
    /// Lo que se vigila junto al socket: queda listo para leer cuando se cierra `despertador`.
    aviso: UnixStream,
    despertador: UnixStream,
}

impl Escucha {
    /// Enlaza el socket `extremo` en su carpeta privada, que crea si falta, y lo deja en 0600.
    ///
    /// # Errors
    ///
    /// [`ErrorEscucha::Ocupado`] si la ruta está en uso o el permiso se deniega;
    /// [`ErrorEscucha::Otro`] si su carpeta no vale, si no se le pueden fijar los permisos al socket
    /// (se retira) o ante cualquier otro fallo del sistema.
    pub fn abrir(extremo: &str) -> Result<Self, ErrorEscucha> {
        crear_carpeta_del_socket(extremo).map_err(|e| ErrorEscucha::Otro(e.to_string()))?;
        match UnixListener::bind(extremo) {
            Ok(listener) => {
                let retirar = |motivo: String| {
                    let _ = std::fs::remove_file(extremo);
                    ErrorEscucha::Otro(format!("{extremo}: {motivo}"))
                };
                // Sin `umask`: es del proceso entero y afectaría a lo que creen los demás hilos.
                std::fs::set_permissions(extremo, std::fs::Permissions::from_mode(0o600)).map_err(
                    |e| {
                        retirar(format!(
                            "no se pudieron fijar los permisos 0600 del socket: {e}"
                        ))
                    },
                )?;
                let (aviso, despertador) = listener
                    .set_nonblocking(true)
                    .and_then(|()| UnixStream::pair())
                    .map_err(|e| retirar(format!("no se pudo preparar la escucha: {e}")))?;
                let identidad = std::fs::symlink_metadata(extremo)
                    .ok()
                    .map(|m| (m.dev(), m.ino()));
                Ok(Self {
                    listener,
                    extremo: extremo.to_string(),
                    identidad,
                    parada: AtomicBool::new(false),
                    aviso,
                    despertador,
                })
            }
            Err(e) if disco_sin_sockets(&e) => {
                let carpeta = extremo.rsplit_once('/').map_or(extremo, |(c, _)| c);
                Err(ErrorEscucha::Otro(en_otro_disco(
                    carpeta,
                    &format!("no admite conexiones locales ({e})"),
                )))
            }
            Err(e) if matches!(e.kind(), ErrorKind::AddrInUse | ErrorKind::PermissionDenied) => {
                Err(ErrorEscucha::Ocupado(format!("{extremo}: {e}")))
            }
            Err(e) => Err(ErrorEscucha::Otro(format!("{extremo}: {e}"))),
        }
    }

    /// Espera al siguiente cliente. `Ok(None)` cuando se pidió parar con [`Escucha::detener`].
    ///
    /// # Errors
    ///
    /// [`ErrorTuberia::Internal`] ante un fallo de `accept` (por ejemplo, sin descriptores libres) o de
    /// la espera: el llamador espera un poco y reintenta.
    pub fn aceptar(&self) -> Result<Option<Conexion>, ErrorTuberia> {
        let fallo =
            |que: &str, e: std::io::Error| ErrorTuberia::Internal(format!("{que} falló: {e}"));
        loop {
            if self.parada.load(Ordering::SeqCst) {
                return Ok(None);
            }
            match self.listener.accept() {
                Ok((flujo, _)) => {
                    // En macOS la conexión hereda el «sin bloqueo» de la escucha.
                    flujo
                        .set_nonblocking(false)
                        .map_err(|e| fallo("preparar la conexión", e))?;
                    return Conexion::desde_flujo(flujo).map(Some);
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    esperar_a_alguno(self.listener.as_fd(), self.aviso.as_fd())
                        .map_err(|e| fallo("la espera de conexiones", e))?;
                }
                Err(e) => return Err(fallo("accept", e)),
            }
        }
    }

    /// Borra el fichero del socket SOLO si sigue siendo el que creamos.
    ///
    /// CAUSA RAÍZ (misma que la del testigo): en un reinicio del servicio el demonio moribundo
    /// termina su limpieza DESPUÉS de que el nuevo haya enlazado su propio socket en la misma
    /// ruta; borrarlo a ciegas dejaría al demonio nuevo sano y sin extremo. Se compara el
    /// inodo para no tocar el de otro.
    pub fn retirar_socket(&self) {
        let actual = std::fs::symlink_metadata(&self.extremo)
            .ok()
            .map(|m| (m.dev(), m.ino()));
        if actual.is_some() && actual == self.identidad {
            let _ = std::fs::remove_file(&self.extremo);
        }
    }

    /// Despierta y detiene [`Escucha::aceptar`] desde cualquier hilo.
    pub fn detener(&self) {
        self.parada.store(true, Ordering::SeqCst);
        let _ = self.despertador.shutdown(Shutdown::Both);
    }
}

/// ¿Dice `e`, al enlazar, que ese disco no sabe guardar sockets? Un disco que no los conoce da
/// `EPERM` y no `EACCES`, que es un permiso denegado de verdad; otros, «no soportado».
fn disco_sin_sockets(e: &std::io::Error) -> bool {
    const EPERM: i32 = 1;
    e.raw_os_error() == Some(EPERM) || no_admitido(e)
}

/// ¿Está el socket huérfano de verdad? Solo `ConnectionRefused` (el fichero está pero nadie
/// escucha: restos de un fallo previo) o `NotFound` lo confirman.
///
/// CAUSA RAÍZ (rareza R-11): Node daba por huérfano cualquier fallo antes de conectar y, con
/// un demonio vivo muy ocupado (cola de conexiones llena), borraba su socket y levantaba otro.
/// Aquí cualquier otro error (`EAGAIN`, permisos...) se interpreta como «hay alguien» y el
/// socket NO se toca.
pub fn nadie_escucha(extremo: &str) -> bool {
    match UnixStream::connect(extremo) {
        Ok(_) => false,
        Err(e) => matches!(e.kind(), ErrorKind::ConnectionRefused | ErrorKind::NotFound),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use std::os::unix::fs::DirBuilderExt;
    use std::path::PathBuf;
    use std::sync::{Arc, Barrier};

    /// Carpeta 0700 propia de la prueba, como la que deja `tuberia::extremo`.
    fn carpeta_privada(nombre: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("engram-escucha-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        dir
    }

    fn modo(ruta: &std::path::Path) -> u32 {
        std::fs::symlink_metadata(ruta).unwrap().mode() & 0o777
    }

    #[test]
    fn el_socket_queda_0600_dentro_de_su_carpeta_0700() {
        let dir = carpeta_privada("permisos");
        let socket = dir.join("s.sock");
        let escucha = Escucha::abrir(socket.to_str().unwrap()).unwrap();
        assert_eq!(modo(&dir), 0o700);
        assert_eq!(modo(&socket), 0o600);
        escucha.retirar_socket();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Se para también cuando su carpeta ya no existe, con el aceptador ya dormido, y sigue
    /// entregando conexiones que leen con bloqueo.
    #[test]
    fn se_detiene_aunque_le_hayan_borrado_la_carpeta() {
        let dir = carpeta_privada("borrada");
        let socket = dir.join("s.sock");
        let escucha = Arc::new(Escucha::abrir(socket.to_str().unwrap()).unwrap());
        let (avisa, espera) = std::sync::mpsc::channel();
        let para_hilo = Arc::clone(&escucha);
        std::thread::spawn(move || loop {
            let vuelta = para_hilo.aceptar().unwrap();
            let fin = vuelta.is_none();
            avisa.send(vuelta).unwrap();
            if fin {
                return;
            }
        });
        let plazo = std::time::Duration::from_secs(10);
        let _cliente = UnixStream::connect(&socket).unwrap();
        let conexion = espera.recv_timeout(plazo).unwrap().unwrap();
        // Sin datos, leer espera al plazo: una conexión «sin bloqueo» volvería en el acto.
        let pausa = std::time::Duration::from_millis(50);
        conexion.lectura.set_read_timeout(Some(pausa)).unwrap();
        let inicio = std::time::Instant::now();
        assert!(std::io::Read::read(&mut &conexion.lectura, &mut [0]).is_err());
        assert!(inicio.elapsed() >= pausa / 2);
        std::fs::remove_dir_all(&dir).unwrap();
        escucha.detener();
        assert!(espera.recv_timeout(plazo).unwrap().is_none());
    }

    #[test]
    fn un_disco_que_no_admite_sockets_no_es_un_extremo_ocupado() {
        const EACCES: i32 = 13;
        const ENOTSUP: i32 = if cfg!(target_os = "macos") { 45 } else { 95 };
        let del_disco = |n| disco_sin_sockets(&std::io::Error::from_raw_os_error(n));
        assert!(del_disco(1) && del_disco(ENOTSUP));
        assert!(!del_disco(EACCES) && !disco_sin_sockets(&ErrorKind::AddrInUse.into()));
    }

    #[test]
    fn la_carpeta_del_socket_se_crea_cerrada_y_un_enlace_en_su_sitio_no_vale() {
        let dir = carpeta_privada("falta");
        let socket = dir.join("run").join("s.sock");
        let escucha = Escucha::abrir(socket.to_str().unwrap()).unwrap();
        assert_eq!(modo(&dir.join("run")), 0o700);
        escucha.retirar_socket();
        std::os::unix::fs::symlink(dir.join("run"), dir.join("enlace")).unwrap();
        let socket = dir.join("enlace").join("s.sock");
        let error = Escucha::abrir(socket.to_str().unwrap()).err();
        assert!(matches!(error, Some(ErrorEscucha::Otro(_))), "{error:?}");
        assert!(!socket.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Vigila que abrir la escucha no toque la máscara de creación del proceso: mientras se abre en
    /// bucle, otro hilo crea carpetas y todas deben nacer como la de referencia.
    #[test]
    fn abrir_la_escucha_no_cambia_los_permisos_de_lo_que_crean_otros_hilos() {
        let dir = carpeta_privada("mascara");
        let referencia = dir.join("referencia");
        std::fs::create_dir(&referencia).unwrap();
        let esperado = modo(&referencia);
        let parar = Arc::new(AtomicBool::new(false));
        // Las dos partes arrancan a la vez: sin solaparse, la prueba no vigilaría nada.
        let salida = Arc::new(Barrier::new(2));
        let creador = {
            let (dir, parar, salida) = (dir.clone(), Arc::clone(&parar), Arc::clone(&salida));
            std::thread::spawn(move || {
                let mut distintos = Vec::new();
                salida.wait();
                // Cota: aunque nadie lo pare, no crea más de 20 000 carpetas.
                for i in 0..20_000 {
                    if parar.load(Ordering::SeqCst) {
                        break;
                    }
                    let d = dir.join(format!("d{i}"));
                    std::fs::create_dir(&d).unwrap();
                    let m = modo(&d);
                    if m != esperado {
                        distintos.push(format!("{}: {m:o}", d.display()));
                    }
                    std::fs::remove_dir(&d).unwrap();
                }
                distintos
            })
        };
        let socket = dir.join("s.sock");
        salida.wait();
        for _ in 0..300 {
            let escucha = Escucha::abrir(socket.to_str().unwrap()).unwrap();
            escucha.retirar_socket();
        }
        parar.store(true, Ordering::SeqCst);
        let distintos = creador.join().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(
            distintos.is_empty(),
            "carpetas con permisos distintos de {esperado:o}: {distintos:?}"
        );
    }
}
