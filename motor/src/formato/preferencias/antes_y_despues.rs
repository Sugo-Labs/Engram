//! «Antes y después» de un plan simulado: lo que se le enseña al usuario ANTES de confirmar un
//! cambio de preferencias.
//!
//! Lo compone el motor y no el modelo (spec §7.2): así el usuario ve exactamente lo que se va a
//! aplicar, y el texto de cada entrada llega ÍNTEGRO (capa, cuándo aplica y regla), sin recortes:
//! una regla recortada en la confirmación sería una regla que el usuario aprobó sin leer entera.
//! El orden es estable (capas por nombre, entradas por id con las nuevas al final) para que la
//! misma simulación dé siempre el mismo texto.

use std::collections::{BTreeMap, BTreeSet};

use crate::almacen::capas::NombreDeCapa;
use crate::almacen::preferencias::{
    medida_de_capa, medida_del_cuerpo, nombre_visible, palabras, Conjunto, Cuenta, Destino,
    Entrada, FormaDeCapa, IdEntrada, Simulacion, Tocada, CUANDO_PALABRAS_AVISO, CUERPO_AVISO,
    TOPE_DE_CAPA,
};

/// El texto que enseña lo que cambia `simulacion` sobre `antes`: cambios de capas, entradas
/// nuevas, retocadas o movidas, las que solo cambian de posición, las que desaparecen (con su
/// destino y su motivo) y el tamaño de cada capa afectada frente al tope.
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
            .map(bloque_de_cuenta)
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

fn bloque_retocada(t: &Tocada) -> String {
    let mut partes = vec![format!("**{}**", t.id)];
    if let Some(m) = &t.motivo {
        partes.push(format!("Motivo: {m}"));
    }
    if let Some(a) = &t.antes {
        partes.push(texto_de("Antes", a));
    }
    if let Some(d) = &t.despues {
        partes.push(texto_de("Después", d));
    }
    partes.join("\n")
}

/// Añade la línea de motivo si la operación lo llevaba.
fn con_motivo(texto: String, motivo: Option<&str>) -> String {
    match motivo {
        Some(m) => format!("{texto}\nMotivo: {m}"),
        None => texto,
    }
}

fn bloque_de_cuenta(c: &Cuenta<IdEntrada>) -> String {
    format!(
        "**#{}** · capa «{}» · {}\nMotivo: {}\nCuándo aplica: {}\nRegla: {}",
        c.id,
        capa(c.capa.as_ref()),
        describir_destino(&c.destino),
        c.motivo,
        c.trigger,
        c.lesson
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
