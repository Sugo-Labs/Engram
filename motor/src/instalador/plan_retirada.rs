//! Cálculo del plan de desinstalación: qué se quita, en qué orden y de qué fichero.
//!
//! Es el espejo de [`super::plan`]: solo recorre, en el orden inverso al de instalar, las
//! operaciones inversas que cada módulo tiene junto a la directa (`planificar_retirada`). Ninguna
//! regla de «qué es nuestro» vive aquí: cada dueño reconoce lo suyo con las mismas marcas con que
//! lo puso y lo que no puede atribuir sale como «revisar a mano» en vez de borrarse.
//!
//! Orden y su porqué: primero se para el demonio (nada se toca con él vivo), después se quitan los
//! cableados de los clientes (que apuntan al ejecutable) y la entrada de arranque, y al final la
//! carpeta del motor, el `.env` y los datos: el ejecutable es lo último en desaparecer, como fue lo
//! primero en instalarse. Planificar NO escribe nada.
//!
//! «Los clientes» no son solo la carpeta de trabajo: también la propia raíz (la instalación que lanza
//! el relevo la usa de workspace), los proyectos que conoce Claude Code y los clientes de la tabla
//! que el instalador escribe (Cursor, Gemini CLI): ver [`super::clientes_mcp`].
//!
//! Puerta pública: [`planificar`].

use super::accion::{Accion, Efecto, Plan, Tipo};
use super::arranque;
use super::entorno::Entorno;
use super::entradas::Ambito;
use super::estilo_ruta::norm_path;
use super::{
    carpetas_cableadas, clientes_mcp, datos_producto, ejecutable, env_fichero, espejo,
    extension_editor, ficheros_md, hooks_antigravity, hooks_claude, mcp, mcp_antigravity,
    orden_en_path, proyectos_claude, skills, vscode,
};
use crate::rutas::Rutas;
use crate::servicio::consola::Montaje;
use std::path::{Path, PathBuf};

/// Calcula el plan de desinstalación del workspace `entorno.cwd` y de la instalación
/// `entorno.raiz`. `montaje` es la entrada de arranque y su sistema (`None` si no lo hay); con
/// `sin_arranque` no se mira la entrada de arranque (el demonio sí se para: no depende de ella).
/// `borrar_datos` es la orden expresa de borrar `data/` y el `.env`; sin ella se enseñan como «se
/// conservan».
pub fn planificar(
    entorno: &Entorno,
    montaje: Option<&Montaje>,
    borrar_datos: bool,
    sin_arranque: bool,
) -> Plan {
    let workspace = entorno.cwd.as_str();
    let raiz = Path::new(&entorno.raiz);
    let mut plan = Plan::default();
    let a = &mut plan.acciones;

    a.extend(arranque::planificar_parada(montaje));
    // Primero lo GLOBAL (ajustes de usuario, registro MCP de usuario, reglas globales, espejo) y
    // después, con la MISMA regla que las demás carpetas de proyecto, lo de la carpeta de trabajo.
    a.extend(hooks_claude::planificar_retirada(
        entorno,
        &hooks_claude::ruta_settings(entorno, Ambito::Global, ""),
    ));
    a.extend(mcp::planificar_retirada_de_usuario(entorno));
    a.extend(ficheros_md::planificar_retirada_globales(entorno));
    a.extend(espejo::planificar_retirada(entorno));
    a.extend(retirada_de_carpeta(entorno, workspace, Procedencia::Propia));
    a.extend(skills::planificar_retirada_incrustadas(entorno));
    a.extend(hooks_antigravity::planificar_retirada(entorno));
    a.extend(mcp_antigravity::planificar_retirada(entorno));
    a.extend(clientes_mcp::planificar_retirada(entorno));
    // Un registro ilegible NO bloquea la desinstalación: se enseña con su ruta para revisarlo a
    // mano y se sigue con las demás fuentes de carpetas (y no se borra: puede guardar carpetas).
    let registro = carpetas_cableadas::leer_con_ignoradas(raiz);
    let fichero = carpetas_cableadas::ruta(raiz);
    let fichero = fichero.to_string_lossy();
    let aviso = match &registro {
        Err(motivo) => Some(format!("{motivo}: no se retiran las carpetas que apuntó (solo las demás fuentes); revísalo o bórralo a mano")),
        Ok((_, ignoradas)) if !ignoradas.is_empty() => Some(format!(
            "{} entrada(s) de {fichero} ignorada(s) por no ser una ruta absoluta: «{}»; no se retira nada de ellas, revisa a mano esas carpetas",
            ignoradas.len(),
            ignoradas.join("», «")
        )),
        Ok(_) => None,
    };
    if let Some(aviso) = aviso {
        a.push(Accion::manual(
            "Registro de carpetas cableadas",
            &fichero,
            &aviso,
        ));
    }
    a.extend(otras_carpetas(
        entorno,
        workspace,
        registro.as_ref().map_or(&[], |(carpetas, _)| carpetas),
    ));
    a.extend(vscode::planificar_retirada(entorno));
    a.extend(extension_editor::planificar_retirada(entorno));
    if !sin_arranque {
        a.extend(arranque::planificar_retirada(montaje));
    }
    // La orden `engram` por su nombre: antes del punto de no retorno y sin bloquearlo (su fallo es un
    // aviso, no un cliente roto).
    a.extend(orden_en_path::planificar_retirada(entorno));
    // Desde aquí no hay vuelta atrás: con un cliente aún apuntando al motor, borrarlo lo dejaría
    // lanzando un programa que ya no existe (`Plan::irreversible_desde`).
    plan.irreversible_desde = Some(a.len());
    a.extend(ejecutable::planificar_retirada(entorno));
    // Un clon de desarrollo no se toca (ni el motor ni los datos): `--borrar-datos` se ignora y se
    // dice, porque `data/` de un repositorio es el corpus de quien lo desarrolla.
    let es_clon = Rutas::desde_raiz(raiz).es_repositorio();
    let borrar = borrar_datos && !es_clon;
    if borrar_datos && es_clon {
        a.push(Accion {
            titulo: "--borrar-datos".to_string(),
            ruta: entorno.raiz.clone(),
            tipo: Tipo::Omitir,
            descripcion: "ignorada: es un clon de desarrollo (lleva el package.json de Engram) y sus datos no se borran".to_string(),
            efecto: Efecto::Ninguno,
        });
    }
    a.extend(env_fichero::planificar_retirada(entorno, borrar));
    // El registro vive en `data/`: con `--borrar-datos` se va con ella (el plan ya lo leyó, antes de
    // borrar nada); sin ella se borra aparte, ya retirado lo suyo. Ilegible, se conserva (arriba).
    if !borrar && registro.is_ok() {
        a.extend(carpetas_cableadas::planificar_olvido(raiz));
    }
    a.extend(datos_producto::planificar_retirada(raiz, borrar));
    plan
}

