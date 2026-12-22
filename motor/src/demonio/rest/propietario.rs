//! De quién es el proceso que está al otro lado de una conexión de loopback.
//!
//! En Linux y en macOS otro usuario del equipo puede leer la línea de órdenes del navegador, vale
//! incluido, y canjearlo antes que él. Lo que no puede es abrir un socket a nombre del dueño del
//! demonio: el núcleo publica de qué usuario es cada uno, y ahí se busca la fila del cliente (la que
//! tiene por dirección local la que aquí es remota). Linux lo publica en `/proc/net/tcp` y
//! `/proc/net/tcp6`; macOS, en la lista que analiza [`pcblist`].
//!
//! Root cuenta como propio: puede leer la base de todas formas, y en WSL el navegador de Windows
//! llega por un proceso de root. Una fila de root SIN inodo es otra cosa: así publica el núcleo un
//! socket que su proceso ya ha cerrado, sin decir de quién era, de modo que se toma por ajeno. En macOS la que ya no tiene
//! socket se pasa por alto, como si no estuviera.
//!
//! No saberlo no es una respuesta única, porque otro usuario puede provocarlo: con miles de sockets
//! suyos la tabla pasa del tope, y agotando los descriptores del demonio no se puede ni abrir. Por eso
//! cada motivo es un caso de [`Propietario`], y el «no lo sé» sin motivo solo existe donde el sistema
//! no publica el dato.
//!
//! Puerta pública: [`Propietario`] y [`del_otro_extremo`].

#[cfg(any(target_os = "macos", test))]
mod creciente;
#[cfg(any(target_os = "macos", test))]
mod pcblist;
#[cfg(target_os = "macos")]
mod sysctl;

use crate::red::http::servidor::ContextoConexion;
#[cfg(any(target_os = "linux", test))]
use std::net::{Ipv4Addr, Ipv6Addr};
#[cfg(any(target_os = "linux", target_os = "macos", test))]
use std::{
    io,
    net::{IpAddr, SocketAddr},
};

/// De quién es el socket del cliente, o por qué no se sabe.
#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos", test)),
    expect(
        dead_code,
        reason = "solo Linux y macOS publican de quién es un socket"
    )
)]
pub(super) enum Propietario {
    /// Del usuario del demonio o de root.
    Propio,
    /// De otro usuario.
    Ajeno,
    /// Las tablas se han leído y no está. En WSL cabe que sea legítimo: con la red en modo espejo, el
    /// navegador de Windows llega por una red que el núcleo de Linux no enseña.
    SinFila { en_wsl: bool },
    /// Alguna tabla no se ha podido leer entera, y en las demás no está. Lleva el motivo.
    Ilegible(String),
    /// El usuario ha pedido que no se mire.
    SinComprobar,
    /// Este sistema no publica de quién es un socket.
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    Desconocido,
}

/// Las tablas de sockets del núcleo.
#[cfg(any(target_os = "linux", test))]
const TABLAS: [&str; 2] = ["/proc/net/tcp", "/proc/net/tcp6"];

/// La versión del núcleo.
#[cfg(any(target_os = "linux", test))]
const VERSION_DEL_NUCLEO: &str = "/proc/sys/kernel/osrelease";

/// Tope de lectura de cada tabla (unos 100.000 sockets).
#[cfg(target_os = "linux")]
const TOPE_DE_TABLA: u64 = 16 * 1024 * 1024;

/// De quién es el socket que abrió esta conexión.
#[cfg(target_os = "linux")]
pub(super) fn del_otro_extremo(conexion: &ContextoConexion) -> Propietario {
    buscar(conexion, crate::tuberia::usuario::uid_real(), |ruta| {
        crate::lectura_acotada::leer_texto_laxo(ruta, TOPE_DE_TABLA)
    })
}

