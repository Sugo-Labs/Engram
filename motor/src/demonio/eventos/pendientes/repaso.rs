//! Cuándo se ofreció por última vez el repaso de los atrasados, por proyecto: ofrecerlo en uno no lo
//! calla en los demás. La fecha vive en `corpus_meta`; que se ofreció en ESTA sesión, en su marca, para
//! poder retirarlo si resulta que el asistente no llegó a decirlo.

use crate::almacen::marcas::ContextoDeMarcas;
use crate::almacen::meta;
use crate::almacen::transaccion::{Lectura, Transaccion};
use crate::error::ErrorAlmacen;
use crate::pendientes::sesion;
use crate::vocabulario::clave_de_ambito;

/// Principio de la clave; detrás va la del proyecto (nada si no hay).
const CLAVE: &str = "pendientes.repaso_ofrecido_en:";

/// El proyecto en la forma en que se guarda aquí y en la marca de la sesión.
pub(super) fn proyecto(ambito: Option<&str>) -> String {
    clave_de_ambito(ambito).unwrap_or_default()
}

/// Cuándo se ofreció en `proyecto` (ms epoch).
pub(super) fn ofrecido_en(l: &Lectura<'_>, proyecto: &str) -> Result<Option<i64>, ErrorAlmacen> {
    Ok(meta::leer(l, &format!("{CLAVE}{proyecto}"))?.and_then(|t| t.parse().ok()))
}

/// Se ofrece ahora en `proyecto`.
pub(super) fn ofrecer(
    t: &mut Transaccion<'_>,
    contexto: &ContextoDeMarcas,
    proyecto: &str,
    ahora: i64,
) -> Result<(), ErrorAlmacen> {
    meta::fijar(t, &format!("{CLAVE}{proyecto}"), &ahora.to_string())?;
    sesion::repaso_ofrecido(t, contexto, proyecto)
}

/// El usuario no llegó a oírlo: como si no se hubiera ofrecido.
pub(super) fn retirar(
    t: &mut Transaccion<'_>,
    contexto: &ContextoDeMarcas,
    proyecto: &str,
) -> Result<(), ErrorAlmacen> {
    meta::borrar(t, &format!("{CLAVE}{proyecto}"))?;
    sesion::repaso_retirado(t, contexto)
}
