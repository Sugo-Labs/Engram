//! La lista de conexiones TCP de macOS: de los bytes de `sysctl net.inet.tcp.pcblist_n` a filas con
//! direcciones y usuario.
//!
//! Es la lista que lee `netstat`. Cada conexión son varios registros seguidos, y todos empiezan por
//! su longitud y su tipo; aquí interesan dos: `struct xinpcb_n` (`bsd/netinet/in_pcb.h` de xnu), con
//! las direcciones, y `struct xsocket_n` (`bsd/sys/socketvar.h`), con el usuario. Abre y cierra la
//! lista un `struct xinpgen` (también en `in_pcb.h`). La escribe `bsd/netinet/in_pcblist.c`.
//!
//! No es una interfaz con promesa de estabilidad, así que se avanza por la longitud que declara cada
//! registro y no por la que se conoce: un sistema nuevo que añada campos al final o tipos de registro
//! se sigue leyendo. Lo que no cuadre (longitud cero, un registro cortado, una lista sin cierre) es un
//! error: quien llama no deja pasar a nadie con una tabla a medias.
//!
//! El módulo no toca el sistema: se compila y se prueba en todos.

use std::net::{IpAddr, Ipv6Addr};

/// Dirección y puerto de un lado de la conexión.
pub(super) type Extremo = (IpAddr, u16);

/// Tipos de registro que interesan (`XSO_SOCKET` y `XSO_INPCB` de `bsd/sys/socketvar.h`).
const XSO_SOCKET: u32 = 0x001;
const XSO_INPCB: u32 = 0x010;

/// `sizeof(struct xinpgen)`.
const CIERRE: usize = 24;

/// Campos de `struct xinpcb_n`: puertos y direcciones en orden de red, el otro extremo primero.
mod inpcb {
    pub(super) const PUERTO_REMOTO: usize = 16;
    pub(super) const PUERTO_LOCAL: usize = 18;
    pub(super) const FAMILIA: usize = 44;
    pub(super) const REMOTA: usize = 48;
    pub(super) const LOCAL: usize = 64;
    /// Bits de [`FAMILIA`] (`INP_IPV4` e `INP_IPV6`).
    pub(super) const INP_IPV4: u8 = 0x1;
    pub(super) const INP_IPV6: u8 = 0x2;
    /// Una IPv4 ocupa el final de los 16 bytes de la dirección (`struct in_addr_4in6`).
    pub(super) const RELLENO_IPV4: usize = 12;
}

/// Campos de `struct xsocket_n`.
mod socket {
    pub(super) const IDENTIDAD: usize = 8;
    pub(super) const UID: usize = 64;
}

/// Una conexión de la lista.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Fila {
    /// Dirección y puerto del proceso dueño del socket.
    pub(super) local: Extremo,
    /// Dirección y puerto del otro extremo.
    pub(super) remota: Extremo,
    /// Usuario que abrió el socket; `None` si la conexión ya no tiene socket. En ese caso el sistema
    /// rellena el usuario con un cero, que no es root.
    pub(super) uid: Option<u32>,
}

/// Las conexiones de la lista, en su orden.
///
/// # Errors
/// El motivo, si la lista no se puede recorrer entera.
pub(super) fn filas(lista: &[u8]) -> Result<Vec<Fila>, String> {
    let apertura = longitud(lista, 0)?;
    if apertura < CIERRE {
        return Err(format!(
            "la lista de conexiones empieza por {apertura} bytes, y no por {CIERRE}"
        ));
    }
    let mut filas = Vec::new();
    let mut direcciones = None;
    let mut en = alinear(apertura);
    loop {
        let largo = longitud(lista, en)?;
        // Ningún registro mide tan poco como el cierre, cuyo segundo campo es un recuento y no un tipo.
        if largo == apertura {
            return Ok(filas);
        }
        let registro = Registro(&lista[en..en + largo]);
        match registro.u32(4)? {
            XSO_INPCB => direcciones = registro.direcciones()?,
            XSO_SOCKET => {
                let uid = registro.u32(socket::UID)?;
                let con_socket = registro.bytes::<8>(socket::IDENTIDAD)? != [0; 8];
                if let Some((local, remota)) = direcciones.take() {
                    filas.push(Fila {
                        local,
                        remota,
                        uid: con_socket.then_some(uid),
                    });
                }
            }
            _ => {}
        }
        en += alinear(largo);
    }
}

/// Los registros empiezan en múltiplos de 8 (`ROUNDUP64`); su longitud no cuenta el relleno.
fn alinear(largo: usize) -> usize {
    largo.next_multiple_of(8)
}

/// Longitud declarada del registro que empieza en `en`, comprobado que está entero.
fn longitud(lista: &[u8], en: usize) -> Result<usize, String> {
    let resto = lista.get(en..).unwrap_or_default();
    let largo = Registro(resto)
        .u32(0)
        .ok()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or("la lista de conexiones acaba sin su cierre")?;
    // Menos que longitud y tipo no es un registro, y con cero no se avanzaría nunca.
    if largo < 8 {
        return Err(format!(
            "registro de {largo} bytes en la lista de conexiones"
        ));
    }
    if largo > resto.len() {
        return Err("la lista de conexiones está cortada".to_string());
    }
    Ok(largo)
}

/// Los bytes de un registro, que pueden ser menos o más de los que se conocen.
struct Registro<'a>(&'a [u8]);

impl Registro<'_> {
    fn bytes<const N: usize>(&self, en: usize) -> Result<[u8; N], String> {
        self.0
            .get(en..en + N)
            .and_then(|b| b.try_into().ok())
            .ok_or_else(|| {
                format!(
                    "registro de conexión de {} bytes: demasiado corto",
                    self.0.len()
                )
            })
    }

    /// Un entero en el orden de la máquina.
    fn u32(&self, en: usize) -> Result<u32, String> {
        self.bytes(en).map(u32::from_ne_bytes)
    }

    /// Un puerto, en orden de red.
    fn puerto(&self, en: usize) -> Result<u16, String> {
        self.bytes(en).map(u16::from_be_bytes)
    }

    /// Extremo local y remoto de un `xinpcb_n`; `None` si no es ni IPv4 ni IPv6.
    fn direcciones(&self) -> Result<Option<(Extremo, Extremo)>, String> {
        let [familia] = self.bytes(inpcb::FAMILIA)?;
        let local = (self.bytes(inpcb::LOCAL)?, self.puerto(inpcb::PUERTO_LOCAL)?);
        let remota = (
            self.bytes(inpcb::REMOTA)?,
            self.puerto(inpcb::PUERTO_REMOTO)?,
        );
        let ip = |b: [u8; 16]| -> Option<IpAddr> {
            if familia & inpcb::INP_IPV4 != 0 {
                let v4: [u8; 4] = b[inpcb::RELLENO_IPV4..].try_into().ok()?;
                Some(IpAddr::from(v4))
            } else if familia & inpcb::INP_IPV6 != 0 {
                Some(Ipv6Addr::from(b).to_canonical())
            } else {
                None
            }
        };
        Ok(ip(local.0)
            .zip(ip(remota.0))
            .map(|(l, r)| ((l, local.1), (r, remota.1))))
    }
}

#[cfg(test)]
#[path = "pcblist_pruebas.rs"]
pub(super) mod pruebas;
