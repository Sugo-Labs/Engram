//! Preparar un plan contra la base y aplicarlo, todo o nada.
//!
//! [`preparar`] lee el conjunto (y la instantánea si el plan restaura), simula y añade las dos
//! comprobaciones que solo la base puede hacer: que ningún texto resultante choque con OTRA memoria
//! del corpus (`content_hash` es único en toda la tabla) y que una restauración no reinserte un id
//! que hoy ocupa otra memoria. No escribe nada: es lo que usará la propuesta de la fase 3 y lo
//! primero que hace [`aplicar`].
//!
//! [`aplicar`] escribe exactamente lo que la simulación dio por bueno, calculado como diferencia
//! entre el conjunto de partida y el resultante (no hay una segunda implementación de las
//! operaciones), y antes de dar por buena la revisión COMPRUEBA que el conjunto leído de la base
//! tras escribir coincide con el simulado y que ninguna entrada previa falta sin cuenta. Todo va en
//! un punto de guardado propio: si algo falla a mitad, no queda nada suyo aunque quien llama
//! confirme su transacción.
//!
//! Orden de las escrituras, por las reglas de la base: capas nuevas y retocadas; bajas; cambios
//! (los que cambian de texto, con un hash de paso); altas; hash definitivo de los cambiados; y por
//! último la retirada de capas, que el registro solo admite vacías.
//!
//! Puerta pública: [`preparar`], [`aplicar`] y [`Aplicado`].

use std::collections::{HashMap, HashSet};

use super::cuentas::{comprobar_cuentas, Cuenta};
use super::escritura::{actualizar, hash_de_paso, insertar};
use super::historial::{hay_revisiones, insertar as insertar_revision, leer_instantanea};
use super::plan::{Operacion, Plan};
use super::simulacion::{simular, Simulacion};
use super::textos::Resumen;
use super::{
    error, incoherencia, leer_conjunto, Conjunto, Entrada, FormaDeCapa, IdEntrada, Instantanea,
    Origen, Revision,
};
use crate::almacen::capas::{crear_capa, retirar_capa, retocar_capa, CambiosDeCapa};
use crate::almacen::id::IdMemoria;
use crate::almacen::memorias::{borrar, hash_de_contenido, id_por_hash, por_id_ligera};
use crate::almacen::transaccion::{Lectura, Transaccion};
use crate::error::{ErrorAlmacen, MotivoPreferencias};

/// Resumen fijo de la revisión 0, la que guarda el estado previo al primer cambio.
const RESUMEN_REVISION_CERO: &str = "estado previo al primer cambio";

/// Lo que deja [`aplicar`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Aplicado {
    /// La revisión nueva.
    pub revision: Revision,
    /// El conjunto tal como queda, con los ids reales.
    pub conjunto: Conjunto,
}

/// Lee el conjunto y simula `plan` sobre él, con las comprobaciones que necesitan la base. No
/// escribe nada.
///
/// # Errors
///
/// Los de [`leer_conjunto`] y [`simular`]; [`MotivoPreferencias::RevisionNoExiste`] si el plan
/// restaura una revisión que no está; [`MotivoPreferencias::RevisionCorrupta`] si su instantánea
/// es ilegible; [`MotivoPreferencias::ColisionConMemoria`] y [`MotivoPreferencias::IdOcupado`].
pub fn preparar(l: &Lectura<'_>, plan: &Plan) -> Result<(Conjunto, Simulacion), ErrorAlmacen> {
    let conjunto = leer_conjunto(l)?;
    let restaurada = match plan.operaciones() {
        [Operacion::Restaurar { revision }] => {
            leer_instantanea(l, *revision)?.map(|inst| (*revision, inst))
        }
        _ => None,
    };
    let sim = simular(
        &conjunto,
        plan,
        restaurada.as_ref().map(|(r, inst)| (*r, inst)),
    )?;
    comprobar_contra_el_corpus(l, &conjunto, &sim)?;
    Ok((conjunto, sim))
}

