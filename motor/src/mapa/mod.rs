//! Mapa del corpus: el grafo de Sparks con una posición fija por nodo.
//!
//! Puerta del dominio. Cada regla tiene un único módulo dueño dentro de él y esta puerta solo
//! ORQUESTA: leer, comparar huella, colocar, guardar y componer la respuesta. No hay SQL (es de
//! `almacen::grafo`), ni fórmulas de peso (`relaciones`), ni reglas de proyecto (`proyectos`,
//! `encendido`), ni algoritmo (`colocacion`).
//!
//! Reparto del cerrojo del almacén (`Base::con` detiene a las demás sesiones mientras dura):
//! 1. DENTRO, un tramo corto de lectura: nodos, pares y posiciones guardadas. Solo se lee.
//! 2. FUERA: agrupar, pesar, fundir, huella, decidir, colocar (hasta un segundo en frío) y
//!    encender (lee directorios del disco). Nada de esto toca la base.
//! 3. DENTRO, solo si se colocó, una transacción corta que guarda las posiciones.
//!
//! Con la huella sin cambios la petición no coloca ni escribe: es una lectura.
//!
//! Puerta pública: [`obtener_mapa`], [`pares_entidad`], [`ErrorMapa`] y [`incidencias`].

pub mod colocacion;
pub mod encendido;
pub mod proyectos;
pub mod relaciones;

mod decision;
mod error;
pub mod incidencias;
mod medida;
mod preparado;
mod respuesta;

#[cfg(test)]
mod pruebas;

use std::collections::BTreeSet;

use crate::almacen::grafo::{guardar_posiciones, leer_posiciones, redondear_milesimas, Posicion};
use crate::almacen::nombres_proyecto::leer_nombres;
use crate::config::Config;
use crate::herramientas::Base;
use crate::json::Valor;
use colocacion::{caja, colocar_en_frio, colocar_en_tibio, Ajustes, Punto};
use decision::{decidir, Decision};
use encendido::encender;
pub use error::ErrorMapa;
pub use incidencias::{incidencias, Incidencias};
use medida::Cronometro;
#[doc(hidden)]
pub use medida::Tramos;
use preparado::{leer_datos, Preparado};

/// El mapa del corpus (lo que sirve `admin.grafo`): posiciones, textos, proyectos, relaciones
/// fuertes, caja y contadores, con la forma del apartado 7.1 de la especificación.
///
/// Puede ESCRIBIR: si la huella cambió respecto de la guardada, coloca (en tibio o en frío) y
/// guarda las posiciones antes de responder. Si guardar falla, responde igual y lo cuenta.
/// `carpetas` son las del usuario (la extensión manda sus carpetas de trabajo) y solo sirven para
/// marcar qué proyectos van encendidos.
///
/// # Errors
///
/// [`ErrorMapa`] si falla la lectura del almacén o el grafo o los ajustes no son colocables. Un
/// fallo al guardar NO es un error: se cuenta en [`incidencias`].
pub fn obtener_mapa<B: Base>(
    base: &B,
    config: &Config,
    carpetas: &[String],
) -> Result<Valor, ErrorMapa> {
    obtener_mapa_medido(base, config, carpetas).map(|(mapa, _)| mapa)
}

