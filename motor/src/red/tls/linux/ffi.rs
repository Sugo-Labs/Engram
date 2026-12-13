//! Frontera con `libssl` (OpenSSL 3 o 1.1) cargada EN EJECUCIÓN con `dlopen`: el binario no
//! enlaza OpenSSL, así que arranca en cualquier Linux y los parches de seguridad llegan con el
//! paquete del sistema. Si la biblioteca no está (Alpine sin `libssl`, imágenes mínimas), la
//! salida cifrada falla con [`ErrorTls::SinBiblioteca`] y el resto del motor sigue.
//!
//! Abrir la biblioteca y buscar símbolos es de [`crate::biblioteca`] (dueño común de la carga
//! dinámica). Aquí vive el resto del `unsafe` de Linux: la conversión tipada de cada símbolo, la
//! tabla de funciones, los manejadores con liberación automática ([`Contexto`], [`Ssl`]) y las
//! operaciones sobre ellos, que se ofrecen seguras. Las funciones de `libcrypto` (`ERR_*`,
//! `X509_*`) se resuelven a través de `libssl`: la búsqueda incluye las dependencias que se
//! cargaron con ella.

#![expect(
    unsafe_code,
    reason = "frontera con el sistema operativo: libssl cargada en ejecución"
)]

use std::ffi::{c_char, c_int, c_long, c_ulong, c_void, CStr};
use std::io;
use std::os::fd::RawFd;
use std::sync::OnceLock;

use super::estado::{Codigo, Fallo};
use crate::biblioteca::{self, Biblioteca};
use crate::red::tls::ErrorTls;

/// Sonames por orden de preferencia. Sin el `libssl.so` genérico: es un enlace de desarrollo y
/// su versión (y por tanto su ABI) no está fijada.
const BIBLIOTECAS: [&str; 2] = ["libssl.so.3", "libssl.so.1.1"];

/// `SSL_VERIFY_PEER`: el cliente aborta el apretón si la validación falla.
const SSL_VERIFY_PEER: c_int = 1;
/// `SSL_CTRL_SET_MIN_PROTO_VERSION` (macro `SSL_CTX_set_min_proto_version`).
const SSL_CTRL_SET_MIN_PROTO_VERSION: c_int = 123;
/// `SSL_CTRL_SET_TLSEXT_HOSTNAME` (macro `SSL_set_tlsext_host_name`, el SNI).
const SSL_CTRL_SET_TLSEXT_HOSTNAME: c_int = 55;
/// `TLSEXT_NAMETYPE_host_name`.
const TLSEXT_NAMETYPE_HOST_NAME: c_long = 0;
/// `TLS1_2_VERSION`.
pub(super) const TLS1_2_VERSION: c_int = 0x0303;

/// `SSL*` y `SSL_CTX*`: punteros opacos.
type Puntero = *mut c_void;

/// Funciones de OpenSSL usadas, con la firma común a las series 1.1 y 3.
pub(super) struct Libssl {
    tls_client_method: unsafe extern "C" fn() -> *const c_void,
    ctx_new: unsafe extern "C" fn(*const c_void) -> Puntero,
    ctx_free: unsafe extern "C" fn(Puntero),
    ctx_set_default_verify_paths: unsafe extern "C" fn(Puntero) -> c_int,
    ctx_set_verify: unsafe extern "C" fn(Puntero, c_int, *const c_void),
    ctx_ctrl: unsafe extern "C" fn(Puntero, c_int, c_long, *mut c_void) -> c_long,
    ssl_new: unsafe extern "C" fn(Puntero) -> Puntero,
    ssl_free: unsafe extern "C" fn(Puntero),
    ssl_set_fd: unsafe extern "C" fn(Puntero, c_int) -> c_int,
    ssl_ctrl: unsafe extern "C" fn(Puntero, c_int, c_long, *mut c_void) -> c_long,
    ssl_set1_host: unsafe extern "C" fn(Puntero, *const c_char) -> c_int,
    ssl_connect: unsafe extern "C" fn(Puntero) -> c_int,
    ssl_read: unsafe extern "C" fn(Puntero, *mut c_void, c_int) -> c_int,
    ssl_write: unsafe extern "C" fn(Puntero, *const c_void, c_int) -> c_int,
    ssl_shutdown: unsafe extern "C" fn(Puntero) -> c_int,
    ssl_pending: unsafe extern "C" fn(Puntero) -> c_int,
    ssl_get_error: unsafe extern "C" fn(Puntero, c_int) -> c_int,
    ssl_get_verify_result: unsafe extern "C" fn(Puntero) -> c_long,
    ssl_version: unsafe extern "C" fn(Puntero) -> c_int,
    /// `SSL_get1_peer_certificate` (serie 3) o `SSL_get_peer_certificate` (serie 1.1): las dos
    /// devuelven una referencia propia que se suelta con `X509_free`.
    ssl_get_peer_certificate: unsafe extern "C" fn(Puntero) -> *mut c_void,
    x509_free: unsafe extern "C" fn(*mut c_void),
    x509_verify_cert_error_string: unsafe extern "C" fn(c_long) -> *const c_char,
    err_get_error: unsafe extern "C" fn() -> c_ulong,
    err_error_string_n: unsafe extern "C" fn(c_ulong, *mut c_char, usize),
    err_clear_error: unsafe extern "C" fn(),
}

