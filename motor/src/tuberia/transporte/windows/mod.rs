//! Transporte de Windows: tubería con nombre abierta en modo SUPERPUESTO
//! (`FILE_FLAG_OVERLAPPED`), por FFI directa a kernel32 (sin crates).
//!
//! POR QUÉ NO `std::fs::File` (causa raíz de que este módulo exista): un descriptor
//! de tubería abierto en modo síncrono SERIALIZA sus operaciones. Una lectura
//! bloqueada en un hilo deja colgadas las escrituras de otro hilo sobre el mismo
//! descriptor, y duplicarlo no lo arregla (comparten el objeto de fichero). Como el
//! servidor MCP atenderá peticiones concurrentes mientras un hilo lector espera
//! respuestas, con `File` la primera escritura tras arrancar el lector se colgaría
//! para siempre. En modo superpuesto cada operación lleva su propia estructura
//! `OVERLAPPED` con su evento: lectura y escritura avanzan a la vez y cualquiera
//! puede esperar con tiempo límite y cancelarse.
//!
//! Diseño de cada operación: se lanza, se espera sobre DOS eventos a la vez (el de
//! la operación y el de cierre) y, si gana el tiempo o el cierre, se cancela con
//! `CancelIoEx` y se ESPERA a que el núcleo confirme la cancelación
//! (`GetOverlappedResult` bloqueante) antes de soltar el búfer y la estructura, que
//! el núcleo puede seguir tocando hasta entonces. El evento de cierre evita la
//! carrera clásica «cerrar mientras el lector aún no ha lanzado su lectura»: quien
//! llegue después lo ve ya activado.
//!
//! `ERROR_PIPE_BUSY` (todas las instancias del servidor ocupadas un instante) se
//! resuelve con `WaitNamedPipeW` y reintento dentro del presupuesto de conexión.
//!
//! El mismo `Conexion` sirve a los dos lados: el cliente la abre con [`Conexion::abrir`] y el
//! servidor recibe la suya ya conectada de [`Escucha`] (`escucha.rs`) por
//! [`Conexion::desde_manejador`]. Lectura, escritura y cierre son UNA sola implementación.
//!
//! Puerta pública: [`Conexion`], [`Escucha`], [`ErrorEscucha`], [`DescriptorUsuario`], [`nadie_escucha`].

#![expect(
    unsafe_code,
    reason = "frontera con el sistema operativo: E/S solapada sobre tuberías con nombre de Windows"
)]

mod escucha;
pub(crate) mod ffi;
pub(crate) mod seguridad;

pub use escucha::{instancias_fallidas, ErrorEscucha, Escucha};
pub use seguridad::DescriptorUsuario;

