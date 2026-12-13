//! Registro de SChannel: descifrar lo recibido (`DecryptMessage`) y cifrar lo que se envía
//! (`EncryptMessage`). Cada resultado se atiende caso a caso: datos, registro incompleto, aviso de
//! cierre del servidor y vuelta al lazo de apretón (renegociación o tickets de TLS 1.3).

#![expect(
    unsafe_code,
    reason = "frontera con el sistema operativo: DecryptMessage y EncryptMessage de SChannel"
)]

use std::ops::Range;

use super::estado::{error_de, inesperado, Estado, TipoBufer};
use super::ffi::{
    Contexto, DecryptMessage, EncryptMessage, SecBuffer, SecBufferDesc, TamanosFlujo,
    SECBUFFER_DATA, SECBUFFER_STREAM_HEADER, SECBUFFER_STREAM_TRAILER,
};
use crate::red::tls::ErrorTls;

/// Qué dejó un intento de descifrar el primer registro pendiente.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Progreso {
    /// Se descifró un registro (sus datos, quizá ninguno, ya están en el destino).
    Datos,
    /// El registro aún no está entero: hay que leer más del socket.
    FaltanDatos,
    /// El servidor mandó el aviso de cierre: fin limpio del flujo.
    AvisoDeCierre,
    /// Hay que volver al lazo de apretón con lo que quedó pendiente.
    Renegociar,
}

/// Descifra el primer registro de `cifrado` (en el sitio), añade su texto en claro a `claro` y
/// deja en `cifrado` solo lo que viene detrás.
pub(super) fn descifrar(
    contexto: &mut Contexto,
    cifrado: &mut Vec<u8>,
    claro: &mut Vec<u8>,
) -> Result<Progreso, ErrorTls> {
    let usados = cifrado.len();
    let tamano = u32::try_from(usados).map_err(|_| ErrorTls::Sistema {
        detalle: "registro pendiente demasiado grande".to_string(),
    })?;
    let base = cifrado.as_mut_ptr();
    let mut buferes = [
        SecBuffer::nuevo(SECBUFFER_DATA, tamano, base.cast()),
        SecBuffer::vacio(),
        SecBuffer::vacio(),
        SecBuffer::vacio(),
    ];
    let mut desc = SecBufferDesc::de(&mut buferes);
    // SAFETY: contexto válido y exclusivo; `desc` describe `cifrado` (vivo, sin otros préstamos,
    // `usados` bytes), que SChannel descifra en el sitio, y tres búferes vacíos que rellena con
    // punteros DENTRO de ese mismo bloque. Esos punteros no se desreferencian: se convierten en
    // rangos comprobados (`rango_dentro`) y se lee con índices seguros.
    let codigo = unsafe { DecryptMessage(contexto.puntero(), &mut desc, 0, std::ptr::null_mut()) };
    let estado = Estado::de(codigo);
    let progreso = match estado {
        Estado::Ok => Progreso::Datos,
        Estado::Renegociar => Progreso::Renegociar,
        Estado::ContextoCaducado => Progreso::AvisoDeCierre,
        Estado::MensajeIncompleto => return Ok(Progreso::FaltanDatos),
        Estado::Fallo(c) => return Err(error_de(c)),
        otro @ (Estado::ContinuarNegociacion
        | Estado::CredencialesIncompletas
        | Estado::Aviso(_)) => return Err(inesperado("DecryptMessage", otro)),
    };
    let mut datos: Option<Range<usize>> = None;
    let mut sobrante = 0usize;
    let [_, resto @ ..] = &buferes;
    for b in resto {
        match TipoBufer::de(b.tipo) {
            TipoBufer::Datos => {
                datos = Some(rango_dentro(
                    base as usize,
                    usados,
                    b.datos as usize,
                    b.tamano,
                )?);
            }
            TipoBufer::Sobrante => sobrante = b.tamano as usize,
            TipoBufer::Vacio
            | TipoBufer::Token
            | TipoBufer::Faltan
            | TipoBufer::Cabecera
            | TipoBufer::Cola
            | TipoBufer::Alerta
            | TipoBufer::Otro(_) => {}
        }
    }
    if let Some(r) = datos {
        claro.extend_from_slice(cifrado.get(r).unwrap_or(&[]));
    }
    super::apreton::conservar_cola(cifrado, sobrante)?;
    Ok(progreso)
}

