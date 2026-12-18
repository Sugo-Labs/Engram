//! Sustitución EN SITIO de la entrada «engram» de un fichero de servidores MCP de cualquier cliente
//! (el `.mcp.json` de un proyecto, el `mcp_config.json` de Antigravity…).
//!
//! Por qué un solo dueño: la regla «se cambia la entrada de Engram por la de esta instalación, sin
//! crear el fichero ni la entrada, conservando lo demás» es la misma para todos; nació en el
//! servidor MCP de Antigravity y, al pasar a los proyectos y a otros clientes, copiarla habría
//! dejado dos reglas que acabarían discrepando. Qué entrada es de Engram lo decide
//! [`reconocer_servidor_mcp`]; escribirla, [`registrar_en_servidores`] (que además depura el `env`
//! heredado de la 4.x). Aquí solo se decide CUÁL se puede tocar ([`Filtro`]) y se deja la entrada
//! con la forma pedida.
//!
//! Garantías: fichero ausente, vacío, ilegible o sin la entrada: no se escribe nada. Copia previa y
//! escritura solo si el contenido cambia (segunda pasada sin copias). Otros servidores, otras
//! claves y los campos propios de la entrada (`disabled`) se conservan.
//!
//! Dueño también de la TABLA de clientes MCP conocidos ([`CLIENTES`]): dónde guarda cada uno su
//! fichero, bajo qué clave y en qué formato, y qué trato recibe. Por qué una tabla: tras el traslado,
//! un cliente cableado según el README de la 4.x (Cursor, Gemini CLI) seguía arrancándola y nadie
//! lo miraba; los que la 4.x no documentaba (Claude Desktop, Windsurf, VS Code de usuario, Codex)
//! solo se detectan y se avisa con el fragmento exacto, porque el instalador no los cablea y no
//! debe empezar a escribirlos. Una fila nueva la ven a la vez el inventario, la política, la salud y
//! la desinstalación.
//!
//! Puerta pública: [`ClienteMcp`], [`RutaCliente`], [`FormatoFichero`], [`TratoCliente`],
//! [`CLIENTES`], [`ANTIGRAVITY`], [`rutas`]; del instalador: [`Filtro`], [`sustituir`],
//! [`planificar_retirada`], [`ruta_corta`].

use super::accion::{Accion, Efecto};
use super::consola::Nivel;
use super::contexto::Contexto;
use super::entorno::Entorno;
use super::error::ErrorInstalador;
use super::estilo_ruta::unir;
use super::mcp::{
    planificar_retirada_en, registrar_en_servidores, renombrar_clave_antigua, Registro,
    CLAVE_ANTIGUA,
};
use super::mcp_antigravity::RUTA_BAJO_HOME;
use super::ordenes_propias::{
    menciona_la_instalacion, raiz_node_de_servidor, reconocer_servidor_mcp, servidor_mcp,
    CLAVE_SERVIDOR_MCP,
};
use super::origen::Origen;
use super::respaldo::{escribir_json_con_formato, examinar_json, leer_texto_laxo, Examen};
use crate::json::{escribir, Objeto, Valor};
use crate::tuberia::Plataforma;

/// Dónde guarda un cliente su fichero de servidores.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RutaCliente {
    /// Bajo el directorio personal, igual en todas las plataformas.
    Personal(&'static [&'static str]),
    /// Bajo la carpeta de datos de aplicación: en Windows `<APPDATA>`; fuera de Windows se prueban
    /// las dos de siempre (`~/Library/Application Support` en macOS y `~/.config` en Linux), porque
    /// la plataforma del proceso no dice cuál usa el cliente.
    Aplicacion(&'static [&'static str]),
}

/// Formato del fichero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FormatoFichero {
    /// JSON estricto.
    Json,
    /// JSON con comentarios (VS Code): el lector estricto puede no leerlo; nunca se edita.
    Jsonc,
    /// TOML (Codex): nunca se lee como estructura ni se edita.
    Toml,
}

/// Qué recibe una entrada de Engram en forma Node de ese cliente.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TratoCliente {
    /// La sustituye su propio paso del instalador, sea de la 4.x que sea (Antigravity).
    SustituirCualquiera,
    /// Se sustituye solo si arranca la 4.x trasladada (clientes del README de la 4.x).
    SustituirOrigen,
    /// Solo se detecta y se avisa: el instalador no escribe este fichero.
    SoloDetectar,
}

/// Un cliente MCP conocido.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ClienteMcp {
    /// Identificador estable.
    pub id: &'static str,
    /// Nombre para el usuario.
    pub nombre: &'static str,
    /// Dónde está su fichero.
    pub ruta: RutaCliente,
    /// Clave del mapa de servidores.
    pub clave: &'static str,
    /// Formato del fichero.
    pub formato: FormatoFichero,
    /// Qué se hace con una entrada en forma Node.
    pub trato: TratoCliente,
}