static LIBSSL: OnceLock<Result<Libssl, String>> = OnceLock::new();

/// La biblioteca, cargada la primera vez que se pide (y nunca descargada: vive lo que el proceso).
///
/// # Errors
///
/// [`ErrorTls::SinBiblioteca`] si no hay `libssl` de la serie 3 ni 1.1, o le falta un símbolo.
pub(super) fn libssl() -> Result<&'static Libssl, ErrorTls> {
    LIBSSL
        .get_or_init(cargar)
        .as_ref()
        .map_err(|detalle| ErrorTls::SinBiblioteca {
            detalle: detalle.clone(),
        })
}

fn cargar() -> Result<Libssl, String> {
    let mut fallos = Vec::new();
    for nombre in BIBLIOTECAS {
        // Abrir `libssl` ejecuta sus constructores, que dejan OpenSSL inicializado (las series
        // 1.1 y 3 se autoinicializan).
        let biblioteca = match biblioteca::abrir(nombre) {
            Ok(b) => b,
            Err(detalle) => {
                fallos.push(format!("{nombre}: {detalle}"));
                continue;
            }
        };
        // SAFETY: `biblioteca` es una `libssl` de la serie 3 o 1.1 (por su soname).
        match unsafe { Libssl::de(&biblioteca) } {
            Ok(l) => return Ok(l),
            Err(e) => fallos.push(format!("{nombre}: {e}")),
        }
    }
    Err(fallos.join("; "))
}

/// Resuelve un símbolo como puntero a función.
///
/// # Safety
///
/// `T` es un `unsafe extern "C" fn` con la firma exacta del símbolo `nombre` en la ABI de
/// OpenSSL.
unsafe fn simbolo<T: Copy>(biblioteca: &Biblioteca, nombre: &CStr) -> Result<T, String> {
    let p = biblioteca.simbolo(nombre);
    if p.is_null() {
        return Err(format!("falta el símbolo {}", nombre.to_string_lossy()));
    }
    if size_of::<T>() != size_of::<*mut c_void>() {
        return Err("tipo de símbolo con tamaño distinto de un puntero".to_string());
    }
    // SAFETY: mismo tamaño (comprobado) y, por el contrato de esta función, `T` es el puntero a
    // función con la firma del símbolo: en las plataformas POSIX un puntero de `dlsym` a una
    // función es convertible a puntero a función.
    Ok(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&p) })
}

