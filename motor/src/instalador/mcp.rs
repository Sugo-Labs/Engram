//! Registro del servidor MCP de Claude Code: dueño ÚNICO del plan, la aplicación, el texto de la
//! orden manual y el reconocimiento de lo ya registrado.
//!
//! Dónde se registra (corrige el hallazgo H3 de la batería de instalación limpia): Claude Code solo
//! carga el `.mcp.json` del proyecto que tiene abierto, así que un registro solo allí deja sin las
//! herramientas `recall`/`remember` a quien abre sus propios proyectos. El registro correcto es el
//! de NIVEL USUARIO y se hace con la orden oficial `claude mcp add --scope user engram -- <exe>
//! mcp`, lanzada por la costura [`crate::instalador::entorno::EjecutorClaude`] (sin `claude` real en
//! las pruebas). El `~/.claude.json` guarda estado propio del cliente y NO se escribe a mano jamás
//! (D-16, D-17): solo se LEE para saber qué hay ya registrado.
//!
//! Idempotente: si el `engram` de usuario ya es el de esta instalación no se ejecuta nada; si es
//! nuestro pero con otra ruta o en la forma vieja (`node …/src/server.js`) se sustituye con
//! `claude mcp remove` + `claude mcp add`; si es AJENO se deja intacto (el instalador de Node lo
//! sobrescribía a ciegas). Sin `claude` localizable (ver [`super::ubicacion_claude`]), o si la orden falla, se enseña al usuario la
//! orden exacta y, para no dejarlo sin servidor, se mantiene el registro en el `.mcp.json` del
//! workspace (formato de Claude Code), que se fusiona conservando el `env` del usuario y renombra la
//! clave del nombre anterior (`miura-recall`).
//!
//! La sustitución nunca deja al cliente sin servidor (D-703): si tras el `remove` falla el `add` se
//! repone el registro anterior y la acción sale como error con las órdenes manuales.
//!
//! La desinstalación ([`planificar_retirada`], [`aplicar_retirada`], [`aplicar_retirada_usuario`])
//! deshace lo mismo con la misma regla de «es el de esta instalación»: el registro de usuario por
//! `claude mcp remove` y la entrada del `.mcp.json`; lo que lleva nuestro nombre pero no es de esta
//! instalación no se toca y se enseña.
//!
//! Puerta pública: [`planificar`], [`aplicar`], [`fusionar_servidor`], [`registrar_en_servidores`],
//! [`Registro`], [`planificar_retirada`],
//! [`aplicar_retirada`], [`aplicar_retirada_usuario`].

use super::accion::{Accion, Cierre, Efecto, Tipo};
use super::consola::Nivel;
use super::contexto::Contexto;
use super::entorno::Entorno;
use super::error::ErrorInstalador;
use super::estilo_ruta::{norm_path, unir};
use super::ordenes_propias::{
    menciona_la_instalacion, raiz_node_de_servidor, reconocer_servidor_mcp, servidor_mcp, Forma,
    CLAVE_SERVIDOR_MCP,
};
use super::respaldo::{
    aplicar_retirada_json, calcular_retirada, escribir_json_con_formato, examinar_json,
    leer_objeto_json, leer_texto, leer_texto_laxo, sin_bom, Calculo, Examen,
};
use super::ubicacion_claude::{de_entorno, Ubicacion, SIN_EJECUTABLE};
use crate::compat_js::{a_cadena_js, es_verdadero_js};
use crate::json::{escribir, leer, Objeto, Valor};
use crate::tuberia::Plataforma;

/// Clave del nombre anterior del producto.
pub(super) const CLAVE_ANTIGUA: &str = "miura-recall";

/// Migración de marca: renombra la clave vieja a la nueva conservando command, args y env, salvo
/// que ya haya una entrada con la clave nueva. Dueño ÚNICO del renombrado: el `.mcp.json` y el
/// `mcp_config.json` de Antigravity lo comparten.
pub(super) fn renombrar_clave_antigua(servidores: &mut Objeto) {
    let verdadero = |o: &Objeto, k: &str| o.obtener(k).is_some_and(es_verdadero_js);
    if verdadero(servidores, CLAVE_ANTIGUA) && !verdadero(servidores, CLAVE_SERVIDOR_MCP) {
        if let Some(v) = servidores.eliminar(CLAVE_ANTIGUA) {
            servidores.insertar(CLAVE_SERVIDOR_MCP, v);
        }
    }
}

/// Ruta del `.mcp.json` de `workspace`: único dueño del nombre (planificar, retirar y el rastro de
/// Node lo piden aquí).
pub(super) fn ruta_mcp_json(entorno: &Entorno, workspace: &str) -> String {
    ruta_mcp_json_en(entorno.plataforma, workspace)
}

/// [`ruta_mcp_json`] sin entorno (el inventario de rastros de Node trabaja con su alcance).
pub(super) fn ruta_mcp_json_en(plataforma: Plataforma, workspace: &str) -> String {
    unir(plataforma, &[workspace, ".mcp.json"])
}

/// Planifica la acción del `.mcp.json`.
pub fn planificar(entorno: &Entorno, workspace: &str) -> Accion {
    let ruta = ruta_mcp_json(entorno, workspace);
    Accion {
        titulo: "Servidor MCP de Claude Code".to_string(),
        tipo: Tipo::Fusionar,
        descripcion: "registrar el servidor \"engram\" a nivel usuario con `claude mcp add --scope user engram -- <raíz>/bin/engram mcp` (idempotente: no repite si ya es el de esta instalación y sustituye el de otra ruta o forma vieja; si no se encuentra `claude` (PATH, instalación nativa o extensión del editor) o falla, enseña la orden y deja el registro en el .mcp.json del proyecto; limpia el residuo \"miura-recall\" del proyecto)".to_string(),
        efecto: Efecto::Mcp { ruta: ruta.clone() },
        ruta,
    }
}

/// `mcpServers` como objeto mutable; lo crea si falta o es nulo y falla si es de otro tipo.
fn objeto_servidores<'a>(
    ruta: &str,
    mcp: &'a mut Objeto,
) -> Result<&'a mut Objeto, ErrorInstalador> {
    if mcp.obtener("mcpServers").is_none_or(Valor::es_nulo) {
        mcp.insertar("mcpServers", Valor::Objeto(Objeto::new()));
    }
    match mcp.obtener_mut("mcpServers") {
        Some(Valor::Objeto(o)) => Ok(o),
        _ => Err(ErrorInstalador::Estructura {
            ruta: ruta.to_string(),
            detalle: "el campo `mcpServers` no es un objeto".to_string(),
        }),
    }
}

/// ¿Es `entrada` exactamente el registro de ESTA instalación (mismo programa, con las rutas
/// normalizadas, y mismos argumentos)? Es la única definición de «ya está registrado»: la comparten
/// el `.mcp.json` del proyecto y el registro de nivel usuario, para que no discrepen.
fn es_el_registro_actual(entrada: &Valor, command: &str, args: &[String]) -> bool {
    let mismo_comando = entrada
        .campo("command")
        .is_some_and(|c| norm_path(&a_cadena_js(c)) == norm_path(command));
    let mismos_args = entrada.campo("args").is_some_and(|a| {
        escribir(a).ok()
            == escribir(&Valor::Lista(
                args.iter().map(|x| Valor::Texto(x.clone())).collect(),
            ))
            .ok()
    });
    mismo_comando && mismos_args
}

