//! TLS de cliente con Secure Transport (macOS), por FFI propia a `Security.framework`.
//!
//! Partes: [`ffi`] (declaraciones, contexto y funciones de E/S del socket; todo el `unsafe`) y
//! [`estado`] (códigos `OSStatus` como `enum` y su clasificación). Aquí vive la sesión: apretón
//! no bloqueante con plazo, lectura, escritura y espera con plazo.
//!
//! Secure Transport negocia hasta TLS 1.2 (TLS 1.3 solo existe en Network.framework).

use std::io;
use std::net::TcpStream;
use std::time::Instant;

use super::entrada::{self, demasiadas_vueltas, Claro, Fin, Paso, VUELTAS_MAX};
use super::{esperar_turno, ErrorTls};
use crate::red::espera::{esperar, Interes};

mod estado;
mod ffi;

use estado::Estado;
use ffi::{Contexto, TLS_1_2};

/// Sesión TLS sobre Secure Transport (el contexto es dueño del socket).
pub(super) struct Sesion {
    contexto: Contexto,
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
        // Apretón en modo no bloqueante para que cada espera respete `limite`; luego el socket
        // vuelve a bloqueante con sus plazos de inactividad intactos.
        tcp.set_nonblocking(true).map_err(ErrorTls::Io)?;
        let mut contexto = Contexto::cliente(tcp, nombre)?;
        apreton(&mut contexto, limite)?;
        contexto
            .tcp()
            .set_nonblocking(false)
            .map_err(ErrorTls::Io)?;
        Ok(Sesion {
            contexto,
            claro: Claro::default(),
            fin: Fin::Abierta,
            escritura_cerrada: false,
        })
    }

    pub(super) fn leer(&mut self, destino: &mut [u8]) -> io::Result<usize> {
        if destino.is_empty() {
            return Ok(0);
        }
        // Cota: `SSLRead` puede volver sin datos ni error (un registro vacío); cada vuelta
        // consume bytes del servidor.
        for _ in 0..VUELTAS_MAX {
            if let Some(n) = self.claro.entregar(destino) {
                return Ok(n);
            }
            if let Some(r) = self.fin.lectura() {
                return r;
            }
            // Socket bloqueante: «bloquearía» significa que venció la inactividad del socket.
            let (n, estado) = self.contexto.leer(destino);
            match self.paso(n, estado)? {
                Paso::Datos(n) => return Ok(n),
                Paso::SinDatosAun if estado == Estado::Bloquearia => {
                    return Err(entrada::inactividad_vencida())
                }
                Paso::SinDatosAun | Paso::Fin => {}
            }
        }
        Err(demasiadas_vueltas())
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
        match self.contexto.escribir(datos) {
            (n, Estado::Bien | Estado::Bloquearia) if n > 0 => Ok(n),
            (_, estado) => {
                let io = self.contexto.tomar_error();
                Err(estado.a_io(io))
            }
        }
    }

    pub(super) fn vaciar(&mut self) -> io::Result<()> {
        // Secure Transport escribe entero en cada `SSLWrite` (o falla): no guarda nada.
        Ok(())
    }

    pub(super) fn esperar_datos(&mut self, limite: Instant) -> io::Result<bool> {
        if self.claro.hay() || self.fin != Fin::Abierta || self.contexto.en_bufer() > 0 {
            return Ok(true);
        }
        // Sin bloquear: un registro a medias en el socket no debe pasar de `limite`.
        self.contexto.tcp().set_nonblocking(true)?;
        let hay = self.esperar_sin_bloquear(limite);
        let restaurado = self.contexto.tcp().set_nonblocking(false);
        let hay = hay?;
        restaurado?;
        Ok(hay)
    }

    pub(super) fn cerrar(&mut self) -> Result<(), ErrorTls> {
        if self.escritura_cerrada {
            return Ok(());
        }
        self.escritura_cerrada = true;
        match self.contexto.cerrar() {
            Estado::Bien => Ok(()),
            otro => {
                let io = self.contexto.tomar_error();
                Err(ErrorTls::Io(otro.a_io(io)))
            }
        }
    }

    fn esperar_sin_bloquear(&mut self, limite: Instant) -> io::Result<bool> {
        let mut trozo = [0u8; 16 * 1024];
        for _ in 0..VUELTAS_MAX {
            if !esperar(self.contexto.tcp(), Interes::Lectura, limite)? {
                return Ok(false);
            }
            let (n, estado) = self.contexto.leer(&mut trozo);
            match self.paso(n, estado)? {
                Paso::Datos(n) => {
                    self.claro
                        .bufer()
                        .extend_from_slice(trozo.get(..n).unwrap_or(&[]));
                    return Ok(true);
                }
                Paso::Fin => return Ok(true),
                // Llegó parte de un registro, o uno sin datos: a esperar.
                Paso::SinDatosAun => {}
            }
        }
        Err(demasiadas_vueltas())
    }

    /// Interpreta una lectura; anota en `fin` cómo terminó el flujo si terminó. Con bytes Y un
    /// estado de fin, se entregan los bytes y el fin queda anotado para la lectura siguiente.
    fn paso(&mut self, n: usize, estado: Estado) -> io::Result<Paso> {
        match estado {
            Estado::CierreLimpio => self.fin = Fin::AvisoRecibido,
            Estado::CorteSinAviso => self.fin = Fin::CorteSinAviso,
            Estado::Bien | Estado::Bloquearia => {}
            Estado::Io | Estado::Certificado(..) | Estado::Negociacion(_) | Estado::Otro(_) => {
                let io = self.contexto.tomar_error();
                return Err(estado.a_io(io));
            }
        }
        Ok(if n > 0 {
            Paso::Datos(n)
        } else if self.fin != Fin::Abierta {
            Paso::Fin
        } else {
            Paso::SinDatosAun
        })
    }
}

/// Lazo del apretón sobre el socket no bloqueante y comprobación de la versión al terminar.
fn apreton(contexto: &mut Contexto, limite: Instant) -> Result<(), ErrorTls> {
    // Cota: cada vuelta espera al socket consumiendo plazo; el tope corta un servidor que
    // despierta el socket sin avanzar nunca.
    for _ in 0..VUELTAS_MAX {
        match contexto.apreton() {
            Estado::Bien => {
                // Defensa en profundidad: el mínimo ya lo exige `SSLSetProtocolVersionMin`.
                return match contexto.version() {
                    Some(v) if v >= TLS_1_2 => Ok(()),
                    otra => Err(ErrorTls::Negociacion {
                        detalle: format!("versión negociada {otra:?}"),
                    }),
                };
            }
            Estado::Bloquearia => esperar_turno(contexto.tcp(), contexto.bloqueo(), limite)?,
            otro @ (Estado::CierreLimpio
            | Estado::CorteSinAviso
            | Estado::Certificado(..)
            | Estado::Negociacion(_)
            | Estado::Io
            | Estado::Otro(_)) => {
                let io = contexto.tomar_error();
                return Err(otro.error_de_apreton(io));
            }
        }
    }
    Err(ErrorTls::Negociacion {
        detalle: "el apretón no terminó tras demasiadas vueltas".to_string(),
    })
}
