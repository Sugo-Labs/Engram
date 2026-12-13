//! `repair` (`handleRepair` de `engram-app.js` y `runRepair` de `src/repair.js`): verificación y
//! reparación SEGURA e idempotente del corpus.
//!
//! La herramienta solo orquesta, en el orden de Node, a los dueños de cada arreglo: los vectores
//! ausentes (la lista es de `almacen::estadisticas`, el vector de quien embebe documentos y el
//! alta de `almacen::memorias`), los `content_hash` legacy (`almacen::memorias`), las sesiones mal
//! etiquetadas (`almacen::sesiones`) y el grafo (`almacen::grafo`, con el corte semántico del
//! backend sellado que resuelve `recall::anclajes`). Lo no autorreparable (corpus vacío) solo se
//! informa.
//!
//! Transacciones: cada paso es la suya, como en Node, donde cada sentencia se confirmaba sola. Así
//! un fallo a mitad deja hecho lo anterior, igual que allí. Embeber va FUERA del almacén y antes de
//! escribir; si el embebedor falla en la memoria k, se guardan los k-1 vectores ya calculados (Node
//! los había insertado uno a uno antes de lanzar) y la llamada responde el error.
//!
//! Los dos pasos del grafo tragan su error en Node (`try { … } catch { }`): aquí tampoco cortan la
//! reparación, pero no fallan en silencio: dejan una línea en el registro del proceso.

use super::super::{Base, Contexto, FuenteDeDocumento, Respuesta};
use crate::almacen::estadisticas::{contar_aristas, estadisticas, memorias_a_reembeber};
use crate::almacen::grafo::{reconstruir_aristas_semanticas, refrescar_pmi};
use crate::almacen::memorias::{migrar_hashes_legacy, poner_vector_faltante};
use crate::almacen::{meta, sesiones, IdMemoria};
use crate::error::ErrorAlmacen;
use crate::json::{objeto, Objeto, Valor};
use crate::recall::anclajes::umbral_de_aristas_sellado;
use std::path::Path;

/// Vecinos máximos por nodo al retejer las aristas semánticas (`max_per_node: 10` de `repair.js`).
const MAX_VECINOS_POR_NODO: usize = 10;

/// Por qué se corta la reparación (`repair: <mensaje>`).
pub(crate) enum Corte {
    /// El embebedor falló (con los vectores anteriores ya guardados).
    Embebedor(String),
    /// El almacén falló.
    Almacen(ErrorAlmacen),
}

impl Corte {
    /// El texto que se le enseña a quien llama (sin el prefijo `repair: ` de la herramienta).
    pub(crate) fn mensaje(&self) -> String {
        match self {
            Corte::Embebedor(m) => m.clone(),
            Corte::Almacen(e) => e.mensaje_cliente(),
        }
    }
}

impl From<ErrorAlmacen> for Corte {
    fn from(e: ErrorAlmacen) -> Self {
        Corte::Almacen(e)
    }
}

/// Una acción del informe (`{id, detected?, fixed, detail}`, en el orden de claves de Node).
fn accion(id: &str, detectadas: Option<usize>, arregladas: usize, detalle: String) -> Valor {
    let mut o = Objeto::new();
    o.insertar("id", Valor::Texto(id.to_string()));
    if let Some(d) = detectadas {
        o.insertar("detected", Valor::Numero(d as f64));
    }
    o.insertar("fixed", Valor::Numero(arregladas as f64));
    o.insertar("detail", Valor::Texto(detalle));
    Valor::Objeto(o)
}

/// `repair`: con `dry_run: true` (exactamente) solo diagnostica.
pub fn repair<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor) -> Respuesta {
    let simulacro = args.campo("dry_run") == Some(&Valor::Booleano(true));
    let anclajes = cx.entorno.anclajes.clone();
    match reparar_corpus(
        cx.base,
        cx.documentos,
        anclajes.as_deref(),
        cx.ahora,
        simulacro,
        &mut cx.efectos.registro,
    ) {
        Ok(v) => Respuesta::Json(v),
        Err(c) => Respuesta::Error(format!("repair: {}", c.mensaje())),
    }
}

