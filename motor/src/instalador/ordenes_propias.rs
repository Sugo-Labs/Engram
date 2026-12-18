//! Órdenes de hook y de servidor MCP que se cablean en los clientes, y su reconocimiento
//! (porte de `src/hooks-cableado.js`).
//!
//! FUENTE ÚNICA de tres cosas:
//! 1. la tabla «guion viejo de Node → orden del ejecutable» ([`ORDENES_RUST`]);
//! 2. cómo se escribe la orden de un hook en cada cliente ([`orden_de_script`]) y la entrada del
//!    servidor MCP ([`servidor_mcp`]);
//! 3. cómo se RECONOCE una orden como nuestra, en forma vieja (`node …/bin/hook-x.js`,
//!    `node …/src/server.js`) y nueva (`…/bin/engram[.exe] hook x`, `… mcp`):
//!    [`reconocer_hook_propio`] y [`reconocer_servidor_mcp`].
//!
//! Por qué un solo reconocedor: el instalador lo usa para retirar y sustituir órdenes propias; con
//! dos copias, una forma reconocida en una y no en la otra dejaría órdenes viejas apuntando a
//! guiones que ya no existen o duplicaría hooks al reinstalar. Se reconoce por SUFIJO estable
//! (`bin/hook-*.js`, `bin/engram… hook <x>`) y no por la carpeta de instalación: el usuario la elige
//! libremente y depender de ella rompía la auto-limpieza tras mover o renombrar el repositorio.
//!
//! Todos los hooks que el instalador cablea están en la tabla: no hay ya un segundo camino que
//! componga `node <guion>` a mano. La rama de [`orden_de_script`] para un guion AJENO a la tabla
//! solo existe para no inventar una orden de ejecutable que no existe; ningún llamador del
//! instalador la usa hoy (lo fija `los_eventos_gestionados_son_los_del_cableado_con_toque`, de hooks_claude).
//!
//! Puerta pública: [`ORDENES_RUST`], [`GUION_OIDO`], [`CLAVE_SERVIDOR_MCP`], [`GUION_LINEA_ESTADO`],
//! [`orden_de_script`], [`nombre_de_orden`], [`reconocer_hook_propio`], [`es_orden_pendiente`], [`servidor_mcp`],
//! [`reconocer_servidor_mcp`], [`es_orden_de_la_instalacion`], [`menciona_la_instalacion`],
//! [`raices_node_en_texto`],
//! [`HookPropio`], [`Forma`].

use super::entorno::nombre_ejecutable;
use super::estilo_ruta::{norm_path, unir};
use crate::compat_js::{a_minusculas, colapsar_espacios_js};
use crate::json::Valor;
use crate::regex::Regex;
use crate::tuberia::Plataforma;
use std::sync::OnceLock;

/// Guion del oído de la 4.x (`bin/hook-oido.js`): además de su fila en [`ORDENES_RUST`], lo usa el
/// relevo para reconocer los procesos de escucha de una instalación de Node por su línea de órdenes.
pub const GUION_OIDO: &str = "hook-oido.js";

/// Guion viejo de Node → argumentos que recibe el ejecutable. Un hook entra aquí cuando su cáscara
/// de Rust tiene paridad demostrada contra el guion real (`engram/tests/paridad_*.rs`);
/// `session-start`, `vscode` y los tres de Antigravity se demuestran en `paridad_antigravity.rs`.
/// `server.js` no es un hook sino el servidor MCP: vive en la misma tabla para que el
/// reconocedor y el migrador sean UNO solo.
pub const ORDENES_RUST: &[(&str, &[&str])] = &[
    ("hook-pretooluse.js", &["hook", "pretooluse"]),
    ("hook-posttooluse.js", &["hook", "posttooluse"]),
    (
        "hook-posttoolusefailure.js",
        &["hook", "posttoolusefailure"],
    ),
    ("hook-stop.js", &["hook", "stop"]),
    ("hook-subagent-stop.js", &["hook", "subagent-stop"]),
    ("hook-precompact.js", &["hook", "precompact"]),
    ("hook-session-end.js", &["hook", "session-end"]),
    ("hook-antigravity-tool.js", &["hook", "antigravity-tool"]),
    (GUION_OIDO, &["hook", "oido"]),
    ("hook-stopfailure.js", &["hook", "stopfailure"]),
    ("hook-user-prompt.js", &["hook", "user-prompt"]),
    ("hook-subagent-start.js", &["hook", "subagent-start"]),
    ("hook-postmodelswitch.js", &["hook", "postmodelswitch"]),
    ("hook-session-start.js", &["hook", "session-start"]),
    ("hook-vscode.js", &["hook", "vscode"]),
    (
        "hook-antigravity-session.js",
        &["hook", "antigravity-session"],
    ),
    ("hook-antigravity-pre.js", &["hook", "antigravity-pre"]),
    ("hook-antigravity-stop.js", &["hook", "antigravity-stop"]),
    ("statusline-engram.js", &["statusline"]),
    ("server.js", &["mcp"]),
];

/// Clave bajo la que se registra el servidor MCP en los clientes (`mcpServers.engram`).
pub const CLAVE_SERVIDOR_MCP: &str = "engram";

