//! Apretón de SChannel: credenciales con TLS 1.2 como mínimo y validación automática del sistema,
//! el lazo de `InitializeSecurityContextA` (el mismo para el apretón inicial y para lo que el
//! servidor mande después: renegociación o tickets de TLS 1.3) y el aviso de cierre.

#![expect(
    unsafe_code,
    reason = "frontera con el sistema operativo: llamadas a SSPI/SChannel"
)]

use std::ffi::{c_char, c_void, CStr};
use std::net::TcpStream;
use std::time::Instant;

use super::estado::{error_de, inesperado, Estado, TipoBufer};
use super::ffi::{
    AcquireCredentialsHandleA, ApplyControlToken, Contexto, Credenciales,
    InitializeSecurityContextA, QueryContextAttributesA, SalidaToken, SchCredentials, SchannelCred,
    SecBuffer, SecBufferDesc, SecHandle, TamanosFlujo, TlsParameters, ISC_REQ_ALLOCATE_MEMORY,
    ISC_REQ_CONFIDENTIALITY, ISC_REQ_REPLAY_DETECT, ISC_REQ_SEQUENCE_DETECT, ISC_REQ_STREAM,
    ISC_RET_CONFIDENTIALITY, SCHANNEL_CRED_VERSION, SCHANNEL_SHUTDOWN, SCH_CREDENTIALS_VERSION,
    SCH_CRED_AUTO_CRED_VALIDATION, SCH_CRED_IGNORE_NO_REVOCATION_CHECK,
    SCH_CRED_IGNORE_REVOCATION_OFFLINE, SCH_CRED_NO_DEFAULT_CREDS,
    SCH_CRED_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT, SCH_USE_STRONG_CRYPTO, SECBUFFER_TOKEN,
    SECPKG_ATTR_STREAM_SIZES, SECPKG_CRED_OUTBOUND, SP_PROT_TLS1_2_CLIENT, SP_PROT_TLS1_3_CLIENT,
    UNISP_NAME,
};
use crate::red::tls::{enviar_todo, recibir, ErrorTls};

/// Lo que se pide al contexto. Sin `ISC_REQ_MANUAL_CRED_VALIDATION`: la cadena y el nombre los
/// valida SChannel dentro del apretón y un fallo sale como error del propio apretón.
const PETICION: u32 = ISC_REQ_SEQUENCE_DETECT
    | ISC_REQ_REPLAY_DETECT
    | ISC_REQ_CONFIDENTIALITY
    | ISC_REQ_ALLOCATE_MEMORY
    | ISC_REQ_STREAM;

/// Banderas de las credenciales:
/// - `AUTO_CRED_VALIDATION` (y NUNCA `MANUAL_CRED_VALIDATION` ni `NO_SERVERNAME_CHECK`): el
///   sistema valida cadena, caducidad y nombre contra sus raíces; es la garantía de seguridad.
/// - Revocación «lo mejor posible»: un certificado revocado falla; si la lista de revocación no
///   se puede consultar (sin red hacia el emisor), se sigue, como hacen los navegadores.
/// - `NO_DEFAULT_CREDS`: jamás se ofrece un certificado de cliente del usuario.
/// - `USE_STRONG_CRYPTO`: fuera los cifrados débiles.
const BANDERAS: u32 = SCH_CRED_AUTO_CRED_VALIDATION
    | SCH_CRED_NO_DEFAULT_CREDS
    | SCH_CRED_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT
    | SCH_CRED_IGNORE_NO_REVOCATION_CHECK
    | SCH_CRED_IGNORE_REVOCATION_OFFLINE
    | SCH_USE_STRONG_CRYPTO;

/// Protocolos permitidos: TLS 1.2 y 1.3. Todo lo demás (SSL, TLS 1.0 y 1.1) queda fuera.
const PROTOCOLOS: u32 = SP_PROT_TLS1_2_CLIENT | SP_PROT_TLS1_3_CLIENT;

/// Tope de vueltas del lazo de apretón (un apretón real da 2 o 3).
const VUELTAS_MAX: usize = 64;
/// Tope de bytes de apretón pendientes de procesar (cadenas de certificados largas incluidas).
const TOPE_APRETON: usize = 256 * 1024;
/// Bytes que se piden al socket en cada lectura del apretón.
const TROZO: usize = 16 * 1024;

/// Credenciales de cliente. Primero la estructura moderna (`SCH_CREDENTIALS`, TLS 1.3); si el
/// sistema no la entiende (Windows anterior a la 10 1809), la clásica limitada a TLS 1.2.
pub(super) fn credenciales() -> Result<Credenciales, ErrorTls> {
    match credenciales_modernas() {
        Ok(c) => Ok(c),
        Err(_) => credenciales_clasicas(),
    }
}

