//! Prompts MCP servidos desde los `SKILL.md` de producto (porte de `src/prompts.js`).
//!
//! UNA FUENTE, DOS PUERTAS: el protocolo se escribe en `.claude/skills/<nombre>/SKILL.md` del
//! repositorio (lo descubre Claude Code en un clon) y este módulo lo sirve además como prompt MCP
//! a cualquier cliente. No hay copia ni lectura de disco en ejecución: el ejecutable lleva
//! incrustados esos mismos ficheros al compilar ([`crate::recursos::skills`]), así que una
//! instalación sin repositorio sirve exactamente lo mismo; editar un skill exige recompilar (como
//! los demás datos de producto). El servidor no ejecuta el protocolo, solo entrega el texto
//! (cero-LLM, cero-red).
//!
//! Puerta pública: [`listar`], [`obtener`].

use super::mensaje::objeto;
use crate::compat_js::{es_espacio_js, recortar_js};
use crate::json::Valor;
use crate::recursos;

/// Un skill descubierto.
struct Skill {
    nombre: String,
    descripcion: String,
    crudo: String,
}

/// Frontmatter mínimo (`name`/`description`) y cuerpo de un `SKILL.md`.
///
/// Se reproduce a propósito la tolerancia del analizador de Node (una expresión regular
/// perezosa), rarezas incluidas: el cierre es la primera línea que EMPIEZA por `---` aunque
/// lleve más guiones detrás, y una línea del bloque que no sea `clave: valor` se salta.
/// No se mete gramática YAML por dos campos planos.
fn analizar(crudo: &str) -> (Vec<(String, String)>, String) {
    let mut meta: Vec<(String, String)> = Vec::new();
    let sin_frontmatter = || (Vec::new(), recortar_js(crudo).to_string());
    let Some(interior) = crudo
        .strip_prefix("---\r\n")
        .or_else(|| crudo.strip_prefix("---\n"))
    else {
        return sin_frontmatter();
    };
    // `\r?\n---` perezoso: la primera aparición de salto de línea seguido de tres guiones.
    let Some(pos) = interior.find("\n---") else {
        return sin_frontmatter();
    };
    let bloque = interior[..pos]
        .strip_suffix('\r')
        .unwrap_or(&interior[..pos]);
    let tras = &interior[pos + 4..];
    // El cierre consume además un `\r?\n?` opcional.
    let cuerpo = tras
        .strip_prefix("\r\n")
        .or_else(|| tras.strip_prefix('\n'))
        .unwrap_or(tras);
    for linea in bloque.split('\n') {
        let linea = linea.strip_suffix('\r').unwrap_or(linea);
        if let Some((clave, valor)) = clave_valor(linea) {
            // Una clave repetida pisa a la anterior (asignación a un objeto).
            meta.retain(|(k, _)| *k != clave);
            meta.push((clave, valor));
        }
    }
    (meta, recortar_js(cuerpo).to_string())
}

/// `^(\w[\w-]*):\s*(.*)$` con el valor recortado y sin comillas envolventes iguales.
fn clave_valor(linea: &str) -> Option<(String, String)> {
    let dos_puntos = linea.find(':')?;
    let clave = &linea[..dos_puntos];
    let mut chars = clave.chars();
    let es_palabra = |c: char| c.is_ascii_alphanumeric() || c == '_';
    if !es_palabra(chars.next()?) || !chars.all(|c| es_palabra(c) || c == '-') {
        return None;
    }
    let valor = linea[dos_puntos + 1..].trim_start_matches(es_espacio_js);
    // `.` no casa con los terminadores de línea: una línea que los contenga no encaja.
    if valor.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
        return None;
    }
    let valor = recortar_js(valor);
    // Como `startsWith(q) && endsWith(q)` + `slice(1, -1)`: una comilla suelta (que cumple
    // ambas) deja el valor vacío.
    let desenvuelto = if ['"', '\'']
        .iter()
        .any(|q| valor.starts_with(*q) && valor.ends_with(*q))
    {
        valor.get(1..valor.len().saturating_sub(1)).unwrap_or("")
    } else {
        valor
    };
    Some((clave.to_string(), desenvuelto.to_string()))
}