/// Guion de la línea de estado (va en `statusLine`, no en `hooks`).
pub const GUION_LINEA_ESTADO: &str = "statusline-engram.js";

fn args_de(guion: &str) -> Option<&'static [&'static str]> {
    ORDENES_RUST
        .iter()
        .find(|(g, _)| *g == guion)
        .map(|(_, a)| *a)
}

/// Nombre de la orden de `engram` que atiende un guion viejo, para los textos que el instalador
/// MUESTRA (`engram hook session-start`). Dueño único de ese nombre legible: los textos no deben
/// citar el guion de Node (`hook-session-start.js`), que ya no existe en Rust. Un guion sin orden
/// propia (no está en [`ORDENES_RUST`]) se cita tal cual: es lo único que ocupa ese lugar.
pub fn nombre_de_orden(guion: &str) -> String {
    match args_de(guion) {
        Some(a) => format!("engram {}", a.join(" ")),
        None => guion.to_owned(),
    }
}

/// Escribe la orden de un hook para un cliente.
///
/// `guion` es el nombre del fichero de Node que ocupaba ese lugar (`hook-stop.js`): la clave
/// estable del instalador; la tabla decide si hoy lo atiende el ejecutable. `plano` es el estilo
/// del host de Antigravity: barras `/` y SIN comillas (su host tokeniza el comando por su cuenta y
/// pasa las comillas literales al programa); el resto de clientes admiten comillas y rutas
/// nativas. El separador lo fija la plataforma de DESTINO, no la del proceso.
pub fn orden_de_script(plataforma: Plataforma, bin_dir: &str, guion: &str, plano: bool) -> String {
    let args = args_de(guion);
    let programa = match args {
        Some(_) => unir(plataforma, &[bin_dir, nombre_ejecutable(plataforma)]),
        None => unir(plataforma, &[bin_dir, guion]),
    };
    let ruta = if plano {
        programa.replace('\\', "/")
    } else {
        programa
    };
    let entre = if plano { ruta } else { format!("\"{ruta}\"") };
    match args {
        Some(a) => format!("{entre} {}", a.join(" ")),
        None => format!("node {entre}"),
    }
}

/// Forma en que está escrita una orden propia.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Forma {
    /// Vieja: `node …/bin/hook-x.js`.
    Node,
    /// Nueva: `…/bin/engram[.exe] hook x`.
    Ejecutable,
}

/// Una orden reconocida como propia.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookPropio {
    /// Forma de la orden.
    pub forma: Forma,
    /// Guion viejo equivalente; `None` si es una orden del ejecutable con un hook que la tabla no
    /// conoce.
    pub guion: Option<String>,
}

/// Forma vieja de un hook: `…/bin/hook-<x>.js` o `…/bin/statusline-engram.js`.
fn forma_node() -> Option<&'static Regex> {
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    Regex::constante(
        &R,
        "[\\\\/]bin[\\\\/](hook-[\\w-]+\\.js|statusline-engram\\.js)",
        "i",
    )
}

/// Forma vieja del servidor MCP: `…/src/server.js`. NO se mezcla con la de los hooks a propósito:
/// `src/server.js` es un nombre genérico (podría ser el servidor de OTRO proyecto) y, usado como
/// criterio de hook, haría que el instalador retirase hooks ajenos. Solo se aplica a la entrada
/// registrada bajo [`CLAVE_SERVIDOR_MCP`], cuya identidad ya es nuestra.
fn forma_node_servidor() -> Option<&'static Regex> {
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    Regex::constante(&R, "[\\\\/]src[\\\\/]server\\.js(?=[\"'\\s]|$)", "i")
}

/// Forma nueva: `…/bin/engram[.exe]` (con o sin comillas) seguido de `hook <nombre>`,
/// `statusline` o `mcp`. Se exige el resto de la orden para no reconocer cualquier `bin/engram`
/// ajeno.
fn forma_ejecutable() -> Option<&'static Regex> {
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    Regex::constante(
        &R,
        "[\\\\/]bin[\\\\/]engram(?:\\.exe)?[\"']?\\s+(hook\\s+[\\w-]+|statusline|mcp)(?=\\s|$)",
        "i",
    )
}

/// Reconoce una orden de hook (o de `statusLine`) como propia de Engram.
///
/// `None` si no es nuestra. La orden puede venir ya unida (`command` + `args`).
pub fn reconocer_hook_propio(orden: &str) -> Option<HookPropio> {
    if let Ok(Some(c)) = forma_node()?.buscar(orden) {
        let guion = a_minusculas(c.grupo(1)?);
        return Some(HookPropio {
            forma: Forma::Node,
            guion: Some(guion),
        });
    }
    let c = forma_ejecutable()?.buscar(orden).ok()??;
    let args = colapsar_espacios_js(&a_minusculas(c.grupo(1)?));
    let guion = ORDENES_RUST
        .iter()
        .find(|(_, a)| a.join(" ") == args)
        .map(|(g, _)| (*g).to_string());
    Some(HookPropio {
        forma: Forma::Ejecutable,
        guion,
    })
}

