//! Textos que genera el instalador y fusión del bloque SLE delimitado dentro de un markdown
//! (porte de las funciones `generate*`, `upsertMiuraBlock` y `retirarBloqueSle` de
//! `bin/init-engram.js`).
//!
//! El bloque va entre marcadores (`<!-- SUGO-ENGRAM:START … -->` … `<!-- SUGO-ENGRAM:END -->`, ver
//! [`crate::bloque_semilla`]) para poder regenerarlo sin tocar el contenido que el usuario escriba
//! en el mismo fichero (`AGENTS.md`, `GEMINI.md`, `~/.claude/CLAUDE.md`).
//!
//! Diferencia deliberada con Node (anotada en `MIGRACION.md`): Node insertaba el bloque con
//! `String.replace(regex, texto)`, donde `$&`, `` $` ``, `$'` o `$1` del texto se interpretan como
//! patrones de sustitución. Hoy el cuerpo no contiene ningún `$`, pero un `$&` futuro en el genoma
//! o en las reglas corrompería el fichero del usuario en silencio. Aquí el bloque se inserta
//! LITERALMENTE.
//!
//! Puerta pública: [`BASENAME_ESPEJO`], [`tiene_bloque_sle`], [`upsert_bloque`],
//! [`retirar_bloque`], [`es_claude_md_generado`], [`generar_claude_md`], [`generar_agents_md`], [`bloque_claude_global`].

use super::error::ErrorInstalador;
use crate::adn::compositor::{render_bloque, Seleccion};
use crate::adn::Adn;
use crate::bloque_semilla::{marcadores, rango_bloque, tiene_bloque_semilla};
use crate::compat_js::{es_espacio_js, recortar_js};
use crate::error::ErrorRecursos;
use crate::recursos;
use std::path::Path;

/// Nombre del fichero del espejo de preferencias en `~/.claude/` (su dueño es [`crate::rutas`]).
pub use crate::rutas::BASENAME_ESPEJO;

/// Marcadores del bloque generado con el nombre VIEJO del producto (rebrand): se reconocen para
/// reemplazarlos o retirarlos sin dejar un bloque huérfano.
const LEGADO_INICIO: &str = "<!-- MIURA-RECALL:START";
const LEGADO_FIN: &str = "<!-- MIURA-RECALL:END -->";

/// Topics por defecto cuando el usuario no aporta ninguno.
const TOPICS_POR_DEFECTO: &str = "arquitectura, debugging, refactor";