/// De quién es el socket que abrió esta conexión.
#[cfg(target_os = "macos")]
pub(super) fn del_otro_extremo(conexion: &ContextoConexion) -> Propietario {
    en_la_lista(
        conexion,
        crate::tuberia::usuario::uid_real(),
        sysctl::leer(c"net.inet.tcp.pcblist_n"),
    )
}

/// De quién es, según la lista de conexiones de macOS (o el fallo al pedirla).
#[cfg(any(target_os = "macos", test))]
fn en_la_lista(conexion: &ContextoConexion, uid: u32, lista: io::Result<Vec<u8>>) -> Propietario {
    let filas = match lista
        .map_err(|e| e.to_string())
        .and_then(|l| pcblist::filas(&l))
    {
        Ok(filas) => filas,
        Err(motivo) => return Propietario::Ilegible(motivo),
    };
    let (cliente, servidor) = (canonica(conexion.remoto), canonica(conexion.local));
    filas
        .iter()
        .filter(|f| f.local == cliente && f.remota == servidor)
        .find_map(|f| f.uid)
        .map_or(Propietario::SinFila { en_wsl: false }, |dueno| {
            segun_uid(dueno, uid)
        })
}

/// La regla, igual en todos los sistemas: propio si el socket (vivo) es del usuario `uid` o de root.
#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn segun_uid(dueno: u32, uid: u32) -> Propietario {
    if dueno == uid || dueno == 0 {
        Propietario::Propio
    } else {
        Propietario::Ajeno
    }
}

/// De quién es el socket que abrió esta conexión: este sistema no lo publica.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) fn del_otro_extremo(_conexion: &ContextoConexion) -> Propietario {
    Propietario::Desconocido
}

/// [`del_otro_extremo`] con el sistema por parámetro: `leer` da el texto de un fichero de `/proc`.
#[cfg(any(target_os = "linux", test))]
fn buscar(
    conexion: &ContextoConexion,
    uid: u32,
    leer: impl Fn(&str) -> io::Result<String>,
) -> Propietario {
    let mut fallo = None;
    for ruta in TABLAS {
        match leer(ruta) {
            Ok(tabla) => {
                if let Some(hallado) = en_la_tabla(&tabla, conexion.remoto, conexion.local, uid) {
                    return hallado;
                }
            }
            // Un núcleo sin IPv6 no tiene la segunda tabla: no hay sockets suyos que mirar.
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => fallo = Some(e.to_string()),
        }
    }
    match fallo {
        Some(motivo) => Propietario::Ilegible(motivo),
        None => Propietario::SinFila {
            en_wsl: es_wsl(leer),
        },
    }
}

/// ¿Es el núcleo de WSL? Los de Microsoft llevan su nombre en la versión; uno compilado por el
/// usuario, normalmente, «WSL». Si no se puede leer, no lo es.
#[cfg(any(target_os = "linux", test))]
fn es_wsl(leer: impl Fn(&str) -> io::Result<String>) -> bool {
    leer(VERSION_DEL_NUCLEO).is_ok_and(|version| {
        let version = version.to_ascii_lowercase();
        version.contains("microsoft") || version.contains("wsl")
    })
}