impl Libssl {
    /// # Safety
    ///
    /// `b` es una `libssl` de la serie 1.1 o 3.
    unsafe fn de(b: &Biblioteca) -> Result<Libssl, String> {
        // SAFETY: cumple el contrato de `simbolo` en todas las llamadas: `b` es una `libssl` 1.1 o 3
        // (contrato de esta función) y el tipo de cada campo (`T`, inferido de él) es la firma
        // documentada de OpenSSL para ese símbolo, común a las dos series. Con la forma
        // `SAFETY (...)` Clippy no reconocía el comentario (`undocumented_unsafe_blocks`).
        unsafe {
            let ssl_get_peer_certificate = simbolo(b, c"SSL_get1_peer_certificate")
                .or_else(|_| simbolo(b, c"SSL_get_peer_certificate"))?;
            Ok(Libssl {
                tls_client_method: simbolo(b, c"TLS_client_method")?,
                ctx_new: simbolo(b, c"SSL_CTX_new")?,
                ctx_free: simbolo(b, c"SSL_CTX_free")?,
                ctx_set_default_verify_paths: simbolo(b, c"SSL_CTX_set_default_verify_paths")?,
                ctx_set_verify: simbolo(b, c"SSL_CTX_set_verify")?,
                ctx_ctrl: simbolo(b, c"SSL_CTX_ctrl")?,
                ssl_new: simbolo(b, c"SSL_new")?,
                ssl_free: simbolo(b, c"SSL_free")?,
                ssl_set_fd: simbolo(b, c"SSL_set_fd")?,
                ssl_ctrl: simbolo(b, c"SSL_ctrl")?,
                ssl_set1_host: simbolo(b, c"SSL_set1_host")?,
                ssl_connect: simbolo(b, c"SSL_connect")?,
                ssl_read: simbolo(b, c"SSL_read")?,
                ssl_write: simbolo(b, c"SSL_write")?,
                ssl_shutdown: simbolo(b, c"SSL_shutdown")?,
                ssl_pending: simbolo(b, c"SSL_pending")?,
                ssl_get_error: simbolo(b, c"SSL_get_error")?,
                ssl_get_verify_result: simbolo(b, c"SSL_get_verify_result")?,
                ssl_version: simbolo(b, c"SSL_version")?,
                ssl_get_peer_certificate,
                x509_free: simbolo(b, c"X509_free")?,
                x509_verify_cert_error_string: simbolo(b, c"X509_verify_cert_error_string")?,
                err_get_error: simbolo(b, c"ERR_get_error")?,
                err_error_string_n: simbolo(b, c"ERR_error_string_n")?,
                err_clear_error: simbolo(b, c"ERR_clear_error")?,
            })
        }
    }

    /// Vacía la cola de errores del hilo y la devuelve como texto.
    fn vaciar_cola(&self) -> String {
        let mut textos = Vec::new();
        // Cota: la cola es finita y cada vuelta la acorta; el tope protege de una cola anómala.
        for _ in 0..32 {
            // SAFETY: sin precondiciones; saca el error más antiguo de la cola del hilo.
            let codigo = unsafe { (self.err_get_error)() };
            if codigo == 0 {
                break;
            }
            let mut bufer = [0 as c_char; 256];
            // SAFETY: escribe como mucho `bufer.len()` bytes, terminados en nulo, en `bufer`.
            unsafe { (self.err_error_string_n)(codigo, bufer.as_mut_ptr(), bufer.len()) };
            // SAFETY: `ERR_error_string_n` deja siempre una cadena terminada en nulo dentro.
            textos.push(
                unsafe { CStr::from_ptr(bufer.as_ptr()) }
                    .to_string_lossy()
                    .into_owned(),
            );
        }
        // Lo que quede tras el tope no debe contaminar la próxima operación.
        // SAFETY: sin precondiciones.
        unsafe { (self.err_clear_error)() };
        textos.join("; ")
    }

    fn sistema(&self, que: &str) -> ErrorTls {
        ErrorTls::Sistema {
            detalle: format!("{que}: {}", self.vaciar_cola()),
        }
    }
}

/// `SSL_CTX` de cliente: raíces del sistema, validación obligatoria y TLS 1.2 como mínimo.
pub(super) struct Contexto {
    lib: &'static Libssl,
    ptr: Puntero,
}

impl Contexto {
    /// # Errors
    ///
    /// [`ErrorTls::Sistema`] si OpenSSL no pudo crear el contexto, cargar las raíces del sistema
    /// o fijar el mínimo de protocolo.
    pub(super) fn cliente(lib: &'static Libssl) -> Result<Contexto, ErrorTls> {
        // SAFETY: sin precondiciones; el método es estático dentro de la biblioteca.
        let metodo = unsafe { (lib.tls_client_method)() };
        // SAFETY: `metodo` lo dio `TLS_client_method`.
        let ptr = unsafe { (lib.ctx_new)(metodo) };
        if ptr.is_null() {
            return Err(lib.sistema("SSL_CTX_new"));
        }
        let contexto = Contexto { lib, ptr };
        // SAFETY: `ptr` es un `SSL_CTX` vivo (lo suelta `Drop`).
        if unsafe { (lib.ctx_set_default_verify_paths)(ptr) } != 1 {
            return Err(lib.sistema("no se pudieron cargar las raíces del sistema"));
        }
        // SAFETY: `ptr` vivo; sin función de validación propia (nulo): decide OpenSSL con las
        // raíces del sistema y, si falla, aborta el apretón.
        unsafe { (lib.ctx_set_verify)(ptr, SSL_VERIFY_PEER, std::ptr::null()) };
        // SAFETY: `ptr` vivo; la orden 123 toma la versión en `larg` y no usa `parg`.
        let minimo = unsafe {
            (lib.ctx_ctrl)(
                ptr,
                SSL_CTRL_SET_MIN_PROTO_VERSION,
                c_long::from(TLS1_2_VERSION),
                std::ptr::null_mut(),
            )
        };
        if minimo != 1 {
            return Err(lib.sistema("no se pudo exigir TLS 1.2 como mínimo"));
        }
        Ok(contexto)
    }
}

