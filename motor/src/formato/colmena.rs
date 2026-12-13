//! Secciones anexas del recall: puentes del grafo y experiencia de la Colmena (porte de
//! `renderBridges`, `renderHive` y `renderHiveResumen` de `src/formatters/SparkFormatter.js`).
//!
//! Son bloques de Markdown que el recall manual del agente anexa tras los Sparks locales; el hook
//! nunca los pide y su salida queda intacta. Coste deliberadamente bajo en bytes: una línea por
//! arista, sin lecciones.
//!
//! Puerta pública: [`Puentes`], [`render_puentes`], [`SeccionColmena`], [`render_colmena`],
//! [`ResumenColmena`], [`render_resumen_colmena`].

use crate::almacen::IdMemoria;
use crate::compat_js::{a_fijo_js, redondear_js};
use crate::json::numero_a_texto;

/// Una arista entre dos Sparks del resultado.
#[derive(Debug, Clone, PartialEq)]
pub struct ParDePuente {
    /// Id de un extremo.
    pub a: IdMemoria,
    /// Id del otro extremo.
    pub b: IdMemoria,
    /// Etiqueta legible de la relación.
    pub etiqueta: String,
}

/// Una entidad que conecta el resultado con Sparks de fuera de él.
#[derive(Debug, Clone, PartialEq)]
pub struct PuenteSaliente {
    /// Entidad compartida.
    pub entidad: String,
    /// Cuántos Sparks más cuelgan de ella fuera del resultado.
    pub otros: i64,
}

/// Puentes del grafo entre los Sparks devueltos (resultado de `computeBridges`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Puentes {
    /// Aristas dentro del resultado.
    pub pares: Vec<ParDePuente>,
    /// Entidades que enlazan con el exterior.
    pub hacia_fuera: Vec<PuenteSaliente>,
}

/// Lo que el render lee de los puentes que calcula el almacén (`computeBridges` →
/// `renderBridges`): las aristas con su etiqueta y las entidades salientes con su recuento.
impl From<&crate::almacen::recuperacion::Puentes> for Puentes {
    fn from(p: &crate::almacen::recuperacion::Puentes) -> Self {
        Puentes {
            pares: p
                .pares
                .iter()
                .map(|x| ParDePuente {
                    a: x.a,
                    b: x.b,
                    etiqueta: x.etiqueta.clone(),
                })
                .collect(),
            hacia_fuera: p
                .hacia_fuera
                .iter()
                .map(|x| PuenteSaliente {
                    entidad: x.entidad.clone(),
                    otros: x.otros,
                })
                .collect(),
        }
    }
}

/// Renderiza la sección de PUENTES del grafo: las conexiones entre los Sparks devueltos y la
/// invitación al segundo salto. El multi-salto lo ejecuta el AGENTE encadenando recalls (cero LLM
/// en el motor, invariante del proyecto): esto solo le da el mapa. Cadena vacía si no hay nada
/// que contar.
pub fn render_puentes(puentes: &Puentes) -> String {
    if puentes.pares.is_empty() && puentes.hacia_fuera.is_empty() {
        return String::new();
    }
    let mut lineas: Vec<String> = Vec::new();
    lineas.push(
        "🕸 **Puentes del grafo** (estructura entre estos Sparks · invitación al 2º salto):"
            .to_string(),
    );
    for p in &puentes.pares {
        lineas.push(format!("- #{} ↔ #{} · {}", p.a, p.b, p.etiqueta));
    }
    for o in &puentes.hacia_fuera {
        lineas.push(format!(
            "- ⤴ «{e}» conecta este resultado con {n} Spark{s} más fuera de él → `recall(query=\"{e} …\")` o repite con `expand_entities:true`",
            e = o.entidad,
            n = o.otros,
            s = if o.otros == 1 { "" } else { "s" }
        ));
    }
    lineas.push(String::new());
    lineas.push("*Si la respuesta sigue incompleta tras leer las lessons, encadena un recall de SEGUIMIENTO usando el puente como query (multi-hop, 2-3 saltos máx).*".to_string());
    lineas.join("\n")
}