/// Busca en una tabla de sockets el que va de `cliente` a `servidor`. `None` si no está.
#[cfg(any(target_os = "linux", test))]
fn en_la_tabla(
    tabla: &str,
    cliente: SocketAddr,
    servidor: SocketAddr,
    uid: u32,
) -> Option<Propietario> {
    // Columnas: `sl local remota estado colas temporizador reintentos uid espera inodo ...`.
    tabla.lines().skip(1).find_map(|fila| {
        let mut columnas = fila.split_whitespace().skip(1);
        let local = direccion(columnas.next()?)?;
        let remota = direccion(columnas.next()?)?;
        if local != canonica(cliente) || remota != canonica(servidor) {
            return None;
        }
        let dueno: u32 = columnas.nth(4)?.parse().ok()?;
        let cerrado = columnas.nth(1)? == "0";
        Some(match dueno {
            0 if cerrado => Propietario::Ajeno,
            _ => segun_uid(dueno, uid),
        })
    })
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn canonica(d: SocketAddr) -> (IpAddr, u16) {
    (d.ip().to_canonical(), d.port())
}

/// `0100007F:0BB9` o su forma de 32 dígitos: palabras de 32 bits en el orden de bytes de la máquina,
/// y el puerto en hexadecimal corriente.
#[cfg(any(target_os = "linux", test))]
fn direccion(texto: &str) -> Option<(IpAddr, u16)> {
    let (ip, puerto) = texto.split_once(':')?;
    let palabra = |i: usize| {
        let trozo = ip.get(i * 8..(i + 1) * 8)?;
        u32::from_str_radix(trozo, 16).ok().map(u32::to_ne_bytes)
    };
    let ip = match ip.len() {
        8 => IpAddr::V4(Ipv4Addr::from(palabra(0)?)),
        32 => {
            let mut bytes = [0u8; 16];
            for (i, hueco) in bytes.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                *hueco = palabra(i)?;
            }
            IpAddr::V6(Ipv6Addr::from(bytes)).to_canonical()
        }
        _ => return None,
    };
    Some((ip, u16::from_str_radix(puerto, 16).ok()?))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    const CABECERA: &str = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode";

    /// Una fila tal como la escribe el núcleo.
    fn fila(local: &str, remota: &str, uid: u32, inodo: u32) -> String {
        format!("   7: {local} {remota} 01 00000000:00000000 00:00000000 00000000  {uid}        0 {inodo} 1 0000000000000000 20 4 30 10 -1")
    }

    fn mirar(filas: &[String], uid: u32) -> Option<Propietario> {
        let tabla = format!("{CABECERA}\n{}\n", filas.join("\n"));
        let (cliente, servidor) = ("127.0.0.1:43000", "127.0.0.1:3001");
        en_la_tabla(
            &tabla,
            cliente.parse().unwrap(),
            servidor.parse().unwrap(),
            uid,
        )
    }

    // 43000 = A7F8, 3001 = 0BB9.
    const CLIENTE: &str = "0100007F:A7F8";
    const SERVIDOR: &str = "0100007F:0BB9";

    #[test]
    fn el_uid_de_la_fila_del_cliente_dice_de_quien_es() {
        // La fila del lado del servidor (la del propio demonio) no cuenta: es la del revés.
        let mia = fila(SERVIDOR, CLIENTE, 1000, 11);
        let del_cliente =
            |uid, inodo| mirar(&[mia.clone(), fila(CLIENTE, SERVIDOR, uid, inodo)], 1000);
        assert_eq!(del_cliente(1000, 22), Some(Propietario::Propio));
        assert_eq!(del_cliente(0, 22), Some(Propietario::Propio));
        assert_eq!(del_cliente(1001, 22), Some(Propietario::Ajeno));
        // Ya cerrado: el núcleo lo publica como de root y sin inodo.
        assert_eq!(del_cliente(0, 0), Some(Propietario::Ajeno));
        assert_eq!(mirar(&[mia], 1000), None);
    }

    #[test]
    fn un_demonio_de_root_tampoco_da_por_suyo_un_socket_cerrado() {
        assert_eq!(
            mirar(&[fila(CLIENTE, SERVIDOR, 0, 0)], 0),
            Some(Propietario::Ajeno)
        );
        assert_eq!(
            mirar(&[fila(CLIENTE, SERVIDOR, 0, 5)], 0),
            Some(Propietario::Propio)
        );
    }

    #[test]
    fn un_cliente_de_doble_pila_aparece_en_la_tabla_de_ipv6() {
        let mapeada = |puerto: &str| format!("0000000000000000FFFF00000100007F:{puerto}");
        assert_eq!(
            mirar(&[fila(&mapeada("A7F8"), &mapeada("0BB9"), 1001, 9)], 1000),
            Some(Propietario::Ajeno)
        );
    }

    #[test]
    fn otro_puerto_o_una_fila_ilegible_no_son_el_cliente() {
        assert_eq!(
            mirar(
                &[
                    fila("0100007F:A7F9", SERVIDOR, 1001, 9),
                    fila(CLIENTE, "0100007F:0BBA", 1001, 9),
                    "basura".to_string(),
                    fila("ñ100007:A7F8", SERVIDOR, 1001, 9),
                ],
                1000
            ),
            None
        );
    }

    /// `en_la_lista` con esa fila para el cliente, para el usuario 501.
    fn en_macos(uid: u32, con_socket: bool) -> Propietario {
        let c = conexion();
        let (cliente, demonio) = (canonica(c.remoto), canonica(c.local));
        let lista = pcblist::pruebas::lista(&[
            // El otro lado de la misma conexión, que es del demonio y no dice nada del cliente.
            pcblist::pruebas::conexion(demonio, cliente, 501, true, 0),
            pcblist::pruebas::conexion(cliente, demonio, uid, con_socket, 0),
        ]);
        en_la_lista(&c, 501, Ok(lista))
    }

    #[test]
    fn en_macos_el_usuario_de_la_fila_del_cliente_dice_de_quien_es() {
        assert_eq!(en_macos(501, true), Propietario::Propio);
        assert_eq!(en_macos(0, true), Propietario::Propio);
        assert_eq!(en_macos(502, true), Propietario::Ajeno);
        // Sin socket, el cero no es root: nadie dice de quién es.
        assert_eq!(en_macos(0, false), Propietario::SinFila { en_wsl: false });
    }

    #[test]
    fn en_macos_ni_la_ausencia_ni_una_lista_ilegible_pasan_por_propias() {
        let vacia = pcblist::pruebas::lista(&[]);
        assert_eq!(
            en_la_lista(&conexion(), 501, Ok(vacia.clone())),
            Propietario::SinFila { en_wsl: false }
        );
        for lista in [
            Ok(vacia[..30].to_vec()),
            Ok(Vec::new()),
            Err(io::Error::from_raw_os_error(12)),
        ] {
            assert!(matches!(
                en_la_lista(&conexion(), 501, lista),
                Propietario::Ilegible(_)
            ));
        }
    }

    /// La lista del sistema de verdad: una conexión abierta por este proceso sale como propia, y la
    /// misma con otro usuario por dueño del demonio, como ajena.
    #[cfg(target_os = "macos")]
    #[test]
    fn en_macos_el_sistema_dice_que_una_conexion_de_este_proceso_es_propia() {
        use std::net::{TcpListener, TcpStream};
        for direccion in ["127.0.0.1:0", "[::1]:0"] {
            let escucha = TcpListener::bind(direccion).unwrap();
            let cliente = TcpStream::connect(escucha.local_addr().unwrap()).unwrap();
            let (_servidor, remoto) = escucha.accept().unwrap();
            let c = ContextoConexion {
                remoto,
                local: cliente.peer_addr().unwrap(),
            };
            assert_eq!(del_otro_extremo(&c), Propietario::Propio, "{direccion}");
            let yo = crate::tuberia::usuario::uid_real();
            // Lo de root es de todos: ahí no se puede ver un ajeno.
            if yo != 0 {
                let lista = sysctl::leer(c"net.inet.tcp.pcblist_n");
                assert_eq!(en_la_lista(&c, yo + 1, lista), Propietario::Ajeno);
            }
        }
    }

    const NATIVO: &str = "6.8.0-49-generic\n";
    const DE_WSL: &str = "6.18.58.1-microsoft-standard-WSL2\n";

    fn conexion() -> ContextoConexion {
        ContextoConexion {
            remoto: "127.0.0.1:43000".parse().unwrap(),
            local: "127.0.0.1:3001".parse().unwrap(),
        }
    }

    fn tabla_con(uid: u32) -> io::Result<String> {
        Ok(format!(
            "{CABECERA}\n{}\n",
            fila(CLIENTE, SERVIDOR, uid, 22)
        ))
    }

    fn vacia() -> io::Result<String> {
        Ok(format!("{CABECERA}\n"))
    }

    fn error(clase: io::ErrorKind) -> io::Result<String> {
        Err(io::Error::new(clase, "no se deja leer"))
    }

    /// `del_otro_extremo` con esas dos tablas y esa versión del núcleo, para el usuario 1000.
    fn con(
        tcp: fn() -> io::Result<String>,
        tcp6: fn() -> io::Result<String>,
        version: fn() -> io::Result<String>,
    ) -> Propietario {
        buscar(&conexion(), 1000, |ruta| match ruta {
            "/proc/net/tcp" => tcp(),
            "/proc/net/tcp6" => tcp6(),
            "/proc/sys/kernel/osrelease" => version(),
            otra => panic!("no hay por qué leer {otra}"),
        })
    }

    #[test]
    fn una_tabla_que_no_se_puede_leer_entera_no_se_confunde_con_no_estar() {
        let ilegible = Propietario::Ilegible("no se deja leer".to_string());
        let muchos = || error(io::ErrorKind::FileTooLarge);
        let sin_descriptores = || Err(io::Error::from_raw_os_error(24));
        // En WSL tampoco: ahí solo se explica que falte la fila.
        assert_eq!(con(muchos, vacia, || Ok(DE_WSL.into())), ilegible);
        assert_eq!(con(vacia, muchos, || Ok(NATIVO.into())), ilegible);
        assert!(matches!(
            con(sin_descriptores, sin_descriptores, || Ok(DE_WSL.into())),
            Propietario::Ilegible(_)
        ));
    }

    #[test]
    fn si_una_tabla_ya_da_la_fila_no_importa_que_falle_la_otra() {
        let denegada = || error(io::ErrorKind::PermissionDenied);
        let nativo = || Ok(NATIVO.to_string());
        assert_eq!(
            con(|| tabla_con(1000), denegada, nativo),
            Propietario::Propio
        );
        assert_eq!(
            con(denegada, || tabla_con(1000), nativo),
            Propietario::Propio
        );
        assert_eq!(
            con(denegada, || tabla_con(1001), nativo),
            Propietario::Ajeno
        );
    }

    #[test]
    fn que_falte_la_fila_dice_si_es_wsl() {
        let sin_fila = |version| con(vacia, vacia, version);
        for (version, en_wsl) in [
            (
                (|| Ok(NATIVO.to_string())) as fn() -> io::Result<String>,
                false,
            ),
            (|| Ok(DE_WSL.to_string()), true),
            (|| Ok("4.4.0-19041-Microsoft\n".to_string()), true),
            (|| Ok("6.6.0-mio-wsl2+\n".to_string()), true),
            (|| error(io::ErrorKind::PermissionDenied), false),
        ] {
            assert_eq!(sin_fila(version), Propietario::SinFila { en_wsl });
        }
    }

    #[test]
    fn un_nucleo_sin_ipv6_no_es_un_fallo_de_lectura() {
        let no_existe = || error(io::ErrorKind::NotFound);
        assert_eq!(
            con(vacia, no_existe, || Ok(DE_WSL.into())),
            Propietario::SinFila { en_wsl: true }
        );
    }

    /// Contra el núcleo de verdad: un socket de esta prueba es del usuario que la ejecuta.
    #[cfg(target_os = "linux")]
    #[test]
    fn el_nucleo_dice_que_un_socket_propio_es_nuestro() {
        let oyente = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let _cliente = std::net::TcpStream::connect(oyente.local_addr().unwrap()).unwrap();
        let (aceptada, remoto) = oyente.accept().unwrap();
        let conexion = ContextoConexion {
            remoto,
            local: aceptada.local_addr().unwrap(),
        };
        assert_eq!(del_otro_extremo(&conexion), Propietario::Propio);
    }
}
