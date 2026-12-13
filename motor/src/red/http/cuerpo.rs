//! Cuerpo de una respuesta HTTP/1.1: decidir cómo se delimita (RFC 9112 §6.3) y entregarlo por
//! trozos a un sumidero, sin guardarlo entero (las descargas pasan de cientos de MB).

use super::cabeza::{leer_linea, Cabeceras, ErrorLongitud};
use super::ErrorHttp;
use crate::red::flujo::Flujo;
use crate::red::lector::Lector;

/// Tope de la línea de tamaño de un trozo (`chunked`), extensiones incluidas.
const TOPE_LINEA_TROZO: usize = 4096;
/// Tope de las cabeceras finales de un cuerpo troceado.
const TOPE_COLA: usize = 16 * 1024;

/// Cómo se delimita el cuerpo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Marco {
    /// Sin cuerpo (1xx, 204, 304).
    Vacio,
    /// `Content-Length`.
    Longitud(u64),
    /// `Transfer-Encoding: chunked`.
    Troceado,
    /// Hasta que el servidor cierre.
    HastaCierre,
}

/// Decide el marco del cuerpo. Rechaza lo ambiguo (longitud y troceado a la vez, longitudes
/// distintas) y las codificaciones que el cliente no pidió.
pub(super) fn marco(estado: u16, cabeceras: &Cabeceras) -> Result<Marco, ErrorHttp> {
    if (100..200).contains(&estado) || estado == 204 || estado == 304 {
        return Ok(Marco::Vacio);
    }
    if let Some(codificacion) = cabeceras.obtener("content-encoding") {
        if !codificacion.eq_ignore_ascii_case("identity") {
            return Err(ErrorHttp::CodificacionNoSoportada {
                valor: codificacion.to_string(),
            });
        }
    }
    if let Some(transferencia) = cabeceras.obtener("transfer-encoding") {
        // Cualquier `Content-Length` junto a `Transfer-Encoding` es ambiguo, sea válido o no.
        if cabeceras.todas("content-length").next().is_some() {
            return Err(ErrorHttp::CuerpoAmbiguo);
        }
        if cabeceras.todas("transfer-encoding").count() == 1
            && transferencia.trim().eq_ignore_ascii_case("chunked")
        {
            return Ok(Marco::Troceado);
        }
        return Err(ErrorHttp::CodificacionNoSoportada {
            valor: transferencia.to_string(),
        });
    }
    // La regla de la longitud única es de `Cabeceras` (la misma que aplica el servidor).
    match cabeceras.longitud_unica() {
        Ok(Some(n)) => Ok(Marco::Longitud(n)),
        Ok(None) => Ok(Marco::HastaCierre),
        Err(ErrorLongitud::Contradictoria) => Err(ErrorHttp::CuerpoAmbiguo),
        Err(ErrorLongitud::NoValida(texto)) => Err(ErrorHttp::RespuestaMalFormada {
            detalle: format!("Content-Length no válido: «{texto}»"),
        }),
        Err(ErrorLongitud::FueraDeRango(texto)) => Err(ErrorHttp::RespuestaMalFormada {
            detalle: format!("Content-Length fuera de rango: «{texto}»"),
        }),
    }
}

/// Lee el cuerpo según `marco` y lo entrega por trozos a `sumidero`. Devuelve los bytes del
/// cuerpo leídos.
pub(super) fn leer<F: Flujo>(
    lector: &mut Lector<F>,
    marco: Marco,
    sumidero: &mut dyn FnMut(&[u8]) -> Result<(), ErrorHttp>,
) -> Result<u64, ErrorHttp> {
    match marco {
        Marco::Vacio => Ok(0),
        Marco::Longitud(n) => pasar(lector, n, 0, sumidero),
        Marco::HastaCierre => {
            let mut recibidos = 0u64;
            // Cota: termina en el cierre; cada vuelta entrega o lee (acotada por la inactividad).
            loop {
                if lector.pendiente().is_empty()
                    && lector.rellenar().map_err(ErrorHttp::de_io)? == 0
                {
                    return Ok(recibidos);
                }
                let trozo = lector.pendiente();
                let n = trozo.len();
                sumidero(trozo)?;
                lector.consumir(n);
                recibidos += n as u64;
            }
        }
        Marco::Troceado => leer_troceado(lector, sumidero),
    }
}

fn leer_troceado<F: Flujo>(
    lector: &mut Lector<F>,
    sumidero: &mut dyn FnMut(&[u8]) -> Result<(), ErrorHttp>,
) -> Result<u64, ErrorHttp> {
    let mut recibidos = 0u64;
    // Cota: cada vuelta consume una línea de tamaño y su trozo; termina en el trozo de tamaño 0.
    loop {
        let linea = leer_linea(lector, TOPE_LINEA_TROZO).map_err(|e| cortado(e, recibidos))?;
        let tamano = tamano_de_trozo(&linea)?;
        if tamano == 0 {
            leer_cola(lector)?;
            return Ok(recibidos);
        }
        recibidos = pasar(lector, tamano, recibidos, sumidero)?;
        let fin = leer_linea(lector, 2).map_err(|e| cortado(e, recibidos))?;
        if !fin.is_empty() {
            return Err(ErrorHttp::RespuestaMalFormada {
                detalle: "trozo sin CRLF final".to_string(),
            });
        }
    }
}