/// ¿Es `orden` una orden propia en forma VIEJA cuyo guion ya atiende el ejecutable
/// (`esOrdenPendienteDeMigrar`)? Sigue funcionando mientras el guion exista, pero reinstalar la
/// migra. Las de un guion que la tabla no conoce no cuentan: no hay a qué migrarlas.
pub fn es_orden_pendiente(orden: &str) -> bool {
    reconocer_hook_propio(orden)
        .is_some_and(|h| h.forma == Forma::Node && h.guion.as_deref().and_then(args_de).is_some())
}

/// Entrada de `mcpServers` para el servidor MCP, con programa y argumentos SEPARADOS (como los
/// piden `.mcp.json` y los demás clientes). La ruta es la nativa de la plataforma de destino y SIN
/// comillas: al ir en un campo propio de un JSON, el cliente la pasa tal cual al sistema
/// operativo y entrecomillarla la rompería.
pub fn servidor_mcp(plataforma: Plataforma, bin_dir: &str) -> (String, Vec<String>) {
    let args = args_de("server.js").unwrap_or(&["mcp"]);
    (
        unir(plataforma, &[bin_dir, nombre_ejecutable(plataforma)]),
        args.iter().map(|a| (*a).to_string()).collect(),
    )
}

/// Reconoce la entrada `engram` de un `mcpServers` como nuestra, en forma vieja
/// (`node …/src/server.js`) o nueva (`…/bin/engram[.exe] mcp`). `None` si es ajena o ilegible.
pub fn reconocer_servidor_mcp(entrada: &Valor) -> Option<Forma> {
    let comando = entrada.campo("command")?.como_texto()?;
    let mut partes = vec![comando];
    if let Some(args) = entrada.campo("args").and_then(Valor::como_lista) {
        partes.extend(args.iter().filter_map(Valor::como_texto));
    }
    let orden = partes.join(" ");
    // Forma nueva primero: exige `bin/engram[.exe]` y el argumento `mcp`.
    if reconocer_hook_propio(&orden)
        .and_then(|h| h.guion)
        .as_deref()
        == Some("server.js")
    {
        return Some(Forma::Ejecutable);
    }
    match forma_node_servidor()?.coincide(&orden) {
        Ok(true) => Some(Forma::Node),
        _ => None,
    }
}

/// Los argumentos de una orden escrita como UNA cadena (`node "C:\Mis Cosas\x\bin\hook-stop.js"`),
/// ya sin sus comillas. Dueño de cómo se parte una orden de hook en argumentos.
///
/// Reglas, y el porqué de cada una:
/// - Fuera de comillas, los espacios separan argumentos: sin comillas, una ruta con espacios sale
///   cortada, y no pasa nada (quien recibe la raíz la valida contra el disco, `relevo::hallazgo`).
/// - Una comilla (`"` o `'`) solo ABRE un tramo al principio de un argumento: un apóstrofo en medio
///   es parte de la ruta (`/home/o'brien/e`).
/// - Un tramo solo se CIERRA con su misma comilla seguida de un espacio o del final: así un
///   apóstrofo dentro de una ruta entrecomillada (`'/home/o'brien/mi e/…'`) no la corta.
/// - Un tramo sin cierre llega hasta el final (orden mal escrita: mejor una candidata que ninguna).
///
/// Causa raíz (12a): antes se buscaba la raíz en el texto que precede a `bin/…` como un solo
/// tramo, y con el intérprete entrecomillado delante (`"C:\Program Files\nodejs\node.exe"
/// "C:\x\bin\hook-stop.js"`) la primera comilla abría un tramo que no se cerraba nunca: la raíz
/// salía `C:\Program Files\nodejs\node.exe" "C:\x` y el hook del origen se tomaba por el de otra
/// instalación (ni se quitaba ni bloqueaba). Argumento a argumento, cada ruta se lee sola.
fn argumentos_de_orden(orden: &str) -> Vec<String> {
    let mut argumentos = Vec::new();
    let mut letras = orden.chars().peekable();
    loop {
        while letras.next_if(|c| c.is_whitespace()).is_some() {}
        let Some(primera) = letras.next() else {
            return argumentos;
        };
        let mut argumento = String::new();
        if primera == '"' || primera == '\'' {
            while let Some(c) = letras.next() {
                if c == primera && letras.peek().is_none_or(|s| s.is_whitespace()) {
                    break;
                }
                argumento.push(c);
            }
        } else {
            argumento.push(primera);
            while let Some(c) = letras.next_if(|c| !c.is_whitespace()) {
                argumento.push(c);
            }
        }
        argumentos.push(argumento);
    }
}

/// La raíz que precede al sufijo `sufijo` (`bin/hook-*.js`, `src/server.js`) en el primer argumento
/// de `orden` que lo lleva ([`argumentos_de_orden`]); `None` si ninguno lo lleva o no hay nada antes
/// (ruta relativa).
fn raiz_en_argumentos(orden: &str, sufijo: &Regex) -> Option<String> {
    argumentos_de_orden(orden)
        .iter()
        .find_map(|a| {
            sufijo
                .buscar(a)
                .ok()
                .flatten()
                .map(|c| raiz_no_vacia(c.antes()))
        })
        .flatten()
}

