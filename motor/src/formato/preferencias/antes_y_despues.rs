//! «Antes y después» de un plan simulado: lo que se le enseña al usuario ANTES de confirmar un
//! cambio de preferencias.
//!
//! Lo compone el motor y no el modelo (spec §7.2): así el usuario ve exactamente lo que se va a
//! aplicar. Para que lo pueda leer entero, de una entrada que cambia se enseñan solo las frases
//! quitadas y añadidas; las nuevas y las que desaparecen van enteras, y de una fundida o partida,
//! las frases que no pasan literales a ningún destino. Garantía: toda frase que se pierde o aparece
//! sale en el texto. El orden es estable (capas por nombre, entradas por id con las nuevas al final)
//! para que la misma simulación dé siempre el mismo texto.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use super::frases::{comparar, normalizado, partir, Cambio};

use crate::almacen::capas::NombreDeCapa;
use crate::almacen::preferencias::{
    medida_de_capa, medida_del_cuerpo, nombre_visible, palabras, Conjunto, Cuenta, Destino,
    Entrada, FormaDeCapa, IdEntrada, Simulacion, Tocada, CUANDO_PALABRAS_AVISO, CUERPO_AVISO,
    TOPE_DE_CAPA,
};

/// Palabras del «Cuándo» que bastan para reconocer una entrada.
const PALABRAS_DEL_NOMBRE: usize = 8;

/// El texto que enseña lo que cambia `simulacion` sobre `antes`: cambios de capas, entradas
/// nuevas, retocadas o movidas, las que solo cambian de posición, las que desaparecen (con su
/// destino y su motivo), el tamaño de cada capa afectada frente al tope y cómo leer lo vigente.
///
/// `antes` es el conjunto sobre el que se simuló; con otro, las capas y los tamaños de «antes»
/// no cuadrarían con las entradas tocadas.
pub fn render_antes_y_despues(antes: &Conjunto, simulacion: &Simulacion) -> String {
    let mut nuevas: Vec<&Tocada> = Vec::new();
    let mut retocadas: Vec<&Tocada> = Vec::new();
    let mut solo_orden: Vec<&Tocada> = Vec::new();
    for t in &simulacion.tocadas {
        match (&t.antes, &t.despues) {
            (None, Some(_)) => nuevas.push(t),
            (Some(a), Some(d)) if a.mismo_texto(d) && a.capa == d.capa => solo_orden.push(t),
            (Some(_), Some(_)) => retocadas.push(t),
            // Las que desaparecen salen de las cuentas, que llevan su texto completo y su destino.
            (Some(_), None) | (None, None) => {}
        }
    }

    let mut secciones: Vec<String> = vec![format!(
        "**Cambio propuesto sobre la revisión {}**",
        antes.revision
    )];
    if let Some(s) = seccion_de_avisos(simulacion) {
        secciones.push(s);
    }
    if let Some(s) = seccion_de_capas(antes, simulacion) {
        secciones.push(s);
    }
    if !nuevas.is_empty() {
        let bloques = nuevas.iter().map(|t| bloque_nueva(t)).collect::<Vec<_>>();
        secciones.push(format!("**Entradas nuevas**\n\n{}", bloques.join("\n\n")));
    }
    if !retocadas.is_empty() {
        let bloques = retocadas
            .iter()
            .map(|t| bloque_retocada(t))
            .collect::<Vec<_>>();
        secciones.push(format!(
            "**Entradas que cambian**\n\n{}",
            bloques.join("\n\n")
        ));
    }
    if !simulacion.cuentas.is_empty() {
        let bloques = simulacion
            .cuentas
            .iter()
            .map(|c| bloque_de_cuenta(c, simulacion))
            .collect::<Vec<_>>();
        secciones.push(format!(
            "**Entradas que desaparecen**\n\n{}",
            bloques.join("\n\n")
        ));
    }
    if !solo_orden.is_empty() {
        // Su texto no cambia: se enseña el «cuándo aplica» entero para identificarlas y se dice
        // que la regla sigue igual, en vez de repetir miles de caracteres idénticos.
        let lineas = solo_orden
            .iter()
            .map(|t| linea_de_orden(t))
            .collect::<Vec<_>>();
        secciones.push(format!(
            "**Entradas que solo cambian de posición** (su texto no cambia)\n\n{}",
            lineas.join("\n")
        ));
    }
    if let Some(s) = seccion_de_tamanos(antes, simulacion) {
        secciones.push(s);
    }
    secciones.push(como_leer_lo_vigente(antes, simulacion));
    let mut texto = secciones.join("\n\n");
    texto.push('\n');
    texto
}

