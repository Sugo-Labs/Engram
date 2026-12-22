//! Supersesión: marcar una memoria como sustituida por otra (`Lifecycle.supersede`,
//! `Lifecycle.js:41`), deshacer las automáticas (`Lifecycle.unsupersede`, `Lifecycle.js:107`) y
//! subir a la cabeza activa de una cadena (`Lifecycle.resolveActiveHead`, `Lifecycle.js:139`).
//!
//! Las cadenas son lineales hacia delante (`superseded_by` es 1-valuado) pero hacia atrás son un
//! árbol: varias memorias pueden haber sido sustituidas por la misma sucesora (una fusión).
//!
//! Los números de entrada de las dos operaciones de escritura son `f64` porque llegan de JSON
//! (que no distingue enteros); se validan con [`IdMemoria::desde_js`] (`Number.isInteger`, `>= 1`)
//! y dentro se trabaja con el tipo. Los mensajes de error son los de Node.
//!
//! Puerta pública: [`superseder`], [`ResultadoSupersesion`], [`deshacer_supersesion`],
//! [`ResultadoDeshacer`], [`cabeza_activa`] y [`CabezaActiva`].

use crate::almacen::colmena::heredar_privacidad;
use crate::almacen::id::{IdJs, IdMemoria};
use crate::almacen::modelo::CampoFila;
use crate::almacen::sqlite::NumeroJs;
use crate::almacen::transaccion::{Lectura, Transaccion};
use crate::error::ErrorAlmacen;
use crate::json::{numero_a_texto, objeto, Valor as Json};

/// `Lifecycle.resolveActiveHead` y el recorrido anti-ciclo de `supersede`: un `SELECT` por salto
/// (`Lifecycle.js:77` y `:140`, el mismo texto).
pub(super) const SUPERSEDIDA_POR: &str = "SELECT superseded_by FROM memories WHERE id = ?1";
/// `Lifecycle.supersede`, la memoria vieja (`Lifecycle.js:54`).
const LA_VIEJA: &str = "SELECT id, superseded_by FROM memories WHERE id = ?1";
/// `Lifecycle.supersede`, la memoria nueva (`Lifecycle.js:57`).
const LA_NUEVA: &str = "SELECT id, superseded_by, created_at FROM memories WHERE id = ?1";
/// `Lifecycle.supersede`, el sellado (`Lifecycle.js:85-88`): también cierra el intervalo de validez
/// de la versión vieja (`valid_to`) y anota quién lo decidió (`supersede_origin`).
const SELLAR: &str = "UPDATE memories SET superseded_by = ?1, superseded_at = ?2, supersede_reason = ?3, valid_to = ?4, supersede_origin = ?5, updated_at = ?6 WHERE id = ?7";
/// `Lifecycle.unsupersede`, lectura previa (`Lifecycle.js:112`).
const PARA_DESHACER: &str =
    "SELECT id, superseded_by, supersede_origin FROM memories WHERE id = ?1";
/// `Lifecycle.unsupersede`, la reversión (`Lifecycle.js:126-129`).
const DESELLAR: &str = "UPDATE memories SET superseded_by = NULL, superseded_at = NULL, supersede_reason = NULL, valid_to = NULL, supersede_origin = NULL, updated_at = ?1 WHERE id = ?2";

/// Tope de saltos de las guardas anti-ciclo (`Lifecycle.js:70` y `:143`): la clave ajena no impide
/// que una escritura externa cierre un anillo.
const SALTOS_MAXIMOS: usize = 1000;

/// Lo que devolvía `supersede`.
#[derive(Debug, Clone, PartialEq)]
pub struct ResultadoSupersesion {
    /// La memoria sustituida.
    pub id_vieja: IdMemoria,
    /// Su sustituta.
    pub id_nueva: IdMemoria,
    /// Marca temporal del sellado (también el `updated_at` de la vieja).
    pub superseded_at: i64,
    /// `created_at` de la sustituta: hasta cuándo valió la vieja.
    pub valid_to: f64,
    /// Motivo declarado.
    pub motivo: Option<String>,
    /// Quién lo decidió (`manual` o `auto-ship`).
    pub origen: String,
}

