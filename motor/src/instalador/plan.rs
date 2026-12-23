//! Cálculo del plan: qué acciones, en qué orden y con qué condición de existencia.
//!
//! Planificar NO escribe nada (lee el disco para describir el estado actual): es lo que hace la
//! simulación y lo que comparan las pruebas. El orden es el de Node (`planActions`):
//!
//! 1. Ejecutable (solo si algún cliente cablea hooks; se inserta la primera al final)
//! 2. `.env` · 3. `CLAUDE.md` del workspace · 4. `AGENTS.md` · 5. purga del fósil
//! 6. `GEMINI.md` y 7. hooks de Antigravity (con semilla global) · 8. skills
//! 9. espejo de preferencias y 10. `CLAUDE.md` global (con `~/.claude`)
//! 11. hooks, 12. servidor MCP y 13. permisos de Claude Code · 14. extensión de VS Code · 15. poda
//!
//! Al final, la orden `engram` por su nombre ([`super::orden_en_path`]).
//!
//! El ejecutable va PRIMERO porque los hooks cableados después apuntan a ese fichero; si no se
//! puede asegurar, el plan falla antes de cablear nada.
//!
//! La acción del espejo de preferencias solo abre la base (que crea y migra) al APLICAR; planificar
//! y simular no la tocan.
//!
//! Puerta pública: [`planificar`].

use super::accion::{Efecto, Plan};
use super::deteccion::{claude_code_instalado, Cliente, Deteccion};
use super::entorno::Entorno;
use super::entradas::{Ambito, Entradas};
use super::error::ErrorInstalador;
use super::estilo_ruta::norm_path;
use super::ficheros_md::{
    escribe_semilla_global, planificar_agents_md, planificar_claude_global, planificar_claude_md,
    planificar_fosiles, planificar_gemini, procede_bloque_agents_md,
    ruta_reglas_propias_antigravity,
};
use super::hooks_claude::{decidir_toque, hooks_claude_code, ruta_settings};
use super::inventario_node::{inventariar, Alcance};
use super::origen::Origen;
use super::politica_node::{self, ContextoPlan};
use super::{
    datos_producto, ejecutable, env_fichero, espejo, extension_editor, hooks_antigravity,
    hooks_claude, mcp, mcp_antigravity, orden_en_path, permisos, poda, skills, vscode,
};
use std::path::Path;