/// Resultado de [`registrar_en_servidores`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Registro {
    /// La entrada se ha creado o actualizado.
    Escrito,
    /// Ya era exactamente el registro de esta instalación: no hay nada que escribir.
    SinCambios,
    /// Había una entrada con nuestro nombre que NO es de Engram (lleva su `command`, o
    /// `undefined` si no tiene): no se toca.
    Ajeno(String),
}

/// DUEÑO ÚNICO de «¿la entrada `engram` de este mapa de servidores es nuestra y se puede
/// escribir?», compartido por el `.mcp.json` (`mcpServers`) y los ajustes de VS Code
/// (`claude.mcp.servers`): recibe el mapa contenedor, no el fichero, y la regla no se copia.
///
/// Causa raíz de que viva aquí: el instalador de Node sobrescribía a ciegas una entrada `engram`
/// ajena y, al llevar la regla de «respetar lo ajeno» solo al `.mcp.json`, VS Code seguía pisando
/// la configuración del usuario (M8-09, D-717). Entrada ausente o reconocible
/// ([`reconocer_servidor_mcp`], que cubre la forma 4.x `node …/src/server.js` y la 5.0
/// `…/bin/engram mcp`): se crea o actualiza. Ajena: intacta.
///
/// `env_fijo`: `None` conserva el `env` que el usuario hubiera añadido a mano (`.mcp.json`);
/// `Some` lo impone entero (VS Code necesita `ENGRAM_ROOT` apuntando a esta instalación).
pub fn registrar_en_servidores(
    servidores: &mut Objeto,
    command: String,
    args: Vec<String>,
    env_fijo: Option<Objeto>,
) -> Registro {
    let actual = servidores
        .obtener(CLAVE_SERVIDOR_MCP)
        .filter(|c| es_verdadero_js(c))
        .cloned();
    if let Some(cur) = &actual {
        if reconocer_servidor_mcp(cur).is_none() {
            let comando = cur.campo("command").map_or_else(
                || "undefined".to_string(),
                |c| escribir(c).unwrap_or_default(),
            );
            return Registro::Ajeno(comando);
        }
        // Idempotente cuando YA está correcto (mismo command y args y, si se impone, mismo env).
        let env_igual = env_fijo
            .as_ref()
            .is_none_or(|e| cur.campo("env") == Some(&Valor::Objeto(e.clone())));
        if env_igual && es_el_registro_actual(cur, &command, &args) {
            return Registro::SinCambios;
        }
    }
    // Crea o ACTUALIZA (repetible: tras mover el repositorio o subir de versión corrige command y
    // args), conservando el `env` que el usuario hubiera añadido a mano si no se impone uno.
    let impone_env = env_fijo.is_some();
    let mut env = env_fijo.map_or_else(
        || {
            actual
                .as_ref()
                .and_then(|c| c.campo("env"))
                .filter(|e| es_verdadero_js(e))
                .cloned()
                .unwrap_or_else(|| Valor::Objeto(Objeto::new()))
        },
        Valor::Objeto,
    );
    // Pasar de la 4.x a la 5.0 no puede heredar su base ni sus rutas (`env_heredado`): la 5.0
    // abriría la base vieja. Una entrada que ya era del ejecutable conserva su `env` íntegro.
    let mut vaciado = false;
    if let (false, Some(cur), Valor::Objeto(e)) = (impone_env, &actual, &mut env) {
        if reconocer_servidor_mcp(cur) == Some(Forma::Node) {
            let quito = super::env_heredado::depurar(e, raiz_node_de_servidor(cur).as_deref());
            vaciado = quito && e.is_empty();
        }
    }
    let mut entrada = Objeto::new();
    entrada.insertar("command", Valor::Texto(command));
    entrada.insertar(
        "args",
        Valor::Lista(args.into_iter().map(Valor::Texto).collect()),
    );
    // Un `env` que solo tenía lo heredado de la 4.x no deja un `"env": {}` que el usuario no puso.
    if !vaciado {
        entrada.insertar("env", env);
    }
    servidores.insertar(CLAVE_SERVIDOR_MCP, Valor::Objeto(entrada));
    Registro::Escrito
}

/// Registra el servidor en un `.mcp.json` ya leído. Devuelve `true` si cambió algo (y hay que
/// escribir) y los avisos que Node escribía durante la fusión.
///
/// # Errors
///
/// [`ErrorInstalador::Estructura`] si la sección de servidores existe y no es un objeto.
pub fn fusionar_servidor(
    entorno: &Entorno,
    ruta: &str,
    mcp: &mut Objeto,
    avisos: &mut Vec<String>,
) -> Result<bool, ErrorInstalador> {
    let (command, args) = servidor_mcp(entorno.plataforma, &entorno.bin());
    let servidores = objeto_servidores(ruta, mcp)?;
    renombrar_clave_antigua(servidores);
    Ok(
        match registrar_en_servidores(servidores, command, args, None) {
            Registro::Escrito => true,
            Registro::SinCambios => false,
            Registro::Ajeno(comando) => {
                avisos.push(format!(
                    "El servidor MCP \"{CLAVE_SERVIDOR_MCP}\" del .mcp.json no es el de SUGO Engram ({comando}): no se toca."
                ));
                false
            }
        },
    )
}

/// Ruta del `~/.claude.json`, el estado propio de Claude Code.
fn ruta_claude_json(entorno: &Entorno) -> String {
    ruta_claude_json_en(entorno.plataforma, &entorno.home)
}

/// [`ruta_claude_json`] sin entorno.
pub(super) fn ruta_claude_json_en(plataforma: Plataforma, home: &str) -> String {
    unir(plataforma, &[home, ".claude.json"])
}

/// El `~/.claude.json` entero (solo lectura: es estado propio de Claude Code y NUNCA se reescribe).
/// `Ok(None)` si no existe; `Err` si no se puede leer o no es JSON. Único lector del fichero: lo
/// usan el registro de nivel usuario y los proyectos que conoce Claude Code.
pub(super) fn leer_claude_json(plataforma: Plataforma, home: &str) -> Result<Option<Valor>, ()> {
    let Some(texto) = leer_texto(&ruta_claude_json_en(plataforma, home)).map_err(|_| ())? else {
        return Ok(None);
    };
    leer(sin_bom(&texto)).map(Some).map_err(|_| ())
}

/// `mcpServers` del `~/.claude.json` (solo lectura). El fichero es de Claude Code y se llena de
/// estado propio: nunca se reescribe. Sin fichero o sin esa clave es «sin servidores»; `Err` si es
/// ilegible (el que pregunta decide qué hacer: instalar lo ignora, desinstalar lo avisa porque no
/// puede saber si hay un registro nuestro).
pub(super) fn leer_servidores_de_usuario(entorno: &Entorno) -> Result<Valor, ()> {
    let vacio = Valor::Objeto(Objeto::new());
    let Some(v) = leer_claude_json(entorno.plataforma, &entorno.home)? else {
        return Ok(vacio);
    };
    Ok(v.campo("mcpServers")
        .filter(|s| es_verdadero_js(s))
        .cloned()
        .unwrap_or(vacio))
}

