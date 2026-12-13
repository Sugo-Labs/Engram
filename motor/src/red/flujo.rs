//! El rasgo mínimo que necesitan HTTP y WebSocket de un flujo de bytes: leer, escribir y esperar
//! datos con plazo sin consumirlos.
//!
//! Por qué un rasgo y no `TcpStream` a secas: HTTP y WebSocket no saben de plataforma ni de TLS.
//! Se prueban enteros sobre TCP llano en bucle local y el TLS se les inyecta para `https://` y
//! `wss://` con el mismo contrato.
//!
//! Contrato de quien lo implementa:
//! - `read` bloquea como mucho el plazo de INACTIVIDAD de la conexión; si vence, devuelve un error
//!   y la conexión ya no es fiable (se desecha).
//! - [`Flujo::esperar_datos`] no consume nada y no rompe la conexión al vencer: es la espera que
//!   usa el dueño de un WebSocket para mandar el latido sin un hilo por conexión. Cuando devuelve
//!   `true`, el siguiente `read` no se queda esperando datos que no van a llegar (hay datos de
//!   aplicación, o un fin, o un error que leer).
//!
//! Puerta pública: [`Flujo`].

use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::time::Instant;

use super::espera::{esperar, Interes};

/// Flujo de bytes de una conexión de red con espera de datos con plazo.
pub trait Flujo: Read + Write {
    /// Espera hasta que haya algo que leer (datos, fin o error) o venza `limite`, sin consumir
    /// nada. `Ok(false)` si venció el plazo; la conexión sigue intacta.
    ///
    /// # Errors
    ///
    /// El error del sistema o del protocolo de transporte (por ejemplo, un registro TLS dañado).
    fn esperar_datos(&mut self, limite: Instant) -> io::Result<bool>;

    /// Avisa del cierre al otro extremo si el transporte lo tiene (el `close_notify` de TLS); en
    /// TCP llano no hace nada: el cierre lo hace soltar el flujo.
    ///
    /// # Errors
    ///
    /// El error del transporte al componer o enviar el aviso.
    fn cerrar_aviso(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Flujo for TcpStream {
    fn esperar_datos(&mut self, limite: Instant) -> io::Result<bool> {
        esperar(self, Interes::Lectura, limite)
    }
}
