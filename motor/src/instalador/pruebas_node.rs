//! Pruebas del paso a la 5.0 de lo que aún arranca la 4.x trasladada: inventario, política, plan,
//! aplicación y cierre del instalador. Todo en carpetas temporales con un `Entorno` literal.

use super::accion::{Accion, Efecto, Plan, Tipo};
use super::aplicar::aplicar_plan;
use super::consola::Consola;
use super::contexto::Contexto;
use super::deteccion::detectar;
use super::entorno::{Entorno, Reloj};
use super::entradas::{Ambito, Entradas};
use super::estilo_ruta::norm_path;
use super::plan::planificar;
use crate::json::{escribir, leer, Valor};
use crate::relevo::sello::{self, Sello};
use crate::tuberia::Plataforma;
use std::path::{Path, PathBuf};

/// Una máquina en `base`: `home`, `ws` (trabajo), `raiz` (la 5.0) y `n/o` (la 4.x trasladada).
pub(super) struct Maquina {
    pub(super) base: PathBuf,
    pub(super) entorno: Entorno,
}

impl Maquina {
    pub(super) fn nueva(nombre: &str, con_claude: bool) -> Maquina {
        let base =
            std::env::temp_dir().join(format!("engram-node-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for d in ["home", "ws", "raiz/recursos", "n/o/bin"] {
            std::fs::create_dir_all(base.join(d)).unwrap();
        }
        if con_claude {
            std::fs::create_dir_all(base.join("home").join(".claude")).unwrap();
        }
        let s = |p: &str| base.join(p).to_string_lossy().into_owned();
        let entorno = Entorno {
            plataforma: Plataforma::actual(),
            home: s("home"),
            cwd: s("ws"),
            cwd_origen: s("ws"),
            raiz: s("raiz"),
            variables: Default::default(),
            reloj: Reloj::escalonado(1_700_000_000_000, 1000),
            ejecutor_claude: Box::new(|_| None),
            sonda_gpu: Box::new(crate::inferencia::dispositivo::Sondeo::default),
            nombre_corto: Box::new(|_| None),
            editores: super::extension_editor::MundoEditores::de_prueba(),
            path_usuario: crate::instalador::orden_en_path::MundoPath::de_prueba(),
            exe_actual: s("externo/engram"),
            version: "9.9.9".into(),
        };
        Maquina { base, entorno }
    }

    pub(super) fn origen(&self) -> PathBuf {
        self.base.join("n").join("o")
    }

    pub(super) fn sellar(&self) {
        let o = self.origen();
        let s = Sello {
            base_origen: o.join("data").join("memories.db"),
            raiz_origen: o,
            copiada_ms: 1,
            foto: None,
            huella_destino: None,
        };
        sello::escribir(Path::new(&self.entorno.raiz), &s).unwrap();
    }

    /// Un proyecto conocido por Claude Code (se crea la carpeta).
    pub(super) fn proyecto(&self, nombre: &str) -> PathBuf {
        let p = self.base.join(nombre);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    /// `~/.claude.json` con esos proyectos (y, si se da, el ámbito local del primero).
    pub(super) fn proyectos(&self, carpetas: &[&Path], local: Option<&str>) {
        let entradas: Vec<String> = carpetas
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let datos = match (i, local) {
                    (0, Some(l)) => format!(r#"{{"mcpServers":{{"engram":{l}}}}}"#),
                    _ => "{}".to_string(),
                };
                format!("{}:{datos}", js(&c.to_string_lossy()))
            })
            .collect();
        let texto = format!(r#"{{"projects":{{{}}}}}"#, entradas.join(","));
        std::fs::write(self.base.join("home").join(".claude.json"), texto).unwrap();
    }

    pub(super) fn entradas(&self, ambito: Ambito) -> Entradas {
        Entradas {
            workspace: self.entorno.cwd.clone(),
            topics: String::new(),
            api_key: None,
            ambito,
            agents_md: false,
        }
    }

    /// Lo que deja el paso de los hooks de usuario cuando se aplica bien: un hook de esta
    /// instalación en `~/.claude/settings.json` (las pruebas que aplican solo lo de la 4.x lo
    /// necesitan para que los hooks de un proyecto se puedan quitar).
    pub(super) fn poner_hooks_de_usuario(&self) {
        let orden = super::ordenes_propias::orden_de_script(
            self.entorno.plataforma,
            &self.entorno.bin(),
            "hook-stop.js",
            false,
        );
        escribir_en(
            &self.base.join("home").join(".claude").join("settings.json"),
            &format!(
                r#"{{"hooks":{{"Stop":[{{"hooks":[{{"type":"command","command":{}}}]}}]}}}}"#,
                js(&orden)
            ),
        );
    }

    /// Las acciones del plan que tocan la 4.x.
    pub(super) fn plan_node(&self, ambito: Ambito) -> Vec<Accion> {
        let e = &self.entorno;
        planificar(e, &detectar(e), &self.entradas(ambito))
            .unwrap()
            .acciones
            .into_iter()
            .filter(es_de_node)
            .collect()
    }
}

impl Drop for Maquina {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

pub(super) fn es_de_node(a: &Accion) -> bool {
    matches!(
        a.efecto,
        Efecto::McpCliente { .. } | Efecto::HooksNodeProyecto { .. } | Efecto::AvisoNode
    )
}

pub(super) fn js(s: &str) -> String {
    escribir(&Valor::Texto(s.to_string())).unwrap()
}

/// La entrada «engram» en forma Node que arranca la 4.x de `raiz`, con su `env`.
pub(super) fn entrada_node(raiz: &Path, env: &str) -> String {
    let servidor = raiz.join("src").join("server.js");
    format!(
        r#"{{"command":"node","args":[{}],"env":{env}}}"#,
        js(&servidor.to_string_lossy())
    )
}

pub(super) fn escribir_en(ruta: &Path, texto: &str) {
    std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
    std::fs::write(ruta, texto).unwrap();
}

pub(super) fn copias(dir: &Path) -> usize {
    std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter(|f| f.file_name().to_string_lossy().contains(".bak-"))
        .count()
}

pub(super) fn aplicar(m: &Maquina, acciones: Vec<Accion>) -> String {
    let (mut consola, memoria) = Consola::en_memoria();
    let plan = Plan {
        acciones,
        ..Plan::default()
    };
    let r = aplicar_plan(
        &mut Contexto {
            entorno: &m.entorno,
            consola: &mut consola,
        },
        &plan,
    );
    assert_eq!(r.errores, 0, "{}", memoria.texto());
    memoria.texto()
}

pub(super) fn una<'a>(acciones: &'a [Accion], ruta: &Path) -> Vec<&'a Accion> {
    let r = norm_path(&ruta.to_string_lossy());
    acciones
        .iter()
        .filter(|a| norm_path(&a.ruta) == r)
        .collect()
}

/// P1 a P6 de la especificación, la aplicación y la segunda pasada.
#[test]
fn los_proyectos_se_pasan_a_la_5_0_o_se_avisan_segun_la_regla() {
    let m = Maquina::nueva("p1p6", true);
    m.sellar();
    let o = m.origen();
    let (p1, p2, p4, p5) = (
        m.proyecto("p1"),
        m.proyecto("p2"),
        m.proyecto("p4"),
        m.proyecto("p5"),
    );
    let p6 = m.proyecto("n/o/sub");
    let p3 = m.base.join("p3");
    let mcp1 = p1.join(".mcp.json");
    escribir_en(
        &mcp1,
        &format!(
            r#"{{"mcpServers":{{"otro":{{"command":"x"}},"engram":{}}}}}"#,
            entrada_node(&o, r#"{"MCP_MEMORY_DB":"/d.db","A":"1"}"#)
        ),
    );
    let mcp2 = p2.join(".mcp.json");
    let otra = format!(
        r#"{{"mcpServers":{{"engram":{}}}}}"#,
        entrada_node(&m.base.join("otra"), "{}")
    );
    escribir_en(&mcp2, &otra);
    let hook = js(&format!(
        "node \"{}\"",
        o.join("bin").join("hook-stop.js").display()
    ));
    let linea = js(&format!(
        "node \"{}\"",
        o.join("bin").join("statusline-engram.js").display()
    ));
    let ajustes4 = p4.join(".claude").join("settings.json");
    escribir_en(
        &ajustes4,
        &format!(
            r#"{{"hooks":{{"Stop":[{{"hooks":[{{"type":"command","command":{hook}}},{{"type":"command","command":"node /x/notify.js"}}]}}]}},"statusLine":{{"type":"command","command":{linea}}}}}"#
        ),
    );
    let mcp6 = p6.join(".mcp.json");
    escribir_en(
        &mcp6,
        &format!(
            r#"{{"mcpServers":{{"engram":{}}}}}"#,
            entrada_node(&o, "{}")
        ),
    );
    m.proyectos(
        &[&p5, &p1, &p2, &p3, &p4, &p6],
        Some(&entrada_node(&o, "{}")),
    );

    let antes = std::fs::read_to_string(&mcp1).unwrap();
    let plan = m.plan_node(Ambito::Global);
    assert_eq!(
        std::fs::read_to_string(&mcp1).unwrap(),
        antes,
        "planificar no escribe"
    );
    let a1 = una(&plan, &mcp1);
    assert_eq!(a1.len(), 1);
    assert_eq!(a1[0].titulo, "Servidor MCP de un proyecto (.mcp.json)");
    assert!(a1[0]
        .descripcion
        .contains(&o.to_string_lossy().into_owned()));
    let a2 = una(&plan, &mcp2);
    assert!(a2[0].tipo == Tipo::Manual && a2[0].descripcion.contains("no es la trasladada"));
    assert!(plan.iter().all(|a| !a.ruta.contains("p3")), "P3 no existe");
    assert_eq!(
        una(&plan, &ajustes4)[0].titulo,
        "Hooks de la 4.x en un proyecto (Claude Code)"
    );
    let local = plan
        .iter()
        .find(|a| a.titulo.contains("servidor MCP local"))
        .unwrap();
    assert!(local
        .descripcion
        .contains("claude mcp remove engram --scope local"));
    assert!(local
        .descripcion
        .contains(&p5.to_string_lossy().into_owned()));
    assert!(
        una(&plan, &mcp6)
            .first()
            .is_some_and(|a| a.descripcion.contains("dentro de la 4.x")),
        "{plan:#?}"
    );

    // El paso global de los hooks (que esta prueba no aplica) los ha dejado puestos.
    m.poner_hooks_de_usuario();
    let salida = aplicar(&m, plan);
    assert!(salida.contains("REVISAR A MANO"), "{salida}");
    let v = leer(&std::fs::read_to_string(&mcp1).unwrap()).unwrap();
    let e = v.campo("mcpServers").unwrap().campo("engram").unwrap();
    assert_eq!(
        e.campo("command").and_then(Valor::como_texto),
        Some(m.entorno.ejecutable_instalado().as_str())
    );
    let env = e.campo("env").unwrap();
    assert!(env.campo("MCP_MEMORY_DB").is_none() && env.campo("A").is_some());
    assert!(v.campo("mcpServers").unwrap().campo("otro").is_some());
    assert_eq!(copias(&p1), 1);
    assert_eq!(
        std::fs::read_to_string(&mcp2).unwrap(),
        otra,
        "otra 4.x intacta"
    );
    let a4 = std::fs::read_to_string(&ajustes4).unwrap();
    assert!(
        a4.contains("notify.js") && !a4.contains("hook-stop.js"),
        "{a4}"
    );
    assert!(
        !a4.contains("statusline-engram.js") && a4.contains("statusline"),
        "{a4}"
    );

    // Segunda pasada: nada que escribir ni copias nuevas.
    let segunda = m.plan_node(Ambito::Global);
    assert!(
        segunda.iter().all(|a| a.tipo == Tipo::Manual),
        "{segunda:?}"
    );
    aplicar(&m, segunda);
    assert_eq!(copias(&p1), 1);
    assert_eq!(copias(&p4.join(".claude")), 1);
}

/// Sin sello todo es aviso; con ámbito de proyecto los hooks no se quitan solos.
#[test]
fn sin_sello_todo_es_aviso_y_sin_hooks_de_usuario_los_del_proyecto_quedan() {
    let m = Maquina::nueva("sin-sello", true);
    let p1 = m.proyecto("p1");
    let mcp1 = p1.join(".mcp.json");
    escribir_en(
        &mcp1,
        &format!(
            r#"{{"mcpServers":{{"engram":{}}}}}"#,
            entrada_node(&m.origen(), "{}")
        ),
    );
    let hook = js(&format!(
        "node \"{}\"",
        m.origen().join("bin").join("hook-stop.js").display()
    ));
    let ajustes = p1.join(".claude").join("settings.json");
    escribir_en(
        &ajustes,
        &format!(r#"{{"hooks":{{"Stop":[{{"hooks":[{{"command":{hook}}}]}}]}}}}"#),
    );
    // Lo que apunta a la propia raíz es esta instalación en forma vieja (actualizada en su sitio),
    // no una 4.x: de eso se ocupa la migración de siempre y aquí no aparece.
    let p2 = m.proyecto("p2");
    let propia = Path::new(&m.entorno.raiz);
    let entrada = entrada_node(propia, "{}");
    escribir_en(
        &p2.join(".mcp.json"),
        &format!(r#"{{"mcpServers":{{"engram":{entrada}}}}}"#),
    );
    m.proyectos(&[&p1, &p2], None);
    let plan = m.plan_node(Ambito::Global);
    assert_eq!(plan.len(), 2, "{plan:?}");
    assert!(plan
        .iter()
        .all(|a| a.descripcion.contains("no registra haberla trasladado")));
    m.sellar();
    let plan = m.plan_node(Ambito::Proyecto);
    let h = una(&plan, &ajustes);
    assert!(h[0].tipo == Tipo::Manual && h[0].descripcion.contains("no están a nivel de usuario"));
}

/// En el relevo `cwd` es la raíz nueva: el `.mcp.json` de la carpeta de lanzamiento se trata, el
/// del workspace lo atiende su paso (una sola acción) y los ajustes globales no se repiten aunque
/// el directorio personal sea un proyecto.
#[test]
fn la_carpeta_de_lanzamiento_se_trata_y_nada_se_repite() {
    let mut m = Maquina::nueva("relevo", true);
    m.sellar();
    let o = m.origen();
    let lanzado = m.proyecto("lanzado");
    m.entorno.cwd = m.entorno.raiz.clone();
    m.entorno.cwd_origen = lanzado.to_string_lossy().into_owned();
    let nodo = format!(
        r#"{{"mcpServers":{{"engram":{}}}}}"#,
        entrada_node(&o, "{}")
    );
    escribir_en(&lanzado.join(".mcp.json"), &nodo);
    escribir_en(&Path::new(&m.entorno.raiz).join(".mcp.json"), &nodo);
    let hook = js(&format!(
        "node \"{}\"",
        o.join("bin").join("hook-stop.js").display()
    ));
    let global = m.base.join("home").join(".claude").join("settings.json");
    escribir_en(
        &global,
        &format!(r#"{{"hooks":{{"Stop":[{{"hooks":[{{"command":{hook}}}]}}]}}}}"#),
    );
    m.proyectos(&[&m.base.join("home"), &lanzado], None);
    let plan = m.plan_node(Ambito::Global);
    assert_eq!(plan.len(), 1, "{plan:?}");
    assert_eq!(plan[0].ruta, lanzado.join(".mcp.json").to_string_lossy());
    assert!(matches!(plan[0].efecto, Efecto::McpCliente { .. }));
}

/// 11a: los hooks del origen bajo un evento que el instalador no gestiona (`Notification`) se quitan
/// igual que los de `Stop`, y la segunda pasada ya no encuentra nada (antes el pendiente quedaba
/// «reparable» para siempre). El hook del usuario del mismo grupo se queda.
#[test]
fn los_hooks_del_origen_se_quitan_de_cualquier_evento_y_la_segunda_pasada_no_ve_nada() {
    let m = Maquina::nueva("eventos", true);
    m.sellar();
    let o = m.origen();
    let p = m.proyecto("p");
    let hook = |g: &str| js(&format!("node \"{}\"", o.join("bin").join(g).display()));
    let ajustes = p.join(".claude").join("settings.json");
    escribir_en(
        &ajustes,
        &format!(
            r#"{{"hooks":{{"Stop":[{{"hooks":[{{"command":{}}}]}}],"Notification":[{{"hooks":[{{"command":{}}},{{"command":"mio.sh"}}]}}]}}}}"#,
            hook("hook-stop.js"),
            hook("hook-session-end.js")
        ),
    );
    m.proyectos(&[&p], None);
    let plan = m.plan_node(Ambito::Global);
    let a = una(&plan, &ajustes);
    assert!(
        a.len() == 1 && matches!(a[0].efecto, Efecto::HooksNodeProyecto { .. }),
        "{plan:?}"
    );
    m.poner_hooks_de_usuario();
    aplicar(&m, plan);
    let texto = std::fs::read_to_string(&ajustes).unwrap();
    assert!(
        !texto.contains("hook-stop.js") && !texto.contains("hook-session-end.js"),
        "{texto}"
    );
    assert!(texto.contains("mio.sh"), "{texto}");
    assert!(
        una(&m.plan_node(Ambito::Global), &ajustes).is_empty(),
        "repetir converge"
    );
}

/// 11b: «engram» y «miura-recall» apuntan los dos al origen: se sustituye «engram» y se retira
/// «miura-recall» en la misma escritura (una sola copia) y la segunda pasada no ve nada.
#[test]
fn engram_y_miura_recall_del_origen_convergen_en_una_pasada() {
    let m = Maquina::nueva("miura", true);
    m.sellar();
    let p = m.proyecto("p");
    let mcp = p.join(".mcp.json");
    let nodo = entrada_node(&m.origen(), "{}");
    escribir_en(
        &mcp,
        &format!(
            r#"{{"mcpServers":{{"engram":{nodo},"miura-recall":{nodo},"otro":{{"command":"x"}}}}}}"#
        ),
    );
    m.proyectos(&[&p], None);
    let plan = m.plan_node(Ambito::Global);
    assert_eq!(una(&plan, &mcp).len(), 1, "{plan:?}");
    let salida = aplicar(&m, plan);
    assert!(salida.contains("«miura-recall»"), "{salida}");
    let v = leer(&std::fs::read_to_string(&mcp).unwrap()).unwrap();
    let s = v.campo("mcpServers").unwrap();
    assert!(s.campo("miura-recall").is_none() && s.campo("otro").is_some());
    assert_eq!(
        s.campo("engram")
            .and_then(|e| e.campo("command"))
            .and_then(Valor::como_texto),
        Some(m.entorno.ejecutable_instalado().as_str())
    );
    assert_eq!(copias(&p), 1);
    assert!(una(&m.plan_node(Ambito::Global), &mcp).is_empty());
}

/// Regla general de 11: «miura-recall» arranca el origen y «engram» es de otra 4.x. No se decide
/// cuál sobra: la sustitución no cambia nada y la acción falla con la instrucción manual, sin ✅ ni
/// «repite la orden»; el fichero queda intacto.
#[test]
fn un_paso_reparable_que_no_cambia_nada_se_presenta_como_manual() {
    let m = Maquina::nueva("sin-cambio", true);
    m.sellar();
    let p = m.proyecto("p");
    let mcp = p.join(".mcp.json");
    let texto = format!(
        r#"{{"mcpServers":{{"engram":{},"miura-recall":{}}}}}"#,
        entrada_node(&m.base.join("otra"), "{}"),
        entrada_node(&m.origen(), "{}")
    );
    escribir_en(&mcp, &texto);
    m.proyectos(&[&p], None);
    let plan: Vec<Accion> = m
        .plan_node(Ambito::Global)
        .into_iter()
        .filter(|a| matches!(a.efecto, Efecto::McpCliente { .. }))
        .collect();
    assert_eq!(plan.len(), 1, "{plan:?}");
    let (mut consola, memoria) = Consola::en_memoria();
    let r = aplicar_plan(
        &mut Contexto {
            entorno: &m.entorno,
            consola: &mut consola,
        },
        &Plan {
            acciones: plan,
            ..Plan::default()
        },
    );
    let salida = memoria.texto();
    assert_eq!(r.errores, 1, "{salida}");
    assert!(salida.contains("no se ha podido cambiar solo"), "{salida}");
    assert!(!salida.contains("pasado de la 4.x a la 5.0"), "{salida}");
    assert_eq!(std::fs::read_to_string(&mcp).unwrap(), texto);
}

/// 2: el plan cuenta con los hooks de usuario que va a poner el paso global. Si ese paso no los
/// deja puestos (falló), los del proyecto se RETIENEN con la explicación y el fichero queda
/// intacto; el cierre ya no los da por quitables. Con los de usuario puestos, se quitan.
#[test]
fn sin_los_hooks_de_usuario_puestos_los_del_proyecto_se_retienen() {
    use super::origen::Origen;
    use super::plan::{contexto_node, Momento};
    use super::politica_node::pendientes;
    let m = Maquina::nueva("retener", true);
    m.sellar();
    let p = m.proyecto("p");
    let hook = js(&format!(
        "node \"{}\"",
        m.origen().join("bin").join("hook-stop.js").display()
    ));
    let ajustes = p.join(".claude").join("settings.json");
    let texto = format!(r#"{{"hooks":{{"Stop":[{{"hooks":[{{"command":{hook}}}]}}]}}}}"#);
    escribir_en(&ajustes, &texto);
    m.proyectos(&[&p], None);
    let plan = m.plan_node(Ambito::Global);
    assert_eq!(una(&plan, &ajustes).len(), 1, "{plan:?}");

    // El paso global no se ha aplicado: nada en `~/.claude/settings.json`.
    let (mut consola, memoria) = Consola::en_memoria();
    let r = aplicar_plan(
        &mut Contexto {
            entorno: &m.entorno,
            consola: &mut consola,
        },
        &Plan {
            acciones: plan.clone(),
            ..Plan::default()
        },
    );
    let salida = memoria.texto();
    assert_eq!(r.errores, 1, "{salida}");
    assert!(
        salida.contains("no se quitan los hooks de la 4.x")
            && salida.contains("el proyecto se quedaría sin ninguno"),
        "{salida}"
    );
    assert_eq!(std::fs::read_to_string(&ajustes).unwrap(), texto);
    // El cierre mira el disco: el pendiente ya no es «reparable» sino a mano.
    let e = &m.entorno;
    let cierre = contexto_node(e, &m.entradas(Ambito::Global), true, Momento::Cierre);
    let quedan = pendientes(
        &super::inventario_node::inventariar(&super::inventario_node::Alcance::de_entorno(e)),
        Origen::de_la_instalacion(&e.raiz).as_ref(),
        &cierre,
    );
    assert!(
        quedan.len() == 1 && !quedan[0].reparable && quedan[0].bloquea,
        "{quedan:?}"
    );

    m.poner_hooks_de_usuario();
    aplicar(&m, plan);
    assert!(!std::fs::read_to_string(&ajustes)
        .unwrap()
        .contains("hook-stop.js"));
}

/// Escribe en `carpeta` unos ajustes de VS Code como los que trae seguidos por git el repositorio
/// de la 4.x: arranca su propio servidor con `${workspaceFolder}`.
fn ajustes_con_variable(carpeta: &Path) {
    escribir_en(
        &carpeta.join(".vscode").join("settings.json"),
        r#"{"claude.mcp.servers":{"engram":{"command":"node","args":["${workspaceFolder}/src/server.js"],"env":{"ENGRAM_ROOT":"x"}}}}"#,
    );
}

/// Inventario, clasificación, pendientes y plan de una máquina con `carpeta` como único proyecto
/// que conoce Claude Code (y la 4.x trasladada sellada).
fn vscode_de(
    m: &Maquina,
    carpeta: &Path,
) -> (
    Vec<super::inventario_node::Rastro>,
    Vec<super::politica_node::Pendiente>,
    Vec<Accion>,
) {
    use super::inventario_node::{inventariar, Alcance};
    use super::origen::Origen;
    use super::plan::{contexto_node, Momento};
    use super::politica_node::pendientes;
    m.sellar();
    m.proyectos(&[carpeta], None);
    let e = &m.entorno;
    let rastros = inventariar(&Alcance::de_entorno(e)).rastros;
    let cierre = contexto_node(e, &m.entradas(Ambito::Global), true, Momento::Cierre);
    let quedan = pendientes(
        &inventariar(&Alcance::de_entorno(e)),
        Origen::de_la_instalacion(&e.raiz).as_ref(),
        &cierre,
    );
    (rastros, quedan, m.plan_node(Ambito::Global))
}

/// Causa raíz: `${workspaceFolder}` quedaba como raíz literal y la propia carpeta de la 4.x salía
/// como «otra instalación». Aquí el inventario la traduce (a), la política la trata como «dentro
/// de la 4.x»: aviso en el plan, ni pendiente ni bloqueo (b).
#[test]
fn los_ajustes_de_vscode_dentro_de_la_4x_con_workspace_folder_son_de_la_propia_4x() {
    use super::politica_node::{clasificar, Motivo, Trato};
    let m = Maquina::nueva("vscode-dentro", true);
    let o = m.origen();
    ajustes_con_variable(&o);
    let (rastros, quedan, plan) = vscode_de(&m, &o);
    let r = rastros
        .iter()
        .find(|r| r.lugar == super::inventario_node::Lugar::VscodeProyecto)
        .unwrap_or_else(|| panic!("sin rastro de VS Code: {rastros:?}"));
    assert_eq!(norm_path(&r.raiz), norm_path(&o.to_string_lossy()));
    assert!(!r.raiz.contains("${"), "{}", r.raiz);
    let origen = super::origen::Origen::de_la_instalacion(&m.entorno.raiz);
    assert_eq!(
        clasificar(r, origen.as_ref(), true),
        Trato::Manual(Motivo::DentroDeLaCuatro)
    );
    assert!(quedan.is_empty(), "{quedan:?}");
    let aviso = una(&plan, &o.join(".vscode").join("settings.json"));
    assert_eq!(aviso.len(), 1, "{plan:?}");
    assert!(
        aviso[0].descripcion.contains("dentro de la 4.x")
            && !aviso[0].descripcion.contains("no es la trasladada"),
        "{}",
        aviso[0].descripcion
    );
}

/// La misma entrada en OTRO proyecto es de verdad otra instalación, y el texto nombra la carpeta
/// real de ese proyecto, no el literal de la variable (c).
#[test]
fn la_entrada_con_workspace_folder_de_otro_proyecto_nombra_su_carpeta_real() {
    let m = Maquina::nueva("vscode-otra", true);
    let q = m.proyecto("q");
    ajustes_con_variable(&q);
    let (_, quedan, plan) = vscode_de(&m, &q);
    let aviso = una(&plan, &q.join(".vscode").join("settings.json"));
    assert_eq!(aviso.len(), 1, "{plan:?}");
    let d = &aviso[0].descripcion;
    assert!(
        d.contains("no es la trasladada") && d.contains(&q.to_string_lossy().into_owned()),
        "{d}"
    );
    assert!(!d.contains("workspaceFolder"), "{d}");
    // Otra 4.x: se avisa pero ni bloquea ni cuenta como pendiente de la trasladada.
    assert!(quedan.iter().all(|p| !p.bloquea), "{quedan:?}");
}

/// La carpeta de ESTA instalación con esa entrada no se anuncia como «otra instalación» (d).
#[test]
fn la_raiz_propia_con_workspace_folder_no_se_anuncia() {
    let m = Maquina::nueva("vscode-propia", true);
    let propia = PathBuf::from(&m.entorno.raiz);
    ajustes_con_variable(&propia);
    let (rastros, quedan, plan) = vscode_de(&m, &propia);
    assert_eq!(rastros.len(), 1, "{rastros:?}");
    assert!(quedan.is_empty(), "{quedan:?}");
    assert!(plan.is_empty(), "{plan:?}");
}