/// Las dos reglas que la simulación pura no puede ver (ver la cabecera).
fn comprobar_contra_el_corpus(
    l: &Lectura<'_>,
    conjunto: &Conjunto,
    sim: &Simulacion,
) -> Result<(), ErrorAlmacen> {
    let previas: HashMap<IdMemoria, &Entrada> =
        conjunto.entradas.iter().map(|e| (e.id, e)).collect();
    for e in &sim.entradas {
        let previa = match e.id {
            IdEntrada::Real(id) => previas.get(&id).copied(),
            IdEntrada::Provisional(_) => None,
        };
        let operacion = sim.autor(&e.id).unwrap_or(1);
        if let (IdEntrada::Real(id), None) = (e.id, previa) {
            if por_id_ligera(l, id)?.is_some() {
                return Err(error(MotivoPreferencias::IdOcupado {
                    operacion,
                    id: id.valor(),
                }));
            }
        }
        if previa.is_some_and(|p| p.mismo_texto(e)) {
            continue;
        }
        // Texto nuevo: si ya lo tiene una fila, tiene que ser una preferencia de partida (que
        // cambia o desaparece; si siguiera igual, la simulación ya lo habría dado por duplicado).
        let hash = hash_de_contenido(&e.trigger, &e.lesson);
        if let Some(otra) = id_por_hash(l.conexion(), &hash)? {
            if !previas.contains_key(&otra) {
                return Err(error(MotivoPreferencias::ColisionConMemoria {
                    operacion,
                    id: otra.valor(),
                }));
            }
        }
    }
    Ok(())
}

/// Aplica `plan` sobre el conjunto vigente, que debe estar en `revision_esperada`, y registra la
/// revisión nueva con `origen` y `resumen`. Si el historial está vacío, antes guarda la revisión
/// 0 con el estado previo.
///
/// Recibe la transacción de quien llama y trabaja dentro de un punto de guardado propio: con
/// error no queda nada suyo, aunque el llamador confirme después.
///
/// # Errors
///
/// [`MotivoPreferencias::RevisionAntigua`] si `revision_esperada` no es la vigente (otra escritura
/// llegó antes: hay que volver a leer); los de [`preparar`]; [`MotivoPreferencias::Incoherencia`]
/// si lo escrito no coincide con lo simulado (fallo del motor: se deshace todo); [`ErrorAlmacen`]
/// si falla SQLite o el registro de capas.
pub fn aplicar(
    t: &mut Transaccion<'_>,
    plan: &Plan,
    revision_esperada: Revision,
    origen: Origen,
    resumen: &Resumen,
) -> Result<Aplicado, ErrorAlmacen> {
    t.anidada(|t| {
        let vigente = super::revision_vigente(&t.lectura())?;
        if vigente != revision_esperada {
            return Err(error(MotivoPreferencias::RevisionAntigua {
                esperada: revision_esperada.valor(),
                vigente: vigente.valor(),
            }));
        }
        let (antes, sim) = preparar(&t.lectura(), plan)?;
        if !hay_revisiones(&t.lectura())? {
            let resumen_cero = Resumen::nuevo(RESUMEN_REVISION_CERO)?;
            insertar_revision(
                t,
                Revision::CERO,
                origen,
                &resumen_cero,
                &[],
                &antes.instantanea(),
            )?;
        }
        let ids_reales = escribir(t, &antes, &sim)?;
        let resolver = |id: &IdEntrada| -> Result<IdMemoria, ErrorAlmacen> {
            match id {
                IdEntrada::Real(id) => Ok(*id),
                IdEntrada::Provisional(n) => ids_reales
                    .get(n)
                    .copied()
                    .ok_or_else(|| incoherencia(format!("la entrada nueva {n} no se escribió"))),
            }
        };

        // Comprobación interna (criterio 3, «por construcción»): lo leído es lo simulado y nadie
        // falta sin cuenta.
        let mut despues = leer_conjunto(&t.lectura())?;
        let simulada = Instantanea::nueva(
            sim.capas.clone(),
            sim.entradas
                .iter()
                .map(|e| Ok(e.clone().con_id(resolver(&e.id)?)))
                .collect::<Result<Vec<_>, ErrorAlmacen>>()?,
        )
        .map_err(incoherencia)?;
        let instantanea = despues.instantanea();
        if instantanea != simulada {
            return Err(incoherencia(
                "el conjunto escrito no coincide con el simulado",
            ));
        }
        let cuentas = sim
            .cuentas
            .iter()
            .map(|c| {
                Ok(Cuenta {
                    destino: c.destino.traducir(resolver)?,
                    id: c.id,
                    capa: c.capa.clone(),
                    trigger: c.trigger.clone(),
                    lesson: c.lesson.clone(),
                    motivo: c.motivo.clone(),
                })
            })
            .collect::<Result<Vec<_>, ErrorAlmacen>>()?;
        comprobar_cuentas(&antes.entradas, &despues.entradas, &cuentas).map_err(incoherencia)?;

        let revision = vigente.siguiente()?;
        insertar_revision(t, revision, origen, resumen, &cuentas, &instantanea)?;
        despues.revision = revision;
        Ok(Aplicado {
            revision,
            conjunto: despues,
        })
    })
}

