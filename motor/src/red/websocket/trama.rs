//! Tramas WebSocket (RFC 6455 §5): leer las del otro extremo y componer las propias, con la máscara
//! que toca a cada lado (el cliente enmascara todo lo que envía; el servidor, nada). Funciones puras
//! sobre bytes: la E/S es del dueño de la conexión.

use super::CodigoCierre;

/// Qué extremo de la sesión somos. Decide la máscara en los dos sentidos (RFC 6455 §5.1): lo que
/// enviamos la lleva solo si somos cliente, y lo que recibimos debe llevarla solo si somos servidor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Extremo {
    Cliente,
    /// Solo para pruebas (característica `servidor-ws-de-pruebas`): el producto es solo cliente y
    /// el lado servidor no debe entrar en el ejecutable.
    #[cfg(any(test, feature = "servidor-ws-de-pruebas"))]
    Servidor,
}

impl Extremo {
    /// ¿Lleva máscara lo que ENVÍA este extremo? (Lo que recibe, justo lo contrario.)
    pub(super) fn enmascara(self) -> bool {
        match self {
            Extremo::Cliente => true,
            #[cfg(any(test, feature = "servidor-ws-de-pruebas"))]
            Extremo::Servidor => false,
        }
    }
}

/// Código de operación de una trama.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Opcode {
    Continuacion,
    Texto,
    Binario,
    Cierre,
    Ping,
    Pong,
}

impl Opcode {
    fn de(valor: u8) -> Option<Opcode> {
        match valor {
            0x0 => Some(Opcode::Continuacion),
            0x1 => Some(Opcode::Texto),
            0x2 => Some(Opcode::Binario),
            0x8 => Some(Opcode::Cierre),
            0x9 => Some(Opcode::Ping),
            0xA => Some(Opcode::Pong),
            _ => None,
        }
    }

    fn valor(self) -> u8 {
        match self {
            Opcode::Continuacion => 0x0,
            Opcode::Texto => 0x1,
            Opcode::Binario => 0x2,
            Opcode::Cierre => 0x8,
            Opcode::Ping => 0x9,
            Opcode::Pong => 0xA,
        }
    }

    fn es_control(self) -> bool {
        match self {
            Opcode::Cierre | Opcode::Ping | Opcode::Pong => true,
            Opcode::Continuacion | Opcode::Texto | Opcode::Binario => false,
        }
    }
}

/// Trama ya leída.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Trama {
    pub(super) fin: bool,
    pub(super) opcode: Opcode,
    pub(super) carga: Vec<u8>,
}

/// Resultado de mirar los bytes pendientes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Analisis {
    /// Aún no hay una trama entera.
    Incompleta,
    /// Una trama y cuántos bytes ocupaba.
    Completa(Trama, usize),
}

/// El otro extremo rompió el protocolo: código con el que se le cierra y por qué.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Violacion {
    pub(super) codigo: CodigoCierre,
    pub(super) detalle: String,
}

fn violacion(codigo: CodigoCierre, detalle: &str) -> Violacion {
    Violacion {
        codigo,
        detalle: detalle.to_string(),
    }
}

/// Lee la primera trama que `extremo` recibe en `datos` (desenmascarada si venía con máscara). El
/// tope se comprueba con la cabecera, ANTES de esperar la carga: una longitud desmesurada no llega
/// a reservar memoria.
pub(super) fn analizar(
    datos: &[u8],
    tope_trama: usize,
    extremo: Extremo,
) -> Result<Analisis, Violacion> {
    let [b0, b1, ..] = *datos else {
        return Ok(Analisis::Incompleta);
    };
    let fin = b0 & 0x80 != 0;
    if b0 & 0x70 != 0 {
        return Err(violacion(
            CodigoCierre::PROTOCOLO,
            "bits reservados sin extensión",
        ));
    }
    let opcode = Opcode::de(b0 & 0x0F)
        .ok_or_else(|| violacion(CodigoCierre::PROTOCOLO, "código de operación reservado"))?;
    // El otro extremo enmascara justo cuando nosotros no: una trama al revés se rechaza (§5.1).
    let enmascarada = b1 & 0x80 != 0;
    if enmascarada == extremo.enmascara() {
        let detalle = if enmascarada {
            "el servidor no debe enmascarar sus tramas"
        } else {
            "el cliente debe enmascarar sus tramas"
        };
        return Err(violacion(CodigoCierre::PROTOCOLO, detalle));
    }
    let corta = u64::from(b1 & 0x7F);
    if opcode.es_control() && (!fin || corta > 125) {
        return Err(violacion(
            CodigoCierre::PROTOCOLO,
            "trama de control fragmentada o de más de 125 bytes",
        ));
    }
    let (longitud, cabecera): (u64, usize) = match corta {
        126 => {
            let Some(&[a, b]) = datos.get(2..4).and_then(|s| <&[u8; 2]>::try_from(s).ok()) else {
                return Ok(Analisis::Incompleta);
            };
            let n = u64::from(u16::from_be_bytes([a, b]));
            if n < 126 {
                return Err(violacion(CodigoCierre::PROTOCOLO, "longitud no mínima"));
            }
            (n, 4)
        }
        127 => {
            let Some(bytes) = datos.get(2..10).and_then(|s| <[u8; 8]>::try_from(s).ok()) else {
                return Ok(Analisis::Incompleta);
            };
            let n = u64::from_be_bytes(bytes);
            if n >> 63 != 0 || n < 65_536 {
                return Err(violacion(
                    CodigoCierre::PROTOCOLO,
                    "longitud de 64 bits no válida o no mínima",
                ));
            }
            (n, 10)
        }
        n => (n, 2),
    };
    let longitud = usize::try_from(longitud).unwrap_or(usize::MAX);
    if longitud > tope_trama {
        return Err(violacion(
            CodigoCierre::DEMASIADO_GRANDE,
            "trama mayor que el tope",
        ));
    }
    let inicio = cabecera + if enmascarada { 4 } else { 0 };
    let total = inicio.saturating_add(longitud);
    let (Some(mascara), Some(carga)) = (datos.get(cabecera..inicio), datos.get(inicio..total))
    else {
        return Ok(Analisis::Incompleta);
    };
    Ok(Analisis::Completa(
        Trama {
            fin,
            opcode,
            carga: aplicar_mascara(carga, mascara),
        },
        total,
    ))
}

