//! Lectura del CABLEADO de los clientes: hooks y línea de estado de Claude Code, entrada del
//! servidor MCP y bloque de Antigravity, más el reconocimiento de qué órdenes son de ESTA
//! instalación.
//!
//! Solo lee: un fichero ausente, ilegible o con otra forma es «nada cableado», nunca un error
//! (`health` informa, no falla). Las formas raras se leen como las leía Node, para que un
//! `settings.json` a medio editar dé el mismo veredicto en los dos.
//!
//! Qué es «nuestro» lo decide el dueño del instalador (`ordenes_propias::reconocer_hook_propio`);
//! aquí solo se añade de QUÉ instalación es.
//!
//! Puerta pública (del módulo padre): `EVENTOS_CLAUDE`, `HooksClaude`, `linea_de_estado`,
//! `entrada_mcp`, `bloque_antigravity`, `Propias`, `herramientas_sin_cubrir`.

use crate::compat_js::{a_cadena_js, es_verdadero_js};
use crate::hooks::guardas::Fase;
use crate::hooks::herramientas_del_hook;
use crate::hooks::taps::herramienta_casa;
use crate::instalador::estilo_ruta::norm_path;
use crate::instalador::hooks_antigravity::CLAVE_BLOQUE;
use crate::instalador::ordenes_propias::{reconocer_hook_propio, CLAVE_SERVIDOR_MCP};
use crate::json::{self, Valor};
use crate::lectura_acotada::{leer_texto_laxo, TOPE_FICHERO_DE_USUARIO};
use crate::regex::Regex;
use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

/// Eventos de Claude Code que `health` audita, en el ORDEN en que los informa (el de Node: decide
/// el orden de la lista de órdenes pendientes de migrar). El CONJUNTO es el del instalador
/// (`EVENTOS_GESTIONADOS`), y una prueba lo exige: un hook nuevo que el instalador cablea y
/// `health` no lee saldría «no cableado» para siempre (caso real de Node: `SessionEnd` en 3.2.x).
pub(super) const EVENTOS_CLAUDE: [&str; 12] = [
    "SessionStart",
    "UserPromptSubmit",
    "Stop",
    "SubagentStart",
    "SubagentStop",
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "SessionEnd",
    "PreCompact",
    "PostModelSwitch",
    "StopFailure",
];

/// JSON de `ruta`, o `None` si no existe, no se lee o no es JSON.
fn leer_json(ruta: &Path) -> Option<Valor> {
    // Con tope de fichero de usuario: son ficheros de configuración del cliente (no los nuestros).
    json::leer(&leer_texto_laxo(ruta, TOPE_FICHERO_DE_USUARIO).ok()?).ok()
}

/// Lista de `v` como la usaba Node tras un `|| []`: falsa → vacía; lista → ella; cualquier otra
/// cosa verdadera → `None` (allí reventaba el `flatMap`/`map` y se perdía el fichero entero).
fn lista_o_nada(v: Option<&Valor>) -> Option<&[Valor]> {
    match v {
        None => Some(&[]),
        Some(v) if !es_verdadero_js(v) => Some(&[]),
        Some(Valor::Lista(l)) => Some(l),
        Some(_) => None,
    }
}

/// Órdenes de hook de un `settings.json` de Claude Code, por evento (`readClaudeHooks`).
pub(super) struct HooksClaude {
    /// Órdenes por evento, todos los grupos aplanados.
    ordenes: HashMap<&'static str, Vec<String>>,
    /// Por evento, cada grupo con su `matcher` (`None` = sin matcher, o sea todas las herramientas)
    /// y sus órdenes. Lo necesita quien comprueba QUÉ herramientas dispara el hook, no solo si está.
    grupos: HashMap<&'static str, Vec<GrupoLeido>>,
}

/// Un grupo de hooks de un evento tal como está en el `settings.json`.
pub(super) struct GrupoLeido {
    /// `matcher` del grupo si es texto.
    pub(super) matcher: Option<String>,
    /// Órdenes de sus hooks.
    pub(super) ordenes: Vec<String>,
}