use crate::error::ErrorTuberia;
use crate::sincro::bloquear;
use ffi::{
    crear_evento, nuevo_overlapped, restante_ms, ultimo_error, utf16_nul, CancelIoEx, CreateFileW,
    GetOverlappedResult, Manejador, Overlapped, ReadFile, SetEvent, WaitForMultipleObjects,
    WaitNamedPipeW, WriteFile, ERROR_BROKEN_PIPE, ERROR_FILE_NOT_FOUND, ERROR_IO_PENDING,
    ERROR_NO_DATA, ERROR_OPERATION_ABORTED, ERROR_PATH_NOT_FOUND, ERROR_PIPE_BUSY,
    ERROR_PIPE_NOT_CONNECTED, FILE_FLAG_OVERLAPPED, GENERIC_READ, GENERIC_WRITE,
    INVALID_HANDLE_VALUE, OPEN_EXISTING, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
    WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Instant;

/// Motivo por el que una operación superpuesta terminó sin completarse.
enum Fallo {
    Tiempo,
    Cerrada,
    Os(i32),
}

/// Conexión a una tubería con nombre: un lector y un escritor pueden operar a la vez.
pub struct Conexion {
    tuberia: Manejador,
    ev_lectura: Manejador,
    ev_escritura: Manejador,
    ev_cierre: Manejador,
    cerrada: AtomicBool,
    lector: Mutex<()>,
    escritor: Mutex<()>,
}

/// Operación a lanzar sobre la tubería.
enum Operacion<'a> {
    Leer(&'a mut [u8]),
    Escribir(&'a [u8]),
}

impl Conexion {
    /// Abre la tubería `extremo` (`\\.\pipe\...`) en modo superpuesto antes de `limite`.
    ///
    /// # Errors
    ///
    /// [`ErrorTuberia::SinDaemon`] si no existe la tubería o no se puede abrir;
    /// [`ErrorTuberia::Timeout`] si sigue ocupada al agotarse el presupuesto.
    pub fn abrir(extremo: &str, limite: Instant) -> Result<Self, ErrorTuberia> {
        let nombre = utf16_nul(extremo);
        let tuberia = loop {
            // SAFETY: `nombre` es una cadena UTF-16 terminada en nulo viva durante la
            // llamada; el resto son valores por valor o nulos permitidos (seguridad y
            // plantilla). Devuelve un HANDLE propio o INVALID_HANDLE_VALUE.
            let h = unsafe {
                CreateFileW(
                    nombre.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    std::ptr::null_mut(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                    std::ptr::null_mut(),
                )
            };
            if h as isize != INVALID_HANDLE_VALUE {
                break Manejador(h);
            }
            match ultimo_error() {
                ERROR_PIPE_BUSY => {
                    let ms = restante_ms(Some(limite));
                    if ms == 0 {
                        return Err(ErrorTuberia::Timeout(
                            "la tubería sigue ocupada al agotarse el tiempo de conexión"
                                .to_string(),
                        ));
                    }
                    // SAFETY: `nombre` terminada en nulo y viva; solo espera, no retiene el puntero.
                    unsafe {
                        WaitNamedPipeW(nombre.as_ptr(), ms);
                    }
                }
                ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => {
                    return Err(ErrorTuberia::SinDaemon(format!(
                        "no existe la tubería {extremo}: no hay daemon vivo"
                    )))
                }
                otro => {
                    return Err(ErrorTuberia::SinDaemon(format!(
                        "no se pudo abrir la tubería {extremo} (error {otro})"
                    )))
                }
            }
        };
        Self::desde_manejador(tuberia)
    }

    /// Envuelve una tubería YA conectada (superpuesta) con sus eventos y cerrojos. Es la
    /// puerta común: el cliente llega aquí desde [`Conexion::abrir`] y el servidor desde
    /// [`Escucha::aceptar`], de modo que leer, escribir y cerrar son una sola implementación.
    fn desde_manejador(tuberia: Manejador) -> Result<Self, ErrorTuberia> {
        Ok(Self {
            tuberia,
            ev_lectura: crear_evento()?,
            ev_escritura: crear_evento()?,
            ev_cierre: crear_evento()?,
            cerrada: AtomicBool::new(false),
            lector: Mutex::new(()),
            escritor: Mutex::new(()),
        })
    }

    /// Lee como mucho `destino.len()` bytes; `Ok(0)` es el fin de la conexión.
    ///
    /// # Errors
    ///
    /// [`ErrorTuberia::Timeout`] al vencer `limite`; [`ErrorTuberia::SinConexion`] si se cerró
    /// localmente con [`Conexion::cerrar`]; [`ErrorTuberia::ConexionCaida`] ante cualquier otro
    /// fallo del sistema.
    pub fn leer(&self, destino: &mut [u8], limite: Option<Instant>) -> Result<usize, ErrorTuberia> {
        let _g = bloquear(&self.lector);
        match self.operar(&self.ev_lectura, Operacion::Leer(destino), limite) {
            Ok(n) => Ok(n),
            Err(Fallo::Os(ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED)) => Ok(0),
            Err(f) => Err(mapear(f, "lectura")),
        }
    }

    /// Escribe todos los bytes antes de `limite`.
    ///
    /// # Errors
    ///
    /// [`ErrorTuberia::Timeout`] al vencer `limite`; [`ErrorTuberia::SinConexion`] si la conexión
    /// se cerró aquí o por el otro extremo (la petición no salió entera).
    pub fn escribir(&self, datos: &[u8], limite: Option<Instant>) -> Result<(), ErrorTuberia> {
        let _g = bloquear(&self.escritor);
        let mut hechos = 0usize;
        while hechos < datos.len() {
            match self.operar(
                &self.ev_escritura,
                Operacion::Escribir(&datos[hechos..]),
                limite,
            ) {
                Ok(0) => {
                    return Err(ErrorTuberia::SinConexion(
                        "la tubería no aceptó más datos".to_string(),
                    ))
                }
                Ok(n) => hechos += n,
                Err(Fallo::Os(ERROR_BROKEN_PIPE | ERROR_NO_DATA | ERROR_PIPE_NOT_CONNECTED)) => {
                    return Err(ErrorTuberia::SinConexion(
                        "el daemon cerró la tubería".to_string(),
                    ))
                }
                Err(f) => return Err(mapear(f, "escritura")),
            }
        }
        Ok(())
    }

    /// Despedida con el mismo contrato que en Unix. Aquí es solo [`Conexion::cerrar`]: el sentido
    /// de lectura de una tubería no se puede cerrar aparte, y lo ya escrito sigue siendo legible
    /// por el cliente tras soltar el servidor su manejador (las pruebas diferenciales lo fijan), así
    /// que no hace falta vaciar la entrada pendiente.
    pub fn cerrar_ordenado(&self) {
        self.cerrar();
    }

    /// Cierra la conexión: despierta y cancela cualquier lectura o escritura en curso
    /// (y las futuras). El manejador se libera cuando se suelta la última referencia.
    pub fn cerrar(&self) {
        self.cerrada.store(true, Ordering::SeqCst);
        // SAFETY: `ev_cierre` es un evento válido mientras viva `self`.
        unsafe {
            SetEvent(self.ev_cierre.0);
        }
    }

    /// Lanza una operación superpuesta y espera su final, el tiempo o el cierre.
    fn operar(
        &self,
        evento: &Manejador,
        op: Operacion<'_>,
        limite: Option<Instant>,
    ) -> Result<usize, Fallo> {
        if self.cerrada.load(Ordering::SeqCst) {
            return Err(Fallo::Cerrada);
        }
        let mut ov = nuevo_overlapped(evento.0);
        let mut transferidos: u32 = 0;
        // SAFETY: `tuberia` es un HANDLE superpuesto válido; el búfer (`destino` u
        // `origen`) y `ov` viven en esta pila hasta que la operación TERMINE: si queda
        // pendiente, más abajo se espera su final o su cancelación confirmada antes de
        // salir de la función. El tamaño se acota a u32 y `transferidos` es válido.
        let inmediato = unsafe {
            match op {
                Operacion::Leer(d) => ReadFile(
                    self.tuberia.0,
                    d.as_mut_ptr().cast(),
                    d.len().min(u32::MAX as usize) as u32,
                    &mut transferidos,
                    &mut ov,
                ),
                Operacion::Escribir(o) => WriteFile(
                    self.tuberia.0,
                    o.as_ptr().cast(),
                    o.len().min(u32::MAX as usize) as u32,
                    &mut transferidos,
                    &mut ov,
                ),
            }
        };
        if inmediato != 0 {
            return self.resultado(&mut ov, false);
        }
        let e = ultimo_error();
        if e != ERROR_IO_PENDING {
            return Err(Fallo::Os(e));
        }

        // Pendiente: se espera a la operación, al cierre o al tiempo.
        let manejadores = [ov.evento, self.ev_cierre.0];
        // SAFETY: `manejadores` son dos eventos válidos y vivos; solo se espera.
        let r = unsafe { WaitForMultipleObjects(2, manejadores.as_ptr(), 0, restante_ms(limite)) };
        if r == WAIT_OBJECT_0 {
            return self.resultado(&mut ov, false);
        }
        let motivo = if r == WAIT_OBJECT_0 + 1 {
            Fallo::Cerrada
        } else if r == WAIT_TIMEOUT {
            Fallo::Tiempo
        } else {
            Fallo::Os(ultimo_error())
        };
        // SAFETY: `ov` es la estructura de la operación pendiente de ESTE hilo y la
        // tubería es válida: se cancela solo esa operación.
        unsafe {
            CancelIoEx(self.tuberia.0, &mut ov);
        }
        // La operación pudo completarse justo antes de cancelar: si trajo datos se
        // honran (perderlos desincronizaría el marco); si fue abortada, vale el motivo.
        // La espera es bloqueante A PROPÓSITO: hasta que el núcleo no confirma, el
        // búfer y `ov` no pueden salir de la pila.
        match self.resultado(&mut ov, true) {
            Ok(n) if n > 0 => Ok(n),
            _ => Err(motivo),
        }
    }

    /// `GetOverlappedResult`: bytes transferidos o el error con que terminó.
    fn resultado(&self, ov: &mut Overlapped, esperar: bool) -> Result<usize, Fallo> {
        let mut n: u32 = 0;
        // SAFETY: tubería y `ov` válidos y de la operación lanzada por este hilo; `n`
        // es un u32 vivo. Con `esperar` bloquea hasta que el núcleo termine de verdad
        // con la operación (completada o cancelada), que es lo que permite soltar el búfer.
        let ok = unsafe { GetOverlappedResult(self.tuberia.0, ov, &mut n, i32::from(esperar)) };
        if ok != 0 {
            return Ok(n as usize);
        }
        match ultimo_error() {
            ERROR_OPERATION_ABORTED => Ok(0),
            e => Err(Fallo::Os(e)),
        }
    }
}

fn mapear(f: Fallo, que: &str) -> ErrorTuberia {
    match f {
        Fallo::Tiempo => ErrorTuberia::Timeout(format!("tiempo agotado en la {que}")),
        Fallo::Cerrada => ErrorTuberia::SinConexion("conexión cerrada".to_string()),
        Fallo::Os(e) => {
            ErrorTuberia::ConexionCaida(format!("fallo del sistema en la {que} (error {e})"))
        }
    }
}

/// ¿Nadie escucha de verdad en `extremo`? En Windows una tubería sin servidor desaparece
/// del sistema con su último dueño, así que no hay rastro huérfano que distinguir: el
/// llamador trata «no pude conectar» como huérfano y decide el veredicto conservador (ver
/// `demonio::instancia`).
pub fn nadie_escucha(_extremo: &str) -> bool {
    true
}
