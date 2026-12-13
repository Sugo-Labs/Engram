//! Lado servidor del transporte de Windows: la tubería con nombre del demonio.
//!
//! Decisiones de seguridad (D-50 de `MIGRACION.md`, detalle del descriptor en
//! [`super::seguridad`]):
//!
//! - ACL explícita: solo el usuario del proceso. El demonio de Node dejaba el DACL por
//!   defecto (punto abierto de su especificación).
//! - `PIPE_REJECT_REMOTE_CLIENTS`: una tubería con nombre es también un recurso de red
//!   (SMB); un demonio local no tiene motivo para atender a otras máquinas.
//! - `FILE_FLAG_FIRST_PIPE_INSTANCE` en la PRIMERA instancia: si ya existe una tubería con
//!   ese nombre (otro demonio, o un proceso ajeno que ocupó el nombre derivable antes que
//!   nosotros) la creación falla con acceso denegado en vez de unirse a ella y repartirse
//!   los clientes. Ese fallo es lo que el arranque interpreta como «extremo ocupado» (el
//!   cerrojo de instancia única). Las instancias siguientes no la llevan porque ya es
//!   nuestra: pero, al ser el DACL solo del usuario, ningún otro usuario puede crearlas.
//!
//! Modelo: una instancia de tubería atiende a UN cliente. Para no dejar el nombre sin servidor
//! mientras se atiende una conexión, en cuanto una instancia recibe un cliente se crea la
//! siguiente ANTES de entregar la conexión a su hilo (así un cliente que llega justo después
//! encuentra siempre una instancia libre en vez de `ERROR_FILE_NOT_FOUND` o tubería ocupada).
//!
//! Operaciones solapadas, como el cliente: la espera de conexión se hace sobre dos eventos
//! (cliente y parada) para poder despertar al hilo de aceptación desde otro hilo sin
//! cerrar la tubería por debajo de una operación en vuelo.
//!
//! Puerta pública: [`Escucha`], [`ErrorEscucha`].

#![expect(
    unsafe_code,
    reason = "frontera con el sistema operativo: escucha de tuberías con nombre de Windows"
)]

use super::ffi::{
    crear_evento, nuevo_overlapped, ultimo_error, utf16_nul, CancelIoEx, ConnectNamedPipe,
    CreateNamedPipeW, GetOverlappedResult, Manejador, SetEvent, WaitForMultipleObjects,
    ERROR_ACCESS_DENIED, ERROR_IO_PENDING, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED,
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, INFINITE, INVALID_HANDLE_VALUE,
    PIPE_ACCESS_DUPLEX, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
    PIPE_UNLIMITED_INSTANCES, PIPE_WAIT, WAIT_OBJECT_0,
};
use super::{Conexion, DescriptorUsuario};
use crate::error::ErrorTuberia;
use crate::sincro::bloquear;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

/// Tamaño de los búferes de la tubería (entrada y salida): el mismo que usa libuv en Node.
const TAMANO_BUFER: u32 = 65_536;

/// Por qué no se pudo abrir la escucha.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorEscucha {
    /// El nombre ya está en uso: alguien tiene una instancia con ese nombre.
    Ocupado(String),
    /// Cualquier otro fallo (sin descriptor de seguridad, nombre inválido...).
    Otro(String),
}

/// Veces que no se pudo crear la instancia siguiente de la tubería tras aceptar un cliente.
static INSTANCIAS_FALLIDAS: AtomicU64 = AtomicU64::new(0);

/// Instancias de la tubería que no se pudieron preparar en este proceso (siempre 0 fuera de
/// Windows, donde el socket no necesita instancia previa).
pub fn instancias_fallidas() -> u64 {
    INSTANCIAS_FALLIDAS.load(Ordering::Relaxed)
}

/// Punto de conexión en escucha.
pub struct Escucha {
    nombre: Vec<u16>,
    texto: String,
    seguridad: DescriptorUsuario,
    /// Instancia ya creada y a la espera de un cliente (vacía mientras se prepara la siguiente).
    libre: Mutex<Option<Manejador>>,
    ev_parada: Manejador,
    parada: AtomicBool,
}

