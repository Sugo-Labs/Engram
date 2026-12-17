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
//! Puerta pública: [`planificar`].

use super::accion::{Accion, Efecto, Plan, Tipo};
use super::arranque;
use super::entorno::Entorno;
use super::{
    datos_producto, ejecutable, env_fichero, espejo, extension_editor, ficheros_md,
    hooks_antigravity, hooks_claude, mcp, mcp_antigravity, skills, vscode,
};
use crate::rutas::Rutas;
use crate::servicio::consola::Montaje;
use std::path::Path;

/// Calcula el plan de desinstalación del workspace `entorno.cwd` y de la instalación
/// `entorno.raiz`. `montaje` es el servicio del sistema (`None` si no lo hay); con `sin_arranque`
/// no se mira la entrada de arranque (el demonio sí se para: no depende de ella). `borrar_datos`
/// es la orden expresa de borrar `data/` y el `.env`; sin ella se enseñan como «se conservan».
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
    for ruta in hooks_claude::rutas_de_ajustes(entorno, workspace) {
        a.extend(hooks_claude::planificar_retirada(entorno, &ruta));
    }
    a.extend(mcp::planificar_retirada(entorno, workspace));
    a.extend(ficheros_md::planificar_retirada(entorno, workspace));
    a.extend(espejo::planificar_retirada(entorno));
    a.extend(skills::planificar_retirada(entorno, workspace));
    a.extend(hooks_antigravity::planificar_retirada(entorno));
    a.extend(mcp_antigravity::planificar_retirada(entorno));
    a.extend(vscode::planificar_retirada(entorno));
    a.extend(extension_editor::planificar_retirada(entorno));
    if !sin_arranque {
        a.extend(arranque::planificar_retirada(montaje));
    }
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
    a.extend(datos_producto::planificar_retirada(raiz, borrar));
    plan
}