/// Lista de topics normalizada: separa por comas, recorta y descarta vacíos.
fn lista_de_topics(topics: &str) -> String {
    let base = if topics.is_empty() {
        TOPICS_POR_DEFECTO
    } else {
        topics
    };
    base.split(',')
        .map(recortar_js)
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

/// ¿Contiene el texto un bloque SLE, con el marcador actual o con el viejo?
pub fn tiene_bloque_sle(texto: &str) -> bool {
    tiene_bloque_semilla(texto) || rango_bloque(texto, LEGADO_INICIO, LEGADO_FIN).is_some()
}

/// `texto.replace(/\s*$/, '')`: quita los espacios finales (con la definición de JavaScript).
fn sin_espacios_finales(texto: &str) -> &str {
    texto.trim_end_matches(es_espacio_js)
}

/// Inserta o actualiza el bloque SLE dentro de un markdown, conservando el resto.
///
/// Idempotente: con marcadores presentes reemplaza SOLO su interior (la primera aparición, con
/// CUALQUIER variante del comentario tras `:START`); un bloque con el marcador viejo se reemplaza
/// en sitio; si no hay ninguno se anexa al final. Evita pisar el `AGENTS.md` propio del proyecto
/// (la tesis no destructiva del instalador).
///
/// # Errors
///
/// [`ErrorRecursos`] si no se pueden leer los marcadores del bloque desde los recursos incrustados.
pub fn upsert_bloque(existente: &str, cuerpo: &str) -> Result<String, ErrorRecursos> {
    let m = marcadores()?;
    let envuelto = format!("{}\n{cuerpo}\n{}", m.apertura, m.cierre);
    for (ini, fin) in [
        (m.prefijo_apertura.as_str(), m.cierre.as_str()),
        (LEGADO_INICIO, LEGADO_FIN),
    ] {
        if let Some((i, f)) = rango_bloque(existente, ini, fin) {
            return Ok(format!("{}{envuelto}{}", &existente[..i], &existente[f..]));
        }
    }
    let cabeza = if recortar_js(existente).is_empty() {
        String::new()
    } else {
        format!("{}\n\n", sin_espacios_finales(existente))
    };
    Ok(format!("{cabeza}{envuelto}\n"))
}

/// Quita las líneas en blanco iniciales (`/^(?:[ \t]*\r?\n)+/`).
fn sin_lineas_en_blanco_iniciales(texto: &str) -> &str {
    let mut resto = texto;
    loop {
        let sin_sangria = resto.trim_start_matches([' ', '\t']);
        match sin_sangria
            .strip_prefix("\r\n")
            .or_else(|| sin_sangria.strip_prefix('\n'))
        {
            Some(r) => resto = r,
            None => return resto,
        }
    }
}

/// Retira el bloque SLE (y su variante vieja) de un markdown, conservando el resto: es el INVERSO
/// de [`upsert_bloque`]. Solo se recortan las líneas en blanco que separaban el bloque del
/// contenido del usuario (las que añadió el upsert), nunca la sangría de su texto. Un fichero que
/// solo tenía el bloque queda en `""` y el llamante decide borrarlo. También retira los bloques
/// repetidos que dejó una versión vieja del instalador.
///
/// # Errors
///
/// [`ErrorRecursos`] si no se pueden leer los marcadores del bloque desde los recursos incrustados.
pub fn retirar_bloque(existente: &str) -> Result<String, ErrorRecursos> {
    let m = marcadores()?;
    let mut texto = existente.to_string();
    for (ini, fin) in [
        (m.prefijo_apertura.as_str(), m.cierre.as_str()),
        (LEGADO_INICIO, LEGADO_FIN),
    ] {
        while let Some((i, f)) = rango_bloque(&texto, ini, fin) {
            let antes = texto[..i].trim_end_matches(es_espacio_js);
            let despues = sin_lineas_en_blanco_iniciales(&texto[f..]);
            texto = if antes.is_empty() {
                despues.to_string()
            } else if recortar_js(despues).is_empty() {
                format!("{antes}\n")
            } else {
                format!("{antes}\n\n{despues}")
            };
        }
    }
    Ok(texto)
}

/// Genera el `CLAUDE.md` del workspace. Para clientes PUSH (`puede_empujar`) es mínimo: la
/// inyección la hace el hook, así que solo recuerda los topics y el `mark_useful`. Para PULL
/// incluye los «behavioral hooks» que invocan `recall()` a mano.
pub fn generar_claude_md(puede_empujar: bool, topics: &str) -> String {
    let t = lista_de_topics(topics);
    if puede_empujar {
        return format!(
            r#"# Configuración operativa: SUGO Engram (generado)

SUGO Engram te entrega el arranque SIN tool calls: los REFLEJOS entran por hook
(`SessionStart`) y tus PREFERENCIAS por el espejo que importa `~/.claude/CLAUDE.md`
(`engram-preferences.md`, regenerado solo). La REFERENCIA del genoma es bajo
demanda (`get_adn(kind:'reference')`). El corpus de memorias NO se auto-inyecta:
es PULL on-demand. Invoca `recall(query="...")` tú mismo cuando necesites contexto
histórico (ambigüedad, decisión no trivial, o un patrón visto antes).

## 🧠 Topics frecuentes del proyecto

Úsalos como pistas si haces un recall() explícito de algo concreto:

```
{t}
```

## 📌 Termómetro de utilidad (importante)

Al cerrar turno, marca qué Sparks te sirvieron de verdad:

```
mark_useful({{ marks: [{{ memory_id: <id>, value: 1.0 }}] }})
```

Sin ese feedback no se puede medir si el grafo aporta. (El hook de cierre te lo recuerda.)
"#
        );
    }
    format!(
        r#"# Configuración operativa: SUGO Engram (generado · estrategia PULL)

Tu cliente no inyecta contexto automáticamente, así que invoca recall() tú mismo.

## 🧬 Al PRIMER mensaje de la sesión

```
recall(query="ADN del sistema, preferencias del usuario, settings core")
recall(query="{t}")
```

## 🧠 Reflejo de duda

Ante ambigüedad, error recurrente o decisión arquitectónica:

```
recall(query="[tema de la duda]")
```

Si hay resultados fuertes (sim > 0.78), síguelos; si no, investiga.

## 📌 Topics frecuentes del proyecto

```
{t}
```
"#
    )
}

/// Marca que ocupa el lugar de los topics al generar una plantilla para compararla.
const MARCA_TOPICS: &str = "@@TOPICS@@";

/// ¿Es `texto` EXACTAMENTE un `CLAUDE.md` de workspace como lo genera el instalador, con unos
/// topics cualesquiera? Es la marca con la que la desinstalación reconoce un fichero que el
/// instalador reescribe ENTERO (sin marcadores): se regenera cada plantilla con una marca en el
/// sitio de los topics y se comprueba que el texto encaja con las partes fijas y con los mismos
/// topics en todos los sitios donde aparecen. Un fichero que el usuario ha tocado, aunque sea una
/// coma, no encaja: no se puede atribuir y no se borra.
pub fn es_claude_md_generado(texto: &str) -> bool {
    [true, false].into_iter().any(|push| {
        let plantilla = generar_claude_md(push, MARCA_TOPICS);
        let mut partes = plantilla.split(MARCA_TOPICS);
        let Some(primera) = partes.next() else {
            return false;
        };
        let Some(mut resto) = texto.strip_prefix(primera) else {
            return false;
        };
        let mut topics: Option<&str> = None;
        for parte in partes {
            let t = match topics {
                Some(t) => t,
                None => match resto.find(parte) {
                    Some(i) => {
                        let t = &resto[..i];
                        topics = Some(t);
                        t
                    }
                    None => return false,
                },
            };
            let Some(r) = resto.strip_prefix(t).and_then(|r| r.strip_prefix(parte)) else {
                return false;
            };
            resto = r;
        }
        resto.is_empty()
    })
}

/// Arranque común de la primera línea de toda plantilla de `CLAUDE.md` que haya generado un
/// instalador, de ahora o de versiones anteriores («SUGO Engram», «Miura Recall»).
const CABECERA_GENERADA: &str = "# Configuración operativa: ";

/// ¿Es `texto` un `CLAUDE.md` que escribió un instalador nuestro, aunque de otra plantilla o con
/// retoques? Es más amplio que [`es_claude_md_generado`] a propósito: ese pregunta «¿puedo borrar
/// ESTE fichero sin perder nada?» y exige la plantilla exacta; este pregunta «¿lo escribimos
/// nosotros alguna vez?» y le basta la cabecera. Lo usa la desinstalación para no confundir con el
/// original del usuario una copia `.bak-*` de una plantilla antigua o de una generada y editada:
/// restaurarla dejaría al usuario con nuestro fichero en vez del suyo.
pub fn es_claude_md_de_engram(texto: &str) -> bool {
    es_claude_md_generado(texto) || {
        let primera = texto
            .trim_start_matches('\u{feff}')
            .lines()
            .next()
            .unwrap_or("");
        primera.starts_with(CABECERA_GENERADA) && primera.contains("generado")
    }
}

/// Cuerpo del bloque de `AGENTS.md` y `GEMINI.md`: el carril PULL agnóstico.
///
/// Fuente ÚNICA = `docs/universal-agent-rules.md`, incrustada en el ejecutable
/// ([`recursos::reglas_del_agente`], D-603): así una instalación sin repositorio (por paquete,
/// que excluye `docs/`) lleva las reglas completas y no la versión condensada del `CLAUDE.md`
/// a la que Node degradaba. Los REFLEJOS se vuelcan desde el genoma
/// (`recursos/adn.json`), no se escriben a mano: así el carril PULL lleva el MISMO bloque que el
/// hook PUSH inyecta en Claude Code, sin deriva. El arranque (token «🧠 Arrancado y listo») viaja
/// dentro de los reflejos.
///
/// # Errors
///
/// [`ErrorInstalador`] si falta el genoma o el recurso incrustado de las reglas, o no se pueden
/// componer los reflejos.
pub fn generar_agents_md(raiz: &str, topics: &str) -> Result<String, ErrorInstalador> {
    let t = lista_de_topics(topics);
    let base = recortar_js(recursos::reglas_del_agente()).to_string();
    let adn = Adn::de_raiz(Path::new(raiz))?;
    let reflejos = render_bloque(&adn, Seleccion::Reflejos);
    Ok(format!(
        "{base}\n\n{}\n\n---\n\n## Topics frecuentes de ESTE proyecto\n\nUsa estas pistas al construir las queries de `recall`:\n\n```\n{t}\n```\n",
        recortar_js(&reflejos)
    ))
}

/// Cuerpo del bloque SLE del `~/.claude/CLAUDE.md` GLOBAL: la línea `@~/.claude/<espejo>` hace que
/// el cliente cargue el espejo de preferencias de forma nativa al arrancar CUALQUIER proyecto, sin
/// llamadas a herramientas ni el tope de tamaño de los hooks. El `@import` debe ir en columna 0 y
/// FUERA de bloques de código (el analizador del cliente los omite).
pub fn bloque_claude_global() -> String {
    [
        "## 🎯 Preferencias del usuario (SUGO Engram)",
        "",
        "La línea siguiente importa el espejo de preferencias que genera SUGO Engram",
        "(fuente de verdad: el corpus; el fichero se regenera solo — no lo edites a mano).",
        "Así tus preferencias entran al contexto en el arranque de cualquier proyecto,",
        "sin tool calls y sin el cap de tamaño de los hooks.",
        "",
        &format!("@~/.claude/{BASENAME_ESPEJO}"),
    ]
    .join("\n")
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn cuerpo(t: &str) -> String {
        t.to_string()
    }

    #[test]
    fn upsert_vector_12_13() {
        let r = upsert_bloque("", "X").unwrap();
        assert_eq!(
            r,
            "<!-- SUGO-ENGRAM:START · generado por init-engram, no edites dentro de este bloque -->\nX\n<!-- SUGO-ENGRAM:END -->\n"
        );
    }

    #[test]
    fn upsert_y_retirar_son_inversos() {
        // Vector 20 de la especificación.
        let propio = "# Antes\n\nmi texto\n";
        let con = upsert_bloque(propio, &cuerpo("B")).unwrap();
        assert!(tiene_bloque_sle(&con));
        assert_eq!(retirar_bloque(&con).unwrap(), propio);
        assert_eq!(
            retirar_bloque(&upsert_bloque("", "B").unwrap()).unwrap(),
            ""
        );
        let medio = format!(
            "# Antes\n\n{}\n\n    después, con sangría\n",
            upsert_bloque("", "B").unwrap().trim_end()
        );
        assert_eq!(
            retirar_bloque(&medio).unwrap(),
            "# Antes\n\n    después, con sangría\n"
        );
        let variante =
            "<!-- SUGO-ENGRAM:START · generado/parcheado para Antigravity -->\nx\n<!-- SUGO-ENGRAM:END -->\n";
        assert_eq!(retirar_bloque(variante).unwrap(), "");
        let legado = "propio\n\n<!-- MIURA-RECALL:START -->\nviejo\n<!-- MIURA-RECALL:END -->\n";
        assert_eq!(retirar_bloque(legado).unwrap(), "propio\n");
        let sin_cierre = "a\n<!-- SUGO-ENGRAM:START -->\nb";
        assert_eq!(retirar_bloque(sin_cierre).unwrap(), sin_cierre);
    }

    #[test]
    fn un_inicio_huerfano_no_arrastra_texto_del_usuario() {
        // El usuario borró el cierre y escribió debajo: la 1.ª pasada anexa un bloque y la 2.ª
        // no puede tragarse lo que hay entre el inicio huérfano y el bloque anexado.
        let huerfano = "<!-- SUGO-ENGRAM:START -->
texto del usuario
";
        let uno = upsert_bloque(huerfano, "uno").unwrap();
        let dos = upsert_bloque(&uno, "dos").unwrap();
        assert!(dos.contains("texto del usuario"), "{dos}");
        assert!(
            dos.contains(
                "
dos
"
            ) && !dos.contains(
                "
uno
"
            ),
            "{dos}"
        );
        // Retirar tampoco toca el huérfano ni lo que le sigue.
        let sin = retirar_bloque(&dos).unwrap();
        assert_eq!(
            sin,
            huerfano.trim_end().to_string()
                + "
"
        );
    }

    #[test]
    fn el_bloque_se_inserta_literalmente() {
        // R-18: `$&` y `$'` no son patrones de sustitución.
        let r = upsert_bloque("hola\n", "coste $& y $' y $1").unwrap();
        assert!(r.contains("coste $& y $' y $1"));
        let again = upsert_bloque(&r, "otro $&").unwrap();
        assert!(again.contains("otro $&") && !again.contains("coste"));
    }

    #[test]
    fn reemplaza_el_bloque_viejo_en_sitio() {
        let con_legado =
            "uno\n<!-- MIURA-RECALL:START -->\nviejo\n<!-- MIURA-RECALL:END -->\ndos\n";
        let r = upsert_bloque(con_legado, "nuevo").unwrap();
        assert!(r.starts_with("uno\n<!-- SUGO-ENGRAM:START") && r.ends_with("-->\ndos\n"));
        assert!(!r.contains("MIURA"));
    }

    #[test]
    fn claude_md_tiene_la_forma_esperada() {
        let push = generar_claude_md(true, "");
        assert!(push.starts_with("# Configuración operativa: SUGO Engram (generado)\n"));
        assert!(push.contains("```\narquitectura, debugging, refactor\n```"));
        assert!(push.contains("mark_useful({ marks: [{ memory_id: <id>, value: 1.0 }] })"));
        assert!(push.ends_with("(El hook de cierre te lo recuerda.)\n"));
        let pull = generar_claude_md(false, " a , ,b ");
        assert!(pull.contains("recall(query=\"a, b\")"));
        assert!(pull.ends_with("```\na, b\n```\n"));
    }

    #[test]
    fn las_plantillas_conservan_su_huella() {
        // Huellas de la especificación (§5.1): ni un carácter de las plantillas ha cambiado.
        let huella = |t: &str| crate::cifra::hex_codificar(&crate::cifra::sha256(t.as_bytes()));
        assert_eq!(
            huella(&generar_claude_md(true, "")),
            "7e152d080aae18f9f8869746c4668c7e57b03581cd9f9508aac2e3fed60e7b66"
        );
        assert_eq!(
            huella(&generar_claude_md(false, "")),
            "04417ec46f1647c8ec69dd5d521d3f6f9c064af1e7564e5547e44b86d646bf71"
        );
    }

    #[test]
    fn el_claude_md_generado_se_reconoce_con_cualquier_topic_y_solo_si_no_se_ha_tocado() {
        for push in [true, false] {
            for topics in ["", "a, b", "arquitectura refactor"] {
                let g = generar_claude_md(push, topics);
                assert!(es_claude_md_generado(&g), "push={push} topics={topics:?}");
                // Una coma de más, el final recortado o un añadido del usuario: ya no es nuestro.
                assert!(!es_claude_md_generado(&g.replace("recall", "recal")));
                assert!(!es_claude_md_generado(g.trim_end()));
                assert!(!es_claude_md_generado(&format!(
                    "{g}
mi nota
"
                )));
            }
        }
        // Topics distintos en los dos sitios de la plantilla PULL: lo ha editado alguien.
        let pull = generar_claude_md(false, "uno");
        let medio = pull.replacen("recall(query=\"uno\")", "recall(query=\"otro\")", 1);
        assert!(!es_claude_md_generado(&medio));
        assert!(!es_claude_md_generado(""));
        assert!(!es_claude_md_generado(
            "# Mi CLAUDE.md
"
        ));
    }

    #[test]
    fn bloque_global_importa_el_espejo() {
        let b = bloque_claude_global();
        assert!(b.ends_with("\n\n@~/.claude/engram-preferences.md"));
        assert_eq!(b.lines().count(), 8);
    }
}