impl Escucha {
    /// Abre la tubería `extremo` (`\\.\pipe\...`) con la primera instancia exclusiva.
    ///
    /// # Errors
    ///
    /// [`ErrorEscucha::Ocupado`] si el nombre ya existe; [`ErrorEscucha::Otro`] si no se pudo
    /// preparar el descriptor de seguridad o el sistema rechaza la creación.
    pub fn abrir(extremo: &str) -> Result<Self, ErrorEscucha> {
        let seguridad = DescriptorUsuario::del_usuario_actual()
            .map_err(|e| ErrorEscucha::Otro(e.to_string()))?;
        let ev_parada = crear_evento().map_err(|e| ErrorEscucha::Otro(e.to_string()))?;
        let escucha = Self {
            nombre: utf16_nul(extremo),
            texto: extremo.to_string(),
            seguridad,
            libre: Mutex::new(None),
            ev_parada,
            parada: AtomicBool::new(false),
        };
        let primera = escucha.crear_instancia(true)?;
        *bloquear(&escucha.libre) = Some(primera);
        Ok(escucha)
    }

    fn crear_instancia(&self, primera: bool) -> Result<Manejador, ErrorEscucha> {
        let mut atributos = self.seguridad.atributos();
        let apertura = PIPE_ACCESS_DUPLEX
            | FILE_FLAG_OVERLAPPED
            | if primera {
                FILE_FLAG_FIRST_PIPE_INSTANCE
            } else {
                0
            };
        // SAFETY: `nombre` es una cadena UTF-16 terminada en nulo viva durante la llamada;
        // `atributos` apunta a un descriptor que vive en `self.seguridad` (más que la
        // llamada) y el sistema lo copia al crear el objeto, sin retener el puntero; el
        // resto son valores por valor. Devuelve un HANDLE propio o INVALID_HANDLE_VALUE.
        let h = unsafe {
            CreateNamedPipeW(
                self.nombre.as_ptr(),
                apertura,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                TAMANO_BUFER,
                TAMANO_BUFER,
                0,
                &mut atributos,
            )
        };
        if h as isize != INVALID_HANDLE_VALUE {
            return Ok(Manejador(h));
        }
        match ultimo_error() {
            // Con FIRST_PIPE_INSTANCE, «ya existe» llega como acceso denegado (es el
            // mismo código que libuv traduce a EADDRINUSE); ERROR_PIPE_BUSY es el tope de
            // instancias del nombre.
            e @ (ERROR_ACCESS_DENIED | ERROR_PIPE_BUSY) => Err(ErrorEscucha::Ocupado(format!(
                "la tubería {} ya existe (error {e})",
                self.texto
            ))),
            e => Err(ErrorEscucha::Otro(format!(
                "no se pudo crear la tubería {} (error {e})",
                self.texto
            ))),
        }
    }

