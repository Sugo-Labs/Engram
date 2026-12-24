//! Pruebas del paso a la 5.0 de lo que aún arranca la 4.x trasladada en los clientes de la tabla
//! (Cursor, Gemini CLI y los de solo detectar), de los ficheros ilegibles, del código de salida y de
//! la desinstalación. Las máquinas de juguete son las de [`super::pruebas_node`].

use super::accion::Tipo;
use super::bloques::generar_claude_md;
use super::clientes_mcp::{rutas, CLIENTES};
use super::consola::Consola;
use super::deteccion::detectar;
use super::entradas::Ambito;
use super::estilo_ruta::norm_path;
use super::inventario_node::{inventariar, Alcance};
use super::opciones::Opciones;
use super::orden_en_path::orden;
use super::plan::planificar;
use super::plan_retirada;
use super::pruebas_node::{aplicar, copias, entrada_node, escribir_en, js, una, Maquina};
use crate::json::{leer, Valor};
use crate::tuberia::Plataforma;
use std::path::Path;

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
    let repetir = format!("repite {}.", orden(&m.entorno, "instalar --apply"));
    assert!(plan[0].descripcion.contains(&repetir), "{plan:?}");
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

/// 9: un JSON roto DENTRO de la carpeta de la 4.x que la menciona solo se avisa en el plan (como
/// cualquier sitio de dentro): no es un pendiente, así que ni bloquea ni sale en la salud. Fuera de
/// ella, el mismo fichero sí bloquea.
#[test]
fn un_json_roto_dentro_de_la_4x_ni_bloquea_ni_es_pendiente() {
    use super::origen::Origen;
    use super::politica_node::{pendientes, ContextoPlan};
    let m = Maquina::nueva("roto-dentro", false);
    m.sellar();
    let (dentro, fuera) = (m.proyecto("n/o/sub"), m.proyecto("p1"));
    let servidor = m.origen().join("src").join("server.js");
    let roto = format!(
        r#"{{ "mcpServers": {{ "engram": {{ "args": [{}] roto"#,
        js(&servidor.to_string_lossy())
    );
    escribir_en(&dentro.join(".mcp.json"), &roto);
    m.proyectos(&[&dentro], None);
    let plan = m.plan_node(Ambito::Global);
    assert_eq!(plan.len(), 1, "{plan:?}");
    assert!(
        plan[0].tipo == Tipo::Manual && plan[0].descripcion.contains("dentro de la 4.x"),
        "{plan:?}"
    );
    let quedan = || {
        pendientes(
            &inventariar(&Alcance::de_entorno(&m.entorno)),
            Origen::de_la_instalacion(&m.entorno.raiz).as_ref(),
            &ContextoPlan::default(),
        )
    };
    assert!(quedan().is_empty(), "{:?}", quedan());
    escribir_en(&fuera.join(".mcp.json"), &roto);
    m.proyectos(&[&dentro, &fuera], None);
    let q = quedan();
    assert!(q.len() == 1 && q[0].bloquea, "{q:?}");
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

/// El cierre pide la orden a su dueño: con `engram` fuera del PATH de esta terminal sugiere la ruta
/// completa y dice por qué (antes decía `engram doctor`, que daba «orden no encontrada»); con su
/// carpeta ya en el PATH basta el nombre y no añade nota.
#[test]
fn el_cierre_da_la_ruta_completa_si_engram_no_esta_en_el_path_y_el_nombre_si_lo_esta() {
    let mut m = Maquina::nueva("cierre-orden", false);
    let exe = m.entorno.exe_actual.clone();
    let (_, texto) = instalar(&m);
    assert!(
        texto.contains(&format!("Diagnóstico del entorno: {exe} doctor")),
        "{texto}"
    );
    assert!(
        !texto.contains("Diagnóstico del entorno: engram doctor"),
        "{texto}"
    );
    assert!(texto.contains("ruta completa"), "{texto}");
    if texto.contains("no se detectó ningún cliente") {
        assert!(
            texto.contains(&format!("`{exe} instalar --apply`")),
            "{texto}"
        );
    }
    let bin = m.entorno.bin();
    m.entorno.variables.insert("PATH".to_string(), bin);
    let (_, texto) = instalar(&m);
    assert!(
        texto.contains("Diagnóstico del entorno: engram doctor"),
        "{texto}"
    );
    assert!(!texto.contains("ruta completa"), "{texto}");
}

/// Una entrada con `disabled` del usuario.
fn con_disabled(entrada: &str) -> String {
    let sin_cierre = entrada.strip_suffix('}').unwrap_or(entrada);
    format!("{sin_cierre},\"disabled\":true}}")
}

/// La entrada «engram» de ESTA instalación (la 5.0).
fn entrada_propia(m: &Maquina) -> String {
    format!(
        r#"{{"command":{},"args":["mcp"]}}"#,
        js(&m.entorno.ejecutable_instalado())
    )
}

/// Cursor con la entrada del origen: se sustituye en sitio con una sola copia, conserva lo ajeno y
/// `disabled`, y la segunda pasada no hace nada. Gemini CLI con otra 4.x: a mano.
#[test]
fn cursor_del_origen_se_sustituye_y_gemini_con_otra_4x_se_avisa() {
    let m = Maquina::nueva("cursor", false);
    m.sellar();
    let home = m.base.join("home");
    let cursor = home.join(".cursor").join("mcp.json");
    let entrada = con_disabled(&entrada_node(
        &m.origen(),
        r#"{"MCP_MEMORY_DB":"/d.db","A":"1"}"#,
    ));
    escribir_en(
        &cursor,
        &format!(r#"{{"mcpServers":{{"ajeno":{{"command":"a"}},"engram":{entrada}}}}}"#),
    );
    let gemini = home.join(".gemini").join("settings.json");
    let otra = format!(
        r#"{{"mcpServers":{{"engram":{}}}}}"#,
        entrada_node(&m.base.join("otra"), "{}")
    );
    escribir_en(&gemini, &otra);
    let plan = m.plan_node(Ambito::Global);
    let a = una(&plan, &cursor);
    assert_eq!(a.len(), 1, "{plan:?}");
    assert_eq!(a[0].titulo, "Servidor MCP de Cursor (~/.cursor/mcp.json)");
    assert_eq!(a[0].tipo, Tipo::Fusionar);
    let g = una(&plan, &gemini);
    assert!(g[0].tipo == Tipo::Manual && g[0].descripcion.contains("no es la trasladada"));
    let salida = aplicar(&m, plan);
    assert!(salida.contains("pasado de la 4.x a la 5.0"), "{salida}");
    assert!(
        salida.contains("Se han quitado de su env: MCP_MEMORY_DB."),
        "{salida}"
    );
    let v = leer(&std::fs::read_to_string(&cursor).unwrap()).unwrap();
    let e = v.campo("mcpServers").unwrap().campo("engram").unwrap();
    assert_eq!(
        e.campo("command").and_then(Valor::como_texto),
        Some(m.entorno.ejecutable_instalado().as_str())
    );
    assert_eq!(e.campo("disabled"), Some(&Valor::Booleano(true)));
    assert!(v.campo("mcpServers").unwrap().campo("ajeno").is_some());
    assert_eq!(copias(&home.join(".cursor")), 1);
    assert_eq!(std::fs::read_to_string(&gemini).unwrap(), otra);
    let segunda = m.plan_node(Ambito::Global);
    assert!(una(&segunda, &cursor).is_empty(), "{segunda:?}");
    aplicar(&m, segunda);
    assert_eq!(copias(&home.join(".cursor")), 1);
}

/// Una entrada ya en la 5.0, un fichero ausente (no se crea) o uno roto que no menciona la 4.x: nada.
#[test]
fn lo_que_no_arranca_la_4x_no_aparece_y_nada_se_crea() {
    let m = Maquina::nueva("cursor-nada", false);
    m.sellar();
    let cursor = m.base.join("home").join(".cursor").join("mcp.json");
    assert!(m.plan_node(Ambito::Global).is_empty());
    let propia = entrada_propia(&m);
    for texto in [
        format!(r#"{{"mcpServers":{{"engram":{propia}}}}}"#),
        "{ roto".to_string(),
    ] {
        escribir_en(&cursor, &texto);
        let plan = m.plan_node(Ambito::Global);
        assert!(plan.is_empty(), "{texto}: {plan:?}");
        aplicar(&m, plan);
        assert_eq!(std::fs::read_to_string(&cursor).unwrap(), texto);
    }
    std::fs::remove_file(&cursor).unwrap();
    assert!(!cursor.exists());
}

/// Claude Desktop (con `APPDATA` inyectada), Windsurf y VS Code de usuario solo se detectan: aviso
/// con el fragmento exacto (VS Code lleva `"type": "stdio"`) y el fichero intacto.
#[test]
fn los_clientes_de_solo_detectar_se_avisan_con_el_fragmento_exacto() {
    let mut m = Maquina::nueva("detectar", false);
    m.sellar();
    let appdata = m.base.join("appdata");
    m.entorno
        .variables
        .insert("APPDATA".into(), appdata.to_string_lossy().into_owned());
    let home = m.base.join("home").to_string_lossy().into_owned();
    let appdata = m.entorno.variable("APPDATA").map(str::to_string);
    let node = entrada_node(&m.origen(), "{}");
    let mut ficheros = Vec::new();
    for c in &CLIENTES[3..6] {
        for ruta in rutas(c, m.entorno.plataforma, &home, appdata.as_deref()) {
            let texto = format!(r#"{{"{}":{{"engram":{node}}}}}"#, c.clave);
            escribir_en(Path::new(&ruta), &texto);
            ficheros.push((c.nombre, ruta, texto));
        }
    }
    let plan = m.plan_node(Ambito::Global);
    assert_eq!(plan.len(), ficheros.len(), "{plan:?}");
    let exe = js(&m.entorno.ejecutable_instalado());
    for (nombre, ruta, _) in &ficheros {
        let a = una(&plan, Path::new(ruta));
        assert_eq!(a[0].tipo, Tipo::Manual);
        assert_eq!(a[0].titulo, format!("Sigue usando la 4.x: {nombre}"));
        let fragmento = if *nombre == "VS Code" {
            format!(r#""engram": {{ "type": "stdio", "command": {exe}, "args": ["mcp"] }}"#)
        } else {
            format!(r#""engram": {{ "command": {exe}, "args": ["mcp"] }}"#)
        };
        assert!(
            a[0].descripcion.contains(&fragmento),
            "{}",
            a[0].descripcion
        );
        assert!(a[0]
            .descripcion
            .starts_with(&format!("{nombre} sigue arrancando la 4.x")));
    }
    aplicar(&m, plan);
    for (_, ruta, texto) in &ficheros {
        assert_eq!(&std::fs::read_to_string(ruta).unwrap(), texto);
    }
}

/// Las rutas de la tabla: en Windows `APPDATA` (o `AppData\Roaming` si falta); fuera, las dos.
#[test]
fn las_rutas_de_aplicacion_dependen_de_la_plataforma() {
    let desktop = &CLIENTES[3];
    assert_eq!(
        rutas(desktop, Plataforma::Posix, "/h", None),
        [
            "/h/Library/Application Support/Claude/claude_desktop_config.json",
            "/h/.config/Claude/claude_desktop_config.json"
        ]
    );
    assert_eq!(
        rutas(desktop, Plataforma::Windows, "C:\\h", Some("D:\\ad")),
        ["D:\\ad\\Claude\\claude_desktop_config.json"]
    );
    assert_eq!(
        rutas(desktop, Plataforma::Windows, "C:\\h", None),
        ["C:\\h\\AppData\\Roaming\\Claude\\claude_desktop_config.json"]
    );
    assert_eq!(
        rutas(&CLIENTES[1], Plataforma::Posix, "/h", None),
        ["/h/.cursor/mcp.json"]
    );
}

/// Desinstalar: la entrada de esta instalación en Cursor se retira (lo ajeno queda) y la de Node
/// queda a mano; lo que la instalación dejó en su propia raíz (`.mcp.json` y `.claude/CLAUDE.md`)
/// también se retira.
#[test]
fn desinstalar_retira_lo_propio_de_cursor_y_de_la_raiz() {
    let m = Maquina::nueva("desinstalar", false);
    let cursor = m.base.join("home").join(".cursor").join("mcp.json");
    let propia = entrada_propia(&m);
    escribir_en(
        &cursor,
        &format!(r#"{{"mcpServers":{{"ajeno":{{"command":"a"}},"engram":{propia}}}}}"#),
    );
    let raiz = Path::new(&m.entorno.raiz);
    let mcp_raiz = raiz.join(".mcp.json");
    escribir_en(
        &mcp_raiz,
        &format!(r#"{{"mcpServers":{{"engram":{propia}}}}}"#),
    );
    let claude_md = raiz.join(".claude").join("CLAUDE.md");
    escribir_en(&claude_md, &generar_claude_md(false, ""));
    let plan = plan_retirada::planificar(&m.entorno, None, false, true);
    let propios: Vec<_> = plan
        .acciones
        .iter()
        .filter(|a| {
            [&cursor, &mcp_raiz, &claude_md]
                .iter()
                .any(|r| !una(std::slice::from_ref(*a), r).is_empty())
        })
        .cloned()
        .collect();
    assert_eq!(propios.len(), 3, "{:?}", plan.acciones);
    assert!(
        propios.iter().all(|a| a.tipo != Tipo::Manual),
        "{propios:?}"
    );
    aplicar(&m, propios);
    let v = std::fs::read_to_string(&cursor).unwrap();
    assert!(v.contains("ajeno") && !v.contains("engram"), "{v}");
    assert!(!mcp_raiz.exists() && !claude_md.exists());
    escribir_en(
        &cursor,
        &format!(
            r#"{{"mcpServers":{{"engram":{}}}}}"#,
            entrada_node(&m.origen(), "{}")
        ),
    );
    let plan = plan_retirada::planificar(&m.entorno, None, false, true);
    let a = una(&plan.acciones, &cursor);
    assert!(a.len() == 1 && a[0].tipo == Tipo::Manual, "{a:?}");
}

/// Detección por texto: Codex (cadenas básicas y literales; una ruta relativa no cuenta), VS Code
/// con comentarios y un `.mcp.json` roto dan sus raíces, y la misma raíz en el ámbito local y en el
/// proyecto cuenta una vez. Lo leído como texto solo se avisa si es del origen, con el fragmento de
/// su formato.
#[test]
fn lo_que_no_se_interpreta_se_lee_como_texto_y_nada_se_repite() {
    let mut m = Maquina::nueva("texto", false);
    m.sellar();
    let appdata = m.base.join("appdata").to_string_lossy().into_owned();
    m.entorno
        .variables
        .insert("APPDATA".into(), appdata.clone());
    let home = m.base.join("home");
    let servidor_origen = m.origen().join("src").join("server.js");
    let origen_txt = servidor_origen.to_string_lossy().into_owned();
    let codex = home.join(".codex").join("config.toml");
    escribir_en(
        &codex,
        &format!(
            "# it's mine\n[mcp_servers.engram]\ncommand = \"node\"\nargs = ['{origen_txt}']\n[mcp_servers.otro]\nargs = [\"C:\\\\n\\\\x\\\\src\\\\server.js\", 'C:\\n\\y\\src\\server.js', \"src/server.js\"]\n"
        ),
    );
    let hs = home.to_string_lossy().into_owned();
    let vscode = rutas(&CLIENTES[5], m.entorno.plataforma, &hs, Some(&appdata))[0].clone();
    escribir_en(
        Path::new(&vscode),
        &format!(
            "{{\n  // don't touch\n  \"servers\": {{ \"engram\": {{ \"command\": \"node\", \"args\": [{}] }} }}\n}}",
            js(&origen_txt)
        ),
    );
    let (p1, p2) = (m.proyecto("p1"), m.proyecto("p2"));
    let nodo = entrada_node(&m.origen(), "{}");
    escribir_en(
        &p1.join(".mcp.json"),
        &format!(r#"{{"mcpServers":{{"engram":{nodo}}}}}"#),
    );
    let roto = m.base.join("rota").join("src").join("server.js");
    escribir_en(
        &p2.join(".mcp.json"),
        &format!("{{ \"args\": [{}] roto", js(&roto.to_string_lossy())),
    );
    m.proyectos(&[&p1, &p2], Some(&nodo));

    let raices: Vec<String> = inventariar(&Alcance::de_entorno(&m.entorno))
        .raices()
        .iter()
        .map(|r| r.to_string_lossy().into_owned())
        .collect();
    let origen = m.origen().to_string_lossy().into_owned();
    let rota = m.base.join("rota").to_string_lossy().into_owned();
    for esperada in [origen.as_str(), r"C:\n\x", r"C:\n\y", rota.as_str()] {
        assert_eq!(
            raices
                .iter()
                .filter(|r| norm_path(r) == norm_path(esperada))
                .count(),
            1,
            "{esperada}: {raices:?}"
        );
    }
    assert_eq!(raices.len(), 4, "{raices:?}");

    let plan = m.plan_node(Ambito::Global);
    let exe = m.entorno.ejecutable_instalado();
    let c = una(&plan, &codex);
    assert_eq!(c.len(), 1, "solo la del origen: {plan:?}");
    assert!(c[0].descripcion.contains(&format!(
        "[mcp_servers.engram]\ncommand = '{exe}'\nargs = [\"mcp\"]"
    )));
    let v = una(&plan, Path::new(&vscode));
    assert!(
        v[0].descripcion.contains(r#""type": "stdio""#),
        "{}",
        v[0].descripcion
    );
}

/// 1: al desinstalar, los clientes que el instalador no edita (Claude Desktop, Windsurf, VS Code
/// de usuario con comentarios, Codex en TOML) cableados a ESTA instalación salen como «revisar a
/// mano» con cliente, fichero y entrada; no se tocan ni cuentan como error. Uno que apunta a otra
/// instalación no sale.
#[test]
fn desinstalar_avisa_de_los_clientes_sin_editar_que_apuntan_aqui() {
    let mut m = Maquina::nueva("des-detectar", false);
    let appdata = m.base.join("appdata").to_string_lossy().into_owned();
    m.entorno
        .variables
        .insert("APPDATA".into(), appdata.clone());
    let home = m.base.join("home").to_string_lossy().into_owned();
    let exe = m.entorno.ejecutable_instalado();
    let propia = entrada_propia(&m);
    let ruta_de =
        |i: usize| rutas(&CLIENTES[i], m.entorno.plataforma, &home, Some(&appdata))[0].clone();
    let (desktop, windsurf, vscode, codex) = (ruta_de(3), ruta_de(4), ruta_de(5), ruta_de(6));
    let ficheros = [
        (
            &desktop,
            format!(r#"{{"mcpServers":{{"memoria":{propia},"otro":{{"command":"x"}}}}}}"#),
            "Claude Desktop",
            "«memoria» de «mcpServers»",
        ),
        (
            &windsurf,
            format!(r#"{{"mcpServers":{{"engram":{propia}}}}}"#),
            "Windsurf",
            "«engram» de «mcpServers»",
        ),
        (
            &vscode,
            format!("{{\n  // mío\n  \"servers\": {{ \"engram\": {propia} }}\n}}"),
            "VS Code",
            "de «servers» que apunta a",
        ),
        (
            &codex,
            format!("[mcp_servers.engram]\ncommand = '{exe}'\nargs = [\"mcp\"]\n"),
            "Codex",
            "de «mcp_servers» que apunta a",
        ),
    ];
    for (ruta, texto, _, _) in &ficheros {
        escribir_en(Path::new(ruta.as_str()), texto);
    }
    let plan = plan_retirada::planificar(&m.entorno, None, false, true);
    for (ruta, _, nombre, entrada) in &ficheros {
        let a = una(&plan.acciones, Path::new(ruta.as_str()));
        assert_eq!(a.len(), 1, "{nombre}: {:?}", plan.acciones);
        assert_eq!(a[0].tipo, Tipo::Manual);
        let d = &a[0].descripcion;
        assert!(
            d.starts_with(&format!("{nombre} arranca esta instalación"))
                && d.contains(ruta.as_str())
                && d.contains(entrada),
            "{d}"
        );
        assert!(a[0].titulo.contains(nombre), "{}", a[0].titulo);
    }
    aplicar(&m, plan.acciones.clone());
    for (ruta, texto, _, _) in &ficheros {
        assert_eq!(&std::fs::read_to_string(ruta.as_str()).unwrap(), texto);
    }
    // Lo de otra instalación no es nuestro: no sale.
    escribir_en(
        Path::new(&windsurf),
        r#"{"mcpServers":{"engram":{"command":"C:\\otra\\bin\\engram.exe","args":["mcp"]}}}"#,
    );
    let plan = plan_retirada::planificar(&m.entorno, None, false, true);
    assert!(una(&plan.acciones, Path::new(&windsurf)).is_empty());
}