impl HooksClaude {
    /// Lee `ruta`; `None` si no se puede (también si una forma inesperada hacía fallar a Node).
    ///
    /// Un hook puede escribirse COMBINADO (`command: 'node "<guion>"'`) o PARTIDO (`command:
    /// 'node.exe'`, `args: ['<guion>']`): la ruta vive en cualquiera de los dos, así que la orden
    /// es `command` más `args` unidos por espacios (mirando solo `command`, la forma partida daba
    /// un falso «no cableado»).
    pub(super) fn leer(ruta: &Path) -> Option<HooksClaude> {
        let s = leer_json(ruta)?;
        if s.es_nulo() {
            return None;
        }
        let hooks = s.campo("hooks").filter(|h| es_verdadero_js(h));
        let mut mapa = HashMap::new();
        let mut por_grupos = HashMap::new();
        for ev in EVENTOS_CLAUDE {
            let mut ordenes = Vec::new();
            let mut grupos = Vec::new();
            for grupo in lista_o_nada(hooks.and_then(|h| h.campo(ev)))? {
                let handlers = match grupo {
                    Valor::Nulo => return None,
                    Valor::Objeto(_) => lista_o_nada(grupo.campo("hooks"))?,
                    _ => &[],
                };
                let mut del_grupo = Vec::new();
                for x in handlers {
                    let orden = orden_de(x)?;
                    ordenes.push(orden.clone());
                    del_grupo.push(orden);
                }
                grupos.push(GrupoLeido {
                    matcher: grupo
                        .campo("matcher")
                        .and_then(Valor::como_texto)
                        .map(str::to_string),
                    ordenes: del_grupo,
                });
            }
            mapa.insert(ev, ordenes);
            por_grupos.insert(ev, grupos);
        }
        Some(HooksClaude {
            ordenes: mapa,
            grupos: por_grupos,
        })
    }

    /// Órdenes de `evento` (vacío si no hay).
    pub(super) fn de(&self, evento: &str) -> &[String] {
        self.ordenes.get(evento).map_or(&[], Vec::as_slice)
    }

    /// Grupos de `evento` con su matcher (vacío si no hay).
    pub(super) fn grupos_de(&self, evento: &str) -> &[GrupoLeido] {
        self.grupos.get(evento).map_or(&[], Vec::as_slice)
    }
}

/// `[x.command || '', ...(Array.isArray(x.args) ? x.args : [])].join(' ')`; `None` si `x` es
/// `null` (allí, un error que perdía el fichero).
fn orden_de(x: &Valor) -> Option<String> {
    if x.es_nulo() {
        return None;
    }
    let comando = x
        .campo("command")
        .filter(|c| es_verdadero_js(c))
        .map(a_cadena_js)
        .unwrap_or_default();
    let args = x
        .campo("args")
        .and_then(Valor::como_lista)
        .unwrap_or_default();
    let partes: Vec<String> = std::iter::once(comando)
        .chain(args.iter().map(|a| {
            if a.es_nulo() {
                String::new()
            } else {
                a_cadena_js(a)
            }
        }))
        .collect();
    Some(partes.join(" "))
}

/// Herramientas que las guardas de las capas vigilan en `fase` y que el matcher INSTALADO de
/// nuestro hook no dispara. `None` si ninguno de los `grupos` lleva una orden propia: entonces el
/// hook no está cableado y lo dice la comprobación del hook, no esta.
///
/// Por qué existe: `matcher_del_evento` del instalador pasó a unir las herramientas de las guardas,
/// pero un `settings.json` de la 5.0.0 (o uno editado a mano) conserva el matcher viejo y Claude
/// Code ni siquiera lanza el hook para un `Write`: el freno quedaría apagado sin que nada avise.
/// Una herramienta cuenta como cubierta si algún grupo nuestro no tiene matcher (todas) o si su
/// matcher casa con ella (misma regla que los taps, [`herramienta_casa`]).
pub(super) fn herramientas_sin_cubrir<'a>(
    grupos: impl IntoIterator<Item = &'a GrupoLeido>,
    propias: &Propias,
    fase: Fase,
) -> Option<Vec<&'static str>> {
    let nuestros: Vec<&GrupoLeido> = grupos
        .into_iter()
        .filter(|g| propias.alguna(&g.ordenes))
        .collect();
    if nuestros.is_empty() {
        return None;
    }
    Some(
        herramientas_del_hook(fase)
            .into_iter()
            .filter(|herramienta| {
                !nuestros.iter().any(|g| match g.matcher.as_deref() {
                    None | Some("") => true,
                    Some(m) => herramienta_casa(m, herramienta),
                })
            })
            .collect(),
    )
}

/// Orden de la `statusLine` de un `settings.json` (`readClaudeStatusLine`).
pub(super) fn linea_de_estado(ruta: &Path) -> Option<String> {
    leer_json(ruta)?
        .campo("statusLine")?
        .campo("command")?
        .como_texto()
        .map(str::to_string)
}

/// Entrada `engram` de `mcpServers` de un fichero de cliente (`readMcpEngram`).
pub(super) fn entrada_mcp(ruta: &Path) -> Option<Valor> {
    leer_json(ruta)?
        .campo("mcpServers")?
        .campo(CLAVE_SERVIDOR_MCP)
        .filter(|v| !v.es_nulo())
        .cloned()
}