    /// Espera al siguiente cliente. `Ok(None)` cuando se pidió parar con [`Escucha::detener`].
    ///
    /// # Errors
    ///
    /// [`ErrorTuberia::Internal`] ante un fallo del sistema (el llamador espera un poco y
    /// reintenta: un cliente que se va mientras conecta no debe tumbar la escucha).
    pub fn aceptar(&self) -> Result<Option<Conexion>, ErrorTuberia> {
        if self.parada.load(Ordering::SeqCst) {
            return Ok(None);
        }
        let instancia = match bloquear(&self.libre).take() {
            Some(i) => i,
            None => self
                .crear_instancia(false)
                .map_err(|e| ErrorTuberia::Internal(format!("{e:?}")))?,
        };
        let evento = crear_evento()?;
        let mut ov = nuevo_overlapped(evento.0);
        // SAFETY: `instancia` es un HANDLE de tubería superpuesto y válido; `ov` vive en esta
        // pila hasta que la operación termine (si queda pendiente, más abajo se espera su
        // final o su cancelación confirmada antes de salir de la función).
        let inmediato = unsafe { ConnectNamedPipe(instancia.0, &mut ov) };
        let conectado = if inmediato != 0 {
            true
        } else {
            match ultimo_error() {
                // El cliente se conectó entre crear la instancia y llamar aquí.
                ERROR_PIPE_CONNECTED => true,
                ERROR_IO_PENDING => {
                    let manejadores = [evento.0, self.ev_parada.0];
                    // SAFETY: dos eventos válidos y vivos; solo se espera.
                    let r = unsafe { WaitForMultipleObjects(2, manejadores.as_ptr(), 0, INFINITE) };
                    if r == WAIT_OBJECT_0 {
                        let mut n = 0u32;
                        // SAFETY: instancia y `ov` de la operación lanzada arriba; no bloquea
                        // porque el evento ya está señalado.
                        unsafe { GetOverlappedResult(instancia.0, &mut ov, &mut n, 0) != 0 }
                    } else {
                        // Parada (u otro fallo de la espera): se cancela SOLO esta operación y
                        // se espera la confirmación del núcleo antes de soltar `ov`.
                        // SAFETY: `ov` es la estructura de la operación pendiente de este hilo.
                        unsafe {
                            CancelIoEx(instancia.0, &mut ov);
                            let mut n = 0u32;
                            GetOverlappedResult(instancia.0, &mut ov, &mut n, 1);
                        }
                        return Ok(None);
                    }
                }
                otro => {
                    return Err(ErrorTuberia::Internal(format!(
                        "ConnectNamedPipe falló (error {otro})"
                    )))
                }
            }
        };
        if !conectado {
            return Err(ErrorTuberia::Internal(
                "el cliente se fue antes de completar la conexión".to_string(),
            ));
        }
        // Siguiente instancia ya, antes de entregar esta: ver la cabecera del módulo. Si
        // falla, `libre` queda vacío y el próximo `aceptar` lo reintenta (y propaga el error);
        // mientras tanto no hay instancia que atienda a un cliente nuevo, así que el fallo se
        // cuenta para que `health` lo enseñe en vez de pasar inadvertido.
        match self.crear_instancia(false) {
            Ok(siguiente) => *bloquear(&self.libre) = Some(siguiente),
            Err(_) => {
                INSTANCIAS_FALLIDAS.fetch_add(1, Ordering::Relaxed);
            }
        }
        Conexion::desde_manejador(instancia).map(Some)
    }

    /// En Windows la tubería no es un fichero y desaparece sola con su último dueño: nada que
    /// borrar. Existe para que el ciclo de vida del demonio sea el mismo en las dos plataformas.
    pub fn retirar_socket(&self) {}

