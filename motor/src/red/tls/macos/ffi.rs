//! Frontera con Secure Transport (`Security.framework`) y `CoreFoundation`: declaraciones, el
//! contexto con liberación automática y las funciones de E/S que Secure Transport llama para
//! leer y escribir el socket. Aquí vive TODO el `unsafe` de macOS; lo que sale es seguro.
//!
//! Por qué Secure Transport y no Network.framework: Network.framework solo se maneja con
//! bloques de Objective-C y colas de despacho, que sin crates exigirían reimplementar la ABI de
//! bloques; Secure Transport es C llano. Apple lo marca obsoleto pero sigue en el sistema y
//! valida con las raíces y la política de confianza del sistema.

#![expect(
    unsafe_code,
    reason = "frontera con el sistema operativo: Secure Transport de macOS"
)]

use std::ffi::{c_char, c_int, c_void};
use std::io::{self, Read, Write};
use std::net::TcpStream;

use super::estado::{Estado, ERR_IO, ERR_SSL_CLOSED_NO_NOTIFY, ERR_SSL_WOULD_BLOCK, NO_ERR};
use crate::red::espera::Interes;
use crate::red::tls::ErrorTls;

/// `OSStatus`.
pub(super) type CodigoOs = i32;
type ContextoSsl = *mut c_void;
type FuncionLeer = unsafe extern "C" fn(*const c_void, *mut c_void, *mut usize) -> CodigoOs;
type FuncionEscribir = unsafe extern "C" fn(*const c_void, *const c_void, *mut usize) -> CodigoOs;

/// `kSSLClientSide`.
const LADO_CLIENTE: c_int = 1;
/// `kSSLStreamType`.
const TIPO_FLUJO: c_int = 0;
/// `kTLSProtocol12`.
pub(super) const TLS_1_2: c_int = 8;

#[link(name = "Security", kind = "framework")]
extern "C" {
    fn SSLCreateContext(asignador: *const c_void, lado: c_int, tipo: c_int) -> ContextoSsl;
    fn SSLSetIOFuncs(ctx: ContextoSsl, leer: FuncionLeer, escribir: FuncionEscribir) -> CodigoOs;
    fn SSLSetConnection(ctx: ContextoSsl, conexion: *const c_void) -> CodigoOs;
    fn SSLSetPeerDomainName(ctx: ContextoSsl, nombre: *const c_char, longitud: usize) -> CodigoOs;
    fn SSLSetProtocolVersionMin(ctx: ContextoSsl, minimo: c_int) -> CodigoOs;
    fn SSLHandshake(ctx: ContextoSsl) -> CodigoOs;
    fn SSLRead(
        ctx: ContextoSsl,
        datos: *mut c_void,
        longitud: usize,
        hechos: *mut usize,
    ) -> CodigoOs;
    fn SSLWrite(
        ctx: ContextoSsl,
        datos: *const c_void,
        longitud: usize,
        hechos: *mut usize,
    ) -> CodigoOs;
    fn SSLClose(ctx: ContextoSsl) -> CodigoOs;
    fn SSLGetBufferedReadSize(ctx: ContextoSsl, tamano: *mut usize) -> CodigoOs;
    fn SSLGetNegotiatedProtocolVersion(ctx: ContextoSsl, version: *mut c_int) -> CodigoOs;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(objeto: *const c_void);
}

/// Lo que ven las funciones de E/S: el socket y lo que pasó en la última llamada.
struct Conducto {
    tcp: TcpStream,
    /// Error de E/S del socket que provocó un fallo de Secure Transport.
    error: Option<io::Error>,
    /// Hacia dónde se bloqueó la última E/S (para esperar al socket en el apretón).
    bloqueo: Interes,
}

impl Conducto {
    /// Llena `destino` entero o explica por qué no (contrato de `SSLReadFunc`).
    fn leer(&mut self, destino: &mut [u8]) -> (usize, CodigoOs) {
        let mut hechos = 0;
        // Cota: cada vuelta lee al menos un byte o devuelve.
        while let Some(resto) = destino.get_mut(hechos..).filter(|r| !r.is_empty()) {
            match self.tcp.read(resto) {
                // Fin del TCP: NUNCA «cierre limpio» (eso lo decide Secure Transport al ver el
                // aviso de cierre). Así un corte sin aviso no se confunde con un final legítimo.
                Ok(0) => return (hechos, ERR_SSL_CLOSED_NO_NOTIFY),
                Ok(n) => hechos += n,
                Err(e) => match self.fallo(e, Interes::Lectura) {
                    Some(codigo) => return (hechos, codigo),
                    None => continue,
                },
            }
        }
        (hechos, NO_ERR)
    }

