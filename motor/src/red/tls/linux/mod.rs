//! TLS de cliente con la `libssl` del sistema (OpenSSL 3 o 1.1) cargada en ejecución.
//!
//! Partes: [`ffi`] (carga dinámica, manejadores y operaciones seguras sobre ellos; todo el
//! `unsafe`) y [`estado`] (códigos de OpenSSL como `enum` y su clasificación). Aquí vive la
//! sesión: apretón no bloqueante con plazo, lectura, escritura y espera con plazo.
//!
//! `SIGPIPE`: OpenSSL escribe con `write`, que en un socket cerrado lo dispara. El arranque de
//! los ejecutables de Rust lo ignora (la escritura devuelve `EPIPE`); quien incruste el motor en
//! otro proceso debe hacer lo mismo.

use std::ffi::CString;
use std::io;
use std::net::TcpStream;
use std::os::fd::AsRawFd;
use std::time::Instant;

use super::entrada::{self, demasiadas_vueltas, Claro, Fin, Paso, VUELTAS_MAX};
use super::{esperar_turno, ErrorTls, MotivoCertificado};
use crate::red::espera::{esperar, Interes};

mod estado;
mod ffi;

use estado::{Codigo, Fallo};
use ffi::{Contexto, Ssl, TLS1_2_VERSION};

/// Sesión TLS sobre OpenSSL. El `SSL` se declara antes que el socket: se suelta primero.
pub(super) struct Sesion {
    ssl: Ssl,
    tcp: TcpStream,
    /// Descifrado por [`Sesion::esperar_datos`] y aún sin entregar.
    claro: Claro,
    fin: Fin,
    escritura_cerrada: bool,
}

impl Sesion {
    pub(super) fn conectar(
        tcp: TcpStream,
        nombre: &str,
        limite: Instant,
    ) -> Result<Sesion, ErrorTls> {
        let lib = ffi::libssl()?;
        let nombre_c = CString::new(nombre).map_err(|_| ErrorTls::NombreInvalido {
            nombre: nombre.to_string(),
        })?;
        // El contexto se suelta al salir: el `SSL` guarda su propia referencia.
        let contexto = Contexto::cliente(lib)?;
        let mut ssl = Ssl::nuevo(&contexto, tcp.as_raw_fd(), &nombre_c)?;
        // Apretón en modo no bloqueante para que cada espera respete `limite`; luego el socket
        // vuelve a bloqueante con sus plazos de inactividad intactos.
        tcp.set_nonblocking(true).map_err(ErrorTls::Io)?;
        apreton(&mut ssl, &tcp, limite)?;
        tcp.set_nonblocking(false).map_err(ErrorTls::Io)?;
        Ok(Sesion {
            ssl,
            tcp,
            claro: Claro::default(),
            fin: Fin::Abierta,
            escritura_cerrada: false,
        })
    }

    pub(super) fn leer(&mut self, destino: &mut [u8]) -> io::Result<usize> {
        if destino.is_empty() {
            return Ok(0);
        }
        if let Some(n) = self.claro.entregar(destino) {
            return Ok(n);
        }
        if let Some(r) = self.fin.lectura() {
            return r;
        }
        // Socket bloqueante: OpenSSL lee hasta tener un registro con datos o vencer la
        // inactividad del socket (que llega como «quiere leer» y aquí es fatal).
        let r = self.ssl.leer(destino);
        match self.paso(r)? {
            Paso::Datos(n) => Ok(n),
            Paso::SinDatosAun => Err(entrada::inactividad_vencida()),
            Paso::Fin => self.fin.lectura().unwrap_or(Ok(0)),
        }
    }