/// Valor de una clave del frontmatter; vacío cuenta como ausente (`meta.x || alternativa`).
fn buscar<'a>(meta: &'a [(String, String)], clave: &str) -> Option<&'a str> {
    meta.iter()
        .find(|(k, _)| k == clave)
        .map(|(_, v)| v.as_str())
        .filter(|v| !v.is_empty())
}

/// Skills de las fuentes dadas (carpeta, contenido). Un skill sin `name` hereda el de su carpeta.
/// Separada de [`descubrir`] para probar la regla con fuentes de juguete.
fn de_fuentes<S: AsRef<str>>(fuentes: &[(&str, S)]) -> Vec<Skill> {
    fuentes
        .iter()
        .map(|(carpeta, crudo)| {
            let crudo = crudo.as_ref();
            let (meta, _) = analizar(crudo);
            Skill {
                nombre: buscar(&meta, "name")
                    .map_or_else(|| (*carpeta).to_string(), str::to_string),
                descripcion: buscar(&meta, "description").unwrap_or_default().to_string(),
                crudo: crudo.to_string(),
            }
        })
        .collect()
}

/// Los skills de producto incrustados en el ejecutable.
fn descubrir() -> Vec<Skill> {
    de_fuentes(recursos::skills())
}

/// Lo que cada protocolo hace con `tema`, el argumento opcional común a todos los prompts.
struct Tema {
    /// Qué se escribe en él, para quien lo rellena.
    descripcion: &'static str,
    /// Cómo se presenta al final del texto.
    rotulo: &'static str,
    /// Por dónde se empieza cuando viene dado.
    arranque: &'static str,
}

/// El `tema` del prompt `nombre`.
fn tema_de(nombre: &str) -> Tema {
    match nombre {
        "engram-limpia" => Tema {
            descripcion: "Qué limpiar: este proyecto, todos o preferencias (opcional: si falta, el protocolo lo pregunta en el Paso 1)",
            rotulo: "ALCANCE PEDIDO",
            arranque: "No vuelvas a preguntar el alcance: empieza por el Paso 1 con este.",
        },
        _ => Tema {
            descripcion: "Tema o pregunta a investigar (opcional: si falta, el protocolo lo pide en el Paso 1)",
            rotulo: "TEMA DE ESTA RONDA",
            arranque: "Arranca por el Paso 0 (pre-vuelo recall) sobre este tema.",
        },
    }
}

/// Argumentos que anuncia el prompt `nombre`: `tema`, opcional.
fn argumentos_anunciados(nombre: &str) -> Valor {
    Valor::Lista(vec![objeto([
        ("name", Valor::Texto("tema".to_string())),
        (
            "description",
            Valor::Texto(tema_de(nombre).descripcion.to_string()),
        ),
        ("required", Valor::Booleano(false)),
    ])])
}

/// Resultado de `prompts/list`.
pub fn listar() -> Valor {
    let prompts = descubrir()
        .into_iter()
        .map(|s| {
            let argumentos = argumentos_anunciados(&s.nombre);
            objeto([
                ("name", Valor::Texto(s.nombre)),
                ("description", Valor::Texto(s.descripcion)),
                ("arguments", argumentos),
            ])
        })
        .collect();
    objeto([("prompts", Valor::Lista(prompts))])
}

