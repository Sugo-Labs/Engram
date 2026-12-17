//! Salida de texto del instalador: el plan, la verificación y el cableado manual.
//!
//! Los textos son los de `bin/init-engram.js` (`printPlan`, `verifyInstall`, `printManualWiring`):
//! quien automatiza la instalación lee esta salida. La verificación posterior corre el mismo
//! autodiagnóstico de salud que `engram verificar` (dueño: [`crate::salud`]).
//!
//! Puerta pública: [`imprimir_plan`], [`verificar`], [`Veredicto`], [`cableado_manual`].

use super::accion::{Plan, Tipo};
use super::consola::{Consola, Nivel};
use super::deteccion::{Cliente, Deteccion};
use super::entorno::Entorno;
use super::entradas::Entradas;
use super::ficheros_md::{escribe_semilla_global, procede_bloque_agents_md};
use super::hooks_claude::hooks_vscode;
use super::politica_node::Pendiente;
use super::respaldo::escribir_sangrado;
use crate::almacen::ModoAlmacen;
use crate::compat_js::ahora_ms;
use crate::config::Config;
use crate::json::{Objeto, Valor};
use crate::rutas::Rutas;
use crate::salud::{diagnosticar, Estado, HechosCorpus, Mundo};
use std::path::{Path, PathBuf};

/// Imprime el plan: por acción su etiqueta y título, la ruta, la descripción y, si se fusiona un
/// fichero que existe, el aviso de la copia de seguridad.
pub fn imprimir_plan(consola: &mut Consola, plan: &Plan) {
    for a in &plan.acciones {
        consola.log(
            Nivel::Paso,
            &format!("[{}] {}", a.tipo.etiqueta(), a.titulo),
        );
        consola.log(Nivel::Plan, &a.ruta);
        consola.log(Nivel::Plan, &a.descripcion);
        if a.tipo == Tipo::Fusionar && Path::new(&a.ruta).exists() {
            consola.log(
                Nivel::Plan,
                "si el contenido cambia, se respaldará a .bak-<fecha> antes de tocarlo",
            );
        }
    }
}

/// Mundo de la verificación: el del proceso sobre la base de `ruta_bd`, con el directorio personal y
/// de trabajo del ENTORNO del instalador (no los del sistema), para que el diagnóstico mire lo que
/// el plan acaba de cablear.
fn mundo_de_verificacion(entorno: &Entorno, config: Config, ruta_bd: &Path) -> Mundo {
    let mut mundo = Mundo::del_proceso(config, PathBuf::from(&entorno.raiz), ruta_bd);
    mundo.hogar = Some(PathBuf::from(&entorno.home));
    mundo.cwd = PathBuf::from(&entorno.cwd);
    // En el relevo `cwd` es la raíz nueva: la carpeta del usuario es la de lanzamiento.
    mundo.proyectos_extra = vec![PathBuf::from(&entorno.cwd_origen)];
    mundo
}

/// Cómo quedó la instalación según la verificación.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Veredicto {
    /// Todo en verde.
    Verde,
    /// Alguna comprobación en rojo (o la validación no pudo hacerse): se dice, no cambia el código.
    EnRojo,
    /// Queda algún sitio que arranca la 4.x trasladada y que el instalador no ha podido cambiar:
    /// guardaría en la base vieja, así que la instalación no puede darse por buena (código 1).
    QuedaNode,
}

/// Verificación posterior (`verifyInstall`): comprueba que el ejecutable instalado existe y corre
/// el MISMO autodiagnóstico que `engram verificar` y la herramienta `health` ([`diagnosticar`]).
/// Un informe en rojo se dice, no se castiga ([`Veredicto::EnRojo`]); el cierre del instalador no
/// afirma «configurado» sobre una validación en rojo (o que no pudo hacerse). `quedan` son los
/// sitios que siguen usando la 4.x tras aplicar ([`super::politica_node::pendientes`]): si alguno arranca
/// la trasladada, el veredicto es [`Veredicto::QuedaNode`] aunque todo lo demás esté en verde.
///
/// Se lee el `.env` recién escrito para que el diagnóstico resuelva igual que el servidor (sin él,
/// `ENGRAM_HOOK_LOG` y demás ajustes no estarían en la configuración y el canario saldría como un
/// falso «sin registro»). La base se abre como en Node (crea y migra): en una máquina limpia el
/// primer diagnóstico ya la encuentra.
pub fn verificar(consola: &mut Consola, entorno: &Entorno, quedan: &[Pendiente]) -> Veredicto {
    let verde = validar(consola, entorno);
    if quedan.iter().any(|p| p.bloquea) {
        Veredicto::QuedaNode
    } else if verde {
        Veredicto::Verde
    } else {
        Veredicto::EnRojo
    }
}