impl Drop for Contexto {
    fn drop(&mut self) {
        // SAFETY: `ptr` lo creó `SSL_CTX_new` y solo se suelta aquí. Las `SSL` creadas con él
        // guardan su propia referencia: soltarlo antes que ellas es válido.
        unsafe { (self.lib.ctx_free)(self.ptr) };
    }
}

/// `SSL` de una conexión, atado al descriptor de su `TcpStream` (que debe vivir más que él;
/// `SSL_free` no cierra el descriptor: `SSL_set_fd` lo ata sin propiedad).
pub(super) struct Ssl {
    lib: &'static Libssl,
    ptr: Puntero,
}

// SAFETY: en OpenSSL 1.1 y 3 un `SSL` puede usarse desde cualquier hilo mientras no se use desde
// dos a la vez; `Ssl` no es `Clone` y todas sus operaciones toman `&mut self` o leen estado
// inmutable tras el apretón, así que el préstamo de Rust impide el uso concurrente.
unsafe impl Send for Ssl {}

impl Ssl {
    /// Crea la sesión sobre `fd` con SNI y comprobación del nombre `nombre`.
    ///
    /// # Errors
    ///
    /// [`ErrorTls::Sistema`] si OpenSSL rechaza alguno de los ajustes.
    pub(super) fn nuevo(contexto: &Contexto, fd: RawFd, nombre: &CStr) -> Result<Ssl, ErrorTls> {
        let lib = contexto.lib;
        // SAFETY: `contexto.ptr` es un `SSL_CTX` vivo.
        let ptr = unsafe { (lib.ssl_new)(contexto.ptr) };
        if ptr.is_null() {
            return Err(lib.sistema("SSL_new"));
        }
        let ssl = Ssl { lib, ptr };
        // SAFETY: `ptr` vivo; `fd` es el descriptor abierto del `TcpStream` de la sesión.
        if unsafe { (lib.ssl_set_fd)(ptr, fd) } != 1 {
            return Err(lib.sistema("SSL_set_fd"));
        }
        // SAFETY: `ptr` vivo; la orden 55 copia la cadena C de `parg` (no la retiene).
        let sni = unsafe {
            (lib.ssl_ctrl)(
                ptr,
                SSL_CTRL_SET_TLSEXT_HOSTNAME,
                TLSEXT_NAMETYPE_HOST_NAME,
                nombre.as_ptr().cast_mut().cast(),
            )
        };
        if sni != 1 {
            return Err(lib.sistema("no se pudo fijar el SNI"));
        }
        // SAFETY: `ptr` vivo; `SSL_set1_host` copia el nombre y lo exige al certificado.
        if unsafe { (lib.ssl_set1_host)(ptr, nombre.as_ptr()) } != 1 {
            return Err(lib.sistema("no se pudo fijar el nombre a validar"));
        }
        Ok(ssl)
    }

    /// Un paso del apretón (`SSL_connect`).
    pub(super) fn conectar(&mut self) -> Result<usize, Fallo> {
        // SAFETY: `ptr` vivo y con descriptor atado.
        self.operar(|ssl, lib| unsafe { (lib.ssl_connect)(ssl) })
    }

    /// `SSL_read` hacia `destino` (hasta `c_int::MAX` bytes de una vez).
    pub(super) fn leer(&mut self, destino: &mut [u8]) -> Result<usize, Fallo> {
        let n = c_int::try_from(destino.len()).unwrap_or(c_int::MAX);
        let p = destino.as_mut_ptr().cast();
        // SAFETY: `p` apunta a `destino`, que admite al menos `n` bytes y está prestado en
        // exclusiva durante la llamada.
        self.operar(|ssl, lib| unsafe { (lib.ssl_read)(ssl, p, n) })
    }