/// Avisos de longitud de lo que el plan escribe de nuevo; no impiden el cambio.
fn seccion_de_avisos(s: &Simulacion) -> Option<String> {
    let mut lineas: Vec<String> = Vec::new();
    for t in &s.tocadas {
        let Some(d) = &t.despues else { continue };
        let a = t.antes.as_ref();
        let cuando_nuevo = a.is_none_or(|a| a.trigger != d.trigger);
        let n = palabras(&d.trigger);
        if cuando_nuevo && n > CUANDO_PALABRAS_AVISO {
            lineas.push(format!(
                "- {}: el «Cuándo» tiene {n} palabras (conviene no pasar de {CUANDO_PALABRAS_AVISO}).",
                t.id
            ));
        }
        let medida = medida_del_cuerpo(&d.trigger, &d.lesson);
        if a.is_none_or(|a| !a.mismo_texto(d)) && medida > CUERPO_AVISO {
            lineas.push(format!(
                "- {}: el cuerpo (Cuándo, regla y Permitido) mide {medida} caracteres (conviene no pasar de {CUERPO_AVISO}).",
                t.id
            ));
        }
    }
    (!lineas.is_empty()).then(|| {
        format!(
            "**Avisos de longitud** (no impiden el cambio)\n\n{}",
            lineas.join("\n")
        )
    })
}

/// Nombre con que se cita una capa (`None` = base).
fn capa(c: Option<&NombreDeCapa>) -> &str {
    nombre_visible(c)
}

/// El texto de una entrada con su capa: las tres cosas que el usuario tiene que poder leer enteras.
fn texto_de(etiqueta: &str, e: &Entrada<IdEntrada>) -> String {
    format!(
        "{etiqueta} · capa «{}»\nCuándo aplica: {}\nRegla: {}",
        capa(e.capa.as_ref()),
        e.trigger,
        e.lesson
    )
}

fn bloque_nueva(t: &Tocada) -> String {
    let cabecera = format!("**{}**", t.id);
    match &t.despues {
        Some(d) => con_motivo(
            format!("{cabecera}\n{}", texto_de("Después", d)),
            t.motivo.as_deref(),
        ),
        None => cabecera,
    }
}

/// El principio del «Cuándo»: identifica la entrada sin repetirla entera.
fn nombre_corto(trigger: &str) -> String {
    let mut palabras = trigger.split_whitespace();
    let inicio: Vec<&str> = palabras.by_ref().take(PALABRAS_DEL_NOMBRE).collect();
    let puntos = if palabras.next().is_some() { "…" } else { "" };
    format!("{}{puntos}", inicio.join(" "))
}

/// Las frases que cambian de un campo, bajo su rótulo; vacío si el campo no cambia.
fn lineas_de_campo(campo: &str, antes: &str, despues: &str) -> Vec<String> {
    if antes == despues {
        return Vec::new();
    }
    if normalizado(antes) == normalizado(despues) {
        return vec![format!("{campo}: solo cambian espacios o saltos de línea.")];
    }
    let (cambios, espacios) = comparar(antes, despues);
    let mut lineas = vec![format!("{campo}, cambia:")];
    lineas.extend(cambios.iter().map(|c| match c {
        Cambio::Quitada(frase) => format!("- Se quita: {frase}"),
        Cambio::Anadida(frase) => format!("- Se añade: {frase}"),
    }));
    if espacios {
        lineas.push("- Además cambian espacios o saltos de línea.".to_string());
    }
    lineas
}

fn bloque_retocada(t: &Tocada) -> String {
    let (Some(a), Some(d)) = (&t.antes, &t.despues) else {
        return format!("**{}**", t.id);
    };
    let mut partes = vec![format!("**{} · {}**", t.id, nombre_corto(&a.trigger))];
    if let Some(m) = &t.motivo {
        partes.push(format!("Motivo: {m}"));
    }
    if a.capa != d.capa {
        partes.push(format!(
            "Cambia de capa: «{}» → «{}»",
            capa(a.capa.as_ref()),
            capa(d.capa.as_ref())
        ));
    }
    let mut campos = lineas_de_campo("Cuándo aplica", &a.trigger, &d.trigger);
    campos.extend(lineas_de_campo("Regla", &a.lesson, &d.lesson));
    if campos.is_empty() {
        partes.push("El texto no cambia.".to_string());
    } else {
        partes.extend(campos);
        partes.push("El resto no cambia.".to_string());
    }
    partes.join("\n")
}