/// Lo mismo que [`obtener_mapa`] y además los tiempos por tramo. Es la única implementación de la
/// petición: la herramienta de medida mide el camino real, no una copia que pueda divergir.
///
/// # Errors
///
/// Los de [`obtener_mapa`].
#[doc(hidden)]
pub fn obtener_mapa_medido<B: Base>(
    base: &B,
    config: &Config,
    carpetas: &[String],
) -> Result<(Valor, Tramos), ErrorMapa> {
    let mut tramos = Tramos::default();
    // Tramo 1, bajo el cerrojo y solo lectura: los datos y el valor guardado.
    let t = Cronometro::nuevo();
    let (datos, guardado, nombres) =
        base.con(|a| a.leer(|l| Ok((leer_datos(l)?, leer_posiciones(l)?, leer_nombres(l)?))))?;
    tramos.lectura = t.fin();

    // Fuera del cerrojo: todo lo caro.
    let t = Cronometro::nuevo();
    let preparado = Preparado::nuevo_medido(datos, &mut tramos)?;
    tramos.preparacion = t.fin();
    let t = Cronometro::nuevo();
    let ids: Vec<_> = preparado.grafo().nodos().iter().map(|n| n.id).collect();
    let decision = decidir(guardado, preparado.huella(), &ids);
    tramos.decision = t.fin();
    let t = Cronometro::nuevo();
    let (puntos, hay_que_guardar) = resolver(&preparado, decision)?;

    // Tramo 2, bajo el cerrojo: una escritura corta y solo si se colocó. Los puntos se guardan sin
    // redondear porque `guardar_posiciones` redondea con el mismo dueño que el servido de abajo.
    if hay_que_guardar {
        let posiciones: Vec<Posicion> = ids
            .iter()
            .zip(&puntos)
            .map(|(&id, &punto)| Posicion { id, punto })
            .collect();
        let guardado =
            base.con(|a| a.escribir(|t| guardar_posiciones(t, preparado.huella(), &posiciones)));
        if guardado.is_err() {
            // El mapa ya está calculado: se sirve y se recolocará en la petición siguiente.
            incidencias::contar_guardado_fallido();
        }
    }
    tramos.colocacion = t.fin();

    // Fuera del cerrojo: lee directorios.
    let t = Cronometro::nuevo();
    let claves: BTreeSet<String> = preparado
        .proyectos()
        .iter()
        .map(|p| p.clave.clone())
        .collect();
    let enc = encender(config, carpetas, &claves, &nombres);
    incidencias::contar_rutas_ignoradas(enc.rutas_ignoradas);
    incidencias::contar_listados_truncados(enc.listados_truncados);
    tramos.encendido = t.fin();

    // Siempre redondeado a milésimas, recién colocado o leído: el mapa es el mismo antes y después
    // de guardarlo (guardar redondea igual) y la caja se calcula sobre lo que se sirve.
    let servidos: Vec<Punto> = puntos
        .iter()
        .map(|p| p.con_cada(redondear_milesimas))
        .collect();
    let t = Cronometro::nuevo();
    let mapa = respuesta::mapa(
        &preparado,
        &servidos,
        caja(&servidos),
        &enc.claves,
        &incidencias(),
    );
    tramos.respuesta = t.fin();
    Ok((mapa, tramos))
}

/// Pares por entidad compartida (lo que sirve `admin.grafoEntidad`), uno por pareja de nodos
/// dibujados. No coloca ni escribe. Si la huella actual no es `revision`, responde
/// `{"caducado": true}`: los índices de la respuesta principal ya no valen y el cliente recarga.
///
/// # Errors
///
/// [`ErrorMapa`] si falla la lectura del almacén o el grafo no es colocable.
pub fn pares_entidad<B: Base>(base: &B, revision: &str) -> Result<Valor, ErrorMapa> {
    pares_entidad_medido(base, revision).map(|(pares, _)| pares)
}

/// Lo mismo que [`pares_entidad`] y además los tiempos por tramo (lectura, preparación y
/// respuesta; el resto queda a cero).
///
/// # Errors
///
/// Los de [`pares_entidad`].
#[doc(hidden)]
pub fn pares_entidad_medido<B: Base>(
    base: &B,
    revision: &str,
) -> Result<(Valor, Tramos), ErrorMapa> {
    let mut tramos = Tramos::default();
    let t = Cronometro::nuevo();
    let datos = base.con(|a| a.leer(leer_datos))?;
    tramos.lectura = t.fin();
    let t = Cronometro::nuevo();
    let preparado = Preparado::nuevo_medido(datos, &mut tramos)?;
    tramos.preparacion = t.fin();
    if preparado.huella().to_string() != revision {
        return Ok((respuesta::caducado(), tramos));
    }
    let t = Cronometro::nuevo();
    let pares = respuesta::entidad(&preparado);
    tramos.respuesta = t.fin();
    Ok((pares, tramos))
}

/// El grafo tal como lo recibe la colocación (mismo camino de preparación que [`obtener_mapa`]),
/// para que la herramienta de medida pruebe la colocación con datos reales sin escribir nada.
///
/// # Errors
///
/// [`ErrorMapa`] si falla la lectura del almacén o el grafo no es colocable.
#[doc(hidden)]
pub fn grafo_colocable<B: Base>(base: &B) -> Result<colocacion::GrafoAcotado, ErrorMapa> {
    let datos = base.con(|a| a.leer(leer_datos))?;
    Ok(Preparado::nuevo_medido(datos, &mut Tramos::default())?
        .grafo()
        .clone())
}

/// Ejecuta la decisión. Devuelve las posiciones (sin redondear) y si hay que guardarlas: solo lo
/// recién colocado se guarda, lo reutilizado ya está guardado.
fn resolver(preparado: &Preparado, decision: Decision) -> Result<(Vec<Punto>, bool), ErrorMapa> {
    let ajustes = Ajustes::default();
    let colocacion = match decision {
        Decision::Reutilizar(puntos) => return Ok((puntos, false)),
        Decision::Tibio(previas) => colocar_en_tibio(preparado.grafo(), &previas, &ajustes)?,
        Decision::Frio(motivo) => {
            if motivo.is_some() {
                incidencias::contar_posiciones_descartadas();
            }
            colocar_en_frio(preparado.grafo(), &ajustes)?
        }
    };
    incidencias::contar_nodos_reiniciados(colocacion.contadores.reiniciados);
    Ok((colocacion.posiciones, true))
}