/// La raíz sin comillas ni espacios sobrantes; `None` si no queda nada (ruta relativa a la raíz).
fn raiz_no_vacia(texto: &str) -> Option<String> {
    let t = texto.trim_matches(|c: char| c == '"' || c == '\'' || c.is_whitespace());
    (!t.is_empty()).then(|| t.to_string())
}

/// Raíz de la instalación de Node a la que apunta la orden de un hook (o de la línea de estado):
/// lo que hay ANTES de `bin/hook-<x>.js` o `bin/statusline-engram.js`. `None` si la orden no es
/// nuestra, si ya es de la forma nueva (`…/bin/engram hook x`: eso no es Node) o si no lleva ruta
/// completa.
///
/// Dueño de «de qué carpeta es esta orden vieja»: reutiliza el reconocedor de la forma vieja
/// ([`reconocer_hook_propio`] y su expresión), no tiene otra. Lo usa el rastro que deja Node en la
/// configuración de los clientes para ofrecer el traslado.
pub fn raiz_node_de_orden(orden: &str) -> Option<String> {
    let propio = reconocer_hook_propio(orden)?;
    if propio.forma != Forma::Node {
        return None;
    }
    raiz_en_argumentos(orden, forma_node()?)
}

/// Raíz de la instalación de Node a la que apunta la entrada `engram` de un `mcpServers`
/// (`node …/src/server.js`): lo que hay ANTES de `src/server.js`. `None` si es ajena, ya es de la
/// forma nueva o no lleva ruta completa.
///
/// A diferencia de la orden de un hook, aquí `command` y cada elemento de `args` son campos
/// separados: la ruta del guion es un elemento entero y puede tener espacios sin comillas, así que
/// solo en `command` (donde una orden suelta puede traer `node` delante) se corta por espacios.
pub fn raiz_node_de_servidor(entrada: &Valor) -> Option<String> {
    if reconocer_servidor_mcp(entrada) != Some(Forma::Node) {
        return None;
    }
    let regex = forma_node_servidor()?;
    let comando = entrada.campo("command")?.como_texto()?;
    if regex.coincide(comando).unwrap_or(false) {
        return raiz_en_argumentos(comando, regex);
    }
    entrada
        .campo("args")?
        .como_lista()?
        .iter()
        .filter_map(Valor::como_texto)
        .find_map(|a| {
            let c = regex.buscar(a).ok()??;
            raiz_no_vacia(c.antes())
        })
}

/// Raíces de la 4.x que se mencionan en un TEXTO que no se interpreta (un JSON ilegible, un JSON
/// con comentarios, un TOML), sin repetir y en orden de aparición.
///
/// Por qué así y no con un lector de cada formato: esos ficheros no se editan nunca (solo se avisa)
/// y meter un lector de TOML o de JSONC para leer una ruta sería código ajeno para nada. Se recorre
/// cada cadena entrecomillada: entre `"…"` se deshacen `\\` y `\"` (JSON y TOML básico; `"C:\\x"`
/// es `C:\x`), entre `'…'` se toma literal (TOML literal: `'C:\x'`). Fuera de una cadena, `#` y `//`
/// abren un comentario hasta el fin de línea y `/*` uno hasta `*/`, para que un apóstrofo de un
/// comentario (`// don't`, `/* it's */`) no abra una cadena falsa. A cada cadena se le aplican las dos reglas de siempre: la del hook
/// ([`raiz_node_de_orden`]) y la del servidor (`…/src/server.js`). Como no se sabe bajo qué clave
/// estaba, quien recibe una raíz así no la da por nuestra sin más (ver `inventario_node`).
pub fn raices_node_en_texto(texto: &str) -> Vec<String> {
    let mut raices: Vec<String> = Vec::new();
    for cadena in cadenas_del_texto(texto) {
        let raiz = raiz_node_de_orden(&cadena).or_else(|| raiz_de_servidor_en(&cadena));
        if let Some(r) = raiz {
            if !raices.iter().any(|v| norm_path(v) == norm_path(&r)) {
                raices.push(r);
            }
        }
    }
    raices
}

/// Raíz de un `…/src/server.js` dentro de una cadena suelta: lo que precede al sufijo, sin un
/// `node ` delante (la cadena puede ser la orden entera o solo el argumento; la ruta puede llevar
/// espacios sin comillas si es el argumento entero).
fn raiz_de_servidor_en(cadena: &str) -> Option<String> {
    let c = forma_node_servidor()?.buscar(cadena).ok()??;
    let antes = c.antes().trim_start();
    let sin_node = match antes.get(..5) {
        Some(p) if p.eq_ignore_ascii_case("node ") => &antes[5..],
        _ => antes,
    };
    raiz_no_vacia(sin_node)
}