impl ResultadoSupersesion {
    /// La forma JSON de Node.
    pub fn a_json(&self) -> Json {
        objeto([
            ("old_id", self.id_vieja.a_json()),
            ("new_id", self.id_nueva.a_json()),
            ("superseded_at", Json::Numero(self.superseded_at as f64)),
            ("valid_to", Json::Numero(self.valid_to)),
            (
                "reason",
                self.motivo.clone().map_or(Json::Nulo, Json::Texto),
            ),
            ("origin", Json::Texto(self.origen.clone())),
        ])
    }
}

/// Marca `id_vieja` como supersedida por `id_nueva` (`Lifecycle.supersede`) con las validaciones de
/// Node, en este orden: enteros positivos, distintas, que existan, que la vieja no esté ya
/// supersedida y que no se cierre un ciclo (siguiendo la cadena desde la nueva con guarda de 1.000
/// saltos). Sella `valid_to` con el `created_at` de la nueva.
///
/// `origen` sella QUIÉN lo decidió: `manual` (firma humana) o `auto-ship` (el agente lo aplicó
/// como higiene al publicar, reversible con [`deshacer_supersesion`]). El almacén no clasifica ni
/// decide: solo registra lo que el llamador declara. Todas las comprobaciones preceden a la
/// escritura, así que un error no deja nada a medias.
///
/// # Errors
///
/// [`ErrorAlmacen`] de regla si los ids no son enteros positivos distintos, si alguna de las dos
/// memorias no existe, si la vieja ya está supersedida o si la relación cerraría un ciclo; también
/// si falla SQLite. Ningún error deja una escritura a medias.
pub fn superseder(
    t: &mut Transaccion<'_>,
    id_viejo: f64,
    id_nuevo: f64,
    motivo: Option<&str>,
    origen: &str,
) -> Result<ResultadoSupersesion, ErrorAlmacen> {
    // Un entero ≥ 2^63 pasa la validación de Node y luego «no existe» (`IdJs::Inexistente`).
    let viejo = match IdMemoria::clasificar_js(id_viejo) {
        IdJs::NoEntero => {
            return Err(ErrorAlmacen::regla(
                "supersedeMemory: old_id debe ser entero positivo",
            ))
        }
        IdJs::Inexistente(_) => None,
        IdJs::Valido(id) => Some(id),
    };
    let nuevo = match IdMemoria::clasificar_js(id_nuevo) {
        IdJs::NoEntero => {
            return Err(ErrorAlmacen::regla(
                "supersedeMemory: new_id debe ser entero positivo",
            ))
        }
        IdJs::Inexistente(_) => None,
        IdJs::Valido(id) => Some(id),
    };
    // `old_id === new_id` de Node: sobre el número, también para dos enteros sin fila.
    if id_viejo == id_nuevo {
        return Err(ErrorAlmacen::regla(
            "supersedeMemory: old_id y new_id no pueden coincidir (autoreferencia)",
        ));
    }
    let (viejo_txt, nuevo_txt) = (numero_a_texto(id_viejo), numero_a_texto(id_nuevo));
    let c = t.conexion();

    let la_vieja = match viejo {
        Some(v) => c
            .preparar(LA_VIEJA)?
            .una(&[&NumeroJs::from(v)], |f| f.opcional(1, IdMemoria::leer))?
            .map(|por| (v, por)),
        None => None,
    };
    let Some((viejo, supersedida_por)) = la_vieja else {
        return Err(ErrorAlmacen::regla(format!(
            "supersedeMemory: la memoria old_id={viejo_txt} no existe"
        )));
    };
    let la_nueva = match nuevo {
        Some(n) => c
            .preparar(LA_NUEVA)?
            .una(&[&NumeroJs::from(n)], |f| {
                Ok((f.opcional(1, IdMemoria::leer)?, f.numero(2)?))
            })?
            .map(|(por, creada)| (n, por, creada)),
        None => None,
    };
    let Some((nuevo, nueva_supersedida_por, creada)) = la_nueva else {
        return Err(ErrorAlmacen::regla(format!(
            "supersedeMemory: la memoria new_id={nuevo_txt} no existe"
        )));
    };
    if let Some(por) = supersedida_por {
        return Err(ErrorAlmacen::regla(format!(
            "supersedeMemory: old_id={viejo_txt} ya está supersedida por {por}. Marca como sustituta a esa sucesora en su lugar."
        )));
    }

    // Detección de ciclo: ¿se llega a `old_id` siguiendo la cadena desde `new_id`?
    let mut cursor = nueva_supersedida_por;
    let mut saltos = 0;
    while let Some(actual) = cursor {
        if saltos >= SALTOS_MAXIMOS {
            break;
        }
        if actual == viejo {
            return Err(ErrorAlmacen::regla(format!(
                "supersedeMemory: ciclo detectado — la cadena desde new_id={nuevo_txt} regresa a old_id={viejo_txt}."
            )));
        }
        cursor = c
            .preparar(SUPERSEDIDA_POR)?
            .una(&[&NumeroJs::from(actual)], |f| {
                f.opcional(0, IdMemoria::leer)
            })?
            .flatten();
        saltos += 1;
    }

    let ahora = t.lectura().ahora();
    // `valid_to` sella el intervalo de validez de la versión vieja (6ª mesa, P0.4);
    // `supersede_origin`, quién lo decidió (v3.4: auditable y base de `unsupersede`).
    c.preparar(SELLAR)?.ejecutar(&[
        &NumeroJs::from(nuevo),
        &NumeroJs::from(ahora),
        &motivo,
        &NumeroJs(creada),
        &origen,
        &NumeroJs::from(ahora),
        &NumeroJs::from(viejo),
    ])?;
    heredar_privacidad(t, viejo, nuevo)?;
    Ok(ResultadoSupersesion {
        id_vieja: viejo,
        id_nueva: nuevo,
        superseded_at: ahora,
        valid_to: creada,
        motivo: motivo.map(str::to_owned),
        origen: origen.to_owned(),
    })
}

