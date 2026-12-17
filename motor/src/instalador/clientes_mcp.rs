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
//! Puerta pública (del instalador): [`Filtro`], [`sustituir`].

use super::consola::Nivel;
use super::contexto::Contexto;
use super::error::ErrorInstalador;
use super::mcp::{registrar_en_servidores, renombrar_clave_antigua, Registro, CLAVE_ANTIGUA};
use super::ordenes_propias::{
    raiz_node_de_servidor, reconocer_servidor_mcp, servidor_mcp, CLAVE_SERVIDOR_MCP,
};
use super::origen::Origen;
use super::respaldo::{escribir_json_con_formato, examinar_json, Examen};
use crate::json::{Objeto, Valor};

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
/// filtro la admite, y lo anota en la consola con `mensaje`.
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
) -> Result<(), ErrorInstalador> {
    let Ok(Examen::Objeto(mut config, formato)) = examinar_json(ruta) else {
        return Ok(());
    };
    let (command, args) = servidor_mcp(cx.entorno.plataforma, &cx.entorno.bin());
    let Some(Valor::Objeto(servidores)) = config.obtener_mut(clave) else {
        return Ok(());
    };
    // El nombre anterior solo se migra si su entrada es de las que se pueden tocar: una ajena (u
    // otra 4.x) con ese nombre no es nuestra para renombrarla.
    if servidores
        .obtener(CLAVE_ANTIGUA)
        .is_some_and(|e| filtro.admite(e))
    {
        renombrar_clave_antigua(servidores);
    }
    let previa = servidores
        .obtener(CLAVE_SERVIDOR_MCP)
        .filter(|e| filtro.admite(e))
        .cloned();
    let Some(previa) = previa else {
        return Ok(());
    };
    match registrar_en_servidores(servidores, command, args, None) {
        Registro::Escrito => {}
        Registro::SinCambios | Registro::Ajeno(_) => return Ok(()),
    }
    ajustar_entrada(servidores, &previa);
    cx.consola.log(Nivel::Info, mensaje);
    // `para_instalar` y no el formato crudo: mismas reglas de BOM y salto final que el resto de
    // las fusiones del instalador.
    escribir_json_con_formato(
        cx.entorno,
        ruta,
        &Valor::Objeto(config),
        formato.para_instalar(),
    )
}

/// Deja la entrada recién escrita con la forma pedida: solo `command` y `args` (y su `env` si lo
/// tenía), más los campos propios del usuario que traía la anterior. [`registrar_en_servidores`]
/// siempre pone un `env` y no conoce otros campos; sin este ajuste un `disabled: true` del usuario
/// se perdería y el servidor se reactivaría solo.
fn ajustar_entrada(servidores: &mut Objeto, previa: &Valor) {
    let Some(Valor::Objeto(nueva)) = servidores.obtener_mut(CLAVE_SERVIDOR_MCP) else {
        return;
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
}