/// Un Spark de otro nodo de la colmena.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SparkDeColmena {
    /// Dueño del nodo de origen.
    pub dueno: Option<String>,
    /// Par de origen (si no hay dueño).
    pub par: Option<String>,
    /// Trigger.
    pub trigger: String,
    /// Lección.
    pub leccion: String,
    /// Evidencia, si viajó.
    pub evidencia: Option<String>,
    /// Similitud con la consulta.
    pub sim: Option<f64>,
}

/// Resultado de preguntar a la colmena.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SeccionColmena {
    /// Sparks de otros nodos que no estaban ya en el corpus local.
    pub sparks: Vec<SparkDeColmena>,
    /// Nodos que respondieron.
    pub nodos: Option<i64>,
    /// Sparks recibidos en total.
    pub recibidos: Option<i64>,
    /// Cuántos ya estaban en el corpus local (deduplicados por hash de contenido).
    pub ya_locales: Option<i64>,
    /// Duración de la pregunta en milisegundos.
    pub ms: Option<f64>,
}

fn s_plural(n: i64) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

/// Entero de milisegundos como `Math.round(x)` convertido a texto.
fn ms_redondeados(ms: f64) -> String {
    numero_a_texto(redondear_js(ms))
}

/// Renderiza la sección «🐝 De la Colmena» (recall federado, 4.7.0): experiencia de OTROS nodos,
/// anexada como sección APARTE tras los Sparks locales y los puentes. Son pocos y de ADOPCIÓN
/// MANUAL: no están en el corpus local ni tocan su telemetría; el agente decide si hace `remember`
/// de alguno. Cada Spark remoto pinta su origen, su similitud y la experiencia COMPLETA. La
/// cabecera lleva las cifras de la pregunta (de cuántos nodos, cuántos llegaron, cuántos ya
/// estaban en el corpus y cuánto tardó) para ver de un vistazo si lo mostrado es todo o un recorte,
/// sin mirar el registro del demonio. Cadena vacía si no hay Sparks remotos nuevos.
pub fn render_colmena(seccion: &SeccionColmena) -> String {
    if seccion.sparks.is_empty() {
        return String::new();
    }
    let n = seccion.sparks.len() as i64;
    let mut cifras: Vec<String> = Vec::new();
    if let Some(p) = seccion.nodos {
        cifras.push(format!("{p} nodo{}", s_plural(p)));
    }
    if let Some(r) = seccion.recibidos {
        cifras.push(format!("{r} recibido{}", s_plural(r)));
    }
    if let Some(a) = seccion.ya_locales {
        cifras.push(format!("{a} ya en tu corpus"));
    }
    if let Some(ms) = seccion.ms.filter(|m| m.is_finite()) {
        cifras.push(format!("{} ms", ms_redondeados(ms)));
    }
    let detalle = if cifras.is_empty() {
        String::new()
    } else {
        format!(" ({})", cifras.join(" · "))
    };
    let mut lineas: Vec<String> = vec![
        format!("🐝 **De la Colmena** — {n} Spark{} de OTROS nodos{detalle}:", s_plural(n)),
        "*Experiencia federada, NO está en tu corpus. Adopción MANUAL: si alguna te sirve, incorpórala con `remember`. No cuenta en tu telemetría de recall.*".to_string(),
        String::new(),
    ];
    for s in &seccion.sparks {
        let origen = [s.dueno.as_deref(), s.par.as_deref()]
            .into_iter()
            .flatten()
            .find(|o| !o.is_empty())
            .unwrap_or("peer anónimo");
        let sim = s.sim.map_or_else(|| "—".to_string(), |v| a_fijo_js(v, 3));
        lineas.push(format!("**[{origen} · sim {sim}]**"));
        lineas.push(format!("T: {}", s.trigger));
        lineas.push(format!("L: {}", s.leccion));
        if let Some(e) = s.evidencia.as_deref().filter(|e| !e.is_empty()) {
            lineas.push(format!("E: {e}"));
        }
        lineas.push(String::new());
    }
    // La sección se anexa con `texto += '\n' + ...`: sin cola de líneas vacías.
    lineas.join("\n").trim_end_matches('\n').to_string()
}

