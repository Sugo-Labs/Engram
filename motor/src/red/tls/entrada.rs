//! Lado de entrada común a las tres plataformas: lo ya descifrado que aún no se ha entregado y
//! cómo terminó el flujo. Un solo dueño para la regla «el corte sin aviso de cierre es un error»:
//! si cada plataforma la decidiera por su cuenta, una podría aceptar un truncamiento.

use std::io;

/// Tope de vueltas sin entregar datos en una lectura o una espera (registros vacíos, tickets de
/// sesión, lecturas parciales de un registro...). Cada vuelta consume bytes del servidor o plazo;
/// la cota impide un bucle sin fin ante un servidor que solo manda relleno.
pub(super) const VUELTAS_MAX: usize = 4096;

/// Error de quien agota [`VUELTAS_MAX`].
pub(super) fn demasiadas_vueltas() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "demasiados registros TLS seguidos sin datos de aplicación",
    )
}

/// El TCP se acabó sin aviso de cierre.
pub(super) fn corte_sin_aviso() -> io::Error {
    io::Error::new(
        io::ErrorKind::UnexpectedEof,
        "el servidor cortó la conexión TLS sin aviso de cierre",
    )
}

/// En modo bloqueante, una biblioteca que «quiere leer/escribir» significa que venció la
/// inactividad del socket.
#[cfg_attr(
    windows,
    expect(dead_code, reason = "en SChannel el plazo lo informa el propio socket")
)]
pub(super) fn inactividad_vencida() -> io::Error {
    io::Error::new(
        io::ErrorKind::TimedOut,
        "venció el plazo de inactividad de la conexión TLS",
    )
}

/// Se intentó escribir con la conexión ya cerrada por el servidor.
#[cfg_attr(
    windows,
    expect(dead_code, reason = "SChannel cifra sin mirar el estado de la entrada")
)]
pub(super) fn cerrada_por_el_servidor() -> io::Error {
    io::Error::new(
        io::ErrorKind::BrokenPipe,
        "el servidor cerró la conexión TLS",
    )
}

/// Una lectura de la biblioteca ya interpretada, en las plataformas cuya biblioteca lee el socket
/// por su cuenta (OpenSSL, Secure Transport). SChannel no lee: su lazo es otro.
#[cfg_attr(
    windows,
    expect(
        dead_code,
        reason = "SChannel no lee el socket: su sesión lleva su propio lazo"
    )
)]
pub(super) enum Paso {
    /// Se descifraron estos bytes.
    Datos(usize),
    /// No hay un registro completo todavía (en modo bloqueante: venció la inactividad).
    SinDatosAun,
    /// El flujo terminó; el [`Fin`] de la sesión dice cómo.
    Fin,
}

/// Cómo terminó el flujo de entrada.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fin {
    /// Sigue abierto.
    Abierta,
    /// El servidor cerró con aviso (`close_notify`): la lectura devuelve 0.
    AvisoRecibido,
    /// El TCP se cortó sin aviso: la lectura devuelve `UnexpectedEof` (posible truncamiento).
    CorteSinAviso,
}

impl Fin {
    /// Lo que devuelve una lectura cuando ya no queda nada descifrado: `None` si el flujo sigue
    /// abierto y hay que leer más.
    pub(super) fn lectura(self) -> Option<io::Result<usize>> {
        match self {
            Fin::Abierta => None,
            Fin::AvisoRecibido => Some(Ok(0)),
            Fin::CorteSinAviso => Some(Err(corte_sin_aviso())),
        }
    }
}

/// Texto en claro ya descifrado y aún sin entregar (`datos[pos..]`).
#[derive(Debug, Default)]
pub(super) struct Claro {
    datos: Vec<u8>,
    pos: usize,
}

impl Claro {
    /// ¿Queda algo por entregar?
    pub(super) fn hay(&self) -> bool {
        self.pos < self.datos.len()
    }

    /// Búfer al que la plataforma añade lo que descifra.
    pub(super) fn bufer(&mut self) -> &mut Vec<u8> {
        &mut self.datos
    }

    /// Copia a `destino` lo pendiente, si hay; `None` si no queda nada.
    pub(super) fn entregar(&mut self, destino: &mut [u8]) -> Option<usize> {
        let pendiente = self.datos.get(self.pos..).unwrap_or(&[]);
        if pendiente.is_empty() {
            return None;
        }
        let n = pendiente.len().min(destino.len());
        destino
            .get_mut(..n)
            .unwrap_or(&mut [])
            .copy_from_slice(pendiente.get(..n).unwrap_or(&[]));
        self.pos += n;
        if self.pos == self.datos.len() {
            self.datos.clear();
            self.pos = 0;
        }
        Some(n)
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn entrega_por_partes_y_vacia_al_acabar() {
        let mut c = Claro::default();
        assert!(!c.hay());
        c.bufer().extend_from_slice(b"hola");
        let mut d = [0u8; 3];
        assert_eq!(c.entregar(&mut d), Some(3));
        assert_eq!(&d, b"hol");
        c.bufer().extend_from_slice(b"!");
        assert_eq!(c.entregar(&mut d), Some(2));
        assert_eq!(&d[..2], b"a!");
        assert!(!c.hay());
        assert_eq!(c.entregar(&mut d), None);
    }

    #[test]
    fn el_corte_sin_aviso_es_error() {
        assert!(Fin::Abierta.lectura().is_none());
        assert_eq!(Fin::AvisoRecibido.lectura().map(|r| r.ok()), Some(Some(0)));
        let e = Fin::CorteSinAviso.lectura().and_then(|r| r.err());
        assert_eq!(e.map(|e| e.kind()), Some(io::ErrorKind::UnexpectedEof));
    }
}
