//! Cerrar, posponer y reabrir un pendiente: las únicas funciones que lo hacen, con resultado tipado.
//! La herramienta [`super::pending`] las usa por debajo y son la puerta para cualquier otra superficie
//! (el Panel, por ejemplo): así la prueba, los plazos y el orden de las comprobaciones no dependen de
//! desde dónde se pulse.
//!
//! `quien` es quién actúa (`claude-code`, `usuario`...), si se sabe: la lista es de todo el equipo y
//! cada cambio dice de quién es.
//!
//! Quien las llame debe rearmar después el reloj de toques: la próxima hora de despertar puede haber
//! cambiado.
//!
//! Puerta pública (dentro del crate): [`cerrar`], [`posponer`], [`reabrir`], [`Cerrado`],
//! [`Reabierto`] y [`una_linea`].

use super::super::super::contexto::{Base, FuenteDeDocumento};
use super::{exigir_pendiente, no_es_pendiente};
use crate::almacen::pendientes::cadena::{esperan_por, Dependiente};
use crate::almacen::pendientes::cierre::{
    self, leer_cerrada, Cierre, ResultadoCierre, ResultadoReapertura,
};
use crate::almacen::pendientes::estado::{self, texto_a_embeber};
use crate::almacen::IdMemoria;
use crate::compat_js::{colapsar_espacios_js, recortar_js};
use crate::error::ErrorAlmacen;

/// Máximo de caracteres de la prueba o el motivo de un cierre: una frase, no un informe.
const PRUEBA_MAX: usize = 300;
/// Lo más lejos que se pospone: más allá no es posponer, es no querer decidir.
const APLAZAMIENTO_MAX_MS: i64 = 731 * 24 * 60 * 60 * 1000;

/// Un pendiente recién cerrado.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Cerrado {
    /// Su id.
    pub(crate) id: IdMemoria,
    /// Su título.
    pub(crate) titulo: String,
    /// Los que iban después de él, que dejan de esperar.
    pub(crate) siguientes: Vec<Dependiente>,
}

/// Un pendiente recién reabierto.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Reabierto {
    /// Su id.
    pub(crate) id: IdMemoria,
    /// Su título.
    pub(crate) titulo: String,
    /// Los que van después de él, que vuelven a esperar.
    pub(crate) siguientes: Vec<Dependiente>,
}

/// Un texto libre de una línea: sin espacios de más ni saltos y de 1 a `max` caracteres. `Ok(None)`
/// si no hay nada; `Err` con el motivo si no cabe.
pub(crate) fn una_linea(
    texto: Option<&str>,
    nombre: &str,
    max: usize,
) -> Result<Option<String>, String> {
    let limpio = texto.map(|t| colapsar_espacios_js(recortar_js(t)));
    match limpio {
        Some(t) if t.chars().count() > max => Err(format!(
            "`{nombre}` admite como mucho {max} caracteres y trae {}",
            t.chars().count()
        )),
        otro => Ok(otro.filter(|t| !t.is_empty())),
    }
}

/// Cierra un pendiente. Hecho exige `prueba` (qué lo demuestra); descartado la admite como motivo.
///
/// # Errors
///
/// [`ErrorAlmacen`] de regla si falta la prueba, no cabe o `id` no es un pendiente vivo; también si
/// falla SQLite. En todos los casos sigue vivo.
pub(crate) fn cerrar<B: Base>(
    base: &B,
    id: Option<IdMemoria>,
    como: Cierre,
    prueba: Option<&str>,
    quien: Option<&str>,
) -> Result<Cerrado, ErrorAlmacen> {
    let prueba = una_linea(prueba, "proof", PRUEBA_MAX).map_err(ErrorAlmacen::regla)?;
    base.con(|a| {
        a.escribir(|t| {
            let (id, titulo) = exigir_pendiente(&t.lectura(), id)?;
            if como == Cierre::Hecho && prueba.is_none() {
                return Err(ErrorAlmacen::regla(
                    "falta `proof`: en una frase, qué demuestra que está hecho (commit, fichero, prueba o lo que dijo el usuario)",
                ));
            }
            let siguientes = esperan_por(&t.lectura(), id)?;
            match cierre::cerrar(t, id, como, prueba.as_deref(), quien)? {
                ResultadoCierre::Archivado | ResultadoCierre::Borrado => Ok(Cerrado {
                    id,
                    titulo,
                    siguientes,
                }),
                ResultadoCierre::NoExiste => Err(no_es_pendiente()),
            }
        })
    })
}

/// Pospone un pendiente hasta `hasta` (ms epoch, futuro y a dos años como mucho). Devuelve su id y su
/// título.
///
/// # Errors
///
/// [`ErrorAlmacen`] de regla si la fecha no vale o `id` no es un pendiente vivo; también si falla
/// SQLite.
pub(crate) fn posponer<B: Base>(
    base: &B,
    id: Option<IdMemoria>,
    hasta: i64,
    quien: Option<&str>,
) -> Result<(IdMemoria, String), ErrorAlmacen> {
    base.con(|a| {
        a.escribir(|t| {
            let (id, titulo) = exigir_pendiente(&t.lectura(), id)?;
            let ahora = t.lectura().ahora();
            if hasta <= ahora {
                return Err(ErrorAlmacen::regla(
                    "`until` tiene que ser una fecha futura (ms epoch)",
                ));
            }
            if hasta > ahora.saturating_add(APLAZAMIENTO_MAX_MS) {
                return Err(ErrorAlmacen::regla(
                    "`until` admite como mucho dos años: si no toca hacerlo, descártalo con `cancel`",
                ));
            }
            estado::posponer(t, id, hasta, quien)?;
            Ok((id, titulo))
        })
    })
}

/// Devuelve a la lista un pendiente cerrado, con su id de siempre. El vector de su texto se calcula
/// fuera del almacén.
///
/// # Errors
///
/// [`ErrorAlmacen`] de regla si `id` no está entre los cerrados, si ya hay otro igual vivo o si no se
/// pudo embeber; también si falla SQLite. En todos los casos sigue cerrado.
pub(crate) fn reabrir<B: Base>(
    base: &B,
    documentos: &dyn FuenteDeDocumento,
    id: Option<IdMemoria>,
    quien: Option<&str>,
) -> Result<Reabierto, ErrorAlmacen> {
    let no_esta = || {
        ErrorAlmacen::regla(
            "ese id no está entre los cerrados (míralos con `pending list` y `closed: true`)",
        )
    };
    let id = id.ok_or_else(no_esta)?;
    let cerrada = base
        .con(|a| a.leer(|l| leer_cerrada(l, id)))?
        .ok_or_else(no_esta)?;
    let texto = texto_a_embeber(&cerrada.trigger, cerrada.condicion.as_deref());
    let vector = documentos
        .vector_de_documento(&texto)
        .map_err(|e| ErrorAlmacen::regla(e.to_string()))?;
    let siguientes = base.con(|a| {
        a.escribir(|t| match cierre::reabrir(t, &cerrada, &vector, quien)? {
            ResultadoReapertura::Reabierto => esperan_por(&t.lectura(), id),
            ResultadoReapertura::NoExiste => Err(no_esta()),
            ResultadoReapertura::YaHay(otra) => Err(ErrorAlmacen::regla(format!(
                "ya hay otro igual en la lista: #{otra}. No hace falta reabrir este"
            ))),
        })
    })?;
    Ok(Reabierto {
        id,
        titulo: cerrada.trigger,
        siguientes,
    })
}