/// Las cadenas entrecomilladas de `texto`, ya sin escapes (ver [`raices_node_en_texto`]).
fn cadenas_del_texto(texto: &str) -> Vec<String> {
    let mut cadenas = Vec::new();
    let mut chars = texto.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '#' => saltar_linea(&mut chars),
            '/' if chars.peek() == Some(&'/') => saltar_linea(&mut chars),
            // Causa raíz (12b): sin saltar el bloque, un apóstrofo dentro (`/* it's */`) abría una
            // cadena falsa que se tragaba hasta la siguiente comilla simple y escondía las rutas
            // reales que había entre medias.
            '/' if chars.peek() == Some(&'*') => saltar_bloque(&mut chars),
            '"' => {
                let mut cadena = String::new();
                while let Some(d) = chars.next() {
                    match d {
                        '"' => break,
                        '\\' => match chars.next() {
                            Some(e @ ('\\' | '"')) => cadena.push(e),
                            Some(e) => {
                                cadena.push('\\');
                                cadena.push(e);
                            }
                            None => cadena.push('\\'),
                        },
                        _ => cadena.push(d),
                    }
                }
                cadenas.push(cadena);
            }
            '\'' => cadenas.push(chars.by_ref().take_while(|d| *d != '\'').collect()),
            _ => {}
        }
    }
    cadenas
}

/// Consume hasta el fin de la línea (un comentario).
fn saltar_linea(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    for d in chars.by_ref() {
        if d == '\n' {
            break;
        }
    }
}

/// Consume un comentario de bloque: el `*` que lo abre y todo hasta su `*/` (o el final, si no se
/// cierra). El `*` de apertura se consume antes de buscar el cierre para que `/*/` no cuente como
/// abierto y cerrado a la vez.
fn saltar_bloque(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    chars.next();
    while let Some(d) = chars.next() {
        if d == '*' && chars.next_if_eq(&'/').is_some() {
            break;
        }
    }
}

/// ¿Es `orden` una orden propia que apunta a ESTA instalación (su `bin/` es `bin_dir`)?
///
/// Reconocer una orden como de Engram ([`reconocer_hook_propio`]) es por sufijo y NO dice de qué
/// carpeta es: al instalar vale así a propósito (una sola instalación gobierna los clientes y se
/// sustituyen las de otra carpeta), pero al DESINSTALAR, quitar la de otra instalación (la de Node,
/// por ejemplo) la dejaría sin cablear. Este es el único sitio que decide «de esta instalación»:
/// la orden contiene la carpeta `bin/` normalizada, con la barra final para que `…/Engram` no case
/// con `…/Engram2`.
pub fn es_orden_de_la_instalacion(orden: &str, bin_dir: &str) -> bool {
    reconocer_hook_propio(orden).is_some() && nombra_la_carpeta(orden, bin_dir)
}

/// ¿Nombra `texto` algo dentro de la carpeta `bin_dir` (normalizada y con la barra final, para que
/// `…/Engram` no case con `…/Engram2`)? La marca de «de esta instalación».
fn nombra_la_carpeta(texto: &str, bin_dir: &str) -> bool {
    norm_path(texto).contains(&format!("{}/", norm_path(bin_dir)))
}

/// ¿Menciona un TEXTO que no se interpreta (un JSON ilegible o con comentarios, un TOML) algo de
/// ESTA instalación, cuyo `bin/` es `bin_dir`? Se mira cada cadena entrecomillada, ya sin escapes
/// (la misma lectura que [`raices_node_en_texto`]: en un JSON la ruta va como `C:\\x\\bin` y como
/// texto crudo no casaría). Es la regla de los ficheros que no se pueden leer al desinstalar: si
/// mencionan esta instalación, algo nuestro puede seguir ahí apuntando al motor.
pub fn menciona_la_instalacion(texto: &str, bin_dir: &str) -> bool {
    cadenas_del_texto(texto)
        .iter()
        .any(|c| nombra_la_carpeta(c, bin_dir))
}