/// Como [`leer_servidores_de_usuario`] para el instalador: ilegible equivale a «sin servidores»,
/// con aviso.
fn servidores_de_usuario(cx: &mut Contexto) -> Valor {
    leer_servidores_de_usuario(cx.entorno).unwrap_or_else(|()| {
        cx.consola.log(
            Nivel::Aviso,
            &format!(
                "JSON ilegible en {}: se ignora (el instalador no lo modifica).",
                ruta_claude_json(cx.entorno)
            ),
        );
        Valor::Objeto(Objeto::new())
    })
}

/// Argumentos de `claude` que registran el servidor a nivel usuario. Las opciones van ANTES del
/// nombre y el programa tras `--`, que es la forma oficial: sin el separador, `claude` tomaría el
/// `mcp` de nuestros argumentos como una orden suya.
fn args_registro(command: &str, args: &[String]) -> Vec<String> {
    let mut v: Vec<String> = ["mcp", "add", "--scope", "user", CLAVE_SERVIDOR_MCP, "--"]
        .iter()
        .map(|a| (*a).to_string())
        .collect();
    v.push(command.to_string());
    v.extend(args.iter().cloned());
    v
}

/// Argumentos de `claude` que retiran el servidor del nivel usuario (paso previo de una
/// sustitución: `claude mcp add` se niega a pisar un nombre que ya existe).
fn args_retirada() -> Vec<String> {
    ["mcp", "remove", CLAVE_SERVIDOR_MCP, "--scope", "user"]
        .iter()
        .map(|a| (*a).to_string())
        .collect()
}

/// La orden como la tecleará el usuario: `claude` y los argumentos, entrecomillando el que lleva
/// espacios (una carpeta de instalación bajo un nombre de usuario con espacios).
fn texto_orden(args: &[String]) -> String {
    let mut t = "claude".to_string();
    for a in args {
        t.push(' ');
        if a.contains(' ') {
            t.push('"');
            t.push_str(a);
            t.push('"');
        } else {
            t.push_str(a);
        }
    }
    t
}

/// ¿Es imposible lanzar `claude` porque no se encuentra en ningún sitio? Distingue «no hay
/// programa» (el usuario tiene que abrir un terminal con `claude` o instalarlo) de «el programa
/// falló». Lo decide el dueño de la búsqueda, con el PATH y el `home` del entorno.
fn sin_ejecutable(entorno: &Entorno) -> bool {
    de_entorno(entorno) == Ubicacion::Ninguna
}

/// Ejecuta una orden de `claude` por la costura del entorno.
fn lanzar_claude(entorno: &Entorno, args: &[String]) -> Option<String> {
    let referencias: Vec<&str> = args.iter().map(String::as_str).collect();
    (entorno.ejecutor_claude)(&referencias)
}

/// Lanza el alta oficial del servidor a nivel usuario y, si sale bien, lo anota en la consola.
/// `true` si quedó registrado. Es el único sitio que ejecuta `claude mcp add` del servidor propio:
/// el alta inicial y la sustitución comparten así el mensaje de éxito.
fn alta_en_usuario(cx: &mut Contexto, alta: &[String]) -> bool {
    if lanzar_claude(cx.entorno, alta).is_none() {
        return false;
    }
    cx.consola.log(
        Nivel::Info,
        &format!(
            "MCP registrado a nivel usuario (todos tus proyectos) con `{}`.",
            texto_orden(alta)
        ),
    );
    true
}

/// Registra el servidor a nivel usuario con la orden oficial cuando NO había registro previo.
/// `true` si quedó registrado. Si no, avisa con la orden EXACTA para que la ejecute el usuario:
/// nunca se escribe `~/.claude.json` a mano.
fn registrar_en_usuario(cx: &mut Contexto) -> bool {
    let (command, args) = servidor_mcp(cx.entorno.plataforma, &cx.entorno.bin());
    let alta = args_registro(&command, &args);
    if alta_en_usuario(cx, &alta) {
        return true;
    }
    let causa = if sin_ejecutable(cx.entorno) {
        format!("{SIN_EJECUTABLE}:")
    } else {
        "No se pudo registrar el MCP a nivel usuario con `claude`:".to_string()
    };
    cx.consola.log(
        Nivel::Aviso,
        &format!(
            "{causa} el instalador no escribe ~/.claude.json a mano. Para tener recall/remember en todos tus proyectos, ejecuta `{}` en un terminal donde `claude` funcione.",
            texto_orden(&alta)
        ),
    );
    false
}