/// Calcula el plan completo. Falla si no hay plan fiable: sin genoma, sin catálogo o sin poder
/// asegurar este ejecutable en `bin/`.
///
/// # Errors
///
/// [`ErrorInstalador`] si falta el genoma, el catálogo o no se puede asegurar este ejecutable en
/// `bin/`.
pub fn planificar(
    entorno: &Entorno,
    deteccion: &Deteccion,
    entradas: &Entradas,
) -> Result<Plan, ErrorInstalador> {
    let mut plan = Plan::default();
    let workspace = entradas.workspace.as_str();
    let topics = entradas.topics.as_str();
    let mut ejecutable_exigido = false;

    // 1) `.env` del servidor (en la raíz de la instalación: ahí lo lee el servidor).
    plan.acciones.push(env_fichero::planificar(
        entorno,
        entradas.api_key.as_deref(),
    )?);

    // 2) CLAUDE.md del workspace (mínimo para PUSH, conductual para PULL).
    plan.acciones
        .push(planificar_claude_md(entorno, workspace, deteccion, topics));

    // 3) AGENTS.md del workspace: carril PULL agnóstico (lo leen Cursor, Windsurf, Gemini nativo y
    // Cline), fusionado por bloque delimitado y retirado si ya no procede.
    let agents_md = entorno.unir(&[workspace, "AGENTS.md"]);
    let semilla_global = escribe_semilla_global(entorno, deteccion);
    if norm_path(&agents_md) == norm_path(&ruta_reglas_propias_antigravity(entorno)) {
        // El workspace ES `~/.gemini/config`: ese AGENTS.md es el fichero de reglas que el usuario
        // escribe a mano para Antigravity. Ni se escribe ni se retira nada, y no entra en el plan
        // para que tampoco la poda de copias lo mire.
        plan.avisos.push(format!(
            "AGENTS.md: {agents_md} es el fichero de reglas propio de Antigravity; el instalador no lo toca."
        ));
    } else {
        let procede = procede_bloque_agents_md(semilla_global, deteccion, entradas.agents_md);
        plan.acciones
            .push(planificar_agents_md(&agents_md, topics, procede));
    }

    // 4) Purga del fósil `.agents/rules/engram.md`.
    plan.acciones.extend(planificar_fosiles(entorno, workspace));

    // 5) GEMINI.md global y hooks de Antigravity.
    if semilla_global {
        plan.acciones.push(planificar_gemini(entorno, topics));
        // El PostToolUse de Antigravity ya lo atiende el ejecutable de Rust.
        ejecutable_exigido = true;
        plan.acciones.push(hooks_antigravity::planificar(entorno));
        plan.acciones.extend(mcp_antigravity::planificar(entorno));
    }

    // La entrada de VS Code que ya esté en la raíz se pone al día (no se registra si no está).
    plan.acciones.extend(vscode::planificar_limpieza(entorno));

    // 6) Las skills que lleva el propio ejecutable: materializadas en la instalación y enlazadas.
    // Va en el mismo plan que `actualizar` relanza con `instalar --apply`, así que se renuevan con
    // cada versión sin otro camino. Las de la carpeta de trabajo no se enlazan (ver `skills`).
    plan.acciones
        .extend(skills::planificar_incrustadas(entorno));

    // 7) Espejo de preferencias y CLAUDE.md global: solo si la máquina usa Claude Code.
    if claude_code_instalado(entorno) {
        plan.acciones.push(espejo::planificar(entorno));
        plan.acciones.push(planificar_claude_global(entorno));
    }

    // 8) Hooks, servidor MCP y permisos de Claude Code. Gate por TOOLING instalado (`~/.claude`) y
    // no solo por el cliente detectado: desde una terminal normal el detector da «Headless /
    // Unknown» y el paso se omitía aunque Claude Code estuviera instalado.
    let cablea_claude = cablea_claude(entorno, deteccion);
    if cablea_claude {
        ejecutable_exigido = true;
        let toque = decidir_toque(entorno);
        // Sin escribir el genoma: el instalador lo materializa solo tras confirmar (D-704).
        let adn = datos_producto::adn_para_plan(Path::new(&entorno.raiz))?;
        let hooks = hooks_claude_code(entorno, &adn, toque.activo);
        let settings = ruta_settings(entorno, entradas.ambito, workspace);
        plan.acciones.push(hooks_claude::planificar(
            settings.clone(),
            entradas.ambito,
            hooks,
            toque,
        ));
        plan.acciones.push(mcp::planificar(entorno, workspace));
        plan.acciones
            .push(permisos::planificar(entorno, &settings, workspace));
    }

    // 8b) Lo que aún arranca la 4.x trasladada fuera de lo anterior (otros proyectos, otros
    // clientes): se pasa a la 5.0 o se avisa (`politica_node`). Solo aparece si hay algo.
    let node = politica_node::planificar(
        entorno,
        &inventariar(&Alcance::de_entorno(entorno)),
        Origen::de_la_instalacion(&entorno.raiz).as_ref(),
        &contexto_node(entorno, entradas, cablea_claude, Momento::Plan),
    );
    // Lo que se cambia pasa a apuntar al ejecutable: tiene que estar en `bin/` antes.
    ejecutable_exigido |= node.iter().any(|a| {
        matches!(
            a.efecto,
            Efecto::McpCliente { .. } | Efecto::HooksNodeProyecto { .. }
        )
    });
    plan.acciones.extend(node);

    // 9) La extensión de VS Code es parte de Engram: se pone (o se sustituye una más antigua) en
    // cada editor en uso, DESPUÉS de cablear los clientes. Es un paso con fallos blandos: ver
    // `extension_editor`.
    plan.acciones.extend(extension_editor::planificar(entorno));

    // 10) Poda de copias acumuladas.
    plan.acciones
        .extend(poda::planificar(entorno, &plan.acciones));

    // El ejecutable va el primero: los hooks cableados después apuntan a ese fichero.
    if ejecutable_exigido {
        plan.acciones.insert(0, ejecutable::planificar(entorno)?);
    }
    // 11) La orden `engram` por su nombre, solo si el ejecutable queda en `bin/` (lo copia este mismo
    // plan o ya estaba): sin él la carpeta del PATH o el enlace apuntarían a nada. Va al final: no
    // cablea ningún cliente y, si el ejecutable falla, el plan se detiene antes de llegar aquí.
    if ejecutable_exigido || Path::new(&entorno.ejecutable_instalado()).is_file() {
        plan.acciones.push(orden_en_path::planificar(entorno));
    }
    Ok(plan)
}

