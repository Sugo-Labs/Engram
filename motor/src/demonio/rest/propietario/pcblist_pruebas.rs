//! Pruebas de [`super`]: listas escritas a mano con la forma exacta de las estructuras de xnu.

use super::*;
use std::mem::{offset_of, size_of};
use std::net::Ipv4Addr;

/// `struct xinpgen` de `bsd/netinet/in_pcb.h`. Todas van con `#pragma pack(4)`.
#[repr(C, packed(4))]
struct Xinpgen {
    xig_len: u32,
    xig_count: u32,
    xig_gen: u64,
    xig_sogen: u64,
}

/// `struct xinpcb_n` de `bsd/netinet/in_pcb.h`.
#[repr(C, packed(4))]
struct XinpcbN {
    xi_len: u32,
    xi_kind: u32,
    xi_inpp: u64,
    inp_fport: u16,
    inp_lport: u16,
    inp_ppcb: u64,
    inp_gencnt: u64,
    inp_flags: i32,
    inp_flow: u32,
    inp_vflag: u8,
    inp_ip_ttl: u8,
    inp_ip_p: u8,
    inp_dependfaddr: InAddr4in6,
    inp_dependladdr: InAddr4in6,
    inp4_ip_tos: u8,
    inp_depend6: InpDepend6,
    inp_flowhash: u32,
    inp_flags2: u32,
}

/// `struct in_addr_4in6`, el mismo hueco que un `struct in6_addr`.
#[repr(C, packed(4))]
struct InAddr4in6 {
    ia46_pad32: [u32; 3],
    ia46_addr4: [u8; 4],
}

#[repr(C, packed(4))]
struct InpDepend6 {
    inp6_hlim: u8,
    inp6_cksum: i32,
    inp6_ifindex: u16,
    inp6_hops: i16,
}

/// `struct xsocket_n` de `bsd/sys/socketvar.h`, hasta el usuario.
#[repr(C, packed(4))]
struct XsocketN {
    xso_len: u32,
    xso_kind: u32,
    xso_so: u64,
    so_type: i16,
    so_options: u32,
    so_linger: i16,
    so_state: i16,
    so_pcb: u64,
    xso_protocol: i32,
    xso_family: i32,
    so_qlen: i16,
    so_incqlen: i16,
    so_qlimit: i16,
    so_timeo: i16,
    so_error: u16,
    so_pgid: i32,
    so_oobmark: u32,
    so_uid: u32,
}

/// `struct xsocket_n` entera (sin `xso_filter_flags`, que llegó después).
const LARGO_XSOCKET: usize = 104;

#[test]
fn las_posiciones_son_las_de_las_estructuras_de_xnu() {
    assert_eq!(size_of::<Xinpgen>(), CIERRE);
    assert_eq!(offset_of!(XinpcbN, inp_fport), inpcb::PUERTO_REMOTO);
    assert_eq!(offset_of!(XinpcbN, inp_lport), inpcb::PUERTO_LOCAL);
    assert_eq!(offset_of!(XinpcbN, inp_vflag), inpcb::FAMILIA);
    assert_eq!(offset_of!(XinpcbN, inp_dependfaddr), inpcb::REMOTA);
    assert_eq!(offset_of!(XinpcbN, inp_dependladdr), inpcb::LOCAL);
    assert_eq!(offset_of!(InAddr4in6, ia46_addr4), inpcb::RELLENO_IPV4);
    assert_eq!(offset_of!(XsocketN, xso_so), socket::IDENTIDAD);
    assert_eq!(offset_of!(XsocketN, so_uid), socket::UID);
}

/// Un registro de `largo` bytes con esos campos, relleno hasta múltiplo de 8 con basura: el sistema
/// no promete ceros ahí y nadie debe leerlo.
fn registro(largo: usize, tipo: u32, campos: &[(usize, &[u8])]) -> Vec<u8> {
    let mut r = vec![0; largo];
    r[..4].copy_from_slice(&u32::try_from(largo).unwrap().to_ne_bytes());
    r[4..8].copy_from_slice(&tipo.to_ne_bytes());
    for (en, bytes) in campos {
        r[*en..en + bytes.len()].copy_from_slice(bytes);
    }
    r.resize(largo.next_multiple_of(8), 0xAA);
    r
}

fn extremo_de_la_lista(conexiones: u32) -> Vec<u8> {
    registro(CIERRE, conexiones, &[])
}

fn direccion(ip: IpAddr) -> [u8; 16] {
    match ip {
        IpAddr::V4(v4) => {
            let mut b = [0; 16];
            b[12..].copy_from_slice(&v4.octets());
            b
        }
        IpAddr::V6(v6) => v6.octets(),
    }
}