/// Bloque de Engram del `hooks.json` de Antigravity (`|| null`: uno falso cuenta como ausente).
pub(super) fn bloque_antigravity(ruta: &Path) -> Option<Valor> {
    leer_json(ruta)?
        .campo(CLAVE_BLOQUE)
        .filter(|v| es_verdadero_js(v))
        .cloned()
}

/// Reconocedor de las órdenes de ESTA instalación (`isMiura`).
pub(super) struct Propias {
    /// `<raíz>/bin/` normalizado.
    prefijo_bin: String,
}

/// Instalaciones con el nombre de carpeta de siempre: hooks cableados hacia OTRA instalación de
/// Engram (dos clones con los hooks globales apuntando al principal) también cuentan.
fn carpeta_conocida() -> Option<&'static Regex> {
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    Regex::constante(
        &R,
        "(?:miura-recall|sugo-labs-engram)[\\\\/]bin[\\\\/]",
        "i",
    )
}

impl Propias {
    /// Reconocedor para la instalación de `raiz`.
    ///
    /// Por la ruta real y NO por el nombre de la carpeta del repositorio: un clon puede llamarse
    /// como quiera, y depender del nombre daba un «no cableado» permanente en un clon renombrado
    /// (y encadenaba reversiones en actualizaciones sanas).
    pub(super) fn de(raiz: &Path) -> Propias {
        Propias {
            prefijo_bin: format!("{}/", norm_path(&raiz.join("bin").to_string_lossy())),
        }
    }

    /// ¿Es `orden` una orden propia (forma vieja o nueva) de esta instalación?
    pub(super) fn es(&self, orden: &str) -> bool {
        reconocer_hook_propio(orden).is_some()
            && (norm_path(orden).contains(&self.prefijo_bin)
                || carpeta_conocida().is_some_and(|r| r.coincide(orden).unwrap_or(false)))
    }

    /// ¿Alguna de las órdenes lo es?
    pub(super) fn alguna<'a>(&self, ordenes: impl IntoIterator<Item = &'a String>) -> bool {
        ordenes.into_iter().any(|o| self.es(o))
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::instalador::hooks_claude::EVENTOS_GESTIONADOS;

    #[test]
    fn audita_exactamente_los_eventos_que_cablea_el_instalador() {
        let mut a = EVENTOS_CLAUDE.to_vec();
        let mut b = EVENTOS_GESTIONADOS.to_vec();
        a.sort_unstable();
        b.sort_unstable();
        assert_eq!(a, b);
    }

    #[test]
    fn formas_raras_como_node() {
        let d = std::env::temp_dir().join(format!("engram-salud-cableado-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("settings.json");
        let leer = |texto: &str| {
            std::fs::write(&f, texto).unwrap();
            HooksClaude::leer(&f).map(|h| h.de("Stop").to_vec())
        };
        assert_eq!(
            leer(r#"{"hooks":{"Stop":[{"hooks":[{"command":"node","args":["a.js",null,3]}]}]}}"#),
            Some(vec!["node a.js  3".to_string()])
        );
        // Forma combinada, primitivos y valores falsos: cuentan como vacíos.
        assert_eq!(
            leer(r#"{"hooks":{"Stop":[{"hooks":[{"command":0},7]},5,{"hooks":""}]}}"#),
            Some(vec![String::new(), String::new()])
        );
        // Lo que hacía fallar a Node pierde el fichero entero.
        assert_eq!(leer(r#"{"hooks":{"Stop":{"a":1}}}"#), None);
        assert_eq!(leer(r#"{"hooks":{"Stop":[null]}}"#), None);
        assert_eq!(leer(r#"{"hooks":{"Stop":[{"hooks":[null]}]}}"#), None);
        assert_eq!(leer("null"), None);
        assert_eq!(leer("{"), None);
        assert_eq!(leer("[]"), Some(vec![]));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn propias_por_ruta_o_por_carpeta_conocida() {
        let p = Propias::de(Path::new("C:\\Otra Carpeta\\engram"));
        assert!(p.es("\"C:\\Otra Carpeta\\engram\\bin\\engram.exe\" hook stop"));
        assert!(p.es("node \"c:/otra carpeta/ENGRAM/bin/hook-stop.js\""));
        assert!(p.es("node /home/x/sugo-labs-engram/bin/hook-stop.js"));
        assert!(!p.es("node /home/x/otro/bin/hook-stop.js"));
        assert!(!p.es("\"C:\\Otra Carpeta\\engram\\bin\\ajeno.exe\""));
    }
}