/// Lo que devolvía `unsupersede`.
#[derive(Debug, Clone, PartialEq)]
pub struct ResultadoDeshacer {
    /// Si se revirtió.
    pub revertida: bool,
    /// La memoria sobre la que se actuó.
    pub id_viejo: IdMemoria,
    /// Quién la sustituía (`None` si no estaba supersedida).
    pub era_supersedida_por: Option<IdMemoria>,
    /// Por qué se revirtió o por qué no.
    pub motivo: String,
}

impl ResultadoDeshacer {
    /// La forma JSON de Node.
    pub fn a_json(&self) -> Json {
        objeto([
            ("reverted", Json::Booleano(self.revertida)),
            ("old_id", self.id_viejo.a_json()),
            (
                "was_superseded_by",
                self.era_supersedida_por
                    .map_or(Json::Nulo, IdMemoria::a_json),
            ),
            ("reason", Json::Texto(self.motivo.clone())),
        ])
    }
}

/// Revierte una supersesión AUTOMÁTICA (`Lifecycle.unsupersede`): devuelve `id_viejo` a versión
/// viva limpiando `superseded_by`, `superseded_at`, `supersede_reason`, `valid_to` y
/// `supersede_origin`. Asimetría deliberada: SOLO toca filas cuyo origen empieza por `auto-`; un
/// relevo firmado por una persona (`manual` o sin origen) no se deshace sin ella. Es seguro porque
/// superseder no destruye nada: la fila vieja sigue intacta.
///
/// # Errors
///
/// [`ErrorAlmacen`] de regla si el id no es un entero positivo, la memoria no existe, no está
/// supersedida o su origen no es automático; también si falla SQLite.
pub fn deshacer_supersesion(
    t: &mut Transaccion<'_>,
    id_viejo: f64,
) -> Result<ResultadoDeshacer, ErrorAlmacen> {
    let id = match IdMemoria::clasificar_js(id_viejo) {
        IdJs::NoEntero => {
            return Err(ErrorAlmacen::regla(
                "unsupersede: old_id debe ser entero positivo",
            ))
        }
        IdJs::Inexistente(_) => None,
        IdJs::Valido(id) => Some(id),
    };
    let c = t.conexion();
    let fila = match id {
        Some(id) => c
            .preparar(PARA_DESHACER)?
            .una(&[&NumeroJs::from(id)], |f| {
                Ok((
                    f.opcional(1, IdMemoria::leer)?,
                    f.opcional(2, |f, i| f.texto(i).map(str::to_owned))?,
                ))
            })?
            .map(|(por, origen)| (id, por, origen)),
        None => None,
    };
    let Some((id, supersedida_por, origen)) = fila else {
        return Err(ErrorAlmacen::regla(format!(
            "unsupersede: la memoria old_id={} no existe",
            numero_a_texto(id_viejo)
        )));
    };
    let Some(por) = supersedida_por else {
        return Ok(ResultadoDeshacer {
            revertida: false,
            id_viejo: id,
            era_supersedida_por: None,
            motivo: "no estaba supersedida".to_owned(),
        });
    };
    if !origen.as_deref().is_some_and(|o| o.starts_with("auto-")) {
        return Ok(ResultadoDeshacer {
            revertida: false,
            id_viejo: id,
            era_supersedida_por: Some(por),
            motivo: format!(
                "supersede manual (origin={}): requiere intervención humana, no se revierte solo",
                origen.as_deref().unwrap_or("null")
            ),
        });
    }
    c.preparar(DESELLAR)?
        .ejecutar(&[&NumeroJs::from(t.lectura().ahora()), &NumeroJs::from(id)])?;
    // La vieja vuelve a servirse en lugar de la sustituta: si esta se ocultó, la vieja también.
    heredar_privacidad(t, por, id)?;
    Ok(ResultadoDeshacer {
        revertida: true,
        id_viejo: id,
        era_supersedida_por: Some(por),
        motivo: "auto-supersede revertido".to_owned(),
    })
}