/// Resultado de `prompts/get`. Error: el mensaje del caso «prompt desconocido» (el SDK lo
/// devuelve como `-32603` con exactamente ese texto).
///
/// `tema` (opcional y no vacío tras recortar) se añade al final, con el rótulo y el arranque de cada
/// protocolo.
///
/// # Errors
///
/// El mensaje de «prompt desconocido» si `nombre` no es uno de los prompts publicados.
pub fn obtener(nombre: &str, tema: Option<&str>) -> Result<Valor, String> {
    let Some(skill) = descubrir().into_iter().find(|s| s.nombre == nombre) else {
        return Err(format!("Prompt desconocido: {nombre}"));
    };
    let (_, mut texto) = analizar(&skill.crudo);
    if let Some(t) = tema.map(recortar_js).filter(|t| !t.is_empty()) {
        let Tema {
            rotulo, arranque, ..
        } = tema_de(nombre);
        texto.push_str(&format!("\n\n---\n\n**{rotulo}**: {t}\n{arranque}"));
    }
    Ok(objeto([
        ("description", Valor::Texto(skill.descripcion)),
        (
            "messages",
            Valor::Lista(vec![objeto([
                ("role", Valor::Texto("user".to_string())),
                (
                    "content",
                    objeto([
                        ("type", Valor::Texto("text".to_string())),
                        ("text", Valor::Texto(texto)),
                    ]),
                ),
            ])]),
        ),
    ]))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn analiza_frontmatter_y_cuerpo() {
        let (meta, cuerpo) =
            analizar("---\nname: demo\ndescription: \"Hace cosas\"\n---\n\n# Título\n\ncuerpo\n");
        assert_eq!(buscar(&meta, "name"), Some("demo"));
        assert_eq!(buscar(&meta, "description"), Some("Hace cosas"));
        assert_eq!(cuerpo, "# Título\n\ncuerpo");
    }

    #[test]
    fn sin_frontmatter_todo_es_cuerpo() {
        let (meta, cuerpo) = analizar("  hola\n");
        assert!(meta.is_empty());
        assert_eq!(cuerpo, "hola");
    }

    #[test]
    fn lineas_raras_se_saltan_y_la_ultima_clave_gana() {
        let (meta, _) = analizar("---\nname: uno\nsin clave valor\nname: dos\n---\nx");
        assert_eq!(buscar(&meta, "name"), Some("dos"));
    }

    #[test]
    fn crlf_en_frontmatter() {
        let (meta, cuerpo) = analizar("---\r\nname: a\r\n---\r\ncuerpo\r\n");
        assert_eq!(buscar(&meta, "name"), Some("a"));
        assert_eq!(cuerpo, "cuerpo");
    }

    /// Lista y obtiene con tema desde fuentes de juguete.
    #[test]
    fn lista_y_obtiene_con_tema() {
        let skills = de_fuentes(&[("demo", "---\nname: demo\ndescription: d\n---\nCUERPO")]);
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].descripcion, "d");
        // `obtener` sobre lo incrustado: el tema se añade al final del protocolo.
        let r = obtener("SLE-minar", Some("  mi tema ")).unwrap();
        let texto = texto_del_mensaje(&r);
        assert!(texto.ends_with(
            "\n\n---\n\n**TEMA DE ESTA RONDA**: mi tema\nArranca por el Paso 0 (pre-vuelo recall) sobre este tema."
        ));
        assert_eq!(
            obtener("no-existe", None).unwrap_err(),
            "Prompt desconocido: no-existe"
        );
    }

    /// Un skill sin `name` hereda el de su carpeta.
    #[test]
    fn un_skill_sin_name_hereda_el_de_su_carpeta() {
        let skills = de_fuentes(&[("sin-name", "Solo cuerpo.\n")]);
        assert_eq!(skills[0].nombre, "sin-name");
    }

    fn texto_del_mensaje(r: &Valor) -> &str {
        r.campo("messages")
            .and_then(Valor::como_lista)
            .and_then(|m| m[0].campo("content"))
            .and_then(|c| c.campo("text"))
            .and_then(Valor::como_texto)
            .unwrap()
    }

    /// El skill REAL del repositorio, incrustado, se sirve íntegro y sin su frontmatter, y la lista
    /// lo anuncia sin necesitar ninguna carpeta en disco.
    #[test]
    fn sirve_el_skill_real_incrustado() {
        let lista = listar();
        let nombres: Vec<&str> = lista
            .campo("prompts")
            .and_then(Valor::como_lista)
            .unwrap()
            .iter()
            .filter_map(|p| p.campo("name").and_then(Valor::como_texto))
            .collect();
        assert_eq!(nombres, vec!["SLE-minar", "engram-limpia"]);
        let r = obtener("SLE-minar", None).unwrap();
        let texto = texto_del_mensaje(&r);
        assert!(!texto.starts_with("---"));
        assert!(texto.contains("## 2. Invariantes"));
        assert!(texto.contains("La cuadrilla"));
    }

    /// La limpia se sirve a cualquier cliente con su propio argumento: ni el rótulo ni el arranque
    /// son los de minar, que mandarían a investigar en la web.
    #[test]
    fn la_limpia_se_sirve_con_su_alcance() {
        let lista = crate::json::escribir(&listar()).unwrap();
        assert!(lista.contains("Qué limpiar"), "{lista}");
        let sin_tema = obtener("engram-limpia", None).unwrap();
        let protocolo = texto_del_mensaje(&sin_tema);
        assert!(protocolo.starts_with("# /engram-limpia"), "{protocolo}");
        let con_tema = obtener("engram-limpia", Some(" todos ")).unwrap();
        assert_eq!(
            texto_del_mensaje(&con_tema),
            format!("{protocolo}\n\n---\n\n**ALCANCE PEDIDO**: todos\nNo vuelvas a preguntar el alcance: empieza por el Paso 1 con este.")
        );
    }

    /// La orden solo sirve si lo que manda hacer existe: cada operación y cada parámetro que cita de
    /// `pending` está en la herramienta que anuncia el demonio.
    #[test]
    fn la_limpia_solo_cita_lo_que_pending_admite() {
        let datos = recursos::datos(recursos::Fichero::Herramientas).unwrap();
        let parametros = datos
            .campo("herramientas")
            .and_then(Valor::como_lista)
            .unwrap()
            .iter()
            .find(|h| h.campo("name").and_then(Valor::como_texto) == Some("pending"))
            .and_then(|h| h.campo("inputSchema"))
            .and_then(|e| e.campo("properties"))
            .unwrap();
        let operaciones: Vec<&str> = parametros
            .campo("op")
            .and_then(|o| o.campo("enum"))
            .and_then(Valor::como_lista)
            .unwrap()
            .iter()
            .filter_map(Valor::como_texto)
            .collect();
        let limpia = obtener("engram-limpia", None).unwrap();
        let texto = texto_del_mensaje(&limpia);
        for op in ["list", "review", "done", "cancel", "edit", "reopen"] {
            assert!(
                texto.contains(&format!("`{op}`")) || texto.contains(&format!("`pending {op}`")),
                "no cita {op}"
            );
            assert!(operaciones.contains(&op), "pending no tiene {op}");
        }
        for campo in [
            "proof",
            "after",
            "when",
            "waits_for",
            "project_scope",
            "all",
        ] {
            assert!(
                texto.contains(&format!("`{campo}`")) || texto.contains(&format!("`{campo}: ")),
                "no cita {campo}"
            );
            assert!(
                parametros.campo(campo).is_some(),
                "pending no tiene {campo}"
            );
        }
        for (campo, tope) in [("action", 150), ("detail", 500), ("proof", 300)] {
            let descripcion = parametros
                .campo(campo)
                .and_then(|c| c.campo("description"))
                .and_then(Valor::como_texto)
                .unwrap();
            assert!(descripcion.contains(&format!("≤{tope} ")), "{descripcion}");
            let cita = texto
                .split(&format!("`{campo}`"))
                .any(|antes| antes.ends_with(&format!("{tope} en ")))
                || texto.contains(&format!("{tope} caracteres en `{campo}`"));
            assert!(cita, "no dice que en {campo} caben {tope}");
        }
    }
}