fn credenciales_modernas() -> Result<Credenciales, ErrorTls> {
    let mut parametros = TlsParameters {
        num_alpn: 0,
        alpn: std::ptr::null_mut(),
        protocolos_desactivados: !PROTOCOLOS,
        num_cifrados_desactivados: 0,
        cifrados_desactivados: std::ptr::null_mut(),
        banderas: 0,
    };
    let mut datos = SchCredentials {
        version: SCH_CREDENTIALS_VERSION,
        formato: 0,
        num_certificados: 0,
        certificados: std::ptr::null_mut(),
        almacen_raices: std::ptr::null_mut(),
        num_mapeadores: 0,
        mapeadores: std::ptr::null_mut(),
        vida_sesion: 0,
        banderas: BANDERAS,
        num_parametros: 1,
        parametros: &mut parametros,
    };
    adquirir((&mut datos as *mut SchCredentials).cast())
}

fn credenciales_clasicas() -> Result<Credenciales, ErrorTls> {
    let mut datos = SchannelCred {
        version: SCHANNEL_CRED_VERSION,
        num_certificados: 0,
        certificados: std::ptr::null_mut(),
        almacen_raices: std::ptr::null_mut(),
        num_mapeadores: 0,
        mapeadores: std::ptr::null_mut(),
        num_algoritmos: 0,
        algoritmos: std::ptr::null_mut(),
        protocolos_activos: SP_PROT_TLS1_2_CLIENT,
        fuerza_minima: 0,
        fuerza_maxima: 0,
        vida_sesion: 0,
        banderas: BANDERAS,
        formato: 0,
    };
    adquirir((&mut datos as *mut SchannelCred).cast())
}

fn adquirir(datos: *mut c_void) -> Result<Credenciales, ErrorTls> {
    let mut manejador = SecHandle::default();
    // SAFETY: `UNISP_NAME` termina en nulo; `datos` apunta a una estructura de credenciales
    // viva en el marco de quien llama (con sus punteros internos también vivos) que SChannel
    // solo lee durante la llamada; `manejador` es exclusivo y recibe la credencial; los punteros
    // opcionales van nulos.
    let codigo = unsafe {
        AcquireCredentialsHandleA(
            std::ptr::null(),
            UNISP_NAME.as_ptr().cast::<c_char>(),
            SECPKG_CRED_OUTBOUND,
            std::ptr::null_mut(),
            datos,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut manejador,
            std::ptr::null_mut(),
        )
    };
    match Estado::de(codigo) {
        Estado::Ok => Ok(Credenciales(manejador)),
        Estado::Fallo(c) => Err(error_de(c)),
        otro @ (Estado::ContinuarNegociacion
        | Estado::MensajeIncompleto
        | Estado::Renegociar
        | Estado::ContextoCaducado
        | Estado::CredencialesIncompletas
        | Estado::Aviso(_)) => Err(inesperado("AcquireCredentialsHandle", otro)),
    }
}

/// Primera llamada del apretón (crea el contexto y deja el `ClientHello`, que se envía) y lazo
/// hasta completarlo. Devuelve el contexto y deja en `cifrado` lo que llegó tras el apretón.
pub(super) fn apreton_inicial(
    tcp: &mut TcpStream,
    credenciales: &mut Credenciales,
    nombre: &CStr,
    cifrado: &mut Vec<u8>,
    limite: Instant,
) -> Result<Contexto, ErrorTls> {
    let mut manejador = SecHandle::default();
    let mut salida = SalidaToken::nueva();
    let mut desc_salida = SecBufferDesc::de(&mut salida.bufer);
    let mut atributos = 0u32;
    // SAFETY: credencial válida y exclusiva; sin contexto previo (nulo) ni entrada; `nombre`
    // termina en nulo y vive durante la llamada; `manejador`, `desc_salida` (que apunta a
    // `salida.bufer`, vivo) y `atributos` son exclusivos y SChannel escribe en ellos.
    let codigo = unsafe {
        InitializeSecurityContextA(
            credenciales.puntero(),
            std::ptr::null_mut(),
            nombre.as_ptr(),
            PETICION,
            0,
            0,
            std::ptr::null_mut(),
            0,
            &mut manejador,
            &mut desc_salida,
            &mut atributos,
            std::ptr::null_mut(),
        )
    };
    let mut contexto = match Estado::de(codigo) {
        Estado::ContinuarNegociacion => Contexto(manejador),
        Estado::Fallo(c) => return Err(error_de(c)),
        otro @ (Estado::Ok
        | Estado::MensajeIncompleto
        | Estado::Renegociar
        | Estado::ContextoCaducado
        | Estado::CredencialesIncompletas
        | Estado::Aviso(_)) => return Err(inesperado("el primer paso del apretón", otro)),
    };
    enviar_todo(tcp, salida.bytes(), Some(limite))?;
    drop(salida);
    continuar(
        tcp,
        credenciales,
        &mut contexto,
        nombre,
        cifrado,
        Some(limite),
    )?;
    Ok(contexto)
}