    /// Escribe `datos` enteros o explica por qué no (contrato de `SSLWriteFunc`).
    fn escribir(&mut self, datos: &[u8]) -> (usize, CodigoOs) {
        let mut hechos = 0;
        // Cota: cada vuelta escribe al menos un byte o devuelve.
        while let Some(resto) = datos.get(hechos..).filter(|r| !r.is_empty()) {
            match self.tcp.write(resto) {
                Ok(0) => {
                    self.error = Some(io::ErrorKind::WriteZero.into());
                    return (hechos, ERR_IO);
                }
                Ok(n) => hechos += n,
                Err(e) => match self.fallo(e, Interes::Escritura) {
                    Some(codigo) => return (hechos, codigo),
                    None => continue,
                },
            }
        }
        (hechos, NO_ERR)
    }

    /// Código para un error del socket; `None` si hay que reintentar (interrupción).
    fn fallo(&mut self, e: io::Error, direccion: Interes) -> Option<CodigoOs> {
        match e.kind() {
            io::ErrorKind::Interrupted => None,
            // En modo no bloqueante, «aún no»; en bloqueante, venció la inactividad del socket.
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => {
                self.bloqueo = direccion;
                Some(ERR_SSL_WOULD_BLOCK)
            }
            _ => {
                self.error = Some(e);
                Some(ERR_IO)
            }
        }
    }
}

/// `SSLReadFunc`.
///
/// Un pánico no puede cruzar la frontera con C (M7-27): se captura con [`crate::panico::capturar`]
/// y se devuelve `ERR_IO`, así que Secure Transport ve un fallo de E/S y la sesión se desecha en
/// lugar de abortar el proceso. Capturar es trivial aquí porque el cuerpo no deja nada compartido a
/// medias que se reutilice: la sesión entera se descarta tras el error.
unsafe extern "C" fn leer_socket(
    conexion: *const c_void,
    datos: *mut c_void,
    longitud: *mut usize,
) -> CodigoOs {
    // SAFETY: `conexion` es el `Conducto` que [`Contexto::cliente`] registró y que vive tanto
    // como el contexto. Secure Transport solo llama a esta función dentro de `SSLHandshake`,
    // `SSLRead`, `SSLWrite` o `SSLClose`, que [`Contexto`] invoca con `&mut self`: no hay otra
    // referencia viva al conducto. `datos` admite `*longitud` bytes durante la llamada.
    let cuerpo = || unsafe {
        let conducto = &mut *conexion.cast_mut().cast::<Conducto>();
        let destino = std::slice::from_raw_parts_mut(datos.cast::<u8>(), *longitud);
        let (hechos, codigo) = conducto.leer(destino);
        *longitud = hechos;
        codigo
    };
    crate::panico::capturar(cuerpo).unwrap_or(ERR_IO)
}

/// `SSLWriteFunc`. Captura los pánicos igual que [`leer_socket`].
unsafe extern "C" fn escribir_socket(
    conexion: *const c_void,
    datos: *const c_void,
    longitud: *mut usize,
) -> CodigoOs {
    // SAFETY: como en [`leer_socket`]; `datos` tiene `*longitud` bytes legibles.
    let cuerpo = || unsafe {
        let conducto = &mut *conexion.cast_mut().cast::<Conducto>();
        let origen = std::slice::from_raw_parts(datos.cast::<u8>(), *longitud);
        let (hechos, codigo) = conducto.escribir(origen);
        *longitud = hechos;
        codigo
    };
    crate::panico::capturar(cuerpo).unwrap_or(ERR_IO)
}

/// Contexto de Secure Transport dueño de su conducto (y por tanto del socket).
pub(super) struct Contexto {
    ctx: ContextoSsl,
    /// De `Box::into_raw`; se recupera y suelta en `Drop`, después del contexto.
    conducto: *mut Conducto,
}

// SAFETY: un `SSLContext` puede usarse desde cualquier hilo mientras no sea a la vez, y el
// conducto es propiedad exclusiva del contexto. `Contexto` no es `Clone` y toda E/S toma
// `&mut self`, así que el préstamo de Rust impide el uso concurrente.
unsafe impl Send for Contexto {}