/// Cifra como mucho un registro de `datos` y devuelve el registro listo para enviar y cuántos
/// bytes de `datos` lleva.
pub(super) fn cifrar(
    contexto: &mut Contexto,
    tamanos: &TamanosFlujo,
    datos: &[u8],
) -> Result<(Vec<u8>, usize), ErrorTls> {
    let n = datos.len().min(tamanos.maximo_mensaje as usize);
    let cabecera = tamanos.cabecera as usize;
    let cola = tamanos.cola as usize;
    let mut registro = vec![0u8; cabecera + n + cola];
    registro
        .get_mut(cabecera..cabecera + n)
        .unwrap_or(&mut [])
        .copy_from_slice(datos.get(..n).unwrap_or(&[]));
    let base = registro.as_mut_ptr();
    let a_u32 = |v: usize| {
        u32::try_from(v).map_err(|_| ErrorTls::Sistema {
            detalle: "registro demasiado grande".to_string(),
        })
    };
    let mut buferes = [
        SecBuffer::nuevo(SECBUFFER_STREAM_HEADER, a_u32(cabecera)?, base.cast()),
        SecBuffer::nuevo(
            SECBUFFER_DATA,
            a_u32(n)?,
            base.wrapping_add(cabecera).cast(),
        ),
        SecBuffer::nuevo(
            SECBUFFER_STREAM_TRAILER,
            a_u32(cola)?,
            base.wrapping_add(cabecera + n).cast(),
        ),
        SecBuffer::vacio(),
    ];
    let mut desc = SecBufferDesc::de(&mut buferes);
    // SAFETY: contexto válido y exclusivo; los tres búferes son tramos contiguos y disjuntos de
    // `registro` (vivo, sin otros préstamos), con los tamaños de cabecera y cola que dio el
    // propio SChannel; los cifra en el sitio.
    let codigo = unsafe { EncryptMessage(contexto.puntero(), 0, &mut desc, 0) };
    match Estado::de(codigo) {
        Estado::Ok => {}
        Estado::Fallo(c) => return Err(error_de(c)),
        otro @ (Estado::ContinuarNegociacion
        | Estado::MensajeIncompleto
        | Estado::Renegociar
        | Estado::ContextoCaducado
        | Estado::CredencialesIncompletas
        | Estado::Aviso(_)) => return Err(inesperado("EncryptMessage", otro)),
    }
    let [b_cabecera, b_datos, b_cola, _] = &buferes;
    // Se envía cabecera + datos + cola desde el principio: solo es contiguo si la cabecera y los
    // datos conservan su tamaño (la cola sí puede encoger).
    if b_cabecera.tamano as usize != cabecera
        || b_datos.tamano as usize != n
        || b_cola.tamano as usize > cola
    {
        return Err(ErrorTls::Sistema {
            detalle: "EncryptMessage cambió la forma del registro".to_string(),
        });
    }
    registro.truncate(cabecera + n + b_cola.tamano as usize);
    Ok((registro, n))
}

/// Convierte un puntero que devolvió SChannel en un rango del búfer de entrada, comprobando que
/// cae dentro: si no, es un error y no se lee nada.
fn rango_dentro(
    base: usize,
    usados: usize,
    puntero: usize,
    tamano: u32,
) -> Result<Range<usize>, ErrorTls> {
    let fuera = || ErrorTls::Sistema {
        detalle: "SChannel devolvió datos fuera del búfer de entrada".to_string(),
    };
    let inicio = puntero.checked_sub(base).ok_or_else(fuera)?;
    let fin = inicio.checked_add(tamano as usize).ok_or_else(fuera)?;
    if fin > usados {
        return Err(fuera());
    }
    Ok(inicio..fin)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn el_rango_debe_caer_dentro_del_bufer() {
        assert_eq!(rango_dentro(1000, 100, 1005, 10).unwrap(), 5..15);
        assert_eq!(rango_dentro(1000, 100, 1000, 100).unwrap(), 0..100);
        assert!(rango_dentro(1000, 100, 999, 1).is_err());
        assert!(rango_dentro(1000, 100, 1095, 6).is_err());
        assert!(rango_dentro(1000, 100, usize::MAX, 2).is_err());
    }
}
