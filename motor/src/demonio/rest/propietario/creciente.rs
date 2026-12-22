//! Leer un valor del sistema cuyo tamaño cambia mientras se pide: preguntar cuánto ocupa, reservar
//! con margen y repetir con más sitio si entretanto ha crecido.
//!
//! Puerta pública (del módulo padre): [`leer`].

use std::io;

/// `ENOMEM`: lo que responde `sysctl` cuando el valor no cabe en el búfer.
const NO_CABE: i32 = 12;

/// Intentos antes de rendirse: cada uno dobla el sitio, así que agotarlos es otro problema.
const INTENTOS: u32 = 5;

/// Tope del búfer. Una conexión ocupa cerca de 1 KB: son decenas de miles, y otro usuario puede
/// abrirlas para hacer crecer la lista.
const TOPE: usize = 64 * 1024 * 1024;

/// El valor entero. `pedir` recibe el búfer que rellenar (o `None` para preguntar solo el tamaño) y
/// devuelve cuántos bytes ocupa.
///
/// # Errors
/// El de `pedir`, o [`io::ErrorKind::FileTooLarge`] si no cabe en el tope.
pub(super) fn leer(
    mut pedir: impl FnMut(Option<&mut [u8]>) -> io::Result<usize>,
) -> io::Result<Vec<u8>> {
    let mut hueco = pedir(None)?;
    for _ in 0..INTENTOS {
        // Margen para lo que se abra entre la pregunta y la lectura.
        hueco = hueco.saturating_add(hueco / 8).saturating_add(4096);
        if hueco > TOPE {
            break;
        }
        let mut bufer = vec![0; hueco];
        match pedir(Some(&mut bufer)) {
            Ok(leidos) => {
                bufer.truncate(leidos);
                return Ok(bufer);
            }
            Err(e) if e.raw_os_error() == Some(NO_CABE) => hueco = hueco.saturating_mul(2),
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::FileTooLarge,
        "la lista de conexiones del sistema es demasiado grande",
    ))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// Un sistema cuyo valor mide `medidas[i]` en la llamada `i`. Devuelve lo leído y las llamadas.
    fn con(medidas: &[usize]) -> (io::Result<Vec<u8>>, usize) {
        let mut llamadas = 0;
        let r = leer(|bufer| {
            let mide = medidas[llamadas.min(medidas.len() - 1)];
            llamadas += 1;
            match bufer {
                None => Ok(mide),
                Some(b) if b.len() < mide => Err(io::Error::from_raw_os_error(NO_CABE)),
                Some(b) => {
                    b[..mide].fill(7);
                    Ok(mide)
                }
            }
        });
        (r, llamadas)
    }

    #[test]
    fn devuelve_lo_leido_sin_el_margen() {
        let (r, llamadas) = con(&[10_000, 9_000]);
        assert_eq!((r.unwrap(), llamadas), (vec![7; 9_000], 2));
    }

    #[test]
    fn si_crece_mientras_se_pide_se_repite_con_mas_sitio() {
        let (r, llamadas) = con(&[10_000, 60_000]);
        assert_eq!((r.unwrap().len(), llamadas), (60_000, 4));
    }

    #[test]
    fn lo_que_no_cabe_en_el_tope_y_los_demas_fallos_son_errores() {
        let (r, llamadas) = con(&[TOPE]);
        assert_eq!(r.unwrap_err().kind(), io::ErrorKind::FileTooLarge);
        assert_eq!(llamadas, 1, "no se reserva por encima del tope");
        let r = con(&[100, usize::MAX]).0;
        assert_eq!(r.unwrap_err().kind(), io::ErrorKind::FileTooLarge);
        let negado = leer(|_| Err(io::Error::from_raw_os_error(1)));
        assert_eq!(negado.unwrap_err().raw_os_error(), Some(1));
    }
}