/// Orden de alta que repone `anterior` (la entrada `engram` que leyó el instalador de
/// `~/.claude.json` antes de sustituirla). `None` si no trae un `command` de texto, algo que el
/// reconocimiento previo ya exige: es defensa ante un cambio de esa regla, no un caso esperado.
fn args_de_reposicion(anterior: &Valor) -> Option<Vec<String>> {
    let command = anterior.campo("command")?.como_texto()?;
    let args: Vec<String> = anterior
        .campo("args")
        .and_then(Valor::como_lista)
        .map(|l| {
            l.iter()
                .filter_map(|a| a.como_texto().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    Some(args_registro(command, &args))
}

/// Claves de `env` del registro anterior (sin valores: pueden ser secretos). La reposición solo
/// conserva `command` y `args`: `claude mcp add -e` es variádico y se come el nombre del servidor
/// si no se coloca con cuidado, y no se arriesga una orden que no se puede comprobar aquí.
fn claves_de_env(anterior: &Valor) -> Vec<String> {
    anterior
        .campo("env")
        .and_then(Valor::como_objeto)
        .map(|o| o.iter().map(|(k, _)| k.to_string()).collect())
        .unwrap_or_default()
}

/// Sustituye el registro de nivel usuario (`remove` + `add`) sin dejar al cliente sin servidor.
///
/// Causa raíz que cierra (D-703): `claude mcp add` se niega a pisar un nombre existente, así que
/// sustituir exige retirar primero; si el alta fallaba tras la retirada solo se avisaba y el
/// instalador seguía como si nada, con `engram` desaparecido del cliente. Ahora, si el alta falla,
/// se repone el registro anterior (con `anterior`, leído ANTES de retirar: no hay segundo camino de
/// lectura) y el fallo se propaga como error tipado, de modo que la acción sale fallida, el
/// instalador termina con código de error y el mensaje dice si el cliente conserva su registro.
///
/// # Errors
/// Siempre que la sustitución no se completa: `remove` fallido (el registro sigue como estaba),
/// `add` fallido con reposición lograda, o `add` fallido con reposición fallida (sin registro).
fn sustituir_registro_de_usuario(
    cx: &mut Contexto,
    anterior: &Valor,
) -> Result<(), ErrorInstalador> {
    let (command, args) = servidor_mcp(cx.entorno.plataforma, &cx.entorno.bin());
    let alta = args_registro(&command, &args);
    let retirada = args_retirada();
    if lanzar_claude(cx.entorno, &retirada).is_none() {
        // Causa raíz (traslado desde Node con Claude Code solo como extensión de editor): sin
        // `claude` localizable el servidor MCP SIGUE lanzando la instalación antigua mientras los
        // hooks ya van a esta, y el remedio «ejecuta claude mcp…» no le sirve a quien no tiene
        // `claude` en un terminal. Se dice qué pasa, por qué y qué hacer, y sigue siendo un error.
        let manual = format!(
            "`{}` y luego `{}`",
            texto_orden(&retirada),
            texto_orden(&alta)
        );
        return Err(ErrorInstalador::Externo(if sin_ejecutable(cx.entorno) {
            format!(
                "El servidor MCP de Claude Code SIGUE apuntando a la instalación antigua. {SIN_EJECUTABLE}. Abre un terminal donde `claude` funcione (o instálalo) y repite el instalador, que es idempotente; o sustitúyelo a mano con {manual}."
            )
        } else {
            format!(
                "No se pudo retirar el registro anterior del MCP con `claude`: sigue como estaba. Para sustituirlo, ejecuta {manual}."
            )
        }));
    }
    if alta_en_usuario(cx, &alta) {
        return Ok(());
    }
    let reposicion = args_de_reposicion(anterior);
    if let Some(r) = reposicion
        .as_deref()
        .filter(|r| lanzar_claude(cx.entorno, r).is_some())
    {
        let claves = claves_de_env(anterior);
        let env = if claves.is_empty() {
            String::new()
        } else {
            format!(
                " Ojo: la reposición no conserva sus variables de entorno ({}); vuelve a darlas con `claude mcp add -e`.",
                claves.join(", ")
            )
        };
        return Err(ErrorInstalador::Externo(format!(
            "No se pudo registrar el MCP nuevo con `claude`: se ha repuesto el registro anterior (`{}`).{env} Para sustituirlo, ejecuta `{}` y luego `{}`.",
            texto_orden(r),
            texto_orden(&retirada),
            texto_orden(&alta)
        )));
    }
    let anterior_a_mano = reposicion
        .as_deref()
        .map(|r| format!(" (o, para recuperar el anterior, `{}`)", texto_orden(r)))
        .unwrap_or_default();
    Err(ErrorInstalador::Externo(format!(
        "ATENCIÓN: se retiró el registro anterior del MCP pero no se pudo registrar el nuevo ni reponer el anterior: Claude Code se ha quedado SIN el servidor engram. Ejecuta `{}`{anterior_a_mano}.",
        texto_orden(&alta)
    )))
}

/// Deja ordenado el `.mcp.json` del proyecto cuando `engram` ya vive a nivel usuario: retira el
/// residuo de la clave antigua (se saltaba este ámbito sin borrarlo y el aviso de cambio de marca
/// insistía en falso) y pone al día una entrada NUESTRA en forma vieja o con otra ruta, porque la
/// del proyecto manda sobre la de usuario y, sin migrarla, seguiría lanzando Node dentro de esa
/// carpeta. Una entrada ajena no se toca.
fn ordenar_proyecto(cx: &mut Contexto, ruta: &str) -> Result<(), ErrorInstalador> {
    let (mut proyecto, formato) = leer_objeto_json(cx, ruta)?;
    let hay_residuo = proyecto
        .obtener("mcpServers")
        .and_then(Valor::como_objeto)
        .is_some_and(|s| s.obtener(CLAVE_ANTIGUA).is_some_and(es_verdadero_js));
    if hay_residuo {
        if let Some(Valor::Objeto(s)) = proyecto.obtener_mut("mcpServers") {
            s.eliminar(CLAVE_ANTIGUA);
        }
    }
    let (command, args) = servidor_mcp(cx.entorno.plataforma, &cx.entorno.bin());
    let desfasada = proyecto
        .obtener("mcpServers")
        .and_then(Valor::como_objeto)
        .and_then(|s| s.obtener(CLAVE_SERVIDOR_MCP))
        .is_some_and(|e| {
            reconocer_servidor_mcp(e).is_some() && !es_el_registro_actual(e, &command, &args)
        });
    let migrada = desfasada && fusionar_servidor(cx.entorno, ruta, &mut proyecto, &mut Vec::new())?;
    if hay_residuo || migrada {
        escribir_json_con_formato(cx.entorno, ruta, &Valor::Objeto(proyecto), formato)?;
    }
    if hay_residuo {
        cx.consola.log(
            Nivel::Info,
            "Residuo \"miura-recall\" eliminado del .mcp.json del proyecto (engram vive a nivel usuario).",
        );
    }
    if migrada {
        cx.consola.log(
            Nivel::Info,
            "Entrada \"engram\" del .mcp.json del proyecto puesta al día (forma actual del ejecutable).",
        );
    }
    Ok(())
}

/// Aplica la acción: deja `engram` registrado a nivel usuario con la orden oficial de Claude Code
/// y, solo si eso no es posible, en el `.mcp.json` del workspace.
///
/// Devuelve [`Cierre::ConAviso`] solo cuando no se pudo registrar en `claude` y el servidor queda
/// únicamente en el `.mcp.json` (el aviso con la orden ya salió): el cierre del paso no puede
/// llevar entonces el ✅ de lo hecho.
///
/// # Errors
///
/// [`ErrorInstalador`] si falla el registro de nivel usuario o, en su defecto, la lectura, fusión y
/// escritura del `.mcp.json` (no UTF-8, JSON inválido, raíz que no es un objeto o fallo de
/// escritura).
pub fn aplicar(cx: &mut Contexto, ruta: &str) -> Result<Cierre, ErrorInstalador> {
    let usuario = servidores_de_usuario(cx);
    let del_usuario = |k: &str| usuario.campo(k).filter(|v| es_verdadero_js(v));
    if let Some(engram) = del_usuario(CLAVE_SERVIDOR_MCP) {
        let (command, args) = servidor_mcp(cx.entorno.plataforma, &cx.entorno.bin());
        if reconocer_servidor_mcp(engram).is_none() {
            // Entrada ajena: no se toca. No dupliques el MCP entre ámbitos: con `engram` a nivel
            // USUARIO ya es transversal.
            cx.consola.log(
                Nivel::Info,
                "MCP ya registrado a nivel usuario (engram, cross-proyecto) → no se duplica a nivel proyecto.",
            );
        } else if es_el_registro_actual(engram, &command, &args) {
            cx.consola.log(
                Nivel::Info,
                "MCP ya registrado a nivel usuario con esta instalación (engram, cross-proyecto): no se repite.",
            );
        } else {
            cx.consola.log(
                Nivel::Info,
                "MCP de nivel usuario con otra ruta o la forma vieja (Node): se sustituye con la orden oficial.",
            );
            sustituir_registro_de_usuario(cx, engram)?;
        }
        return ordenar_proyecto(cx, ruta).map(|()| Cierre::Completo);
    }
    if del_usuario(CLAVE_ANTIGUA).is_some() {
        cx.consola.log(
            Nivel::Aviso,
            "Server viejo \"miura-recall\" a nivel usuario: renómbralo a \"engram\" en ~/.claude.json (o `claude mcp remove miura-recall` + `add engram`) para no duplicar.",
        );
    }
    if registrar_en_usuario(cx) {
        return ordenar_proyecto(cx, ruta).map(|()| Cierre::Completo);
    }
    // Sin registro de usuario: se mantiene el del proyecto para que Claude Code lo cargue al menos
    // en esta carpeta mientras el usuario ejecuta la orden de arriba.
    let (mut mcp, formato) = leer_objeto_json(cx, ruta)?;
    let mut avisos = Vec::new();
    let cambia = fusionar_servidor(cx.entorno, ruta, &mut mcp, &mut avisos)?;
    for a in &avisos {
        cx.consola.log(Nivel::Aviso, a);
    }
    if cambia {
        escribir_json_con_formato(cx.entorno, ruta, &Valor::Objeto(mcp), formato)?;
    }
    Ok(Cierre::ConAviso)
}

/// Qué hay bajo la clave `engram` de un `mcpServers`, respecto a ESTA instalación.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Entrada {
    /// No hay entrada.
    Ninguna,
    /// Es el registro de esta instalación (mismo programa y argumentos): se puede retirar.
    Nuestra,
    /// Lleva nuestro nombre pero no es el de esta instalación (otra carpeta, la forma vieja de
    /// Node, una edición del usuario): no se puede atribuir con certeza y no se toca.
    Otra,
}

/// Clasifica la entrada `engram` de un `mcpServers` ya leído. Una sola regla para el `.mcp.json`
/// del workspace y el registro de nivel usuario: la de [`es_el_registro_actual`].
fn clasificar(servidores: Option<&Valor>, command: &str, args: &[String]) -> Entrada {
    match servidores
        .and_then(|s| s.campo(CLAVE_SERVIDOR_MCP))
        .filter(|e| es_verdadero_js(e))
    {
        None => Entrada::Ninguna,
        Some(e)
            if reconocer_servidor_mcp(e).is_some() && es_el_registro_actual(e, command, args) =>
        {
            Entrada::Nuestra
        }
        Some(_) => Entrada::Otra,
    }
}

/// Quita de un JSON ya leído la entrada de esta instalación del mapa de servidores que vive bajo
/// `clave` (`mcpServers` en el `.mcp.json`, `claude.mcp.servers` en los ajustes de VS Code): inverso
/// de [`fusionar_servidor`]. Si el mapa queda vacío por ello, también se quita su clave. `true` si
/// cambió algo.
pub(super) fn retirar_servidor(
    ruta: &str,
    json: &mut Objeto,
    clave: &str,
    command: &str,
    args: &[String],
) -> Result<bool, ErrorInstalador> {
    match json.obtener(clave) {
        None | Some(Valor::Nulo) => return Ok(false),
        Some(Valor::Objeto(_)) => {}
        Some(_) => {
            return Err(ErrorInstalador::Estructura {
                ruta: ruta.to_string(),
                detalle: format!("el campo `{clave}` no es un objeto"),
            })
        }
    }
    if clasificar(json.obtener(clave), command, args) != Entrada::Nuestra {
        return Ok(false);
    }
    let vacio = match json.obtener_mut(clave) {
        Some(Valor::Objeto(s)) => {
            s.eliminar(CLAVE_SERVIDOR_MCP);
            s.is_empty()
        }
        _ => false,
    };
    if vacio {
        json.eliminar(clave);
    }
    Ok(true)
}

/// Acciones de desinstalación sobre un JSON que lleva un mapa de servidores MCP bajo `clave`: la
/// retirada de nuestra entrada y, si lleva nuestro nombre pero no es de esta instalación, el
/// «revisar a mano». Compartida por el `.mcp.json` y por los ajustes de VS Code.
pub(super) fn planificar_retirada_en(
    entorno: &Entorno,
    titulo: &str,
    ruta: &str,
    clave: &str,
    efecto: Efecto,
) -> Vec<Accion> {
    let (command, args) = servidor_mcp(entorno.plataforma, &entorno.bin());
    let calculo = calcular_retirada(ruta, &entorno.bin(), |o| {
        retirar_servidor(ruta, o, clave, &command, &args)
    });
    let mut acciones = Vec::new();
    if calculo == Calculo::Nada {
        let otra = matches!(examinar_json(ruta), Ok(Examen::Objeto(o, _))
            if clasificar(o.obtener(clave), &command, &args) == Entrada::Otra);
        if otra {
            acciones.push(Accion::manual(
                titulo,
                ruta,
                "la entrada «engram» no es la de esta instalación (otra carpeta o editada): no se toca",
            ));
        }
    }
    acciones.extend(Accion::de_retirada(
        titulo,
        ruta,
        "quitar la entrada «engram» de esta instalación; los demás servidores no se tocan (copia previa a .bak-<fecha>)",
        calculo,
        efecto,
    ));
    acciones
}

/// Aplica la retirada de nuestra entrada del mapa de servidores de `clave`.
pub(super) fn aplicar_retirada_en(
    cx: &mut Contexto,
    ruta: &str,
    clave: &str,
) -> Result<(), ErrorInstalador> {
    let (command, args) = servidor_mcp(cx.entorno.plataforma, &cx.entorno.bin());
    aplicar_retirada_json(cx, ruta, |o| {
        retirar_servidor(ruta, o, clave, &command, &args)
    })
}

/// Planifica la desinstalación del servidor MCP de NIVEL USUARIO (se retira con la orden oficial,
/// nunca editando `~/.claude.json`); el `.mcp.json` de cada carpeta es de [`planificar_retirada_de_carpeta`].
/// Lo que lleva nuestro nombre pero no es de esta instalación sale como «revisar a mano».
pub fn planificar_retirada_de_usuario(entorno: &Entorno) -> Vec<Accion> {
    let (command, args) = servidor_mcp(entorno.plataforma, &entorno.bin());
    let mut acciones = Vec::new();

    let usuario = ruta_claude_json(entorno);
    match leer_servidores_de_usuario(entorno) {
        // Causa raíz (3): ilegible salía como un «revisar a mano» que contaba como bien y el motor
        // se borraba con el registro aún vivo. Ahora sigue la regla de todos los ilegibles de la
        // desinstalación (`respaldo::calcular_retirada`): si menciona esta instalación se retiene
        // el motor; si no, no es nuestro.
        Err(()) => {
            let bin = entorno.bin();
            if menciona_la_instalacion(&leer_texto_laxo(&usuario), &bin) {
                acciones.push(Accion::retenida(
                    "Registro MCP de nivel usuario",
                    &usuario,
                    "no es un JSON legible",
                    &bin,
                ));
            }
        }
        Ok(servidores) => match clasificar(Some(&servidores), &command, &args) {
            Entrada::Ninguna => {}
            Entrada::Nuestra => acciones.push(Accion {
                titulo: "Registro MCP de nivel usuario".to_string(),
                ruta: usuario,
                tipo: Tipo::Retirar,
                descripcion: format!(
                    "{} (la orden oficial de Claude Code: ~/.claude.json es suyo y no se edita a mano)",
                    texto_orden(&args_retirada())
                ),
                efecto: Efecto::RetirarMcpUsuario,
            }),
            Entrada::Otra => acciones.push(Accion::manual(
                "Registro MCP de nivel usuario",
                &usuario,
                "el servidor «engram» registrado no es el de esta instalación (otra carpeta o editado): no se toca; si sobra, `claude mcp remove engram --scope user`",
            )),
        },
    }

    acciones
}

/// Planifica la retirada de nuestra entrada del `.mcp.json` de `carpeta`. Único dueño de esa regla:
/// la comparten la carpeta de trabajo y todas las demás carpetas de proyecto.
pub fn planificar_retirada_de_carpeta(entorno: &Entorno, carpeta: &str) -> Vec<Accion> {
    let ruta = ruta_mcp_json(entorno, carpeta);
    planificar_retirada_en(
        entorno,
        "Servidor MCP del .mcp.json del proyecto",
        &ruta,
        "mcpServers",
        Efecto::RetirarMcp { ruta: ruta.clone() },
    )
}

/// Aplica la retirada de la entrada del `.mcp.json` del workspace.
///
/// # Errors
///
/// [`ErrorInstalador`] si el fichero existe y no es UTF-8, no es JSON válido o su raíz no es un
/// objeto (no se escribe nada), o si falla la escritura.
pub fn aplicar_retirada(cx: &mut Contexto, ruta: &str) -> Result<(), ErrorInstalador> {
    aplicar_retirada_en(cx, ruta, "mcpServers")
}

/// Aplica la retirada del registro de nivel usuario con `claude mcp remove engram --scope user`.
/// Si `claude` no está o la orden falla, error con la orden EXACTA para el usuario: sin ella el
/// registro quedaría apuntando a un ejecutable que ya no existe.
///
/// # Errors
///
/// [`ErrorInstalador::Externo`] si `claude` no está o la orden falla; el mensaje lleva la orden
/// exacta para el usuario.
pub fn aplicar_retirada_usuario(cx: &mut Contexto) -> Result<(), ErrorInstalador> {
    let retirada = args_retirada();
    match lanzar_claude(cx.entorno, &retirada) {
        Some(_) => Ok(()),
        None => Err(ErrorInstalador::Externo(format!(
            "{} el registro MCP de nivel usuario sigue ahí. Ejecuta `{}` a mano en un terminal donde `claude` funcione.",
            if sin_ejecutable(cx.entorno) {
                format!("{SIN_EJECUTABLE}:")
            } else {
                "No se pudo retirar con `claude`:".to_string()
            },
            texto_orden(&retirada)
        ))),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::instalador::consola::Consola;
    use crate::instalador::entorno::{EjecutorClaude, Reloj};
    use crate::tuberia::Plataforma;
    use std::cell::RefCell;
    use std::rc::Rc;

    type Llamadas = Rc<RefCell<Vec<String>>>;

    /// `claude` de mentira: apunta cada orden (`mcp add ...`) y contesta como `respuesta`.
    fn falso(respuesta: Option<String>) -> (EjecutorClaude, Llamadas) {
        let llamadas: Llamadas = Rc::default();
        let anotadas = Rc::clone(&llamadas);
        let ejecutor: EjecutorClaude = Box::new(move |args| {
            anotadas.borrow_mut().push(args.join(" "));
            respuesta.clone()
        });
        (ejecutor, llamadas)
    }

    /// `claude` guionado: contesta a cada orden con la siguiente respuesta de `guion` (agotado
    /// el guion, `None`) y apunta las órdenes.
    fn guionado(guion: Vec<Option<String>>) -> (EjecutorClaude, Llamadas) {
        let llamadas: Llamadas = Rc::default();
        let anotadas = Rc::clone(&llamadas);
        let turnos = RefCell::new(guion.into_iter());
        let ejecutor: EjecutorClaude = Box::new(move |args| {
            anotadas.borrow_mut().push(args.join(" "));
            turnos.borrow_mut().next().flatten()
        });
        (ejecutor, llamadas)
    }

    /// Casa de pruebas: carpeta temporal con `home` y `ws`, y el `claude` falso dado.
    fn entorno(nombre: &str, ejecutor: EjecutorClaude) -> (Entorno, std::path::PathBuf) {
        let base = std::env::temp_dir().join(format!("engram-mcp-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("home")).unwrap();
        std::fs::create_dir_all(base.join("ws")).unwrap();
        let s = |p: &str| base.join(p).to_string_lossy().into_owned();
        let entorno = Entorno {
            plataforma: Plataforma::actual(),
            home: s("home"),
            cwd: s("ws"),
            cwd_origen: s("ws"),
            raiz: s("raiz"),
            variables: Default::default(),
            reloj: Reloj::escalonado(1_700_000_000_000, 1000),
            ejecutor_claude: ejecutor,
            sonda_gpu: Box::new(crate::inferencia::dispositivo::Sondeo::default),
            nombre_corto: Box::new(|_| None),
            editores: crate::instalador::extension_editor::MundoEditores::de_prueba(),
            path_usuario: crate::instalador::orden_en_path::MundoPath::de_prueba(),
            exe_actual: String::new(),
            version: "0.0.0".into(),
        };
        (entorno, base)
    }

    /// Aplica la acción y devuelve (salida de la consola, existe `.mcp.json`).
    fn aplicar_en(entorno: &Entorno, base: &std::path::Path) -> (String, bool) {
        let (mut consola, mem) = Consola::en_memoria();
        let ruta = base
            .join("ws")
            .join(".mcp.json")
            .to_string_lossy()
            .into_owned();
        aplicar(
            &mut Contexto {
                entorno,
                consola: &mut consola,
            },
            &ruta,
        )
        .unwrap();
        (mem.texto(), std::path::Path::new(&ruta).exists())
    }

    /// Un `claude` (fichero vacío) en la instalación nativa de usuario del `home` de pruebas: lo
    /// justo para que el localizador lo encuentre; la ejecución la hace el ejecutor de mentira.
    fn poner_claude_nativo(base: &std::path::Path) {
        let bin = base.join("home").join(".local").join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let nombre = if cfg!(windows) {
            "claude.exe"
        } else {
            "claude"
        };
        std::fs::write(bin.join(nombre), b"x").unwrap();
    }

    fn registrar_usuario(base: &std::path::Path, entrada: &str) {
        std::fs::write(
            base.join("home").join(".claude.json"),
            format!(r#"{{"mcpServers":{{"engram":{entrada}}}}}"#),
        )
        .unwrap();
    }

    #[test]
    fn sin_registro_previo_ejecuta_la_orden_oficial_y_no_toca_el_proyecto() {
        let (ejecutor, llamadas) = falso(Some(String::new()));
        let (e, base) = entorno("alta", ejecutor);
        let (salida, hay_mcp_json) = aplicar_en(&e, &base);
        let (command, _) = servidor_mcp(e.plataforma, &e.bin());
        assert_eq!(
            *llamadas.borrow(),
            [format!("mcp add --scope user engram -- {command} mcp")]
        );
        assert!(salida.contains("registrado a nivel usuario"), "{salida}");
        assert!(
            !hay_mcp_json,
            "con registro de usuario no se escribe el del proyecto"
        );
        // El `~/.claude.json` es del cliente: jamás se escribe a mano.
        assert!(!base.join("home").join(".claude.json").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Aplica el paso MCP por el mismo cauce que el instalador (`aplicar_plan`) y devuelve la
    /// salida de consola: el cierre del paso lo decide ese cauce, no `aplicar` a solas.
    fn cierre_del_paso(entorno: &Entorno, base: &std::path::Path) -> String {
        use crate::instalador::aplicar::aplicar_plan;
        let (mut consola, mem) = Consola::en_memoria();
        let ruta = base
            .join("ws")
            .join(".mcp.json")
            .to_string_lossy()
            .into_owned();
        let plan = crate::instalador::accion::Plan {
            acciones: vec![Accion {
                titulo: "Servidor MCP de Claude Code".to_string(),
                ruta: ruta.clone(),
                tipo: Tipo::Fusionar,
                descripcion: String::new(),
                efecto: Efecto::Mcp { ruta },
            }],
            ..Default::default()
        };
        let resumen = aplicar_plan(
            &mut Contexto {
                entorno,
                consola: &mut consola,
            },
            &plan,
        );
        assert_eq!(resumen.errores, 0);
        mem.texto()
    }

    #[test]
    fn sin_claude_el_paso_cierra_con_aviso_y_no_con_exito() {
        let (ejecutor, _) = falso(None);
        let (e, base) = entorno("cierre-aviso", ejecutor);
        let salida = cierre_del_paso(&e, &base);
        assert!(
            salida.contains("\u{26A0}\u{FE0F} Servidor MCP de Claude Code"),
            "{salida}"
        );
        assert!(
            !salida.contains("\u{2705} Servidor MCP de Claude Code"),
            "{salida}"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn con_claude_el_paso_cierra_con_exito() {
        let (ejecutor, _) = falso(Some(String::new()));
        let (e, base) = entorno("cierre-exito", ejecutor);
        let salida = cierre_del_paso(&e, &base);
        assert!(
            salida.contains("\u{2705} Servidor MCP de Claude Code"),
            "{salida}"
        );
        assert!(
            !salida.contains("\u{26A0}\u{FE0F} Servidor MCP"),
            "{salida}"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn sin_claude_ensena_la_orden_y_deja_el_mcp_json_del_proyecto() {
        let (ejecutor, llamadas) = falso(None);
        let (e, base) = entorno("sin-claude", ejecutor);
        let (salida, hay_mcp_json) = aplicar_en(&e, &base);
        assert_eq!(llamadas.borrow().len(), 1);
        assert!(
            salida.contains("No se ha encontrado el ejecutable de Claude Code"),
            "{salida}"
        );
        assert!(!salida.contains("¿está en el PATH?"), "{salida}");
        assert!(
            salida.contains("claude mcp add --scope user engram --"),
            "{salida}"
        );
        assert!(hay_mcp_json);
        assert!(!base.join("home").join(".claude.json").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Con `claude` localizable (aquí, la instalación nativa de usuario) un fallo de la orden se
    /// cuenta como fallo de la orden y NO como «no hay Claude Code».
    #[test]
    fn con_claude_localizable_un_fallo_no_dice_que_no_se_encuentra() {
        let (ejecutor, _) = falso(None);
        let (e, base) = entorno("claude-falla", ejecutor);
        poner_claude_nativo(&base);
        let (salida, _) = aplicar_en(&e, &base);
        assert!(
            salida.contains("No se pudo registrar el MCP a nivel usuario con `claude`:"),
            "{salida}"
        );
        assert!(!salida.contains("No se ha encontrado"), "{salida}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn ya_registrado_igual_no_repite() {
        let (ejecutor, llamadas) = falso(Some(String::new()));
        let (e, base) = entorno("igual", ejecutor);
        let (command, args) = servidor_mcp(e.plataforma, &e.bin());
        let entrada = escribir(&Valor::Objeto({
            let mut o = Objeto::new();
            o.insertar("command", Valor::Texto(command));
            o.insertar(
                "args",
                Valor::Lista(args.into_iter().map(Valor::Texto).collect()),
            );
            o
        }))
        .unwrap();
        registrar_usuario(&base, &entrada);
        let (salida, _) = aplicar_en(&e, &base);
        assert!(llamadas.borrow().is_empty(), "no debe ejecutar nada");
        assert!(salida.contains("no se repite"), "{salida}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn con_otra_ruta_o_forma_vieja_sustituye_con_remove_y_add() {
        let (ejecutor, llamadas) = falso(Some(String::new()));
        let (e, base) = entorno("otra-ruta", ejecutor);
        registrar_usuario(
            &base,
            r#"{"command":"node","args":["C:/viejo/src/server.js"]}"#,
        );
        aplicar_en(&e, &base);
        let l = llamadas.borrow();
        assert_eq!(l.len(), 2, "{l:?}");
        assert_eq!(l[0], "mcp remove engram --scope user");
        assert!(l[1].starts_with("mcp add --scope user engram -- "), "{l:?}");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Aplica la acción esperando el error de sustitución y devuelve su texto.
    fn aplicar_fallando(entorno: &Entorno, base: &std::path::Path) -> String {
        let (mut consola, _) = Consola::en_memoria();
        let ruta = base
            .join("ws")
            .join(".mcp.json")
            .to_string_lossy()
            .into_owned();
        let Err(e) = aplicar(
            &mut Contexto {
                entorno,
                consola: &mut consola,
            },
            &ruta,
        ) else {
            panic!("debía fallar la sustitución");
        };
        assert!(matches!(e, ErrorInstalador::Externo(_)), "{e:?}");
        e.to_string()
    }

    const REGISTRO_VIEJO: &str =
        r#"{"command":"node","args":["C:/viejo/src/server.js"],"env":{"CLAVE":"secreto"}}"#;

    #[test]
    fn remove_ok_add_falla_y_se_repone_el_registro_anterior() {
        let vacio = Some(String::new());
        let (ejecutor, llamadas) = guionado(vec![vacio.clone(), None, vacio]);
        let (e, base) = entorno("repone", ejecutor);
        registrar_usuario(&base, REGISTRO_VIEJO);
        let mensaje = aplicar_fallando(&e, &base);
        let l = llamadas.borrow();
        assert_eq!(l.len(), 3, "{l:?}");
        assert_eq!(l[0], "mcp remove engram --scope user");
        assert_eq!(
            l[2],
            "mcp add --scope user engram -- node C:/viejo/src/server.js"
        );
        assert!(
            mensaje.contains("se ha repuesto el registro anterior"),
            "{mensaje}"
        );
        // Dice qué no se conserva, pero nunca el valor (puede ser un secreto).
        assert!(
            mensaje.contains("CLAVE") && !mensaje.contains("secreto"),
            "{mensaje}"
        );
        assert!(
            mensaje.contains("claude mcp remove engram --scope user"),
            "{mensaje}"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn remove_ok_add_falla_y_la_reposicion_falla_avisa_de_que_no_hay_servidor() {
        let (ejecutor, llamadas) = guionado(vec![Some(String::new()), None, None]);
        let (e, base) = entorno("sin-reposicion", ejecutor);
        registrar_usuario(&base, REGISTRO_VIEJO);
        let mensaje = aplicar_fallando(&e, &base);
        assert_eq!(llamadas.borrow().len(), 3);
        assert!(mensaje.contains("SIN el servidor engram"), "{mensaje}");
        assert!(
            mensaje.contains("claude mcp add --scope user engram -- "),
            "{mensaje}"
        );
        assert!(mensaje.contains("node C:/viejo/src/server.js"), "{mensaje}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn si_el_remove_falla_no_se_intenta_el_add_y_el_registro_sigue() {
        let (ejecutor, llamadas) = guionado(vec![None]);
        let (e, base) = entorno("remove-falla", ejecutor);
        registrar_usuario(&base, REGISTRO_VIEJO);
        let mensaje = aplicar_fallando(&e, &base);
        assert_eq!(*llamadas.borrow(), ["mcp remove engram --scope user"]);
        // Sin `claude` en ningún sitio: se dice que SIGUE en la instalación antigua, por qué y qué
        // hacer, sin el «¿está en el PATH?» a secas (que no le sirve a quien solo tiene la
        // extensión del editor).
        assert!(
            mensaje.contains("SIGUE apuntando a la instalación antigua"),
            "{mensaje}"
        );
        assert!(
            mensaje.contains("ni en el PATH ni en la extensión de tu editor"),
            "{mensaje}"
        );
        assert!(mensaje.contains("repite el instalador"), "{mensaje}");
        assert!(!mensaje.contains("¿está en el PATH?"), "{mensaje}");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Con `claude` localizable que falla al retirar: el registro sigue como estaba y el mensaje
    /// es el de siempre, sin acusar de que no se encuentra el programa.
    #[test]
    fn si_el_remove_falla_con_claude_localizable_sigue_como_estaba() {
        let (ejecutor, llamadas) = guionado(vec![None]);
        let (e, base) = entorno("remove-falla-con-claude", ejecutor);
        poner_claude_nativo(&base);
        registrar_usuario(&base, REGISTRO_VIEJO);
        let mensaje = aplicar_fallando(&e, &base);
        assert_eq!(llamadas.borrow().len(), 1);
        assert!(mensaje.contains("sigue como estaba"), "{mensaje}");
        assert!(!mensaje.contains("No se ha encontrado"), "{mensaje}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn la_sustitucion_feliz_no_devuelve_error() {
        let (ejecutor, llamadas) = guionado(vec![Some(String::new()), Some(String::new())]);
        let (e, base) = entorno("feliz", ejecutor);
        registrar_usuario(&base, REGISTRO_VIEJO);
        let (salida, _) = aplicar_en(&e, &base);
        assert_eq!(llamadas.borrow().len(), 2);
        assert!(salida.contains("registrado a nivel usuario"), "{salida}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn una_entrada_ajena_no_se_toca() {
        let (ejecutor, llamadas) = falso(Some(String::new()));
        let (e, base) = entorno("ajena", ejecutor);
        registrar_usuario(&base, r#"{"command":"otro-programa","args":[]}"#);
        aplicar_en(&e, &base);
        assert!(llamadas.borrow().is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn la_orden_manual_entrecomilla_lo_que_lleva_espacios() {
        let a = args_registro("C:/Mis Cosas/engram.exe", &["mcp".to_string()]);
        assert_eq!(
            texto_orden(&a),
            r#"claude mcp add --scope user engram -- "C:/Mis Cosas/engram.exe" mcp"#
        );
    }

    #[test]
    fn un_claude_json_con_bom_se_lee() {
        let (ejecutor, llamadas) = falso(Some(String::new()));
        let (e, base) = entorno("bom", ejecutor);
        std::fs::write(
            base.join("home").join(".claude.json"),
            "\u{feff}{\"mcpServers\":{\"engram\":{\"command\":\"otro\"}}}",
        )
        .unwrap();
        aplicar_en(&e, &base);
        assert!(
            llamadas.borrow().is_empty(),
            "la entrada ajena se vio pese al BOM"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn con_registro_de_usuario_una_entrada_nuestra_vieja_del_proyecto_se_pone_al_dia() {
        let (ejecutor, _) = falso(Some(String::new()));
        let (e, base) = entorno("proyecto-viejo", ejecutor);
        std::fs::write(
            base.join("ws").join(".mcp.json"),
            r#"{"mcpServers":{"engram":{"command":"node","args":["C:/viejo/src/server.js"],"env":{"A":"b"}}}}"#,
        )
        .unwrap();
        aplicar_en(&e, &base);
        let texto = std::fs::read_to_string(base.join("ws").join(".mcp.json")).unwrap();
        assert!(
            !texto.contains("server.js") && texto.contains(r#""A": "b""#),
            "{texto}"
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}

#[cfg(test)]
mod pruebas_retirada {
    use super::*;
    use crate::json::leer;

    fn objeto(json: &str) -> Objeto {
        match leer(json).unwrap() {
            Valor::Objeto(o) => o,
            otro => panic!("no es un objeto: {otro:?}"),
        }
    }

    fn registro() -> (String, Vec<String>) {
        ("/r/bin/engram".to_string(), vec!["mcp".to_string()])
    }

    /// Solo la entrada que es exactamente el registro de esta instalación se quita; la de otra
    /// carpeta, la forma vieja de Node o una editada es «otra» y se deja.
    #[test]
    fn solo_se_quita_el_registro_de_esta_instalacion() {
        let (c, a) = registro();
        let mut nuestro = objeto(
            r#"{"mcpServers":{"engram":{"command":"/r/bin/engram","args":["mcp"],"env":{}},"otro":{"command":"o"}},"x":1}"#,
        );
        assert!(retirar_servidor("f", &mut nuestro, "mcpServers", &c, &a).unwrap());
        assert_eq!(
            nuestro,
            objeto(r#"{"mcpServers":{"otro":{"command":"o"}},"x":1}"#)
        );
        // Si era lo único, el mapa también se va (y el resto del objeto queda).
        let mut solo =
            objeto(r#"{"mcpServers":{"engram":{"command":"/r/bin/engram","args":["mcp"]}},"x":1}"#);
        assert!(retirar_servidor("f", &mut solo, "mcpServers", &c, &a).unwrap());
        assert_eq!(solo, objeto(r#"{"x":1}"#));
        for ajeno in [
            r#"{"mcpServers":{"engram":{"command":"/otra/bin/engram","args":["mcp"]}}}"#,
            r#"{"mcpServers":{"engram":{"command":"node","args":["/r/src/server.js"]}}}"#,
            r#"{"mcpServers":{"engram":{"command":"/r/bin/engram","args":["mcp","--raro"]}}}"#,
        ] {
            let mut o = objeto(ajeno);
            assert!(!retirar_servidor("f", &mut o, "mcpServers", &c, &a).unwrap());
            assert_eq!(o, objeto(ajeno));
            assert_eq!(clasificar(o.obtener("mcpServers"), &c, &a), Entrada::Otra);
        }
        assert!(matches!(
            retirar_servidor(
                "f",
                &mut objeto(r#"{"mcpServers":3}"#),
                "mcpServers",
                &c,
                &a
            ),
            Err(ErrorInstalador::Estructura { .. })
        ));
    }
}