/// Los cinco pasos de `runRepair` y el informe `{dryRun, repaired, summary}`.
///
/// Es el ÚNICO dueño de la reparación del corpus: la herramienta MCP `repair` y la orden de
/// consola `engram almacen reparar` la llaman con lo suyo (la base, quien embebe, los anclajes, el
/// reloj y dónde anotar los avisos) en vez de que la consola recompute la lista de pasos.
///
/// # Errors
/// [`Corte`]: el embebedor falló (con los vectores anteriores ya guardados) o lo hizo el almacén.
pub(crate) fn reparar_corpus<B: Base>(
    base: &B,
    documentos: &dyn FuenteDeDocumento,
    anclajes: Option<&Path>,
    ahora: i64,
    simulacro: bool,
    registro: &mut Vec<String>,
) -> Result<Valor, Corte> {
    let mut acciones = Vec::new();

    // 1. Vectores ausentes: sin vector de trigger el recall nunca encuentra la memoria.
    let faltan = base.con(|a| a.leer(memorias_a_reembeber))?;
    if !faltan.is_empty() {
        let mut arreglados = 0;
        if !simulacro {
            let mut vectores: Vec<(IdMemoria, Vec<f32>)> = Vec::with_capacity(faltan.len());
            let mut fallo = None;
            for (id, trigger) in &faltan {
                match documentos.vector_de_documento(trigger) {
                    Ok(v) => vectores.push((*id, v)),
                    Err(e) => {
                        fallo = Some(e.to_string());
                        break;
                    }
                }
            }
            arreglados = base.con(|a| {
                a.escribir(|t| {
                    let mut n = 0;
                    for (id, v) in &vectores {
                        n += usize::from(poner_vector_faltante(t, *id, v)?);
                    }
                    Ok(n)
                })
            })?;
            if let Some(m) = fallo {
                return Err(Corte::Embebedor(m));
            }
        }
        let detalle = if simulacro {
            format!("{} vectores ausentes (se re-embeberían)", faltan.len())
        } else {
            format!(
                "{arreglados}/{} vectores ausentes re-embebidos",
                faltan.len()
            )
        };
        acciones.push(accion(
            "embeddings",
            Some(faltan.len()),
            arreglados,
            detalle,
        ));
    }

    // 2. `content_hash` legacy → canónico; un duplicado real de contenido se informa sin tocar.
    let hashes = base.con(|a| a.escribir(|t| migrar_hashes_legacy(t, simulacro)))?;
    if hashes.detectados > 0 {
        let detalle = if simulacro {
            format!(
                "{} content_hash legacy (se recomputarían al canónico)",
                hashes.detectados
            )
        } else {
            let mut d = format!(
                "{}/{} content_hash legacy migrados al canónico",
                hashes.arreglados, hashes.detectados
            );
            if !hashes.duplicados.is_empty() {
                let ids: Vec<String> = hashes.duplicados.iter().map(ToString::to_string).collect();
                d.push_str(&format!(
                    " · {} duplicado(s) real(es) de contenido sin tocar (ids: {})",
                    hashes.duplicados.len(),
                    ids.join(", ")
                ));
            }
            d
        };
        acciones.push(accion(
            "content-hash",
            Some(hashes.detectados),
            hashes.arreglados,
            detalle,
        ));
    }

    // 3. Sesiones duplicadas por el cliente mal adivinado (la lógica es de su dueño).
    let ses =
        base.con(|a| a.escribir(|t| sesiones::reparar_clientes_mal_etiquetados(t, simulacro)))?;
    let sesiones_arregladas = ses.merged + ses.relabeled;
    if ses.merged > 0 || ses.relabeled > 0 || ses.ambiguous > 0 {
        let detectadas = sesiones_arregladas + ses.ambiguous;
        acciones.push(accion(
            "sessions",
            Some(detectadas as usize),
            if simulacro {
                0
            } else {
                sesiones_arregladas as usize
            },
            ses.detail.clone(),
        ));
    }

    // 4. El grafo: PMI y aristas semánticas, cada uno a su suerte (Node traga sus errores).
    if !simulacro {
        if let Err(e) = base.con(|a| a.escribir(|t| refrescar_pmi(t, ahora))) {
            registro.push(format!(
                "[engram] repair: PMI sin refrescar: {}",
                e.mensaje_cliente()
            ));
        }
        let tejido = base.con(|a| {
            let sellado = a.leer(|l| meta::leer(l, "embed_backend"))?;
            let umbral = umbral_de_aristas_sellado(sellado.as_deref(), anclajes);
            a.escribir(|t| reconstruir_aristas_semanticas(t, umbral, MAX_VECINOS_POR_NODO, ahora))
        });
        if let Err(e) = tejido {
            registro.push(format!(
                "[engram] repair: aristas semánticas sin retejer: {}",
                e.mensaje_cliente()
            ));
        }
    }
    let (pmi, semanticas) = base.con(|a| a.leer(contar_aristas))?;
    acciones.push(accion(
        "edges",
        None,
        (pmi + semanticas) as usize,
        format!(
            "{}: {pmi} PMI + {semanticas} semánticas",
            if simulacro {
                "grafo actual"
            } else {
                "grafo reconstruido"
            }
        ),
    ));

    // 5. Corpus vacío: sembrar es un paso de instalación, no de la reparación.
    let vacio = base
        .con(|a| a.leer(|l| estadisticas(l, false)))?
        .total_active
        == 0;
    if vacio {
        acciones.push(accion(
            "adn",
            Some(1),
            0,
            "corpus VACÍO (normal en un install nuevo): se llena con tu uso; el ADN (recursos/adn.json) ya da el conocimiento operativo. Nada que sembrar.".to_string(),
        ));
    }

    let resumen = if simulacro {
        let detalles: Vec<&str> = acciones
            .iter()
            .filter_map(|a| a.campo("detail").and_then(Valor::como_texto))
            .collect();
        // `actions.map(...).join(' · ') || 'nada que reparar'`: nunca está vacío (la acción del
        // grafo va siempre), pero la regla es la de Node.
        let unidos = detalles.join(" · ");
        format!(
            "Diagnóstico: {}",
            if unidos.is_empty() {
                "nada que reparar"
            } else {
                &unidos
            }
        )
    } else if vacio {
        "Reparado lo automático; falta sembrar el ADN (corpus vacío)".to_string()
    } else if !faltan.is_empty() || hashes.arreglados > 0 || sesiones_arregladas > 0 {
        let mut r = format!("✅ Reparado: {} vectores + grafo", faltan.len());
        if hashes.arreglados > 0 {
            r.push_str(&format!(" + {} content_hash", hashes.arreglados));
        }
        if sesiones_arregladas > 0 {
            r.push_str(&format!(
                " + {sesiones_arregladas} sesiones mal etiquetadas"
            ));
        }
        r
    } else {
        "✅ Grafo reconstruido; sin vectores ausentes que reparar".to_string()
    };

    Ok(objeto([
        ("dryRun", Valor::Booleano(simulacro)),
        ("repaired", Valor::Lista(acciones)),
        ("summary", Valor::Texto(resumen)),
    ]))
}
