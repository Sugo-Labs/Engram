//! TLS de cliente con SChannel (Windows), por FFI propia a `secur32`.
//!
//! Partes: [`ffi`] (declaraciones y manejadores que se liberan solos), [`estado`] (códigos de
//! SChannel como `enum` propios y su clasificación en errores), [`apreton`] (credenciales, lazo de
//! `InitializeSecurityContext` y aviso de cierre) y [`registro`] (descifrar y cifrar). Aquí vive
//! la sesión que los une y la máquina de lectura.

use std::ffi::CString;
use std::io;
use std::net::TcpStream;
use std::time::Instant;

use super::entrada::{demasiadas_vueltas, Claro, Fin, VUELTAS_MAX};
use super::{enviar_todo, recibir, ErrorTls};
use crate::red::espera::{esperar, Interes};

mod apreton;
mod estado;
mod ffi;
mod registro;

use ffi::{Contexto, Credenciales, TamanosFlujo};
use registro::Progreso;

/// Un registro TLS nunca pasa de 5 + 2^14 + 2048 bytes (RFC 5246 §6.2.3). Si hay más pendiente y
/// SChannel sigue pidiendo bytes, el servidor miente sobre la longitud.
const TOPE_REGISTRO: usize = 5 + 16 * 1024 + 2048;

/// Sesión TLS sobre SChannel. El contexto se declara antes que las credenciales: al soltarse se
/// borra primero.
pub(super) struct Sesion {
    tcp: TcpStream,
    contexto: Contexto,
    credenciales: Credenciales,
    nombre: CString,
    tamanos: TamanosFlujo,
    /// Recibido y aún sin descifrar.
    cifrado: Vec<u8>,
    /// Descifrado y aún sin entregar.
    claro: Claro,
    fin: Fin,
    escritura_cerrada: bool,
}

impl Sesion {
    pub(super) fn conectar(
        mut tcp: TcpStream,
        nombre: &str,
        limite: Instant,
    ) -> Result<Sesion, ErrorTls> {
        let nombre = CString::new(nombre).map_err(|_| ErrorTls::NombreInvalido {
            nombre: nombre.to_string(),
        })?;
        // El apretón va en modo no bloqueante para que cada espera respete `limite`; luego el
        // socket vuelve a bloqueante con sus plazos de inactividad intactos.
        tcp.set_nonblocking(true).map_err(ErrorTls::Io)?;
        let mut credenciales = apreton::credenciales()?;
        let mut cifrado = Vec::new();
        let mut contexto =
            apreton::apreton_inicial(&mut tcp, &mut credenciales, &nombre, &mut cifrado, limite)?;
        tcp.set_nonblocking(false).map_err(ErrorTls::Io)?;
        let tamanos = apreton::tamanos(&mut contexto)?;
        Ok(Sesion {
            tcp,
            contexto,
            credenciales,
            nombre,
            tamanos,
            cifrado,
            claro: Claro::default(),
            fin: Fin::Abierta,
            escritura_cerrada: false,
        })
    }

    pub(super) fn leer(&mut self, destino: &mut [u8]) -> io::Result<usize> {
        if destino.is_empty() {
            return Ok(0);
        }
        for _ in 0..VUELTAS_MAX {
            if let Some(n) = self.claro.entregar(destino) {
                return Ok(n);
            }
            if let Some(r) = self.fin.lectura() {
                return r;
            }
            if self.cifrado.is_empty() || self.avanzar()? == Progreso::FaltanDatos {
                self.leer_mas()?;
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
        let (registro, n) = registro::cifrar(&mut self.contexto, &self.tamanos, datos)?;
        enviar_todo(&mut self.tcp, &registro, None)?;
        Ok(n)
    }

    pub(super) fn vaciar(&mut self) -> io::Result<()> {
        io::Write::flush(&mut self.tcp)
    }

    pub(super) fn esperar_datos(&mut self, limite: Instant) -> io::Result<bool> {
        for _ in 0..VUELTAS_MAX {
            if self.claro.hay() || self.fin != Fin::Abierta {
                return Ok(true);
            }
            if !self.cifrado.is_empty() && self.avanzar()? != Progreso::FaltanDatos {
                continue;
            }
            if !esperar(&self.tcp, Interes::Lectura, limite)? {
                return Ok(false);
            }
            // El socket tiene datos (o un cierre): esta lectura no se queda esperando.
            self.leer_mas()?;
        }
        Err(demasiadas_vueltas())
    }

    pub(super) fn cerrar(&mut self) -> Result<(), ErrorTls> {
        if self.escritura_cerrada {
            return Ok(());
        }
        self.escritura_cerrada = true;
        apreton::aviso_de_cierre(
            &mut self.tcp,
            &mut self.credenciales,
            &mut self.contexto,
            &self.nombre,
        )
    }

    /// Procesa el primer registro pendiente y atiende lo que diga SChannel.
    fn avanzar(&mut self) -> Result<Progreso, ErrorTls> {
        let progreso =
            registro::descifrar(&mut self.contexto, &mut self.cifrado, self.claro.bufer())?;
        match progreso {
            Progreso::Datos => {}
            Progreso::FaltanDatos => {
                if self.cifrado.len() >= TOPE_REGISTRO {
                    return Err(ErrorTls::Negociacion {
                        detalle: "registro TLS mayor que el máximo del protocolo".to_string(),
                    });
                }
                // Quien llama decide cómo pedir más: `leer` lee ya; `esperar_datos` espera antes
                // al socket para no bloquear.
            }
            Progreso::AvisoDeCierre => self.fin = Fin::AvisoRecibido,
            Progreso::Renegociar => apreton::continuar(
                &mut self.tcp,
                &mut self.credenciales,
                &mut self.contexto,
                &self.nombre,
                &mut self.cifrado,
                None,
            )?,
        }
        Ok(progreso)
    }

    /// Lee del socket (bloqueante, acotado por la inactividad) y lo añade a lo cifrado pendiente.
    fn leer_mas(&mut self) -> Result<(), ErrorTls> {
        let mut trozo = [0u8; 16 * 1024];
        let n = recibir(&mut self.tcp, &mut trozo, None)?;
        if n == 0 {
            self.fin = Fin::CorteSinAviso;
        }
        self.cifrado
            .extend_from_slice(trozo.get(..n).unwrap_or(&[]));
        Ok(())
    }
}