/// ¿Es la entrada del servidor MCP una nuestra en forma VIEJA (hay que migrarla al ejecutable)?
pub fn es_servidor_mcp_pendiente(entrada: &Valor) -> bool {
    reconocer_servidor_mcp(entrada) == Some(Forma::Node)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::leer;

    const WIN: Plataforma = Plataforma::Windows;
    const POSIX: Plataforma = Plataforma::Posix;

    #[test]
    fn el_nombre_de_orden_es_el_de_engram_y_no_cita_el_guion_de_node() {
        assert_eq!(
            nombre_de_orden("hook-session-start.js"),
            "engram hook session-start"
        );
        assert_eq!(nombre_de_orden("server.js"), "engram mcp");
        // Un guion que no tiene orden propia se cita como es: no se inventa una orden.
        assert_eq!(nombre_de_orden("hook-inventado.js"), "hook-inventado.js");
        for (guion, _) in ORDENES_RUST {
            assert!(!nombre_de_orden(guion).contains(".js"), "{guion}");
        }
    }

    #[test]
    fn escritura_vectores_12_6() {
        assert_eq!(
            orden_de_script(WIN, "C:\\x\\bin", "hook-stop.js", false),
            "\"C:\\x\\bin\\engram.exe\" hook stop"
        );
        assert_eq!(
            orden_de_script(POSIX, "/x/bin", "hook-stop.js", false),
            "\"/x/bin/engram\" hook stop"
        );
        assert_eq!(
            orden_de_script(WIN, "C:\\x\\bin", "hook-antigravity-tool.js", true),
            "C:/x/bin/engram.exe hook antigravity-tool"
        );
        assert_eq!(
            orden_de_script(WIN, "C:\\x\\bin", "hook-session-start.js", false),
            "\"C:\\x\\bin\\engram.exe\" hook session-start"
        );
        // Un guion ajeno a la tabla conserva la forma de Node (rama defensiva, ver cabecera).
        assert_eq!(
            orden_de_script(WIN, "C:\\x\\bin", "hook-inventado.js", false),
            "node \"C:\\x\\bin\\hook-inventado.js\""
        );
        assert_eq!(
            orden_de_script(POSIX, "/x/bin", "statusline-engram.js", false),
            "\"/x/bin/engram\" statusline"
        );
        assert_eq!(
            orden_de_script(WIN, "C:\\x\\bin", "hook-antigravity-pre.js", true),
            "C:/x/bin/engram.exe hook antigravity-pre"
        );
    }

    /// Los cinco hooks con base de datos: orden de Rust en las dos plataformas, ida y vuelta, y
    /// la forma vieja de Node de cada uno se reconoce como pendiente de migrar.
    #[test]
    fn los_cinco_hooks_con_base_de_datos() {
        const CINCO: [(&str, &str); 5] = [
            ("hook-session-start.js", "session-start"),
            ("hook-vscode.js", "vscode"),
            ("hook-antigravity-session.js", "antigravity-session"),
            ("hook-antigravity-pre.js", "antigravity-pre"),
            ("hook-antigravity-stop.js", "antigravity-stop"),
        ];
        for (guion, nombre) in CINCO {
            assert_eq!(args_de(guion), Some(&["hook", nombre][..]), "{guion}");
            assert_eq!(
                orden_de_script(POSIX, "/x/bin", guion, false),
                format!("\"/x/bin/engram\" hook {nombre}")
            );
            assert_eq!(
                orden_de_script(WIN, "C:\\x\\bin", guion, true),
                format!("C:/x/bin/engram.exe hook {nombre}")
            );
            let vieja = format!("node \"C:\\x\\bin\\{guion}\"");
            assert!(es_orden_pendiente(&vieja), "{vieja}");
            assert!(!es_orden_pendiente(&orden_de_script(
                WIN,
                "C:\\x\\bin",
                guion,
                false
            )));
        }
    }

    #[test]
    fn ida_y_vuelta() {
        for (plat, bin) in [
            (WIN, "C:\\Users\\u\\Engram\\bin"),
            (POSIX, "/home/u/engram/bin"),
            (WIN, "D:\\Mis Programas\\Engram\\bin"),
        ] {
            for (guion, _) in ORDENES_RUST.iter().filter(|(g, _)| *g != "server.js") {
                for plano in [false, true] {
                    let orden = orden_de_script(plat, bin, guion, plano);
                    let r = reconocer_hook_propio(&orden);
                    assert_eq!(r.and_then(|h| h.guion).as_deref(), Some(*guion), "{orden}");
                }
            }
        }
    }

    #[test]
    fn reconocimiento_vectores_12_6() {
        let g = |o: &str| reconocer_hook_propio(o).map(|h| (h.forma, h.guion));
        assert_eq!(
            g("node \"C:\\x\\bin\\hook-stop.js\""),
            Some((Forma::Node, Some("hook-stop.js".into())))
        );
        assert_eq!(
            g("NODE \"C:\\X\\BIN\\HOOK-STOP.JS\""),
            Some((Forma::Node, Some("hook-stop.js".into())))
        );
        assert_eq!(
            g("\"C:\\x\\bin\\engram.exe\" hook oido"),
            Some((Forma::Ejecutable, Some("hook-oido.js".into())))
        );
        assert_eq!(
            g("\"/x/bin/engram\" statusline"),
            Some((Forma::Ejecutable, Some("statusline-engram.js".into())))
        );
        assert_eq!(
            g("\"/x/bin/engram\" hook session-start"),
            Some((Forma::Ejecutable, Some("hook-session-start.js".into())))
        );
        assert_eq!(
            g("\"/x/bin/engram\" hook no-existe"),
            Some((Forma::Ejecutable, None))
        );
        assert_eq!(
            g("\"/x/bin/engram\"   hook   stop"),
            Some((Forma::Ejecutable, Some("hook-stop.js".into())))
        );
        for ajeno in [
            "node \"C:\\tools\\otro\\notify.js\"",
            "\"/x/bin/otro\" hook stop",
            "\"/x/bin/engram\" daemon",
            "node /x/bin/stats.js",
            "",
        ] {
            assert_eq!(g(ajeno), None, "{ajeno}");
        }
    }

    #[test]
    fn servidor_mcp_y_reconocimiento() {
        assert_eq!(
            servidor_mcp(WIN, "C:\\x\\bin"),
            (
                "C:\\x\\bin\\engram.exe".to_string(),
                vec!["mcp".to_string()]
            )
        );
        let nueva = leer(r#"{"command":"/x/bin/engram","args":["mcp"]}"#).unwrap();
        assert_eq!(reconocer_servidor_mcp(&nueva), Some(Forma::Ejecutable));
        let vieja = leer(r#"{"command":"node","args":["/r/src/server.js"]}"#).unwrap();
        assert_eq!(reconocer_servidor_mcp(&vieja), Some(Forma::Node));
        assert!(es_servidor_mcp_pendiente(&vieja) && !es_servidor_mcp_pendiente(&nueva));
        let ajena = leer(r#"{"command":"otro-programa","args":["--serve"]}"#).unwrap();
        assert_eq!(reconocer_servidor_mcp(&ajena), None);
        assert_eq!(reconocer_servidor_mcp(&leer("null").unwrap()), None);
        assert_eq!(
            reconocer_servidor_mcp(&leer(r#"{"command":5}"#).unwrap()),
            None
        );
        // `src/server.js` solo cuenta como servidor, nunca como hook.
        assert_eq!(reconocer_hook_propio("node /r/src/server.js"), None);
    }

    #[test]
    fn la_raiz_de_node_sale_de_la_orden_de_un_hook() {
        let r = |o: &str| raiz_node_de_orden(o);
        // Comillas, barras de Windows, espacios y acentos.
        assert_eq!(
            r("node \"C:\\Users\\Ana María\\Mi Engram\\bin\\hook-stop.js\""),
            Some("C:\\Users\\Ana María\\Mi Engram".to_string())
        );
        // Barras de Unix, sin comillas, y comillas simples.
        assert_eq!(
            r("node /home/u/engram/bin/hook-session-start.js"),
            Some("/home/u/engram".to_string())
        );
        assert_eq!(
            r("node '/home/u/mi engram/bin/statusline-engram.js'"),
            Some("/home/u/mi engram".to_string())
        );
        // Mayúsculas en el guion (el reconocedor no distingue) y ejecutable directo.
        assert_eq!(
            r("NODE \"C:\\E\\BIN\\HOOK-STOP.JS\""),
            Some("C:\\E".to_string())
        );
        assert_eq!(
            r("/opt/engram/bin/hook-stop.js"),
            Some("/opt/engram".to_string())
        );
        // Nada: forma nueva, ajeno, vacío y sin ruta antes de bin/.
        for no in [
            "\"/x/bin/engram\" hook stop",
            "node \"C:\\tools\\otro\\notify.js\"",
            "node /r/src/server.js",
            "",
            "node \"bin/hook-stop.js\"",
        ] {
            assert_eq!(r(no), None, "{no}");
        }
    }

    /// Un apóstrofo dentro de la ruta no corta la raíz (antes salía `Brien\E`), con y sin comillas;
    /// el entrecomillado simple con espacios sigue funcionando.
    #[test]
    fn un_apostrofo_en_la_ruta_no_corta_la_raiz() {
        let r = |o: &str| raiz_node_de_orden(o);
        assert_eq!(
            r("node \"C:\\Users\\O'Brien\\E\\bin\\hook-stop.js\""),
            Some("C:\\Users\\O'Brien\\E".to_string())
        );
        assert_eq!(
            r("node /home/o'brien/e/bin/hook-stop.js"),
            Some("/home/o'brien/e".to_string())
        );
        assert_eq!(
            r("node '/home/o'brien/mi e/bin/hook-stop.js'"),
            Some("/home/o'brien/mi e".to_string())
        );
    }

    /// 12a: las formas que escribía la 4.22 en Windows (`node "<raíz>\bin\hook-x.js"` en Claude
    /// Code, `node <raíz>/bin/hook-x.js` en Antigravity) y las de un intérprete con ruta completa y
    /// entrecomillada delante, con y sin espacios en las dos rutas. Con el intérprete entrecomillado
    /// la raíz salía `C:\Program Files\nodejs\node.exe" "C:\x`.
    #[test]
    fn dos_argumentos_entrecomillados_dan_la_raiz_del_segundo() {
        let r = |o: &str| raiz_node_de_orden(o);
        for (orden, raiz) in [
            (
                r#"node "C:\Users\u\Engram\bin\hook-stop.js""#,
                r"C:\Users\u\Engram",
            ),
            (
                r#"node "C:\Users\Ana María\Mi Engram\bin\hook-session-start.js""#,
                r"C:\Users\Ana María\Mi Engram",
            ),
            (
                "node C:/Users/u/Engram/bin/hook-antigravity-pre.js",
                "C:/Users/u/Engram",
            ),
            (
                r#""C:\Program Files\nodejs\node.exe" "C:\x\bin\hook-stop.js""#,
                r"C:\x",
            ),
            (
                r#""C:\Program Files\nodejs\node.exe" "C:\Mis Cosas\x\bin\hook-stop.js""#,
                r"C:\Mis Cosas\x",
            ),
            (
                r#"C:\nodejs\node.exe "C:\Mis Cosas\x\bin\hook-stop.js""#,
                r"C:\Mis Cosas\x",
            ),
            (r"C:\nodejs\node.exe C:\x\bin\hook-stop.js", r"C:\x"),
            (
                r#""C:\Program Files\nodejs\node.exe" "C:\Users\O'Brien\E\bin\hook-stop.js""#,
                r"C:\Users\O'Brien\E",
            ),
        ] {
            assert_eq!(r(orden).as_deref(), Some(raiz), "{orden}");
        }
        let s = |j: &str| raiz_node_de_servidor(&leer(j).unwrap());
        assert_eq!(
            s(r#"{"command":"\"C:\\Program Files\\nodejs\\node.exe\" \"C:\\x y\\src\\server.js\""}"#)
                .as_deref(),
            Some(r"C:\x y")
        );
        assert_eq!(
            s(r#"{"command":"C:\\Program Files\\nodejs\\node.exe","args":["C:\\x y\\src\\server.js"]}"#)
                .as_deref(),
            Some(r"C:\x y")
        );
    }

    /// Un texto sin interpretar menciona la instalación si alguna de sus cadenas nombra algo de su
    /// `bin/`: JSON con escapes y comentarios, TOML literal; `bin2` no es `bin`.
    #[test]
    fn la_mencion_de_la_instalacion_se_lee_en_las_cadenas() {
        let jsonc = r#"{ // it's mine
  "mcpServers": { "engram": { "command": "C:\\E\\bin\\engram.exe", "args": ["mcp"] } } "#;
        assert!(menciona_la_instalacion(jsonc, r"C:\E\bin"));
        assert!(menciona_la_instalacion(jsonc, "c:/e/bin/"));
        assert!(!menciona_la_instalacion(jsonc, r"C:\E\bi"));
        let toml = "[mcp_servers.engram]\ncommand = '/o/e/bin/engram'\n";
        assert!(menciona_la_instalacion(toml, "/o/e/bin"));
        assert!(!menciona_la_instalacion(toml, "/o/e/bin2"));
        assert!(!menciona_la_instalacion("{ roto", "/o/e/bin"));
    }

    #[test]
    fn la_raiz_de_node_sale_de_la_entrada_del_servidor_mcp() {
        let r = |j: &str| raiz_node_de_servidor(&leer(j).unwrap());
        // Ruta del guion en `args`, con espacios y sin comillas (campo propio).
        assert_eq!(
            r(r#"{"command":"node","args":["C:\\Program Files\\Engram é\\src\\server.js"]}"#),
            Some(r"C:\Program Files\Engram é".to_string())
        );
        assert_eq!(
            r(r#"{"command":"node","args":["/r/engram/src/server.js"]}"#),
            Some("/r/engram".to_string())
        );
        // Orden suelta en `command`, entrecomillada.
        assert_eq!(
            r(r#"{"command":"node \"/mi r/engram/src/server.js\""}"#),
            Some("/mi r/engram".to_string())
        );
        // Apóstrofo dentro de la ruta del `command`, con y sin comillas.
        assert_eq!(
            r(r#"{"command":"node \"C:\\Users\\O'Brien\\E\\src\\server.js\""}"#),
            Some(r"C:\Users\O'Brien\E".to_string())
        );
        assert_eq!(
            r(r#"{"command":"node /home/o'brien/e/src/server.js"}"#),
            Some("/home/o'brien/e".to_string())
        );
        for no in [
            r#"{"command":"/x/bin/engram","args":["mcp"]}"#,
            r#"{"command":"otro","args":["--serve"]}"#,
            r#"{"command":"node","args":["src/server.js"]}"#,
            r#"{"command":5}"#,
            "null",
        ] {
            assert_eq!(r(no), None, "{no}");
        }
    }

    /// Texto sin interpretar: TOML con cadenas básicas y literales (y un apóstrofo en un
    /// comentario), JSON con comentarios y un hook escapado; una ruta relativa no cuenta y nada se
    /// repite.
    #[test]
    fn las_raices_salen_de_las_cadenas_de_un_texto_sin_interpretar() {
        let codex = r#"# it's mine
[mcp_servers.engram]
command = "node"
args = ["C:\\n\\x\\src\\server.js"]
[mcp_servers.otro]
args = ['C:\n\y\src\server.js', "C:\\n\\x\\src\\server.js"]
"#;
        assert_eq!(raices_node_en_texto(codex), [r"C:\n\x", r"C:\n\y"]);
        let jsonc = r#"{
  // don't touch
  "servers": { "engram": { "command": "node", "args": ["/v/e/src/server.js"] } },
  /* hook */ "h": "node \"/v/e/bin/hook-stop.js\""
}"#;
        assert_eq!(raices_node_en_texto(jsonc), ["/v/e"]);
        // 12b: el apóstrofo de un comentario de bloque abría una cadena falsa hasta el de «it's» y
        // se tragaba la orden de en medio.
        let bloque = r#"{
  /* it's mine */ "h": "node \"/v/b/bin/hook-stop.js\"",
  /**/ "n": "it's", /* sin cerrar ' "#;
        assert_eq!(raices_node_en_texto(bloque), ["/v/b"]);
        assert!(raices_node_en_texto(r#"{ "args": ["src/server.js"] roto"#).is_empty());
        assert_eq!(
            raices_node_en_texto(r#"{"a": "node /mi r/src/server.js""#),
            ["/mi r"]
        );
    }
}