/// ¿Cablea el plan los hooks, el servidor MCP y los permisos de Claude Code? Por TOOLING instalado
/// (`~/.claude`) y no solo por el cliente detectado: desde una terminal normal el detector da
/// «Headless / Unknown» y el paso se omitía aunque Claude Code estuviera instalado. Una sola regla
/// para el plan y para la comprobación del cierre.
pub(super) fn cablea_claude(entorno: &Entorno, deteccion: &Deteccion) -> bool {
    deteccion.cliente == Cliente::ClaudeCode || claude_code_instalado(entorno)
}

/// Para qué se pide el contexto de la política de la 4.x.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Momento {
    /// Al planificar: cuenta lo que el plan va a poner.
    Plan,
    /// Al cerrar, tras aplicar: solo cuenta lo que de verdad quedó en disco.
    Cierre,
}

/// Lo que la política de la 4.x necesita del plan: si los hooks de la 5.0 están a nivel de usuario
/// y qué ficheros ya atiende otro paso (el `.mcp.json` del workspace y el destino de los hooks, si
/// se cablea Claude Code), para no planificarlos dos veces, y cuál es la raíz propia (lo que apunta
/// a ella es esta instalación en forma vieja, no otra 4.x). El cierre lo vuelve a pedir aquí para
/// comprobar con las mismas reglas lo que queda.
///
/// Causa raíz (2): «hooks de usuario» salía solo de lo PLANIFICADO, así que si el paso global
/// fallaba el cierre seguía dándolos por puestos (y los del proyecto por quitables). Ahora, al
/// planificar, cuentan los que el plan pone o los que ya estaban; al cerrar, solo los que están.
pub(super) fn contexto_node(
    entorno: &Entorno,
    entradas: &Entradas,
    cablea_claude: bool,
    momento: Momento,
) -> ContextoPlan {
    let workspace = entradas.workspace.as_str();
    let planificados =
        momento == Momento::Plan && cablea_claude && entradas.ambito == Ambito::Global;
    ContextoPlan {
        hooks_de_usuario: planificados || hooks_claude::hooks_de_usuario_puestos(entorno),
        ya_cubiertos: if cablea_claude {
            vec![
                mcp::ruta_mcp_json(entorno, workspace),
                ruta_settings(entorno, entradas.ambito, workspace),
            ]
        } else {
            Vec::new()
        },
        raiz_propia: entorno.raiz.clone(),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::instalador::accion::{Efecto, Tipo};
    use crate::instalador::deteccion::detectar;
    use crate::instalador::entorno::Reloj;
    use crate::instalador::entradas::Ambito;
    use crate::tuberia::Plataforma;

    /// Una máquina de pruebas en una carpeta temporal con el genoma mínimo.
    fn maquina(nombre: &str, con_claude: bool) -> (Entorno, std::path::PathBuf) {
        let base =
            std::env::temp_dir().join(format!("engram-plan-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (raiz, home, ws) = (base.join("raiz"), base.join("home"), base.join("ws"));
        for d in [raiz.join("recursos"), home.clone(), ws.clone()] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(
            raiz.join("recursos").join("adn.json"),
            r#"{"version":"t","referencia":[],"reflejos":[{"id":"a","trigger":"t","lesson":"l"}]}"#,
        )
        .unwrap();
        if con_claude {
            std::fs::create_dir_all(home.join(".claude")).unwrap();
        }
        let s = |p: &std::path::Path| p.to_string_lossy().into_owned();
        // Lanzado desde fuera de `bin/` (como tras `cargo build`): la acción es copiar.
        let exe = s(&base.join("externo").join(if cfg!(windows) {
            "engram.exe"
        } else {
            "engram"
        }));
        let entorno = Entorno {
            plataforma: Plataforma::actual(),
            home: s(&home),
            cwd: s(&ws),
            cwd_origen: s(&ws),
            raiz: s(&raiz),
            variables: Default::default(),
            reloj: Reloj::Sistema,
            ejecutor_claude: Box::new(|_| Some("2.1.400 (Claude Code)".to_string())),
            sonda_gpu: Box::new(crate::inferencia::dispositivo::Sondeo::default),
            nombre_corto: Box::new(|_| None),
            editores: crate::instalador::extension_editor::MundoEditores::de_prueba(),
            path_usuario: crate::instalador::orden_en_path::MundoPath::de_prueba(),
            exe_actual: exe,
            version: "9.9.9".into(),
        };
        (entorno, base)
    }

    fn entradas(entorno: &Entorno) -> Entradas {
        Entradas {
            workspace: entorno.cwd.clone(),
            topics: String::new(),
            api_key: None,
            ambito: Ambito::Global,
            agents_md: false,
        }
    }

    fn ficheros_bajo(dir: &Path) -> usize {
        std::fs::read_dir(dir)
            .map(|d| {
                d.flatten()
                    .map(|e| {
                        if e.path().is_dir() {
                            ficheros_bajo(&e.path())
                        } else {
                            1
                        }
                    })
                    .sum()
            })
            .unwrap_or(0)
    }

    #[test]
    fn el_plan_de_una_maquina_limpia_no_escribe_y_va_en_orden() {
        let (entorno, base) = maquina("limpia", false);
        let antes = ficheros_bajo(&base);
        let plan = planificar(&entorno, &detectar(&entorno), &entradas(&entorno)).unwrap();
        assert_eq!(ficheros_bajo(&base), antes, "planificar no escribe nada");
        let titulos: Vec<&str> = plan.acciones.iter().map(|a| a.titulo.as_str()).collect();
        assert_eq!(
            titulos,
            [
                ".env del servidor",
                ".claude/CLAUDE.md",
                "AGENTS.md (carril PULL agnóstico)"
            ]
        );
        // Sin cliente que cablee, el ejecutable no entra en el plan.
        assert!(plan.acciones.iter().all(|a| a.tipo != Tipo::Ejecutable));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn instalar_pone_al_dia_la_entrada_de_vs_code_que_lleva_la_variable_retirada() {
        let (entorno, base) = maquina("vscode", false);
        let dir = Path::new(&entorno.raiz).join(".vscode");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("settings.json"),
            r#"{"claude.mcp.servers":{"engram":{"command":"/o/bin/engram","args":["mcp"],"env":{"ENGRAM_ROOT":"/o"}}}}"#,
        )
        .unwrap();
        let plan = planificar(&entorno, &detectar(&entorno), &entradas(&entorno)).unwrap();
        assert!(plan
            .acciones
            .iter()
            .any(|a| matches!(a.efecto, Efecto::LimpiarVscode { .. })));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn con_claude_el_ejecutable_va_primero_y_el_espejo_se_planifica_sin_aplicar() {
        let (entorno, base) = maquina("claude", true);
        let plan = planificar(&entorno, &detectar(&entorno), &entradas(&entorno)).unwrap();
        let titulos: Vec<&str> = plan.acciones.iter().map(|a| a.titulo.as_str()).collect();
        assert_eq!(
            titulos,
            [
                "Ejecutable de Engram (bin/engram.exe)"
                    .replace(".exe", if cfg!(windows) { ".exe" } else { "" })
                    .as_str(),
                ".env del servidor",
                ".claude/CLAUDE.md",
                "AGENTS.md (carril PULL agnóstico)",
                "Skills de Engram (~/.claude/skills)",
                "Espejo de preferencias (~/.claude/engram-preferences.md)",
                "CLAUDE.md GLOBAL (~/.claude · @import del espejo)",
                "Hooks Claude Code (global)",
                "Servidor MCP de Claude Code",
                "Allowlist de permisos (rebrand SLE)",
                if cfg!(windows) {
                    "Orden engram en el PATH del usuario"
                } else {
                    "Orden engram en ~/.local/bin"
                },
            ]
        );
        let espejo = plan
            .acciones
            .iter()
            .find(|a| a.titulo.starts_with("Espejo"))
            .unwrap();
        assert_eq!(espejo.tipo, Tipo::Crear);
        assert!(matches!(espejo.efecto, Efecto::Espejo));
        assert!(plan.acciones[0].descripcion.starts_with("copiar "));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// El servidor MCP de Antigravity entra en el plan SOLO si su `mcp_config.json` ya tiene una
    /// entrada de Engram (crearlo o añadirla sería otra decisión de producto), justo tras los hooks.
    #[test]
    fn el_mcp_de_antigravity_solo_entra_si_ya_hay_entrada_de_engram() {
        let (entorno, base) = maquina("mcp-antigravity", false);
        let config = Path::new(&entorno.home).join(".gemini").join("config");
        std::fs::create_dir_all(&config).unwrap();
        let titulos = |entorno: &Entorno| -> Vec<String> {
            planificar(entorno, &detectar(entorno), &entradas(entorno))
                .unwrap()
                .acciones
                .iter()
                .map(|a| a.titulo.clone())
                .collect()
        };
        assert!(!titulos(&entorno)
            .iter()
            .any(|t| t.contains("MCP de Antigravity")));
        std::fs::write(
            config.join("mcp_config.json"),
            r#"{"mcpServers":{"engram":{"command":"node","args":["/v/src/server.js"]}}}"#,
        )
        .unwrap();
        let t = titulos(&entorno);
        let hooks = t
            .iter()
            .position(|t| t.starts_with("Hooks de Antigravity"))
            .unwrap();
        assert!(t[hooks + 1].contains("MCP de Antigravity"), "{t:?}");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// D-704: sin genoma en disco se planifica con el incrustado (el que se escribirá al aplicar) y
    /// el plan es el mismo; un genoma de disco corrupto sigue sin dar plan.
    #[test]
    fn sin_genoma_en_disco_el_plan_es_el_mismo_y_uno_corrupto_no_da_plan() {
        let (entorno, base) = maquina("sin-adn", true);
        let ruta = Path::new(&entorno.raiz).join("recursos").join("adn.json");
        let con = planificar(&entorno, &detectar(&entorno), &entradas(&entorno)).unwrap();
        std::fs::remove_file(&ruta).unwrap();
        let sin = planificar(&entorno, &detectar(&entorno), &entradas(&entorno)).unwrap();
        assert_eq!(con.acciones.len(), sin.acciones.len());
        assert!(!ruta.exists(), "planificar no escribe el genoma");
        std::fs::write(&ruta, b"{ no es json").unwrap();
        let r = planificar(&entorno, &detectar(&entorno), &entradas(&entorno));
        assert!(matches!(r, Err(ErrorInstalador::Genoma(_))));
        let _ = std::fs::remove_dir_all(&base);
    }
}