    pub(super) fn escribir(&mut self, datos: &[u8]) -> io::Result<usize> {
        if self.escritura_cerrada {
            return Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "la sesión TLS ya mandó su aviso de cierre",
            ));
        }
        if datos.is_empty() {
            return Ok(0);
        }
        self.ssl.escribir(datos).map_err(Fallo::a_io)
    }

    pub(super) fn vaciar(&mut self) -> io::Result<()> {
        io::Write::flush(&mut self.tcp)
    }

    pub(super) fn esperar_datos(&mut self, limite: Instant) -> io::Result<bool> {
        if self.claro.hay() || self.fin != Fin::Abierta || self.ssl.pendiente() > 0 {
            return Ok(true);
        }
        // Sin bloquear: un registro a medias en el socket no debe pasar de `limite`.
        self.tcp.set_nonblocking(true)?;
        let hay = self.esperar_sin_bloquear(limite);
        let restaurado = self.tcp.set_nonblocking(false);
        let hay = hay?;
        restaurado?;
        Ok(hay)
    }

    pub(super) fn cerrar(&mut self) -> Result<(), ErrorTls> {
        if self.escritura_cerrada {
            return Ok(());
        }
        self.escritura_cerrada = true;
        self.ssl.cerrar().map_err(|f| ErrorTls::Io(f.a_io()))
    }

    fn esperar_sin_bloquear(&mut self, limite: Instant) -> io::Result<bool> {
        let mut trozo = [0u8; 16 * 1024];
        for _ in 0..VUELTAS_MAX {
            if !esperar(&self.tcp, Interes::Lectura, limite)? {
                return Ok(false);
            }
            let r = self.ssl.leer(&mut trozo);
            match self.paso(r)? {
                Paso::Datos(n) => {
                    self.claro
                        .bufer()
                        .extend_from_slice(trozo.get(..n).unwrap_or(&[]));
                    return Ok(true);
                }
                Paso::Fin => return Ok(true),
                // Llegó parte de un registro, o uno sin datos (un ticket de sesión): a esperar.
                Paso::SinDatosAun => {}
            }
        }
        Err(demasiadas_vueltas())
    }

    /// Interpreta una lectura; anota en `fin` cómo terminó el flujo si terminó.
    fn paso(&mut self, r: Result<usize, Fallo>) -> io::Result<Paso> {
        let fallo = match r {
            Ok(n) => return Ok(Paso::Datos(n)),
            Err(f) => f,
        };
        match fallo.codigo {
            Codigo::QuiereLeer | Codigo::QuiereEscribir => Ok(Paso::SinDatosAun),
            Codigo::CierreLimpio => {
                self.fin = Fin::AvisoRecibido;
                Ok(Paso::Fin)
            }
            Codigo::Syscall if fallo.retorno == 0 => {
                self.fin = Fin::CorteSinAviso;
                Ok(Paso::Fin)
            }
            // OpenSSL 3 informa el corte sin aviso como `SSL_ERROR_SSL` («unexpected eof»): llega
            // como error de datos, nunca como fin limpio.
            Codigo::Syscall | Codigo::Ssl | Codigo::Ninguno | Codigo::Otro(_) => Err(fallo.a_io()),
        }
    }
}

/// Lazo del apretón sobre el socket no bloqueante, y comprobaciones de defensa al terminar.
fn apreton(ssl: &mut Ssl, tcp: &TcpStream, limite: Instant) -> Result<(), ErrorTls> {
    // Cota: cada vuelta espera al socket consumiendo plazo; el tope corta un servidor que
    // despierta el socket sin avanzar nunca.
    for _ in 0..VUELTAS_MAX {
        let fallo = match ssl.conectar() {
            Ok(_) => return comprobar(ssl),
            Err(f) => f,
        };
        match fallo.codigo {
            Codigo::QuiereLeer => esperar_turno(tcp, Interes::Lectura, limite)?,
            Codigo::QuiereEscribir => esperar_turno(tcp, Interes::Escritura, limite)?,
            Codigo::Ssl
            | Codigo::Syscall
            | Codigo::CierreLimpio
            | Codigo::Ninguno
            | Codigo::Otro(_) => {
                return Err(estado::error_de_apreton(fallo, ssl.verificacion()));
            }
        }
    }
    Err(ErrorTls::Negociacion {
        detalle: "el apretón no terminó tras demasiadas vueltas".to_string(),
    })
}

/// Con `SSL_VERIFY_PEER` OpenSSL ya aborta si la validación falla; esto lo vuelve a mirar para
/// que un cambio de comportamiento de la biblioteca no deje pasar una conexión sin validar.
fn comprobar(ssl: &Ssl) -> Result<(), ErrorTls> {
    if let Some((codigo, texto)) = ssl.verificacion() {
        return Err(estado::certificado(codigo, &texto));
    }
    if !ssl.tiene_certificado() {
        return Err(ErrorTls::Certificado {
            motivo: MotivoCertificado::Otro,
            detalle: "el servidor no presentó certificado".to_string(),
        });
    }
    if ssl.version() < TLS1_2_VERSION {
        return Err(ErrorTls::Negociacion {
            detalle: format!("versión negociada 0x{:04x}", ssl.version()),
        });
    }
    Ok(())
}