    /// `SSL_write` de `datos` (hasta `c_int::MAX` bytes de una vez; sin escrituras parciales:
    /// devuelve todo lo pedido o un fallo).
    pub(super) fn escribir(&mut self, datos: &[u8]) -> Result<usize, Fallo> {
        let n = c_int::try_from(datos.len()).unwrap_or(c_int::MAX);
        let p = datos.as_ptr().cast();
        // SAFETY: `p` apunta a `datos`, con al menos `n` bytes legibles durante la llamada.
        self.operar(|ssl, lib| unsafe { (lib.ssl_write)(ssl, p, n) })
    }

    /// Manda el aviso de cierre. No espera el del servidor (0 de `SSL_shutdown` es éxito aquí).
    pub(super) fn cerrar(&mut self) -> Result<(), Fallo> {
        // SAFETY: `ptr` vivo.
        match self.operar(|ssl, lib| unsafe { (lib.ssl_shutdown)(ssl) }) {
            Ok(_) => Ok(()),
            Err(f) if f.retorno == 0 => Ok(()),
            Err(f) => Err(f),
        }
    }

    /// Bytes ya descifrados que OpenSSL guarda de un registro leído a medias.
    pub(super) fn pendiente(&self) -> usize {
        // SAFETY: `ptr` vivo; solo consulta.
        usize::try_from(unsafe { (self.lib.ssl_pending)(self.ptr) }).unwrap_or(0)
    }

    /// Resultado de la validación del certificado: `None` si fue bien; si no, el código
    /// `X509_V_ERR_*` y su texto.
    pub(super) fn verificacion(&self) -> Option<(c_long, String)> {
        // SAFETY: `ptr` vivo; solo consulta.
        let codigo = unsafe { (self.lib.ssl_get_verify_result)(self.ptr) };
        if codigo == 0 {
            return None;
        }
        // SAFETY: sin precondiciones; devuelve una cadena estática de la biblioteca.
        let texto = unsafe { (self.lib.x509_verify_cert_error_string)(codigo) };
        let texto = if texto.is_null() {
            String::new()
        } else {
            // SAFETY: no nulo: cadena C estática de OpenSSL.
            unsafe { CStr::from_ptr(texto) }
                .to_string_lossy()
                .into_owned()
        };
        Some((codigo, texto))
    }

    /// ¿El servidor presentó certificado? (Defensa en profundidad tras el apretón.)
    pub(super) fn tiene_certificado(&self) -> bool {
        // SAFETY: `ptr` vivo; la llamada devuelve una referencia propia o nulo.
        let certificado = unsafe { (self.lib.ssl_get_peer_certificate)(self.ptr) };
        if certificado.is_null() {
            return false;
        }
        // SAFETY: referencia propia recién obtenida; se suelta una sola vez.
        unsafe { (self.lib.x509_free)(certificado) };
        true
    }

    /// Versión negociada (`TLS1_2_VERSION`, `0x0304` para TLS 1.3...).
    pub(super) fn version(&self) -> c_int {
        // SAFETY: `ptr` vivo; solo consulta.
        unsafe { (self.lib.ssl_version)(self.ptr) }
    }

    /// Ejecuta una operación de E/S de OpenSSL con su protocolo de errores: cola vacía antes
    /// (la exige `SSL_get_error`), y si no devuelve positivo, el motivo, el `errno` y la cola.
    fn operar(&mut self, op: impl FnOnce(Puntero, &Libssl) -> c_int) -> Result<usize, Fallo> {
        // SAFETY: sin precondiciones.
        unsafe { (self.lib.err_clear_error)() };
        let retorno = op(self.ptr, self.lib);
        if let Ok(n) = usize::try_from(retorno) {
            if n > 0 {
                return Ok(n);
            }
        }
        // El `errno` se toma antes de cualquier otra llamada que pueda pisarlo.
        let os = io::Error::last_os_error();
        // SAFETY: `ptr` vivo y `retorno` es el de la última operación sobre él.
        let codigo = unsafe { (self.lib.ssl_get_error)(self.ptr, retorno) };
        Err(Fallo {
            codigo: Codigo::de(codigo),
            retorno,
            os,
            cola: self.lib.vaciar_cola(),
        })
    }
}

impl Drop for Ssl {
    fn drop(&mut self) {
        // SAFETY: `ptr` lo creó `SSL_new` y solo se suelta aquí (no cierra el descriptor).
        unsafe { (self.lib.ssl_free)(self.ptr) };
    }
}
