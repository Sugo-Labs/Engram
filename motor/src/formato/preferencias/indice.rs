//! Índice de capas: el bloque «Capas bajo demanda» que acompaña a la base en el arranque, el
//! espejo, el carril en línea y los subagentes. Es lo único que el modelo sabe de las capas que no
//! están cargadas: qué hay, cuándo pedirlo y con qué llamada exacta.

use crate::almacen::capas::Capa;
use crate::almacen::preferencias::Conjunto;
use crate::formato::como_frase;

/// Título del bloque.
const TITULO: &str = "**📚 Capas bajo demanda**";

/// Una línea por capa del registro, por orden de nombre. Con el registro vacío es la cadena
/// vacía: no aparece ni el título, de modo que quien no usa capas no ve ningún cambio.
///
/// La llamada va escrita entera (`get_preferences(capa: "<nombre>")`) para que el modelo la copie
/// tal cual. Si la capa tiene patrones de fichero, la línea avisa de que tiene freno: escribir un
/// fichero que case sin haberla cargado se deniega, y es mejor que el modelo lo sepa antes de
/// tropezar con la denegación.
pub fn render_indice_de_capas(conjunto: &Conjunto) -> String {
    if conjunto.capas.is_empty() {
        return String::new();
    }
    // El registro ya las lista por nombre; se vuelve a ordenar aquí para que el índice no dependa
    // de quién construyó el conjunto (el orden es parte de lo que se compara byte a byte).
    let mut capas: Vec<&Capa> = conjunto.capas.iter().collect();
    capas.sort_by(|a, b| a.nombre.cmp(&b.nombre));
    let mut lineas = vec![
        TITULO.to_string(),
        String::new(),
        "Reglas por tema que NO están cargadas. Antes de trabajar en uno, pide su capa por el nombre con la llamada indicada.".to_string(),
        String::new(),
    ];
    for capa in capas {
        lineas.push(linea_de_capa(conjunto, capa));
    }
    lineas.push(String::new());
    lineas.join("\n")
}

/// La línea de una capa: nombre, entradas, cuándo cargarla, llamada y, si lo tiene, el freno.
fn linea_de_capa(conjunto: &Conjunto, capa: &Capa) -> String {
    let n = conjunto
        .entradas
        .iter()
        .filter(|e| e.capa.as_ref() == Some(&capa.nombre))
        .count();
    let nombre = capa.nombre.como_texto();
    let entradas = if n == 1 {
        "1 entrada".to_string()
    } else {
        format!("{n} entradas")
    };
    let mut linea = format!(
        "- **{nombre}** ({entradas}): {} Cárgala con `get_preferences(capa: \"{nombre}\")`.",
        como_frase(capa.cuando.como_texto())
    );
    let patrones = capa.ficheros.como_lista();
    if !patrones.is_empty() {
        let lista: Vec<String> = patrones
            .iter()
            .map(|p| format!("`{}`", p.como_texto()))
            .collect();
        linea.push_str(&format!(
            " Tiene freno: escribir un fichero que case con {} sin haberla cargado se deniega.",
            lista.join(", ")
        ));
    }
    linea
}