/// De dónde viene una carpeta de proyecto y, con ello, cuánto se retira de ella.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Procedencia {
    /// Solo la nombra `~/.claude.json`: se sabe que Claude Code la conoce, no que la tocáramos
    /// nosotros; se retira su `.mcp.json` y sus ajustes (donde un `instalar` lanzado desde ella
    /// dejó el registro o los hooks) y nada más.
    SoloClaudeCode,
    /// Esta instalación escribió en ella (la propia raíz que hizo de workspace, o una apuntada en
    /// el registro de carpetas cableadas): además, el bloque de su `AGENTS.md`, su
    /// `.claude/CLAUDE.md` generado y los enlaces de sus skills.
    Propia,
}

/// Lo que esta instalación dejó en una carpeta de proyecto que no es la de trabajo. Es el único
/// sitio que compone esa retirada: cada dueño reconoce lo suyo por la marca de ESTA instalación y
/// lo ajeno o dudoso sale como «revisar a mano».
fn retirada_de_carpeta(entorno: &Entorno, carpeta: &str, procedencia: Procedencia) -> Vec<Accion> {
    let mut acciones = mcp::planificar_retirada_de_carpeta(entorno, carpeta);
    // Los ajustes de usuario (el primero) no son de ninguna carpeta: los retira `planificar`.
    for ruta in hooks_claude::rutas_de_ajustes(entorno, carpeta)
        .into_iter()
        .skip(1)
    {
        acciones.extend(hooks_claude::planificar_retirada(entorno, &ruta));
    }
    if procedencia == Procedencia::Propia {
        acciones.extend(ficheros_md::planificar_retirada_de_carpeta(
            entorno, carpeta,
        ));
        acciones.extend(skills::planificar_retirada(entorno, carpeta));
    }
    acciones
}

/// Lo que esta instalación dejó en carpetas que no son la de trabajo, de tres fuentes: la propia
/// raíz (la instalación que lanza el relevo la usa de workspace y deja ahí su `.mcp.json` y su
/// `.claude/CLAUDE.md`), las carpetas que `registro` (el de [`carpetas_cableadas`]) dice que esta
/// instalación cableó, y los proyectos que conoce Claude Code (`~/.claude.json`). Causa raíz de la
/// segunda: una carpeta donde se instaló y que Claude Code no registró quedaba huérfana si la
/// desinstalación se lanzaba desde otra. Una carpeta que ya no existe se ignora; si está en varias
/// fuentes cuenta una vez, con la procedencia más amplia. Un clon de desarrollo no cuenta como
/// carpeta propia: sus ficheros son del repositorio.
fn otras_carpetas(entorno: &Entorno, workspace: &str, registro: &[PathBuf]) -> Vec<Accion> {
    let mut vistas: Vec<String> = vec![norm_path(workspace)];
    let mut carpetas: Vec<(String, Procedencia)> = Vec::new();
    if !Rutas::desde_raiz(Path::new(&entorno.raiz)).es_repositorio() {
        carpetas.push((entorno.raiz.clone(), Procedencia::Propia));
    }
    carpetas.extend(
        registro
            .iter()
            .filter(|c| c.is_dir())
            .map(|c| (c.to_string_lossy().into_owned(), Procedencia::Propia)),
    );
    let proyectos = proyectos_claude::leer(entorno.plataforma, &entorno.home);
    carpetas.extend(
        proyectos
            .carpetas
            .into_iter()
            .map(|c| (c, Procedencia::SoloClaudeCode)),
    );
    let mut acciones = Vec::new();
    for (carpeta, procedencia) in carpetas {
        if vistas.contains(&norm_path(&carpeta)) {
            continue;
        }
        vistas.push(norm_path(&carpeta));
        acciones.extend(retirada_de_carpeta(entorno, &carpeta, procedencia));
    }
    acciones
}