impl Contexto {
    /// Contexto de cliente sobre `tcp`, con SNI y validación de `nombre` y TLS 1.2 como mínimo.
    ///
    /// # Errors
    ///
    /// [`ErrorTls::Sistema`] si Secure Transport rechaza la creación o algún ajuste.
    pub(super) fn cliente(tcp: TcpStream, nombre: &str) -> Result<Contexto, ErrorTls> {
        // SAFETY: asignador nulo = el de por defecto; las constantes son las de la cabecera.
        let ctx = unsafe { SSLCreateContext(std::ptr::null(), LADO_CLIENTE, TIPO_FLUJO) };
        if ctx.is_null() {
            return Err(ErrorTls::Sistema {
                detalle: "SSLCreateContext".to_string(),
            });
        }
        let conducto = Box::into_raw(Box::new(Conducto {
            tcp,
            error: None,
            bloqueo: Interes::Lectura,
        }));
        // Desde aquí `Drop` libera contexto y conducto, también si un ajuste falla.
        let contexto = Contexto { ctx, conducto };
        // SAFETY: cumple las cuatro llamadas: `ctx` vivo. Las funciones de E/S tienen la firma de
        // `SSLReadFunc`/`SSLWriteFunc`; el conducto vive tanto como el contexto; el nombre se
        // copia (no se retiene) y su longitud es la de `nombre`.
        let ajustes = unsafe {
            [
                (
                    "SSLSetIOFuncs",
                    SSLSetIOFuncs(ctx, leer_socket, escribir_socket),
                ),
                (
                    "SSLSetConnection",
                    SSLSetConnection(ctx, conducto.cast_const().cast()),
                ),
                (
                    "SSLSetPeerDomainName",
                    SSLSetPeerDomainName(ctx, nombre.as_ptr().cast(), nombre.len()),
                ),
                (
                    "SSLSetProtocolVersionMin",
                    SSLSetProtocolVersionMin(ctx, TLS_1_2),
                ),
            ]
        };
        for (que, codigo) in ajustes {
            if codigo != NO_ERR {
                return Err(ErrorTls::Sistema {
                    detalle: format!("{que}: OSStatus {codigo}"),
                });
            }
        }
        Ok(contexto)
    }

    pub(super) fn tcp(&self) -> &TcpStream {
        // SAFETY: el conducto vive tanto como `self` y Secure Transport solo lo toca dentro de
        // llamadas con `&mut self`, que no pueden coexistir con este préstamo compartido.
        unsafe { &(*self.conducto).tcp }
    }

    /// Un paso del apretón.
    pub(super) fn apreton(&mut self) -> Estado {
        // SAFETY: `ctx` vivo y configurado.
        Estado::de(unsafe { SSLHandshake(self.ctx) })
    }

    /// `SSLRead`: bytes descifrados y estado (puede haber bytes Y un estado de fin o espera).
    pub(super) fn leer(&mut self, destino: &mut [u8]) -> (usize, Estado) {
        let mut hechos = 0;
        // SAFETY: `ctx` vivo; `destino` admite `len` bytes y está prestado en exclusiva.
        let codigo = unsafe {
            SSLRead(
                self.ctx,
                destino.as_mut_ptr().cast(),
                destino.len(),
                &mut hechos,
            )
        };
        (hechos.min(destino.len()), Estado::de(codigo))
    }

    /// `SSLWrite`: bytes aceptados y estado.
    pub(super) fn escribir(&mut self, datos: &[u8]) -> (usize, Estado) {
        let mut hechos = 0;
        // SAFETY: `ctx` vivo; `datos` tiene `len` bytes legibles durante la llamada.
        let codigo = unsafe { SSLWrite(self.ctx, datos.as_ptr().cast(), datos.len(), &mut hechos) };
        (hechos.min(datos.len()), Estado::de(codigo))
    }

    /// Manda el aviso de cierre.
    pub(super) fn cerrar(&mut self) -> Estado {
        // SAFETY: `ctx` vivo.
        Estado::de(unsafe { SSLClose(self.ctx) })
    }

    /// Bytes ya descifrados que Secure Transport guarda.
    pub(super) fn en_bufer(&self) -> usize {
        let mut tamano = 0;
        // SAFETY: `ctx` vivo; solo consulta.
        let codigo = unsafe { SSLGetBufferedReadSize(self.ctx, &mut tamano) };
        if codigo == NO_ERR {
            tamano
        } else {
            0
        }
    }

    /// Versión negociada (`kTLSProtocol12`...), si el sistema la da.
    pub(super) fn version(&self) -> Option<c_int> {
        let mut version = 0;
        // SAFETY: `ctx` vivo; solo consulta.
        let codigo = unsafe { SSLGetNegotiatedProtocolVersion(self.ctx, &mut version) };
        (codigo == NO_ERR).then_some(version)
    }

    /// Hacia dónde se bloqueó la última E/S del socket.
    pub(super) fn bloqueo(&self) -> Interes {
        // SAFETY: como en [`Contexto::tcp`].
        unsafe { (*self.conducto).bloqueo }
    }

    /// El error de E/S que provocó el último fallo, si lo hubo (y lo retira).
    pub(super) fn tomar_error(&mut self) -> Option<io::Error> {
        // SAFETY: `&mut self`: nadie más toca el conducto ahora.
        unsafe { (*self.conducto).error.take() }
    }
}

impl Drop for Contexto {
    fn drop(&mut self) {
        // SAFETY: `ctx` lo creó `SSLCreateContext` y se suelta una sola vez; después ya no hay
        // llamadas que usen el conducto, que vino de `Box::into_raw` y se recupera aquí una vez.
        unsafe {
            CFRelease(self.ctx.cast_const());
            drop(Box::from_raw(self.conducto));
        }
    }
}