/// Estado del recall federado cuando no hay sección que mostrar.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ResumenColmena {
    /// `sin_conexion`, `timeout`, `error` u `ok`; cualquier otro valor no se reconoce.
    pub estado: Option<String>,
    /// Sparks recibidos.
    pub recibidos: Option<i64>,
    /// Nodos que ofrecieron experiencia.
    pub ofertas: Option<i64>,
    /// Duración en milisegundos.
    pub ms: Option<f64>,
    /// Causa del fallo, si el estado es `error`.
    pub error: Option<String>,
}

/// Línea de ESTADO de la Colmena para cuando el recall federado salió pero no hay sección que
/// mostrar: sin conexión, tiempo agotado, fallo, nadie sabía nada o todo lo recibido ya estaba en
/// el corpus local. Cadena vacía si el estado no se reconoce.
///
/// Por qué existe (incidente de 28/09/2026): sin sección el recall callaba igual en los cinco
/// casos y «ningún nodo sabía nada» era indistinguible de «el nodo está desconectado» o de «cada
/// pregunta vence por tiempo». Una sola línea, de contenido cero (solo estado y cifras), hace
/// visible el estado real sin meter ruido en el recall.
pub fn render_resumen_colmena(meta: &ResumenColmena) -> String {
    let ms = meta.ms.filter(|m| m.is_finite()).map(ms_redondeados);
    let en_ms = ms
        .as_ref()
        .map_or_else(String::new, |m| format!(" ({m} ms)"));
    match meta.estado.as_deref() {
        Some("sin_conexion") => {
            "🐝 Colmena: sin conexión con el bróker (el nodo está reconectando)".to_string()
        }
        Some("timeout") => format!(
            "🐝 Colmena: sin respuesta en {} ms",
            ms.as_deref().unwrap_or("?")
        ),
        Some("error") => format!(
            "🐝 Colmena: fallo al preguntar ({})",
            meta.error
                .as_deref()
                .filter(|e| !e.is_empty())
                .unwrap_or("sin detalle")
        ),
        Some("ok") => {
            let r = meta.recibidos.unwrap_or(0);
            let ofertas = meta.ofertas.unwrap_or(0);
            // Ofertas sin entrega: los nodos SÍ tenían experiencia y el canal P2P no llegó a
            // servirla. Decir «nadie tenía experiencia» aquí era mentir justo en el caso del
            // incidente; se remite al registro, que lleva la causa.
            if r == 0 && ofertas > 0 {
                return format!(
                    "🐝 Colmena: {ofertas} nodo{} ofrec{} experiencia pero ninguna entrega llegó{en_ms}; la causa está en data/daemon.log",
                    s_plural(ofertas),
                    if ofertas == 1 { "ió" } else { "ieron" }
                );
            }
            if r == 0 {
                return format!(
                    "🐝 Colmena: preguntada · ningún nodo tenía experiencia sobre esto{en_ms}"
                );
            }
            if r == 1 {
                format!("🐝 Colmena: 1 Spark recibido, ya en tu corpus{en_ms}")
            } else {
                format!("🐝 Colmena: {r} Sparks recibidos, todos ya en tu corpus{en_ms}")
            }
        }
        _ => String::new(),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn puentes_vacios_no_pintan_nada() {
        assert_eq!(render_puentes(&Puentes::default()), "");
        assert_eq!(render_colmena(&SeccionColmena::default()), "");
    }

    #[test]
    fn resumen_de_estados() {
        let m = |estado: &str| ResumenColmena {
            estado: Some(estado.into()),
            ..Default::default()
        };
        assert_eq!(
            render_resumen_colmena(&m("timeout")),
            "🐝 Colmena: sin respuesta en ? ms"
        );
        assert_eq!(render_resumen_colmena(&m("x")), "");
        assert!(render_resumen_colmena(&m("ok")).contains("ningún nodo tenía experiencia"));
    }
}
