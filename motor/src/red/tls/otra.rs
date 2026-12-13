//! Plataformas sin TLS en el motor (ni Windows, ni Linux, ni macOS): conectar devuelve
//! [`ErrorTls::PlataformaNoSoportada`] y la sesión es un tipo vacío, que no puede existir, así
//! que el resto de operaciones no tiene caso que tratar.

use std::io;
use std::net::TcpStream;
use std::time::Instant;

use super::ErrorTls;

/// No tiene valores: ninguna conexión TLS llega a abrirse aquí.
pub(super) enum Sesion {}

impl Sesion {
    pub(super) fn conectar(
        _tcp: TcpStream,
        _nombre: &str,
        _limite: Instant,
    ) -> Result<Sesion, ErrorTls> {
        Err(ErrorTls::PlataformaNoSoportada)
    }

    pub(super) fn leer(&mut self, _destino: &mut [u8]) -> io::Result<usize> {
        match *self {}
    }

    pub(super) fn escribir(&mut self, _datos: &[u8]) -> io::Result<usize> {
        match *self {}
    }

    pub(super) fn vaciar(&mut self) -> io::Result<()> {
        match *self {}
    }

    pub(super) fn esperar_datos(&mut self, _limite: Instant) -> io::Result<bool> {
        match *self {}
    }

    pub(super) fn cerrar(&mut self) -> Result<(), ErrorTls> {
        match *self {}
    }
}