/// La validación de [`verificar`]: `true` solo si el informe salió en verde.
fn validar(consola: &mut Consola, entorno: &Entorno) -> bool {
    let exe = entorno.ejecutable_instalado();
    if !Path::new(&exe).exists() {
        consola.log(
            Nivel::Error,
            &format!("No encuentro el servidor (ejecutable): {exe}"),
        );
        return false;
    }
    consola.log(Nivel::Exito, &format!("Servidor: {exe} mcp"));
    let rutas = Rutas::desde_raiz(&entorno.raiz);
    let mut config = Config::desde_pares(entorno.variables.clone());
    // Un `.env` ilegible no impide diagnosticar: se sigue con lo que hay (como `loadEnv` de Node).
    let _ = config.cargar_env(&rutas.archivo_env());
    let ruta_bd = rutas.base_de(&config);
    if let Some(dir) = ruta_bd.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let hechos = match HechosCorpus::abrir(&ruta_bd, ModoAlmacen::Mantenimiento, ahora_ms, &config)
    {
        Ok(h) => h,
        Err(e) => {
            consola.log(
                Nivel::Aviso,
                &format!("No se pudo validar la instalación: {e}"),
            );
            return false;
        }
    };
    let mundo = mundo_de_verificacion(entorno, config, &ruta_bd);
    let informe = diagnosticar(&hechos, &mundo, ahora_ms());
    consola.log(
        Nivel::Paso,
        "Validación de la instalación (de principio a fin):",
    );
    for c in &informe.comprobaciones {
        let nivel = match c.estado {
            Estado::Ok => Nivel::Exito,
            Estado::Aviso => Nivel::Aviso,
            Estado::Fallo => Nivel::Error,
        };
        consola.log(nivel, &format!("{} — {}", c.etiqueta, c.detalle));
    }
    let nivel = if informe.ok() {
        Nivel::Exito
    } else {
        Nivel::Error
    };
    consola.log(nivel, &informe.resumen());
    if !informe.ok() {
        consola.log(
            Nivel::Info,
            "Algo quedó en rojo. Reinicia el cliente MCP y re-ejecuta este instalador (es idempotente).",
        );
    }
    // Tras instalar, el grafo suele estar sin tejer hasta el primer mantenimiento: no es un fallo,
    // pero el recall asociativo no aporta hasta tejerlo, así que se sugiere en vez de dejar un
    // aviso mudo.
    if informe.avisa("grafo") {
        consola.log(
            Nivel::Info,
            "Sugerencia: el grafo aún no tiene aristas tejidas. Ejecuta `engram almacen reparar` para construirlas (mejora el recall asociativo: aristas PMI + semánticas).",
        );
    }
    informe.ok()
}

/// Instrucciones de cableado manual para los clientes que el instalador no cablea solo.
pub fn cableado_manual(
    consola: &mut Consola,
    entorno: &Entorno,
    deteccion: &Deteccion,
    entradas: &Entradas,
) {
    if deteccion.cliente == Cliente::ClaudeCode {
        return;
    }
    consola.seccion("Cableado manual de tu cliente");
    if deteccion.cliente == Cliente::VsCode {
        consola.log(
            Nivel::Info,
            "Servidor MCP: ejecuta `engram preparar-vscode` (configura .vscode/settings.json).",
        );
        consola.log(
            Nivel::Info,
            "Hooks (Preview): añade este bloque a tu hooks.json de VS Code Agent:",
        );
        let mut eventos = Objeto::new();
        for (evento, defs) in hooks_vscode(entorno) {
            let lista = defs.iter().map(|d| d.valor_de_hook()).collect();
            eventos.insertar(evento, Valor::Lista(lista));
        }
        let mut raiz = Objeto::new();
        raiz.insertar("hooks", Valor::Objeto(eventos));
        if let Ok(texto) = escribir_sangrado(&Valor::Objeto(raiz)) {
            consola.linea(&texto);
        }
        return;
    }
    // Misma decisión que el plan: prometer un AGENTS.md que no se ha generado mandaría al usuario
    // a buscar un fichero que no existe.
    let con_agents_md = procede_bloque_agents_md(
        escribe_semilla_global(entorno, deteccion),
        deteccion,
        entradas.agents_md,
    );
    let info = |c: &mut Consola, t: &str| c.log(Nivel::Info, t);
    if con_agents_md {
        info(
            consola,
            "Tu cliente usa estrategia PULL: el AGENTS.md generado (raíz del workspace) le dice",
        );
        info(consola, "cuándo invocar recall(). Lo leen Cursor, Windsurf, Gemini-nativo y Cline de forma nativa.");
        info(consola, "Asegúrate de que tu cliente tiene conectado el servidor MCP (`engram mcp`) y carga el AGENTS.md.");
    } else {
        info(consola, "No se ha generado AGENTS.md en el workspace: Antigravity ya recibe las mismas reglas por");
        info(consola, "~/.gemini/GEMINI.md y duplicarlas haría que su agente las viera dos veces. Si usas otro cliente");
        info(consola, "que lea AGENTS.md (Codex, Windsurf, Cline…), re-ejecuta con --agents-md o ENGRAM_AGENTS_MD=1.");
    }
    // Antigravity ya NO es un cliente PULL: tiene hooks nativos y este instalador se los cablea.
    if deteccion.antigravity_instalado {
        info(consola, "Antigravity: su carril PUSH queda cableado en ~/.gemini/config/hooks.json (SessionStart +");
        info(consola, "PreInvocation + PostToolUse + Stop), común a sus tres superficies (CLI, app de escritorio e");
        info(consola, "IDE/extensión). No hay que copiar nada a mano.");
        info(consola, "Respaldo PULL: ~/.gemini/GEMINI.md (user rules GLOBALES) para el Gemini nativo y superficies sin hooks.");
    }
}