/// XOR con la máscara repetida (RFC 6455 §5.3): enmascarar y desenmascarar son la misma operación.
/// Sin máscara (`mascara` vacía) devuelve la carga tal cual.
fn aplicar_mascara(carga: &[u8], mascara: &[u8]) -> Vec<u8> {
    if mascara.is_empty() {
        return carga.to_vec();
    }
    carga
        .iter()
        .zip(mascara.iter().cycle())
        .map(|(byte, m)| byte ^ m)
        .collect()
}

/// Compone una trama completa (`FIN` puesto): con `Some(mascara)` la de un cliente, con `None` la
/// de un servidor.
pub(super) fn codificar(opcode: Opcode, carga: &[u8], mascara: Option<[u8; 4]>) -> Vec<u8> {
    let bit = if mascara.is_some() { 0x80 } else { 0 };
    let mut trama = Vec::with_capacity(carga.len() + 14);
    trama.push(0x80 | opcode.valor());
    match carga.len() {
        n @ 0..=125 => trama.push(bit | n as u8),
        n @ 126..=0xFFFF => {
            trama.push(bit | 126);
            trama.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            trama.push(bit | 127);
            trama.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    let mascara = mascara.as_ref().map_or(&[][..], |m| &m[..]);
    trama.extend_from_slice(mascara);
    trama.extend(aplicar_mascara(carga, mascara));
    trama
}

#[cfg(test)]
mod pruebas {
    use super::*;

    const MASCARA_RFC: [u8; 4] = [0x37, 0xfa, 0x21, 0x3d];

    fn completa(datos: &[u8]) -> (Trama, usize) {
        match analizar(datos, 1 << 20, Extremo::Cliente).unwrap() {
            Analisis::Completa(t, n) => (t, n),
            Analisis::Incompleta => panic!("incompleta"),
        }
    }

    fn codigo(datos: &[u8], tope: usize) -> u16 {
        analizar(datos, tope, Extremo::Cliente)
            .unwrap_err()
            .codigo
            .valor()
    }

    #[test]
    fn vectores_del_rfc_6455_5_7() {
        // Texto sin máscara de una trama.
        let (t, n) = completa(&[0x81, 0x05, 0x48, 0x65, 0x6c, 0x6c, 0x6f]);
        assert_eq!(
            (t.fin, t.opcode, t.carga.as_slice(), n),
            (true, Opcode::Texto, &b"Hello"[..], 7)
        );
        // Texto con máscara (lo compone el cliente).
        assert_eq!(
            codificar(Opcode::Texto, b"Hello", Some(MASCARA_RFC)),
            [0x81, 0x85, 0x37, 0xfa, 0x21, 0x3d, 0x7f, 0x9f, 0x4d, 0x51, 0x58]
        );
        // Texto fragmentado sin máscara.
        let (t, _) = completa(&[0x01, 0x03, 0x48, 0x65, 0x6c]);
        assert_eq!(
            (t.fin, t.opcode, t.carga.as_slice()),
            (false, Opcode::Texto, &b"Hel"[..])
        );
        let (t, _) = completa(&[0x80, 0x02, 0x6c, 0x6f]);
        assert_eq!(
            (t.fin, t.opcode, t.carga.as_slice()),
            (true, Opcode::Continuacion, &b"lo"[..])
        );
        // Ping sin máscara y su Pong con máscara.
        let (t, _) = completa(&[0x89, 0x05, 0x48, 0x65, 0x6c, 0x6c, 0x6f]);
        assert_eq!(
            (t.opcode, t.carga.as_slice()),
            (Opcode::Ping, &b"Hello"[..])
        );
        assert_eq!(
            codificar(Opcode::Pong, b"Hello", Some(MASCARA_RFC)),
            [0x8a, 0x85, 0x37, 0xfa, 0x21, 0x3d, 0x7f, 0x9f, 0x4d, 0x51, 0x58]
        );
        // 256 bytes binarios (longitud de 16 bits) y 64 KiB (longitud de 64 bits).
        let mut d = vec![0x82, 0x7E, 0x01, 0x00];
        d.extend(std::iter::repeat_n(7u8, 256));
        let (t, n) = completa(&d);
        assert_eq!((t.opcode, t.carga.len(), n), (Opcode::Binario, 256, 260));
        let mut d = vec![0x82, 0x7F, 0, 0, 0, 0, 0, 1, 0, 0];
        d.extend(std::iter::repeat_n(9u8, 65_536));
        let (t, n) = completa(&d);
        assert_eq!((t.carga.len(), n), (65_536, 65_546));
    }

    #[test]
    fn codifica_las_tres_formas_de_longitud() {
        let m = Some([1, 2, 3, 4]);
        assert_eq!(codificar(Opcode::Binario, &[0; 125], m)[1], 0x80 | 125);
        let t = codificar(Opcode::Binario, &[0; 126], m);
        assert_eq!(t[1..4], [0x80 | 126, 0, 126]);
        let t = codificar(Opcode::Binario, &[0; 70_000], m);
        assert_eq!(t[1], 0x80 | 127);
        assert_eq!(u64::from_be_bytes(t[2..10].try_into().unwrap()), 70_000);
        assert_eq!(t.len(), 14 + 70_000);
    }

    #[test]
    fn el_servidor_exige_la_mascara_y_no_la_pone() {
        // Texto con máscara del RFC 6455 §5.7, leído por el servidor y desenmascarado.
        let masc = [
            0x81, 0x85, 0x37, 0xfa, 0x21, 0x3d, 0x7f, 0x9f, 0x4d, 0x51, 0x58,
        ];
        match analizar(&masc, 100, Extremo::Servidor).unwrap() {
            Analisis::Completa(t, n) => assert_eq!((t.carga.as_slice(), n), (&b"Hello"[..], 11)),
            Analisis::Incompleta => panic!("incompleta"),
        }
        // Mientras falte un byte de la máscara o de la carga, incompleta.
        for corte in 0..masc.len() {
            assert_eq!(
                analizar(&masc[..corte], 100, Extremo::Servidor).unwrap(),
                Analisis::Incompleta
            );
        }
        // Una trama de cliente sin máscara es un error de protocolo (§5.1).
        let llana = [0x81, 0x05, 0x48, 0x65, 0x6c, 0x6c, 0x6f];
        let v = analizar(&llana, 100, Extremo::Servidor).unwrap_err();
        assert_eq!(v.codigo.valor(), 1002);
        // Lo que manda el servidor va sin máscara: el primer vector del RFC.
        assert_eq!(codificar(Opcode::Texto, b"Hello", None), llana);
    }

    #[test]
    fn incompletas_hasta_tener_la_trama_entera() {
        let entera = [0x81, 0x05, 0x48, 0x65, 0x6c, 0x6c, 0x6f];
        for corte in 0..entera.len() {
            assert_eq!(
                analizar(&entera[..corte], 100, Extremo::Cliente).unwrap(),
                Analisis::Incompleta
            );
        }
        assert_eq!(
            analizar(&[0x82, 0x7E, 0x01], 1000, Extremo::Cliente).unwrap(),
            Analisis::Incompleta
        );
        assert_eq!(
            analizar(&[0x82, 0x7F, 0, 0, 0], 1 << 20, Extremo::Cliente).unwrap(),
            Analisis::Incompleta
        );
    }

    #[test]
    fn rechaza_tramas_malformadas() {
        assert_eq!(codigo(&[0xC1, 0x00], 100), 1002); // RSV1 sin extensión
        assert_eq!(codigo(&[0x83, 0x00], 100), 1002); // opcode reservado
        assert_eq!(codigo(&[0x81, 0x81, 1, 2, 3, 4, 5], 100), 1002); // máscara del servidor
        assert_eq!(codigo(&[0x09, 0x00], 100), 1002); // ping sin FIN
        assert_eq!(codigo(&[0x89, 0x7E, 0x00, 0x7E], 1000), 1002); // control > 125
        assert_eq!(codigo(&[0x82, 0x7E, 0x00, 0x05], 1000), 1002); // 16 bits no mínima
        assert_eq!(codigo(&[0x82, 0x7F, 0, 0, 0, 0, 0, 0, 0, 5], 1000), 1002); // 64 bits no mínima
        assert_eq!(
            codigo(&[0x82, 0x7F, 0x80, 0, 0, 0, 0, 0, 0, 0], usize::MAX),
            1002
        ); // bit alto
        assert_eq!(codigo(&[0x82, 0x7E, 0x04, 0x00], 1000), 1009); // pasa del tope
        assert_eq!(
            codigo(&[0x82, 0x7F, 0, 0, 0x10, 0, 0, 0, 0, 0], 1 << 20),
            1009
        ); // 16 TiB anunciados: se corta sin reservar
    }
}