/// Los clientes conocidos, en el orden en que se recorren. Antigravity va el primero: su fichero ya
/// lo lee el recorrido de siempre y no se repite.
pub const CLIENTES: [ClienteMcp; 7] = [
    ClienteMcp {
        id: "antigravity",
        nombre: "Antigravity",
        ruta: RutaCliente::Personal(&RUTA_BAJO_HOME),
        clave: "mcpServers",
        formato: FormatoFichero::Json,
        trato: TratoCliente::SustituirCualquiera,
    },
    ClienteMcp {
        id: "cursor",
        nombre: "Cursor",
        ruta: RutaCliente::Personal(&[".cursor", "mcp.json"]),
        clave: "mcpServers",
        formato: FormatoFichero::Json,
        trato: TratoCliente::SustituirOrigen,
    },
    ClienteMcp {
        id: "gemini-cli",
        nombre: "Gemini CLI",
        ruta: RutaCliente::Personal(&[".gemini", "settings.json"]),
        clave: "mcpServers",
        formato: FormatoFichero::Json,
        trato: TratoCliente::SustituirOrigen,
    },
    ClienteMcp {
        id: "claude-desktop",
        nombre: "Claude Desktop",
        ruta: RutaCliente::Aplicacion(&["Claude", "claude_desktop_config.json"]),
        clave: "mcpServers",
        formato: FormatoFichero::Json,
        trato: TratoCliente::SoloDetectar,
    },
    ClienteMcp {
        id: "windsurf",
        nombre: "Windsurf",
        ruta: RutaCliente::Personal(&[".codeium", "windsurf", "mcp_config.json"]),
        clave: "mcpServers",
        formato: FormatoFichero::Json,
        trato: TratoCliente::SoloDetectar,
    },
    ClienteMcp {
        id: "vscode",
        nombre: "VS Code",
        ruta: RutaCliente::Aplicacion(&["Code", "User", "mcp.json"]),
        clave: "servers",
        formato: FormatoFichero::Jsonc,
        trato: TratoCliente::SoloDetectar,
    },
    ClienteMcp {
        id: "codex",
        nombre: "Codex",
        ruta: RutaCliente::Personal(&[".codex", "config.toml"]),
        clave: "mcp_servers",
        formato: FormatoFichero::Toml,
        trato: TratoCliente::SoloDetectar,
    },
];

/// Antigravity: su fichero lo cablea su propio paso del instalador (`mcp_antigravity`).
pub const ANTIGRAVITY: &ClienteMcp = &CLIENTES[0];

/// Las rutas posibles del fichero del cliente `c`. `appdata` es la variable `APPDATA`; si falta, en
/// Windows se usa la de siempre (`<home>\AppData\Roaming`).
pub fn rutas(
    c: &ClienteMcp,
    plataforma: Plataforma,
    home: &str,
    appdata: Option<&str>,
) -> Vec<String> {
    let con = |base: &[&str], partes: &[&str]| {
        let mut todo: Vec<&str> = base.to_vec();
        todo.extend_from_slice(partes);
        unir(plataforma, &todo)
    };
    match (c.ruta, plataforma) {
        (RutaCliente::Personal(p), _) => vec![con(&[home], p)],
        (RutaCliente::Aplicacion(p), Plataforma::Windows) => {
            let roaming = unir(plataforma, &[home, "AppData", "Roaming"]);
            vec![con(&[appdata.unwrap_or(&roaming)], p)]
        }
        (RutaCliente::Aplicacion(p), Plataforma::Posix) => vec![
            con(&[home, "Library", "Application Support"], p),
            con(&[home, ".config"], p),
        ],
    }
}

/// La desinstalación en los clientes de la tabla. Los que el instalador ESCRIBE (los del README de
/// la 4.x): se retira la entrada de esta instalación y la que no es suya (la de Node, otra carpeta)
/// queda a mano, con la misma regla que el `.mcp.json`. Antigravity tiene su propio paso. Los de
/// solo detectar no se editan nunca, pero si el usuario los cableó a ESTA instalación se avisa
/// ([`aviso_sin_editar`]).
pub(super) fn planificar_retirada(entorno: &Entorno) -> Vec<Accion> {
    let appdata = entorno.variable("APPDATA");
    let bin = entorno.bin();
    let mut acciones = Vec::new();
    for c in &CLIENTES {
        for ruta in rutas(c, entorno.plataforma, &entorno.home, appdata) {
            let titulo = format!(
                "Servidor MCP de {} ({})",
                c.nombre,
                ruta_corta(&entorno.home, &ruta)
            );
            match c.trato {
                TratoCliente::SustituirOrigen => acciones.extend(planificar_retirada_en(
                    entorno,
                    &titulo,
                    &ruta,
                    c.clave,
                    Efecto::RetirarMcpCliente {
                        ruta: ruta.clone(),
                        clave: c.clave,
                    },
                )),
                TratoCliente::SoloDetectar => {
                    acciones.extend(aviso_sin_editar(c, &titulo, &ruta, &bin));
                }
                TratoCliente::SustituirCualquiera => {}
            }
        }
    }
    acciones
}

