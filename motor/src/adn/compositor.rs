//! Presentación del genoma (porte de `src/AdnComposer.js`): bloque markdown por clase y taps
//! por perfil de cliente.
//!
//! Por qué una sola pieza: el hook de arranque (PUSH) y la herramienta `get_adn` (PULL) tienen
//! que ver EXACTAMENTE el mismo texto; dos renders driftearían. El bloque de reflejos viaja en
//! la caché de prompts del cliente, así que debe coincidir byte a byte con el de Node mientras
//! convivan (verificado con la prueba diferencial), no solo ser equivalente.
//!
//! Cero base de datos y cero modelo: opera solo sobre el genoma ya cargado.
//!
//! Puerta pública: [`Seleccion`], [`render_bloque`], [`componer_para`], [`Composicion`], [`Tap`].

use super::{Adn, Clase, Spark};

/// Qué clase de Sparks se renderiza (`kind` de `renderBlock`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seleccion {
    /// Solo los reflejos.
    Reflejos,
    /// Solo la referencia.
    Referencia,
    /// Todo el conjunto.
    Todo,
}

/// Un tap: puntero por evento que re-dispara un reflejo en el momento.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tap {
    /// Id del reflejo.
    pub id: String,
    /// Texto breve.
    pub tap: String,
    /// Herramientas a las que aplica (`*` si el dato no lo trae).
    pub matcher: String,
}

/// Resultado de componer el genoma para un cliente.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Composicion {
    /// Los reflejos íntegros (idéntico a `render_bloque(Reflejos)`).
    pub bloque_arranque: String,
    /// Taps por evento, en orden de primera aparición del evento y, dentro de cada uno, del
    /// genoma (como el objeto de JS, que conserva el orden de inserción).
    pub taps: Vec<(String, Vec<Tap>)>,
}

/// Renderiza el genoma como bloque markdown filtrando por clase. Cadena vacía si no hay
/// Sparks de esa clase.
pub fn render_bloque(adn: &Adn, seleccion: Seleccion) -> String {
    let elegidos: Vec<&Spark> = adn
        .conjunto()
        .filter(|s| match seleccion {
            Seleccion::Reflejos => s.clase == Clase::Reflejo,
            Seleccion::Referencia => s.clase == Clase::Referencia,
            Seleccion::Todo => true,
        })
        .collect();
    if elegidos.is_empty() {
        return String::new();
    }

    let mut lineas: Vec<&str> = Vec::new();
    if seleccion == Seleccion::Reflejos {
        lineas.push("**🧬 REFLEJOS DE SUGO ENGRAM (cada comienzo de sesión)**");
        lineas.push("");
        lineas.push("Hábitos que disparas TÚ, sin que nadie te los pida. No son datos que consultar: son acciones que ejecutar cuando aplican. Tenlos presentes este turno:");
        lineas.push("");
    } else {
        lineas.push("**🧬 INSTRUCCIÓN DE BOOT — Lee esto primero**");
        lineas.push("");
        lineas.push("Lo que viene a continuación es tu ADN operativo: el genoma de SUGO Engram que define cómo FUNCIONAS en este entorno.");
        lineas.push("");
        lineas.push("**Qué hacer:**");
        lineas.push("1. LEE los Sparks de referencia como tu guía rectora.");
        lineas.push("2. Si alguien menciona \"SUGO Engram\", \"memoria\", \"recall\" o \"remember\", ÚSALO como referencia.");
        lineas.push("3. Si detectas ambigüedad o necesitas contexto histórico, llama `recall(query=\"...\")` automáticamente.");
        lineas.push("4. RESPETA los invariantes: cero-LLM en hot path, supersede manual por defecto (auto solo Clase A, adn-011), asociación emerge del uso.");
        lineas.push("");
        lineas.push("Este ADN es DETERMINISTA. Todos los clientes (Claude Code, Antigravity, VS Code, Cursor) reciben IDÉNTICO.");
        lineas.push("");
        lineas.push("---");
        lineas.push("");
        lineas.push("**🧬 ADN DE SUGO ENGRAM — referencia**");
        lineas.push("");
    }

    // Los títulos se construyen aparte porque necesitan propiedad (el trigger va ÍNTEGRO: es la
    // situación-llave que le dice al modelo CUÁNDO aplica el reflejo; recortarlo era perder
    // justo la señal de disparo).
    let titulos: Vec<String> = elegidos
        .iter()
        .map(|s| format!("**{} · {}**", s.id, s.trigger))
        .collect();
    let mut salida: Vec<&str> = lineas;
    for (spark, titulo) in elegidos.iter().zip(titulos.iter()) {
        salida.push(titulo);
        salida.push("");
        salida.push(&spark.lesson);
        salida.push("");
    }
    salida.push("---");
    salida.push("");
    salida.join("\n")
}

/// Compone el genoma para un cliente según su perfil de capacidades.
///
/// Modelo PUNTERO: el bloque de arranque lleva los reflejos íntegros y los taps solo se
/// emiten donde el perfil declara PUSH para el evento (`es_push`); donde es PULL o no aplica,
/// el agente se autodispara desde el arranque. El perfil se pasa como predicado para no
/// atar el compositor a la tabla de clientes (`hooks::perfiles`).
pub fn componer_para(adn: &Adn, es_push: impl Fn(&str) -> bool) -> Composicion {
    let mut taps: Vec<(String, Vec<Tap>)> = Vec::new();
    for spark in adn.reflejos.iter() {
        let (Some(evento), Some(tap)) = (&spark.event, &spark.tap) else {
            continue;
        };
        if !es_push(evento) {
            continue;
        }
        let entrada = Tap {
            id: spark.id.clone(),
            tap: tap.clone(),
            matcher: spark.matcher.clone().unwrap_or_else(|| "*".to_string()),
        };
        match taps.iter_mut().find(|(e, _)| e == evento) {
            Some((_, lista)) => lista.push(entrada),
            None => taps.push((evento.clone(), vec![entrada])),
        }
    }
    Composicion {
        bloque_arranque: render_bloque(adn, Seleccion::Reflejos),
        taps,
    }
}