    /// Despierta y detiene la espera de [`Escucha::aceptar`] desde cualquier hilo.
    pub fn detener(&self) {
        self.parada.store(true, Ordering::SeqCst);
        // SAFETY: `ev_parada` es un evento válido mientras viva `self`.
        unsafe {
            SetEvent(self.ev_parada.0);
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::super::ffi::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertSidToStringSidW,
        GetSecurityInfo, LocalFree,
    };
    use super::super::seguridad::sid_del_proceso;
    use super::*;
    use std::ffi::c_void;
    use std::time::Instant;

    fn nombre(clave: &str) -> String {
        format!(r"\\.\pipe\engram-escucha-{clave}-{}", std::process::id())
    }

    #[test]
    fn la_primera_instancia_es_exclusiva() {
        let n = nombre("exclusiva");
        let _primera = Escucha::abrir(&n).unwrap();
        // Un segundo dueño del mismo nombre no puede suplantar el punto de conexión.
        assert!(matches!(Escucha::abrir(&n), Err(ErrorEscucha::Ocupado(_))));
    }

    #[test]
    fn la_tuberia_solo_concede_acceso_al_usuario_actual() {
        let n = nombre("dacl");
        let escucha = Escucha::abrir(&n).unwrap();
        let cliente =
            Conexion::abrir(&n, Instant::now() + std::time::Duration::from_secs(2)).unwrap();
        let mut descriptor: *mut c_void = std::ptr::null_mut();
        // SAFETY: `cliente.tuberia` es un manejador de tubería válido abierto con GENERIC_READ (que
        // incluye READ_CONTROL); las salidas son punteros válidos o nulos permitidos. El
        // descriptor devuelto lo reserva el sistema y se libera abajo.
        let estado = unsafe {
            GetSecurityInfo(
                cliente.tuberia.0,
                6,
                4,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut descriptor,
            )
        };
        assert_eq!(estado, 0, "GetSecurityInfo falló");
        let mut texto: *mut u16 = std::ptr::null_mut();
        // SAFETY: `descriptor` es el devuelto arriba; `texto` es un puntero válido donde el sistema
        // deja una cadena terminada en nulo reservada con LocalAlloc.
        let ok = unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor,
                1,
                4,
                &mut texto,
                std::ptr::null_mut(),
            )
        };
        assert_ne!(ok, 0);
        // SAFETY: cadena terminada en nulo: se mide y se copia antes de liberarla.
        let sddl = unsafe {
            let mut largo = 0usize;
            while *texto.add(largo) != 0 {
                largo += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(texto, largo));
            LocalFree(texto.cast::<c_void>());
            LocalFree(descriptor);
            s
        };
        let sid = sid_del_proceso().unwrap();
        // DACL protegido (sin herencia) con UNA sola entrada de «permitir» para nuestro SID.
        assert!(sddl.starts_with("D:P"), "{sddl}");
        assert_eq!(sddl.matches("(A;").count(), 1, "{sddl}");
        assert_eq!(sddl.matches('(').count(), 1, "{sddl}");
        // Causa raíz del fallo en CI: el SDDL abrevia los SID conocidos (el administrador local sale
        // como `LA`), así que comparar el texto contra `S-1-5-21-…-500` falla con una tubería
        // correcta. Se compara como SID: el trustee (con o sin abreviatura) se lleva a su forma
        // canónica y esa es la que debe ser la del usuario actual.
        let trustee = sddl
            .strip_suffix(')')
            .and_then(|s| s.rsplit_once(";;;"))
            .map(|(_, t)| t)
            .unwrap_or_else(|| panic!("entrada sin trustee: {sddl}"));
        assert_eq!(sid_canonico(trustee), sid, "{sddl}");
        drop(escucha);
    }

    /// Forma canónica `S-1-…` de un SID escrito en SDDL, abreviaturas incluidas (`LA`, `BA`…).
    fn sid_canonico(trustee: &str) -> String {
        #[link(name = "advapi32")]
        extern "system" {
            fn ConvertStringSidToSidW(texto: *const u16, sid: *mut *mut c_void) -> i32;
        }
        let entrada: Vec<u16> = trustee.encode_utf16().chain([0]).collect();
        let mut sid: *mut c_void = std::ptr::null_mut();
        // SAFETY: `entrada` termina en nulo; `sid` es un puntero válido donde el sistema deja un SID
        // reservado con LocalAlloc, que se libera abajo.
        let ok = unsafe { ConvertStringSidToSidW(entrada.as_ptr(), &mut sid) };
        assert_ne!(ok, 0, "SID no válido: {trustee}");
        let mut texto: *mut u16 = std::ptr::null_mut();
        // SAFETY: `sid` es el SID válido devuelto arriba; `texto` recibe una cadena terminada en
        // nulo reservada con LocalAlloc.
        let ok = unsafe { ConvertSidToStringSidW(sid, &mut texto) };
        assert_ne!(ok, 0);
        // SAFETY: cadena terminada en nulo: se mide y se copia antes de liberar las dos reservas.
        unsafe {
            let mut largo = 0usize;
            while *texto.add(largo) != 0 {
                largo += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(texto, largo));
            LocalFree(texto.cast::<c_void>());
            LocalFree(sid);
            s
        }
    }
}