/// Aviso de desinstalación para un cliente que el instalador no edita (Claude Desktop, Windsurf,
/// el `mcp.json` de usuario de VS Code, Codex) cuyo fichero menciona ESTA instalación (`bin`):
/// cliente, fichero y entrada que hay que quitar a mano. No bloquea ni es un error: el usuario lo
/// cableó por su cuenta y es suyo; pero si nadie lo dice, ese cliente se queda arrancando un
/// programa que ya no existe (causa raíz de 1: estos clientes no se miraban al desinstalar).
///
/// Se decide por el TEXTO, con la misma regla para todos los formatos (JSON, JSON con comentarios,
/// TOML) y también si el fichero no se puede leer; de un JSON que se lee se nombran además las
/// entradas que apuntan aquí, para decir exactamente cuál quitar.
fn aviso_sin_editar(c: &ClienteMcp, titulo: &str, ruta: &str, bin: &str) -> Option<Accion> {
    if !menciona_la_instalacion(&leer_texto_laxo(ruta), bin) {
        return None;
    }
    let nombres: Vec<String> = match (c.formato, examinar_json(ruta)) {
        (FormatoFichero::Toml, _) | (_, Err(_) | Ok(Examen::Ausente | Examen::Vacio)) => Vec::new(),
        (_, Ok(Examen::Objeto(o, _))) => o
            .obtener(c.clave)
            .and_then(Valor::como_objeto)
            .map(|s| {
                s.iter()
                    .filter(|(_, v)| escribir(v).is_ok_and(|t| menciona_la_instalacion(&t, bin)))
                    .map(|(k, _)| k.to_string())
                    .collect()
            })
            .unwrap_or_default(),
    };
    let que = if nombres.is_empty() {
        format!("la entrada de «{}» que apunta a {bin}", c.clave)
    } else {
        format!("la entrada «{}» de «{}»", nombres.join("», «"), c.clave)
    };
    Some(Accion::manual(
        titulo,
        ruta,
        &format!(
            "{} arranca esta instalación y el desinstalador no edita su fichero: quita a mano de {ruta} {que}; si no, {} intentará arrancar un programa que ya no existe.",
            c.nombre, c.nombre
        ),
    ))
}

/// `ruta` con el directorio personal como `~` y barras `/`, para los títulos.
pub(super) fn ruta_corta(home: &str, ruta: &str) -> String {
    let r = ruta.replace('\\', "/");
    let h = home.replace('\\', "/");
    match r.strip_prefix(&h) {
        Some(resto) => format!("~{resto}"),
        None => r,
    }
}

/// Campos de la entrada que escribe [`registrar_en_servidores`]; el resto es del usuario y se
/// conserva al sustituirla.
const CAMPOS_PROPIOS: [&str; 3] = ["command", "args", "env"];

/// Qué entrada «engram» se puede sustituir.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Filtro {
    /// Cualquiera de Engram, en forma Node o del ejecutable con otra ruta (Antigravity: un cliente
    /// que la instalación cablea).
    CualquieraDeEngram,
    /// Solo la forma Node que arranca la 4.x de esta raíz (la trasladada): una de otra 4.x puede
    /// seguir en uso y no es nuestra para cambiarla.
    NodeDe(String),
}

impl Filtro {
    /// ¿Admite el filtro esta entrada?
    pub(super) fn admite(&self, entrada: &Valor) -> bool {
        match self {
            Filtro::CualquieraDeEngram => reconocer_servidor_mcp(entrada).is_some(),
            Filtro::NodeDe(raiz) => {
                raiz_node_de_servidor(entrada).is_some_and(|r| Origen::de_raiz(raiz).es(&r))
            }
        }
    }
}