/// Lo que devolvía `resolveActiveHead`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CabezaActiva {
    /// La cabeza (la última memoria de la cadena; el propio `id` si no está supersedida).
    pub id: IdMemoria,
    /// `true` si hubo que saltar al menos una vez.
    pub redirigida: bool,
    /// Los ids recorridos, empezando por el de partida.
    pub cadena: Vec<IdMemoria>,
}

impl CabezaActiva {
    /// La forma JSON de Node: `id`, `redirected` y `chain`.
    pub fn a_json(&self) -> Json {
        objeto([
            ("id", self.id.a_json()),
            ("redirected", Json::Booleano(self.redirigida)),
            (
                "chain",
                Json::Lista(self.cadena.iter().map(|n| n.a_json()).collect()),
            ),
        ])
    }
}

/// Sube por `superseded_by` hasta la cabeza activa, sin saltar en silencio (el llamador decide si
/// usarla). Idempotente y con guarda anti-ciclo de 1.000 saltos. Un id inexistente se devuelve
/// tal cual (`!row` corta el bucle), como en Node.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn cabeza_activa(l: &Lectura<'_>, id: IdMemoria) -> Result<CabezaActiva, ErrorAlmacen> {
    let c = l.conexion();
    let mut actual = id;
    let mut cadena = vec![id];
    for _ in 0..SALTOS_MAXIMOS {
        let siguiente = c
            .preparar(SUPERSEDIDA_POR)?
            .una(&[&NumeroJs::from(actual)], |f| {
                f.opcional(0, IdMemoria::leer)
            })?
            .flatten();
        let Some(siguiente) = siguiente else { break };
        actual = siguiente;
        cadena.push(actual);
    }
    Ok(CabezaActiva {
        id: actual,
        redirigida: cadena.len() > 1,
        cadena,
    })
}