/// Lazo de apretón sobre un contexto existente, con `cifrado` como entrada (lo ya recibido; si
/// está vacío, se lee primero). Al terminar, `cifrado` conserva los bytes que siguen al apretón
/// (datos de aplicación ya enviados por el servidor).
///
/// Con `limite` el socket está en modo no bloqueante y cada espera lo respeta; sin él (a mitad de
/// conexión) lo acota el plazo de inactividad del socket.
pub(super) fn continuar(
    tcp: &mut TcpStream,
    credenciales: &mut Credenciales,
    contexto: &mut Contexto,
    nombre: &CStr,
    cifrado: &mut Vec<u8>,
    limite: Option<Instant>,
) -> Result<(), ErrorTls> {
    let mut leer = cifrado.is_empty();
    for _ in 0..VUELTAS_MAX {
        if leer {
            leer_mas(tcp, cifrado, limite)?;
        }
        let usados = u32::try_from(cifrado.len()).map_err(|_| demasiado_grande())?;
        let mut entrada = [
            SecBuffer::nuevo(SECBUFFER_TOKEN, usados, cifrado.as_mut_ptr().cast()),
            SecBuffer::vacio(),
        ];
        let mut desc_entrada = SecBufferDesc::de(&mut entrada);
        let mut salida = SalidaToken::nueva();
        let mut desc_salida = SecBufferDesc::de(&mut salida.bufer);
        let mut atributos = 0u32;
        let ctx = contexto.puntero();
        // SAFETY: credencial y contexto válidos y exclusivos (el mismo manejador como contexto
        // de entrada y de salida, como pide SSPI); `desc_entrada` describe `cifrado` (vivo, sin
        // otros préstamos, `usados` bytes) y un búfer vacío que SChannel rellena; `nombre`
        // termina en nulo; la salida la reserva SChannel y la libera `SalidaToken`.
        let codigo = unsafe {
            InitializeSecurityContextA(
                credenciales.puntero(),
                ctx,
                nombre.as_ptr(),
                PETICION,
                0,
                0,
                &mut desc_entrada,
                0,
                ctx,
                &mut desc_salida,
                &mut atributos,
                std::ptr::null_mut(),
            )
        };
        let estado = Estado::de(codigo);
        match estado {
            Estado::Ok | Estado::ContinuarNegociacion => {
                enviar_todo(tcp, salida.bytes(), limite)?;
                let [_, segundo] = &entrada;
                let sobrante = match TipoBufer::de(segundo.tipo) {
                    TipoBufer::Sobrante => segundo.tamano as usize,
                    TipoBufer::Vacio
                    | TipoBufer::Datos
                    | TipoBufer::Token
                    | TipoBufer::Faltan
                    | TipoBufer::Cabecera
                    | TipoBufer::Cola
                    | TipoBufer::Alerta
                    | TipoBufer::Otro(_) => 0,
                };
                conservar_cola(cifrado, sobrante)?;
                if estado == Estado::Ok {
                    if atributos & ISC_RET_CONFIDENTIALITY == 0 {
                        return Err(ErrorTls::Negociacion {
                            detalle: "el contexto no garantiza confidencialidad".to_string(),
                        });
                    }
                    return Ok(());
                }
                leer = sobrante == 0;
            }
            Estado::MensajeIncompleto => leer = true,
            Estado::CredencialesIncompletas => {
                return Err(ErrorTls::Negociacion {
                    detalle: "el servidor exige un certificado de cliente".to_string(),
                })
            }
            Estado::Fallo(c) => return Err(error_de(c)),
            otro @ (Estado::Renegociar | Estado::ContextoCaducado | Estado::Aviso(_)) => {
                return Err(inesperado("el apretón", otro))
            }
        }
    }
    Err(ErrorTls::Negociacion {
        detalle: "el apretón no terminó en el número máximo de vueltas".to_string(),
    })
}

/// Tamaños de cabecera, cola y mensaje máximo del registro (tras el apretón).
pub(super) fn tamanos(contexto: &mut Contexto) -> Result<TamanosFlujo, ErrorTls> {
    let mut tamanos = TamanosFlujo::default();
    // SAFETY: contexto válido y exclusivo; `tamanos` es la estructura que corresponde a
    // `SECPKG_ATTR_STREAM_SIZES` y SChannel solo escribe en ella.
    let codigo = unsafe {
        QueryContextAttributesA(
            contexto.puntero(),
            SECPKG_ATTR_STREAM_SIZES,
            (&mut tamanos as *mut TamanosFlujo).cast(),
        )
    };
    match Estado::de(codigo) {
        Estado::Ok if tamanos.maximo_mensaje > 0 => Ok(tamanos),
        Estado::Fallo(c) => Err(error_de(c)),
        otro @ (Estado::Ok
        | Estado::ContinuarNegociacion
        | Estado::MensajeIncompleto
        | Estado::Renegociar
        | Estado::ContextoCaducado
        | Estado::CredencialesIncompletas
        | Estado::Aviso(_)) => Err(inesperado("los tamaños del flujo", otro)),
    }
}