/// Aplica `plan` por la puerta del USUARIO en persona (panel y extensión): sin repaso ni
/// propuesta, con su propio origen. Dueño único de «leer la revisión vigente y aplicar en el mismo
/// acto» para las superficies que no tienen una revisión leída antes.
///
/// Con `revision_esperada` se comporta como [`aplicar`] (rechaza una revisión antigua); sin ella
/// aplica sobre la vigente DENTRO de la misma transacción, así que no hay carrera entre leer y
/// escribir. Esa es la puerta de quien está viendo la lista en pantalla y actúa sobre una fila
/// concreta: el plan nombra ids, y un id que ya no existe lo rechaza la simulación.
///
/// # Errors
///
/// Los de [`aplicar`].
pub fn aplicar_en_persona(
    a: &mut crate::almacen::Almacen,
    plan: &Plan,
    revision_esperada: Option<Revision>,
    origen: Origen,
    resumen: &Resumen,
) -> Result<Aplicado, ErrorAlmacen> {
    a.escribir(|t| {
        let revision = match revision_esperada {
            Some(r) => r,
            None => super::revision_vigente(&t.lectura())?,
        };
        aplicar(t, plan, revision, origen, resumen)
    })
}

/// Escribe la diferencia entre `antes` y lo simulado. Devuelve el id real de cada provisional.
fn escribir(
    t: &mut Transaccion<'_>,
    antes: &Conjunto,
    sim: &Simulacion,
) -> Result<HashMap<u32, IdMemoria>, ErrorAlmacen> {
    // Capas: nuevas y retocadas antes de mover entradas a ellas.
    let previas: HashMap<_, FormaDeCapa> = antes
        .capas
        .iter()
        .map(|c| (c.nombre.clone(), FormaDeCapa::from(c)))
        .collect();
    for forma in &sim.capas {
        match previas.get(&forma.nombre) {
            None => crear_capa(t, &forma.nombre, &forma.cuando, &forma.ficheros)?,
            Some(previa) if previa != forma => {
                let cambios = CambiosDeCapa {
                    cuando: (previa.cuando != forma.cuando).then(|| forma.cuando.clone()),
                    ficheros: (previa.ficheros != forma.ficheros).then(|| forma.ficheros.clone()),
                };
                retocar_capa(t, &forma.nombre, &cambios)?;
            }
            Some(_) => {}
        }
    }

    // Bajas: por el dueño del borrado de memorias (vectores, FTS, entidades y aristas).
    let quedan: HashSet<IdEntrada> = sim.entradas.iter().map(|e| e.id).collect();
    for e in &antes.entradas {
        if !quedan.contains(&IdEntrada::Real(e.id)) && !borrar(t, e.id)? {
            return Err(incoherencia(format!(
                "la preferencia #{} no estaba al ir a borrarla",
                e.id
            )));
        }
    }

    // Cambios en su sitio; los de texto, con hash de paso.
    let previas: HashMap<IdMemoria, &Entrada> = antes.entradas.iter().map(|e| (e.id, e)).collect();
    let mut de_texto = Vec::new();
    for e in &sim.entradas {
        let IdEntrada::Real(id) = e.id else { continue };
        let Some(previa) = previas.get(&id) else {
            continue;
        };
        let misma = previa.capa == e.capa && previa.orden == e.orden;
        if previa.mismo_texto(e) {
            if !misma {
                actualizar(t, id, e, &hash_de_contenido(&e.trigger, &e.lesson))?;
            }
        } else {
            actualizar(t, id, e, &hash_de_paso(id))?;
            de_texto.push((id, e));
        }
    }

    // Altas: las nuevas del plan y las que una restauración reinserta con su id.
    let mut ids_reales = HashMap::new();
    for e in &sim.entradas {
        match e.id {
            IdEntrada::Provisional(n) => {
                ids_reales.insert(n, insertar(t, None, e)?);
            }
            IdEntrada::Real(id) if !previas.contains_key(&id) => {
                if insertar(t, Some(id), e)? != id {
                    return Err(incoherencia(format!(
                        "la preferencia #{id} no se reinsertó con su id"
                    )));
                }
            }
            IdEntrada::Real(_) => {}
        }
    }

    for (id, e) in de_texto {
        actualizar(t, id, e, &hash_de_contenido(&e.trigger, &e.lesson))?;
    }

    // Capas que desaparecen: ya vacías.
    let quedan_capas: HashSet<_> = sim.capas.iter().map(|c| &c.nombre).collect();
    for c in &antes.capas {
        if !quedan_capas.contains(&c.nombre) {
            retirar_capa(t, &c.nombre)?;
        }
    }
    Ok(ids_reales)
}