/// Una conexión con todos los registros que manda el sistema. `crece` alarga cada uno.
pub(in crate::demonio::rest::propietario) fn conexion(
    local: Extremo,
    remota: Extremo,
    uid: u32,
    con_socket: bool,
    crece: usize,
) -> Vec<u8> {
    let familia = if local.0.is_ipv4() {
        inpcb::INP_IPV4
    } else {
        inpcb::INP_IPV6
    };
    let identidad = u64::from(con_socket) * 0xFEED_F00D;
    let mut v = registro(
        size_of::<XinpcbN>() + crece,
        XSO_INPCB,
        &[
            // Los puertos, en orden de red.
            (inpcb::PUERTO_REMOTO, &remota.1.to_be_bytes()),
            (inpcb::PUERTO_LOCAL, &local.1.to_be_bytes()),
            (inpcb::FAMILIA, &[familia]),
            (inpcb::REMOTA, &direccion(remota.0)),
            (inpcb::LOCAL, &direccion(local.0)),
        ],
    );
    v.extend(registro(
        LARGO_XSOCKET + crece,
        XSO_SOCKET,
        &[
            (socket::IDENTIDAD, &identidad.to_ne_bytes()),
            (socket::UID, &uid.to_ne_bytes()),
        ],
    ));
    // Los búferes de entrada y salida, la estadística y el estado de TCP: se saltan.
    for (tipo, largo) in [(0x2, 32), (0x4, 32), (0x8, 136), (0x20, 212)] {
        v.extend(registro(largo + crece, tipo, &[]));
    }
    v
}

pub(in crate::demonio::rest::propietario) fn lista(conexiones: &[Vec<u8>]) -> Vec<u8> {
    let cuantas = u32::try_from(conexiones.len()).unwrap();
    let mut v = extremo_de_la_lista(cuantas);
    v.extend(conexiones.concat());
    v.extend(extremo_de_la_lista(cuantas));
    v
}

fn en(ip: impl Into<IpAddr>, puerto: u16) -> Extremo {
    (ip.into(), puerto)
}

const BUCLE: Ipv4Addr = Ipv4Addr::LOCALHOST;

fn fila(local: Extremo, remota: Extremo, uid: Option<u32>) -> Fila {
    Fila { local, remota, uid }
}

#[test]
fn salen_los_dos_lados_de_una_conexion_con_su_usuario() {
    // 43000 y 3001 no son simétricos al darles la vuelta a los bytes: un orden equivocado se nota.
    let (cliente, demonio) = (en(BUCLE, 43000), en(BUCLE, 3001));
    let l = lista(&[
        conexion(cliente, demonio, 501, true, 0),
        conexion(demonio, cliente, 502, true, 0),
    ]);
    assert_eq!(
        filas(&l).unwrap(),
        [
            fila(cliente, demonio, Some(501)),
            fila(demonio, cliente, Some(502))
        ]
    );
}

#[test]
fn ipv6_y_la_ipv4_escrita_como_ipv6() {
    let seis = Ipv6Addr::new(0x20, 1, 2, 3, 4, 5, 6, 7);
    let l = lista(&[
        conexion(en(seis, 1), en(Ipv6Addr::LOCALHOST, 2), 501, true, 0),
        conexion(
            en(BUCLE.to_ipv6_mapped(), 3),
            en(BUCLE.to_ipv6_mapped(), 4),
            501,
            true,
            0,
        ),
    ]);
    assert_eq!(
        filas(&l).unwrap(),
        [
            fila(en(seis, 1), en(Ipv6Addr::LOCALHOST, 2), Some(501)),
            fila(en(BUCLE, 3), en(BUCLE, 4), Some(501)),
        ]
    );
}

#[test]
fn una_conexion_sin_socket_no_es_de_root() {
    let (a, b) = (en(BUCLE, 1), en(BUCLE, 2));
    let l = lista(&[conexion(a, b, 0, false, 0), conexion(a, b, 0, true, 0)]);
    assert_eq!(filas(&l).unwrap(), [fila(a, b, None), fila(a, b, Some(0))]);
}

#[test]
fn registros_mas_largos_de_lo_conocido_o_de_otro_tipo_se_saltan_bien() {
    let (a, b) = (en(BUCLE, 1), en(BUCLE, 2));
    // 4 y 12 dejan largos que no son múltiplo de 8: hay relleno que saltar.
    for crece in [4, 8, 12, 64] {
        let desconocido = registro(40 + crece, 0x4000, &[]);
        let l = lista(&[
            conexion(a, b, 501, true, crece),
            desconocido,
            conexion(b, a, 502, true, 0),
        ]);
        assert_eq!(
            filas(&l).unwrap(),
            [fila(a, b, Some(501)), fila(b, a, Some(502))],
            "crece {crece}"
        );
    }
}

#[test]
fn una_lista_cortada_en_cualquier_punto_es_un_error() {
    let (a, b) = (en(BUCLE, 1), en(BUCLE, 2));
    let l = lista(&[conexion(a, b, 501, true, 0)]);
    assert!(filas(&l).is_ok());
    for corte in 0..l.len() {
        assert!(filas(&l[..corte]).is_err(), "cortada en {corte}");
    }
}

#[test]
fn longitudes_imposibles_son_un_error_y_no_un_bucle() {
    let (a, b) = (en(BUCLE, 1), en(BUCLE, 2));
    for largo in [0u32, 7, u32::MAX] {
        // En la apertura y en el primer registro.
        for en in [0, CIERRE] {
            let mut l = lista(&[conexion(a, b, 501, true, 0)]);
            l[en..en + 4].copy_from_slice(&largo.to_ne_bytes());
            assert!(filas(&l).is_err(), "longitud {largo} en {en}");
        }
    }
}

#[test]
fn un_registro_conocido_demasiado_corto_es_un_error() {
    for tipo in [XSO_INPCB, XSO_SOCKET] {
        let l = lista(&[registro(40, tipo, &[])]);
        assert!(filas(&l).unwrap_err().contains("demasiado corto"));
    }
}

#[test]
fn una_lista_sin_conexiones_no_tiene_filas() {
    assert_eq!(filas(&lista(&[])).unwrap(), []);
}