/// Compone el aviso de cierre (`close_notify`) y lo envía.
pub(super) fn aviso_de_cierre(
    tcp: &mut TcpStream,
    credenciales: &mut Credenciales,
    contexto: &mut Contexto,
    nombre: &CStr,
) -> Result<(), ErrorTls> {
    let mut orden = SCHANNEL_SHUTDOWN;
    let mut control = [SecBuffer::nuevo(
        SECBUFFER_TOKEN,
        4,
        (&mut orden as *mut u32).cast(),
    )];
    let mut desc_control = SecBufferDesc::de(&mut control);
    // SAFETY: contexto válido y exclusivo; `desc_control` describe un búfer de 4 bytes con
    // `SCHANNEL_SHUTDOWN`, vivo durante la llamada.
    let codigo = unsafe { ApplyControlToken(contexto.puntero(), &mut desc_control) };
    match Estado::de(codigo) {
        Estado::Ok => {}
        Estado::Fallo(c) => return Err(error_de(c)),
        otro @ (Estado::ContinuarNegociacion
        | Estado::MensajeIncompleto
        | Estado::Renegociar
        | Estado::ContextoCaducado
        | Estado::CredencialesIncompletas
        | Estado::Aviso(_)) => return Err(inesperado("ApplyControlToken", otro)),
    }
    let mut salida = SalidaToken::nueva();
    let mut desc_salida = SecBufferDesc::de(&mut salida.bufer);
    let mut atributos = 0u32;
    let ctx = contexto.puntero();
    // SAFETY: como en `continuar`, sin entrada (nula): SChannel compone la alerta de cierre en un
    // búfer que reserva y libera `SalidaToken`.
    let codigo = unsafe {
        InitializeSecurityContextA(
            credenciales.puntero(),
            ctx,
            nombre.as_ptr(),
            PETICION,
            0,
            0,
            std::ptr::null_mut(),
            0,
            ctx,
            &mut desc_salida,
            &mut atributos,
            std::ptr::null_mut(),
        )
    };
    match Estado::de(codigo) {
        Estado::Ok | Estado::ContinuarNegociacion => enviar_todo(tcp, salida.bytes(), None),
        Estado::Fallo(c) => Err(error_de(c)),
        otro @ (Estado::MensajeIncompleto
        | Estado::Renegociar
        | Estado::ContextoCaducado
        | Estado::CredencialesIncompletas
        | Estado::Aviso(_)) => Err(inesperado("el aviso de cierre", otro)),
    }
}

/// Lee del socket y añade a `cifrado`. Un cierre del servidor a mitad de apretón es un fallo de
/// negociación (así responden muchos servidores que no admiten nuestras versiones).
fn leer_mas(
    tcp: &mut TcpStream,
    cifrado: &mut Vec<u8>,
    limite: Option<Instant>,
) -> Result<(), ErrorTls> {
    if cifrado.len() >= TOPE_APRETON {
        return Err(demasiado_grande());
    }
    let antes = cifrado.len();
    cifrado.resize(antes + TROZO.min(TOPE_APRETON - antes), 0);
    let leidos = recibir(tcp, cifrado.get_mut(antes..).unwrap_or(&mut []), limite);
    let leidos = match leidos {
        Ok(n) => n,
        Err(e) => {
            cifrado.truncate(antes);
            return Err(e);
        }
    };
    cifrado.truncate(antes + leidos);
    if leidos == 0 {
        return Err(ErrorTls::Negociacion {
            detalle: "el servidor cerró la conexión durante el apretón".to_string(),
        });
    }
    Ok(())
}

/// Deja en `v` solo sus últimos `sobrante` bytes (los que SChannel no procesó).
pub(super) fn conservar_cola(v: &mut Vec<u8>, sobrante: usize) -> Result<(), ErrorTls> {
    let Some(inicio) = v.len().checked_sub(sobrante) else {
        return Err(ErrorTls::Sistema {
            detalle: "SChannel señaló más bytes sobrantes que los recibidos".to_string(),
        });
    };
    v.drain(..inicio);
    Ok(())
}

fn demasiado_grande() -> ErrorTls {
    ErrorTls::Negociacion {
        detalle: "mensaje de apretón mayor que el tope".to_string(),
    }
}