/// Las frases de la entrada que desaparece que no están, literales, en ningún destino.
fn frases_perdidas<'a>(c: &'a Cuenta<IdEntrada>, en: &[IdEntrada], s: &Simulacion) -> Vec<&'a str> {
    let de_los_destinos: HashSet<String> = s
        .entradas
        .iter()
        .filter(|e| en.contains(&e.id))
        .flat_map(|e| partir(&e.trigger).into_iter().chain(partir(&e.lesson)))
        .map(|f| normalizado(f.texto))
        .collect();
    partir(&c.trigger)
        .into_iter()
        .chain(partir(&c.lesson))
        .map(|f| f.texto)
        .filter(|f| !de_los_destinos.contains(&normalizado(f)))
        .collect()
}

/// La línea que dice dónde leer entero lo que está vigente: las capas que el plan toca y ya existen.
fn como_leer_lo_vigente(antes: &Conjunto, s: &Simulacion) -> String {
    let existentes: BTreeSet<&NombreDeCapa> = antes.capas.iter().map(|c| &c.nombre).collect();
    let mut capas: BTreeSet<Option<&NombreDeCapa>> = s
        .tocadas
        .iter()
        .filter_map(|t| t.antes.as_ref())
        .map(|e| e.capa.as_ref())
        .filter(|c| c.is_none_or(|n| existentes.contains(n)))
        .collect();
    if capas.is_empty() {
        capas.insert(None);
    }
    let llamadas: Vec<String> = capas
        .into_iter()
        .map(|c| format!("`get_preferences(capa: \"{}\")`", capa(c)))
        .collect();
    format!(
        "Para leer entero el texto vigente: {}.",
        llamadas.join(", ")
    )
}

/// Añade la línea de motivo si la operación lo llevaba.
fn con_motivo(texto: String, motivo: Option<&str>) -> String {
    match motivo {
        Some(m) => format!("{texto}\nMotivo: {m}"),
        None => texto,
    }
}

fn bloque_de_cuenta(c: &Cuenta<IdEntrada>, s: &Simulacion) -> String {
    let cabecera = format!(
        "**#{}** · capa «{}» · {}\nMotivo: {}",
        c.id,
        capa(c.capa.as_ref()),
        describir_destino(&c.destino),
        c.motivo,
    );
    let en: &[IdEntrada] = match &c.destino {
        Destino::Fundida { en } => std::slice::from_ref(en),
        Destino::Partida { en } => en,
        Destino::Retirada | Destino::RetiradaPorRestauracion { .. } => {
            return format!(
                "{cabecera}\nCuándo aplica: {}\nRegla: {}",
                c.trigger, c.lesson
            );
        }
    };
    let perdidas = frases_perdidas(c, en, s);
    if perdidas.is_empty() {
        return format!("{cabecera}\nTodas sus frases pasan literales a los destinos.");
    }
    let lineas: Vec<String> = perdidas.iter().map(|f| format!("- {f}")).collect();
    format!(
        "{cabecera}\nFrases que no pasan literales a ningún destino:\n{}",
        lineas.join("\n")
    )
}

fn describir_destino(d: &Destino<IdEntrada>) -> String {
    match d {
        Destino::Fundida { en } => format!("fundida en {en}"),
        Destino::Partida { en } => {
            let destinos: Vec<String> = en.iter().map(ToString::to_string).collect();
            format!("partida en {}", destinos.join(", "))
        }
        Destino::Retirada => "retirada".to_string(),
        Destino::RetiradaPorRestauracion { revision } => {
            format!("retirada al restaurar la revisión {revision}")
        }
    }
}

fn linea_de_orden(t: &Tocada) -> String {
    let posicion = |e: &Option<Entrada<IdEntrada>>| {
        e.as_ref()
            .and_then(|e| e.orden)
            .map_or_else(|| "al final".to_string(), |o| o.to_string())
    };
    let trigger = t
        .despues
        .as_ref()
        .map(|e| e.trigger.as_str())
        .unwrap_or_default();
    let capa_de = t.despues.as_ref().map_or("base", |e| capa(e.capa.as_ref()));
    format!(
        "- {} · capa «{capa_de}» · orden {} → {} · {trigger}",
        t.id,
        posicion(&t.antes),
        posicion(&t.despues)
    )
}