/// Las cabeceras finales de un cuerpo troceado se leen y se descartan.
fn leer_cola<F: Flujo>(lector: &mut Lector<F>) -> Result<(), ErrorHttp> {
    let mut restante = TOPE_COLA;
    loop {
        let linea = leer_linea(lector, restante)?;
        if linea.is_empty() {
            return Ok(());
        }
        restante = restante
            .checked_sub(linea.len() + 2)
            .ok_or(ErrorHttp::CabezaDemasiadoGrande)?;
    }
}

/// Tamaño hexadecimal de un trozo, sin extensiones (`;...`).
fn tamano_de_trozo(linea: &[u8]) -> Result<u64, ErrorHttp> {
    let hex = linea.split(|&b| b == b';').next().unwrap_or(&[]);
    let hex = std::str::from_utf8(hex)
        .unwrap_or("")
        .trim_matches([' ', '\t']);
    if hex.is_empty() || hex.len() > 16 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ErrorHttp::RespuestaMalFormada {
            detalle: format!("tamaño de trozo no válido: «{hex}»"),
        });
    }
    u64::from_str_radix(hex, 16).map_err(|_| ErrorHttp::RespuestaMalFormada {
        detalle: format!("tamaño de trozo fuera de rango: «{hex}»"),
    })
}

/// Entrega exactamente `n` bytes del flujo al sumidero. `previos` son los bytes del cuerpo ya
/// entregados (para el informe de corte); devuelve el total acumulado.
fn pasar<F: Flujo>(
    lector: &mut Lector<F>,
    n: u64,
    previos: u64,
    sumidero: &mut dyn FnMut(&[u8]) -> Result<(), ErrorHttp>,
) -> Result<u64, ErrorHttp> {
    let mut faltan = n;
    let mut recibidos = previos;
    // Cota: cada vuelta entrega al menos un byte o lee; el fin del flujo corta con error.
    while faltan > 0 {
        if lector.pendiente().is_empty() {
            let leidos = lector
                .rellenar()
                .map_err(|e| cortado(ErrorHttp::de_io(e), recibidos))?;
            if leidos == 0 {
                return Err(ErrorHttp::CuerpoCortado { recibidos });
            }
        }
        let pendiente = lector.pendiente();
        let k = pendiente
            .len()
            .min(usize::try_from(faltan).unwrap_or(usize::MAX));
        sumidero(pendiente.get(..k).unwrap_or(&[]))?;
        lector.consumir(k);
        faltan -= k as u64;
        recibidos += k as u64;
    }
    Ok(recibidos)
}

/// Un fin de flujo a mitad de cuerpo es un corte, no una respuesta mal formada.
fn cortado(e: ErrorHttp, recibidos: u64) -> ErrorHttp {
    match e {
        ErrorHttp::RespuestaMalFormada { .. } => ErrorHttp::CuerpoCortado { recibidos },
        otro => otro,
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn cab(pares: &[(&str, &str)]) -> Cabeceras {
        let mut c = Cabeceras::default();
        for (n, v) in pares {
            c.0.push((n.to_string(), v.to_string()));
        }
        c
    }

    #[test]
    fn decide_el_marco() {
        assert_eq!(
            marco(204, &cab(&[("Content-Length", "5")])).unwrap(),
            Marco::Vacio
        );
        assert_eq!(marco(304, &cab(&[])).unwrap(), Marco::Vacio);
        assert_eq!(
            marco(200, &cab(&[("content-length", "12")])).unwrap(),
            Marco::Longitud(12)
        );
        assert_eq!(
            marco(200, &cab(&[("Content-Length", "7, 7")])).unwrap(),
            Marco::Longitud(7)
        );
        assert_eq!(
            marco(200, &cab(&[("Transfer-Encoding", "Chunked")])).unwrap(),
            Marco::Troceado
        );
        assert_eq!(marco(200, &cab(&[])).unwrap(), Marco::HastaCierre);
        assert!(matches!(
            marco(
                200,
                &cab(&[("Transfer-Encoding", "chunked"), ("Content-Length", "3")])
            ),
            Err(ErrorHttp::CuerpoAmbiguo)
        ));
        assert!(matches!(
            marco(
                200,
                &cab(&[("Content-Length", "3"), ("Content-Length", "4")])
            ),
            Err(ErrorHttp::CuerpoAmbiguo)
        ));
        assert!(matches!(
            marco(200, &cab(&[("Transfer-Encoding", "gzip, chunked")])),
            Err(ErrorHttp::CodificacionNoSoportada { .. })
        ));
        assert!(matches!(
            marco(200, &cab(&[("Content-Encoding", "gzip")])),
            Err(ErrorHttp::CodificacionNoSoportada { .. })
        ));
        assert!(matches!(
            marco(200, &cab(&[("Content-Length", "-1")])),
            Err(ErrorHttp::RespuestaMalFormada { .. })
        ));
    }

    #[test]
    fn lee_el_tamano_de_trozo() {
        assert_eq!(tamano_de_trozo(b"1a").unwrap(), 26);
        assert_eq!(tamano_de_trozo(b"FF;ext=1").unwrap(), 255);
        assert_eq!(tamano_de_trozo(b"0").unwrap(), 0);
        assert!(tamano_de_trozo(b"").is_err());
        assert!(tamano_de_trozo(b"xz").is_err());
        assert!(tamano_de_trozo(b"11111111111111111").is_err());
    }
}
