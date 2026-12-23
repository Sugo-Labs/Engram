//! Instalador de Engram (porte de `bin/init-engram.js`, etapa 5 de la migración).
//!
//! Cablea los clientes y genera los ficheros de configuración. Se diseña en dos tiempos: el PLAN se
//! calcula sin escribir nada ([`plan::planificar`]) y se APLICA aparte ([`aplicar::aplicar_plan`]).
//! Así la simulación es solo calcular, y las pruebas comparan planes (título, ruta, tipo y
//! descripción) y árboles de ficheros resultantes sin lógica oculta en cierres.
//!
//! Un módulo por cometido (ninguno sabe de los demás más que sus tipos de plan):
//! - Mundo exterior: [`entorno`] (directorio personal, raíz, reloj, `claude --version`),
//!   [`estilo_ruta`] (`path` de Node), [`deteccion`] (cliente y herramientas instaladas),
//!   [`version_claude`] (el lanzado con tope es de `crate::proceso`).
//! - Entrada/salida segura: [`respaldo`] (copias con retención, escritura idempotente, JSON que no
//!   se regenera desde vacío), [`consola`].
//! - Una pieza por familia de acción: [`env_fichero`], [`ficheros_md`] + [`bloques`],
//!   [`hooks_claude`], [`hooks_antigravity`], [`mcp`], [`permisos`], [`skills`] + [`enlace`],
//!   [`ejecutable`], [`poda`]; el reconocedor de órdenes propias vive en [`ordenes_propias`].
//! - Orquestación: [`plan`], [`aplicar`], [`flujo`], [`opciones`], [`presentacion`], [`resultado`]
//!   (el desenlace que el `instalar` relanzado deja a quien lo lanzó).
//! - Lo que aún arranca una 4.x (Node) tras el traslado: [`inventario_node`] (recorrido único, solo
//!   lee; [`rastro_node`] es la vista que usa el relevo para encontrarla), [`origen`] (qué 4.x se
//!   trasladó, por el sello), [`politica_node`] (qué se hace con cada sitio y sus textos) y los que
//!   escriben: [`clientes_mcp`] (tabla de clientes y sustitución en sitio de la entrada «engram») y
//!   `hooks_proyectos`.
//! - La orden inversa, `engram desinstalar`: [`desinstalar`] (opciones, textos y códigos),
//!   [`plan_retirada`] (recorre la operación inversa que cada módulo anterior tiene junto a la
//!   directa: `planificar_retirada`/`aplicar_retirada`), [`arranque`] (demonio y arranque
//!   automático; también el reinicio del demonio al instalar) y [`borrado`] (borrar lo propio sin seguir enlaces). [`carpetas_cableadas`] es el
//!   registro de las carpetas de proyecto donde `instalar` cableó algo: la desinstalación las limpia
//!   aunque se lance desde otra carpeta.
//!
//! Además de las acciones de fichero, el plan incluye el espejo de preferencias ([`espejo`], con la
//! base de datos) y la verificación posterior corre la salud de [`crate::salud`]. [`vscode`] es
//! `engram preparar-vscode` (porte de `bin/setup-vscode.js`); `engram preparar` vive en
//! [`crate::preparacion`]. No es un relevo completo del instalador de Node: el actualizador y el
//! registro del servicio del sistema (que Node solo hace al actualizar) no se han portado.
//!
//! Puerta pública: [`ejecutar_proceso`], [`flujo::ejecutar`], [`plan::planificar`],
//! [`aplicar::aplicar_plan`], [`entorno::Entorno`], [`consola::Consola`] y los tipos de plan de
//! [`accion`].