/// Forma de una capa en una línea para compararla y enseñarla.
fn forma_en_texto(f: &FormaDeCapa) -> String {
    let patrones = f.ficheros.como_lista();
    let ficheros = if patrones.is_empty() {
        "ninguno (sin freno)".to_string()
    } else {
        patrones
            .iter()
            .map(|p| p.como_texto())
            .collect::<Vec<_>>()
            .join(", ")
    };
    format!(
        "Cuándo cargarla: {}\nFicheros: {ficheros}",
        f.cuando.como_texto()
    )
}

/// Capas creadas, retocadas o retiradas por el plan, por nombre; `None` si no cambia ninguna.
fn seccion_de_capas(antes: &Conjunto, s: &Simulacion) -> Option<String> {
    let previas: BTreeMap<&NombreDeCapa, FormaDeCapa> = antes
        .capas
        .iter()
        .map(|c| (&c.nombre, FormaDeCapa::from(c)))
        .collect();
    let resultantes: BTreeMap<&NombreDeCapa, &FormaDeCapa> =
        s.capas.iter().map(|f| (&f.nombre, f)).collect();
    let nombres: BTreeSet<&NombreDeCapa> = previas
        .keys()
        .copied()
        .chain(resultantes.keys().copied())
        .collect();
    let mut bloques: Vec<String> = Vec::new();
    for nombre in nombres {
        let n = nombre.como_texto();
        match (previas.get(nombre), resultantes.get(nombre)) {
            (None, Some(d)) => bloques.push(format!("Capa creada «{n}»\n{}", forma_en_texto(d))),
            (Some(a), None) => bloques.push(format!("Capa retirada «{n}»\n{}", forma_en_texto(a))),
            (Some(a), Some(d)) if a != *d => bloques.push(format!(
                "Capa retocada «{n}»\nAntes:\n{}\nDespués:\n{}",
                forma_en_texto(a),
                forma_en_texto(d)
            )),
            _ => {}
        }
    }
    (!bloques.is_empty()).then(|| format!("**Cambios de capas**\n\n{}", bloques.join("\n\n")))
}

/// Tamaño de cada capa afectada (por una entrada tocada, una cuenta o un cambio de la propia
/// capa) frente al tope, medido con la misma función que lo impone al validar.
fn seccion_de_tamanos(antes: &Conjunto, s: &Simulacion) -> Option<String> {
    let mut afectadas: BTreeSet<Option<NombreDeCapa>> = BTreeSet::new();
    for t in &s.tocadas {
        for e in [&t.antes, &t.despues].into_iter().flatten() {
            afectadas.insert(e.capa.clone());
        }
    }
    for c in &s.cuentas {
        afectadas.insert(c.capa.clone());
    }
    let existentes: BTreeSet<&NombreDeCapa> = s.capas.iter().map(|f| &f.nombre).collect();
    let previas: BTreeSet<&NombreDeCapa> = antes.capas.iter().map(|c| &c.nombre).collect();
    // Una capa creada o retocada también cuenta aunque ninguna entrada suya se haya tocado.
    for f in &s.capas {
        let cambia = !previas.contains(&f.nombre)
            || antes
                .capas
                .iter()
                .any(|c| c.nombre == f.nombre && FormaDeCapa::from(c) != *f);
        if cambia {
            afectadas.insert(Some(f.nombre.clone()));
        }
    }
    let lineas: Vec<String> = afectadas
        .into_iter()
        // Una capa retirada ya no tiene tamaño que comparar con el tope.
        .filter(|c| c.as_ref().is_none_or(|n| existentes.contains(n)))
        .map(|c| {
            format!(
                "- capa «{}»: {} → {} de {TOPE_DE_CAPA} caracteres",
                capa(c.as_ref()),
                medida_de_capa(&antes.entradas, c.as_ref()),
                medida_de_capa(&s.entradas, c.as_ref())
            )
        })
        .collect();
    (!lineas.is_empty())
        .then(|| format!("**Tamaño de las capas afectadas**\n\n{}", lineas.join("\n")))
}
