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
use super::opciones::Opciones;
use super::plan::planificar;
use crate::json::{escribir, leer, Valor};
use crate::relevo::sello::{self, Sello};
use crate::tuberia::Plataforma;
use std::path::{Path, PathBuf};

/// Una máquina en `base`: `home`, `ws` (trabajo), `raiz` (la 5.0) y `n/o` (la 4.x trasladada).
struct Maquina {
    base: PathBuf,
    entorno: Entorno,
}

impl Maquina {
    fn nueva(nombre: &str, con_claude: bool) -> Maquina {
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
            editores: super::extension_editor::MundoEditores::de_prueba(),
            exe_actual: s("externo/engram"),
            version: "9.9.9".into(),
        };
        Maquina { base, entorno }
    }

    fn origen(&self) -> PathBuf {
        self.base.join("n").join("o")
    }

    fn sellar(&self) {
        let o = self.origen();
        let s = Sello {
            base_origen: o.join("data").join("memories.db"),
            raiz_origen: o,
            copiada_ms: 1,
        };
        sello::escribir(Path::new(&self.entorno.raiz), &s).unwrap();
    }

    /// Un proyecto conocido por Claude Code (se crea la carpeta).
    fn proyecto(&self, nombre: &str) -> PathBuf {
        let p = self.base.join(nombre);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    /// `~/.claude.json` con esos proyectos (y, si se da, el ámbito local del primero).
    fn proyectos(&self, carpetas: &[&Path], local: Option<&str>) {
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

    fn entradas(&self, ambito: Ambito) -> Entradas {
        Entradas {
            workspace: self.entorno.cwd.clone(),
            topics: String::new(),
            api_key: None,
            ambito,
            agents_md: false,
        }
    }

    /// Las acciones del plan que tocan la 4.x.
    fn plan_node(&self, ambito: Ambito) -> Vec<Accion> {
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

fn es_de_node(a: &Accion) -> bool {
    matches!(
        a.efecto,
        Efecto::McpCliente { .. } | Efecto::HooksNodeProyecto { .. } | Efecto::AvisoNode
    )
}

fn js(s: &str) -> String {
    escribir(&Valor::Texto(s.to_string())).unwrap()
}

/// La entrada «engram» en forma Node que arranca la 4.x de `raiz`, con su `env`.
fn entrada_node(raiz: &Path, env: &str) -> String {
    let servidor = raiz.join("src").join("server.js");
    format!(
        r#"{{"command":"node","args":[{}],"env":{env}}}"#,
        js(&servidor.to_string_lossy())
    )
}

fn escribir_en(ruta: &Path, texto: &str) {
    std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
    std::fs::write(ruta, texto).unwrap();
}

fn copias(dir: &Path) -> usize {
    std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter(|f| f.file_name().to_string_lossy().contains(".bak-"))
        .count()
}

fn aplicar(m: &Maquina, acciones: Vec<Accion>) -> String {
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

fn una<'a>(acciones: &'a [Accion], ruta: &Path) -> Vec<&'a Accion> {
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

/// Un JSON roto que menciona el origen queda a mano; si no lo menciona, nada. Sin Claude Code,
/// una sola acción de proyecto lleva el ejecutable primero.
#[test]
fn un_json_roto_solo_cuenta_si_menciona_el_origen_y_el_ejecutable_va_primero() {
    let m = Maquina::nueva("roto", false);
    m.sellar();
    let p1 = m.proyecto("p1");
    let servidor = m.origen().join("src").join("server.js");
    escribir_en(
        &p1.join(".mcp.json"),
        &format!(
            r#"{{ "mcpServers": {{ "engram": {{ "args": [{}] roto"#,
            js(&servidor.to_string_lossy())
        ),
    );
    m.proyectos(&[&p1], None);
    let plan = m.plan_node(Ambito::Global);
    assert_eq!(plan.len(), 1);
    assert!(plan[0].tipo == Tipo::Manual && plan[0].descripcion.contains("no se puede leer"));
    escribir_en(&p1.join(".mcp.json"), "{ roto");
    assert!(m.plan_node(Ambito::Global).is_empty());
    let ws = Path::new(&m.entorno.cwd).join(".mcp.json");
    escribir_en(
        &ws,
        &format!(
            r#"{{"mcpServers":{{"engram":{}}}}}"#,
            entrada_node(&m.origen(), "{}")
        ),
    );
    let e = &m.entorno;
    let plan = planificar(e, &detectar(e), &m.entradas(Ambito::Global)).unwrap();
    assert_eq!(plan.acciones[0].tipo, Tipo::Ejecutable);
    assert!(plan
        .acciones
        .iter()
        .any(|a| a.ruta == ws.to_string_lossy() && a.tipo == Tipo::Fusionar));
}

/// Corre el instalador completo con `--apply` y devuelve su código de salida y su texto.
fn instalar(m: &Maquina) -> (i32, String) {
    let (mut consola, memoria) = Consola::en_memoria();
    let opciones = Opciones {
        apply: true,
        ..Opciones::default()
    };
    let codigo = super::flujo::ejecutar(&opciones, &m.entorno, &mut consola, &mut std::io::empty());
    (codigo, memoria.texto())
}

/// Un sitio del origen que el instalador no puede cambiar (ámbito local) cierra con código 1 y lo
/// lista; uno de otra 4.x solo avisa y el código es 0.
#[test]
fn queda_node_sale_con_1_y_otra_instalacion_solo_avisa() {
    let m = Maquina::nueva("d6", false);
    m.sellar();
    let p1 = m.proyecto("p1");
    m.proyectos(&[&p1], Some(&entrada_node(&m.origen(), "{}")));
    let (codigo, texto) = instalar(&m);
    assert_eq!(codigo, 1, "{texto}");
    assert!(
        texto.contains("Quedan 1 sitio(s) que siguen arrancando la 4.x"),
        "{texto}"
    );
    assert!(texto.contains("quedan clientes usando la 4.x"), "{texto}");
    m.proyectos(&[&p1], Some(&entrada_node(&m.base.join("otra"), "{}")));
    let (codigo, texto) = instalar(&m);
    assert_eq!(codigo, 0, "{texto}");
    assert!(texto.contains("no es la trasladada"), "{texto}");
}