pub mod accion;
pub mod aplicar;
pub mod arranque;
pub mod bloques;
pub mod borrado;
pub mod carpetas_cableadas;
pub mod clientes_mcp;
pub mod consola;
pub mod contexto;
pub mod datos_producto;
pub mod desinstalar;
pub mod deteccion;
pub mod diagnostico;
pub mod editores;
pub mod ejecutable;
pub mod ejecutables;
pub mod enlace;
pub mod entorno;
pub mod entradas;
pub mod env_fichero;
mod env_heredado;
pub mod error;
pub mod espejo;
pub mod estado_extension;
pub mod estilo_ruta;
pub mod extension_editor;
pub mod ficheros_md;
pub mod flujo;
pub mod hooks_antigravity;
pub mod hooks_claude;
mod hooks_proyectos;
pub mod inventario_node;
pub mod lector_vsix;
pub mod mcp;
pub mod mcp_antigravity;
pub mod nombre_corto;
#[cfg(windows)]
mod nombre_corto_windows;
pub mod opciones;
pub mod orden_en_path;
pub mod orden_extension;
pub mod ordenes_propias;
pub mod origen;
pub mod permisos;
pub mod plan;
pub mod plan_retirada;
pub mod poda;
pub mod politica_node;
pub mod presentacion;
pub mod primera;
mod proyectos_claude;
#[cfg(test)]
mod pruebas_clientes;
#[cfg(test)]
mod pruebas_diagnostico;
#[cfg(test)]
mod pruebas_node;
#[cfg(test)]
mod pruebas_retirada;
#[cfg(test)]
mod pruebas_skills;
pub mod rastro_node;
pub mod respaldo;
pub mod resultado;
pub mod skills;
pub mod ubicacion_claude;
pub mod version_claude;
pub mod vscode;

use crate::rutas::Rutas;
use consola::Consola;
use entorno::Entorno;
use opciones::Opciones;

/// Ejecuta el instalador sobre el proceso en marcha: lee el entorno real, imprime por la salida
/// estándar y lee las preguntas de la entrada estándar. `args` son los argumentos que siguen al
/// nombre de la orden. Devuelve el código de salida.
pub fn ejecutar_proceso(args: &[String]) -> i32 {
    let mut consola = Consola::estandar();
    // La ayuda y el uso erróneo salen aquí, antes de mirar el entorno, la raíz o el sistema.
    let l = match opciones::GRAMATICA.leer_en_proceso(args) {
        Ok(l) => l,
        Err(codigo) => return codigo,
    };
    // `--detectar` es el diagnóstico (antes `bin/detect-ide.js`): no instala nada ni lee el plan.
    if l.hay("detectar") {
        return diagnostico::ejecutar_proceso(&l);
    }
    let opciones = Opciones::de(&l, std::env::var("ENGRAM_AGENTS_MD").ok().as_deref());
    // `--ruta-por-defecto`: solo imprime la carpeta sugerida. Antes de buscar raíz y de `--en`:
    // la pide quien aún no tiene instalación y no debe escribirse nada.
    if l.hay("ruta-por-defecto") {
        return primera::escribir_ruta_por_defecto(&mut consola);
    }
    // `--en <carpeta>`: primera instalación desde un ejecutable suelto, que crea la raíz que el
    // resto de la orden necesita (D-548 a). Va antes de buscar la raíz: todavía no existe.
    if let Some(carpeta) = l.valor("en") {
        if carpeta.is_empty() {
            return opciones::GRAMATICA
                .rechazar(&mut std::io::stderr(), "«--en» necesita una carpeta");
        }
        return primera::ejecutar(
            std::path::Path::new(carpeta),
            &opciones,
            !l.hay("sin-modelo"),
            &mut consola,
        );
    }
    let preparado = Rutas::detectar().map_err(|e| e.to_string()).and_then(|r| {
        Entorno::del_proceso(
            r.raiz().to_string_lossy().into_owned(),
            version_claude::ejecutor_claude_real(),
        )
        .map(|e| e.con_origen(l.valor("desde").map(str::to_owned)))
        .map_err(|e| e.to_string())
    });
    let entorno = match preparado {
        Ok(e) => e,
        Err(motivo) => {
            eprintln!("\n\u{274C} Error durante la instalación:\n{motivo}");
            return 1;
        }
    };
    let stdin = std::io::stdin();
    let mut entrada = stdin.lock();
    let codigo = flujo::ejecutar(&opciones, &entorno, &mut consola, &mut entrada);
    let _ = std::io::Write::flush(&mut std::io::stdout());
    codigo
}
