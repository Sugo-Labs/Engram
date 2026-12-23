//! Reintento acotado de una operación de disco ante un rechazo que puede ser transitorio.
//!
//! Dueño único de la política: lo usan el intercambio del ejecutable del actualizador (renombrar y
//! enlazar en `bin/`), el renombrado de la escritura atómica y el traslado de modelos y ficheros del
//! relevo. Causa raíz que lo origina: un antivirus (o el indexador del sistema) que tiene abierto un
//! fichero recién escrito lo rechaza un instante con «acceso denegado» o «uso compartido», y sin
//! reintento esa colisión rompía una operación que habría salido bien medio segundo después.
//!
//! El tope es corto a propósito (20 + 40 + 80 ms como mucho): el sondeo del actualizador midió cero
//! rechazos transitorios en 150 ciclos, así que el reintento cubre el caso raro sin convertirse en una
//! espera larga cuando el fallo es real. Un error que no es de esta clase no se reintenta nunca.
//!
//! Puerta pública: [`con_reintento`], [`transitorio`], [`uso_compartido`], [`INTENTOS`].

use std::io;
use std::time::Duration;

/// Intentos de una operación como mucho (el primero incluido).
pub const INTENTOS: u32 = 4;

/// Pausa tras el primer fallo transitorio; se duplica en cada intento siguiente.
const PAUSA_INICIAL: Duration = Duration::from_millis(20);

/// Violación de uso compartido de Windows (`ERROR_SHARING_VIOLATION`).
const ERROR_USO_COMPARTIDO: i32 = 32;

/// Repite `op` mientras falle con un rechazo que puede ser transitorio ([`transitorio`]), hasta
/// [`INTENTOS`] veces. Devuelve el primer éxito o el último error.
///
/// # Errors
/// El error de la última ejecución de `op`: el primero que no es transitorio, o el del último
/// intento si todos fueron rechazos transitorios.
pub fn con_reintento<T>(op: impl Fn() -> io::Result<T>) -> io::Result<T> {
    let mut pausa = PAUSA_INICIAL;
    let mut restantes = INTENTOS;
    loop {
        match op() {
            Ok(valor) => return Ok(valor),
            Err(e) => {
                restantes = restantes.saturating_sub(1);
                if restantes == 0 || !transitorio(&e) {
                    return Err(e);
                }
                std::thread::sleep(pausa);
                pausa = pausa.saturating_mul(2);
            }
        }
    }
}

/// Acceso denegado o (en Windows) uso compartido: lo que da un fichero retenido un instante por
/// otro proceso. El código 32 solo significa eso en Windows (en POSIX es otra cosa).
pub fn transitorio(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::PermissionDenied || uso_compartido(e)
}

/// En Windows, el fichero lo tiene abierto otro proceso de un modo incompatible con el pedido.
pub fn uso_compartido(e: &io::Error) -> bool {
    cfg!(windows) && e.raw_os_error() == Some(ERROR_USO_COMPARTIDO)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn el_reintento_esta_acotado_y_solo_ante_rechazos_transitorios() {
        let veces = Cell::new(0);
        let r = con_reintento(|| {
            veces.set(veces.get() + 1);
            Err::<(), _>(io::Error::from(io::ErrorKind::PermissionDenied))
        });
        assert!(r.is_err());
        assert_eq!(veces.get(), INTENTOS);
        veces.set(0);
        let r = con_reintento(|| {
            veces.set(veces.get() + 1);
            Err::<(), _>(io::Error::from(io::ErrorKind::NotFound))
        });
        assert!(r.is_err());
        assert_eq!(veces.get(), 1, "un error definitivo no se reintenta");
        veces.set(0);
        let r = con_reintento(|| {
            veces.set(veces.get() + 1);
            if veces.get() < 3 {
                Err(io::Error::from(io::ErrorKind::PermissionDenied))
            } else {
                Ok(7)
            }
        });
        assert_eq!(r.unwrap(), 7, "devuelve el valor del intento que sale bien");
        assert_eq!(veces.get(), 3);
        assert_eq!(
            transitorio(&io::Error::from_raw_os_error(ERROR_USO_COMPARTIDO)),
            cfg!(windows)
        );
    }
}