/// Sustituye en `ruta` la entrada «engram» del mapa `clave` por la de esta instalación, si el
/// filtro la admite, y lo anota en la consola con `mensaje`. Devuelve si escribió algo: quien
/// planificó el cambio por un rastro debe saber que no se pudo hacer (ver `aplicar`).
///
/// Con la entrada del nombre anterior (`miura-recall`) admitida: si no hay «engram», se renombra;
/// si la hay y también se admite, se sustituye «engram» y se retira la anterior en la MISMA
/// escritura (y con la misma copia previa). Causa raíz (11b): solo se cambiaba «engram» y la
/// anterior seguía arrancando la 4.x; el pendiente quedaba «reparable» y repetir la orden no
/// convergía nunca. Si «engram» no se admite (ajena u otra 4.x), la anterior no se toca: decidir
/// cuál de las dos sobra no es nuestro.
///
/// # Errors
///
/// [`ErrorInstalador`] si falla la copia previa o la escritura. Un fichero que falta, está vacío o
/// no es un JSON de objeto no es un error: queda como estaba.
pub(super) fn sustituir(
    cx: &mut Contexto,
    ruta: &str,
    clave: &str,
    filtro: &Filtro,
    mensaje: &str,
) -> Result<bool, ErrorInstalador> {
    let Ok(Examen::Objeto(mut config, formato)) = examinar_json(ruta) else {
        return Ok(false);
    };
    let (command, args) = servidor_mcp(cx.entorno.plataforma, &cx.entorno.bin());
    let Some(Valor::Objeto(servidores)) = config.obtener_mut(clave) else {
        return Ok(false);
    };
    // El nombre anterior solo se migra si su entrada es de las que se pueden tocar: una ajena (u
    // otra 4.x) con ese nombre no es nuestra para renombrarla.
    let antigua = servidores
        .obtener(CLAVE_ANTIGUA)
        .is_some_and(|e| filtro.admite(e));
    if antigua {
        renombrar_clave_antigua(servidores);
    }
    let previa = servidores
        .obtener(CLAVE_SERVIDOR_MCP)
        .filter(|e| filtro.admite(e))
        .cloned();
    let Some(previa) = previa else {
        return Ok(false);
    };
    let escrita = match registrar_en_servidores(servidores, command, args, None) {
        Registro::Escrito => true,
        Registro::SinCambios => false,
        Registro::Ajeno(_) => return Ok(false),
    };
    let quitadas = if escrita {
        ajustar_entrada(servidores, &previa)
    } else {
        Vec::new()
    };
    // Sigue ahí solo si no se pudo renombrar porque ya había «engram» (admitida: ver arriba).
    let retirada_antigua = antigua && servidores.eliminar(CLAVE_ANTIGUA).is_some();
    if !escrita && !retirada_antigua {
        return Ok(false);
    }
    // Los NOMBRES (nunca los valores: rutas de usuario o secretos) de lo que cayó del `env`
    // heredado: el usuario debe saber que su entrada ya no lleva esas variables.
    let mut texto = mensaje.to_string();
    if !quitadas.is_empty() {
        texto.push_str(&format!(
            " Se han quitado de su env: {}.",
            quitadas.join(", ")
        ));
    }
    if retirada_antigua {
        texto.push_str(&format!(
            " Se ha quitado también la entrada «{CLAVE_ANTIGUA}», que arrancaba la misma instalación."
        ));
    }
    cx.consola.log(Nivel::Info, &texto);
    // `para_instalar` y no el formato crudo: mismas reglas de BOM y salto final que el resto de
    // las fusiones del instalador.
    escribir_json_con_formato(
        cx.entorno,
        ruta,
        &Valor::Objeto(config),
        formato.para_instalar(),
    )?;
    Ok(true)
}

/// Deja la entrada recién escrita con la forma pedida: solo `command` y `args` (y su `env` si lo
/// tenía), más los campos propios del usuario que traía la anterior. [`registrar_en_servidores`]
/// pone un `env` (salvo el heredado que se vacía) y no conoce otros campos; sin este ajuste un
/// `disabled: true` del usuario se perdería y el servidor se reactivaría solo. Devuelve las claves
/// del `env` anterior que ya no están (las que depuró `env_heredado`).
fn ajustar_entrada(servidores: &mut Objeto, previa: &Valor) -> Vec<String> {
    let Some(Valor::Objeto(nueva)) = servidores.obtener_mut(CLAVE_SERVIDOR_MCP) else {
        return Vec::new();
    };
    let env_vacio = nueva
        .obtener("env")
        .and_then(Valor::como_objeto)
        .is_some_and(Objeto::is_empty);
    if env_vacio && previa.campo("env").is_none() {
        nueva.eliminar("env");
    }
    if let Some(propios) = previa.como_objeto() {
        for (clave, valor) in propios.iter() {
            if !CAMPOS_PROPIOS.contains(&clave) {
                nueva.insertar(clave, valor.clone());
            }
        }
    }
    let ahora = nueva.obtener("env").and_then(Valor::como_objeto);
    previa
        .campo("env")
        .and_then(Valor::como_objeto)
        .map(|antes| {
            antes
                .iter()
                .map(|(k, _)| k)
                .filter(|k| ahora.is_none_or(|a| a.obtener(k).is_none()))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}
