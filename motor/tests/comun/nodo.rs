//! Dueño ÚNICO de la instalación de Node 4.x «de juguete» que fabrican las pruebas del relevo y de
//! la propuesta de `engram instalar`: clon mínimo, `.env`, un corpus con el esquema antiguo, dos
//! GGUF falsos y la identidad de la Colmena. Si cambia lo que el relevo reconoce o traslada, cambia
//! aquí y no en cada fichero de pruebas.

use engram_motor::almacen::sqlite::{Conexion, ModoApertura, ModoPuntoControl, Sincronizacion};
use engram_motor::json::{escribir, Valor};
use engram_motor::rutas::NOMBRE_PAQUETE;
use std::path::Path;

/// Nombres de los dos GGUF que fabrica [`fabricar_nodo`] (embebedor y reranker).
pub const MODELOS: [&str; 2] = [
    "Qwen3-Embedding-0.6B-Q8_0.gguf",
    "bge-reranker-v2-m3-Q8_0.gguf",
];

/// Memorias que lleva el corpus de juguete.
pub const MEMORIAS: i64 = 6;

/// Fabrica en `nodo` una instalación de Node de versión `version` con un corpus del esquema
/// ANTIGUO (versión 0, sin las columnas que Node fue añadiendo): obliga a la migración real.
pub fn fabricar_nodo(nodo: &Path, version: &str) {
    let datos = nodo.join("data");
    std::fs::create_dir_all(datos.join("models")).unwrap();
    std::fs::create_dir_all(nodo.join("src")).unwrap();
    std::fs::create_dir_all(nodo.join("bin")).unwrap();
    std::fs::write(nodo.join("src").join("server.js"), "// juguete").unwrap();
    std::fs::write(nodo.join("bin").join("init-engram.js"), "// juguete").unwrap();
    // El repositorio real de la 4.x trae SIEMPRE, seguido por git, unos ajustes de VS Code que
    // arrancan su propio servidor con `${workspaceFolder}`: quien clonó la 4.x los tiene dentro. La
    // fábrica los lleva para que todo traslado se pruebe con ellos (un aviso falso sobre esa
    // carpeta le saldría a todos los usuarios).
    std::fs::create_dir_all(nodo.join(".vscode")).unwrap();
    std::fs::write(
        nodo.join(".vscode").join("settings.json"),
        format!(
            "{{\"claude.mcp.servers\":{{\"engram\":{{\"command\":\"node\",\"args\":[\"${{workspaceFolder}}/src/server.js\"],\"env\":{{\"ENGRAM_ROOT\":{}}}}}}}}}",
            texto_json(&nodo.to_string_lossy())
        ),
    )
    .unwrap();
    std::fs::write(
        nodo.join("package.json"),
        format!("{{\"name\":\"{NOMBRE_PAQUETE}\",\"version\":\"{version}\"}}"),
    )
    .unwrap();
    {
        let c = Conexion::abrir(
            &datos.join("memories.db"),
            ModoApertura::LecturaEscritura,
            Sincronizacion::Normal,
        )
        .unwrap();
        c.ejecutar(
            "CREATE TABLE memories(id INTEGER PRIMARY KEY AUTOINCREMENT, project_scope TEXT, sector TEXT, topic TEXT, trigger TEXT NOT NULL, lesson TEXT NOT NULL, evidence TEXT, source_path TEXT, content_hash TEXT UNIQUE NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL)",
        )
        .unwrap();
        for i in 1..=MEMORIAS {
            c.preparar("INSERT INTO memories(trigger, lesson, content_hash, created_at, updated_at) VALUES (?1, 'leccion', ?2, 1, 1)")
                .unwrap()
                .ejecutar(&[&format!("disparador {i}"), &format!("h{i}")])
                .unwrap();
        }
        c.punto_de_control(ModoPuntoControl::Truncar).unwrap();
    }
    for m in MODELOS {
        std::fs::write(
            datos.join("models").join(m),
            [b"GGUF".as_slice(), &[9u8; 8000]].concat(),
        )
        .unwrap();
    }
    std::fs::write(datos.join("hive-identity.json"), "{\"id\":\"nodo-1\"}").unwrap();
    std::fs::write(datos.join("daemon.token"), "no-debe-viajar").unwrap();
    std::fs::write(
        nodo.join(".env"),
        format!(
            "GEMINI_API_KEY=clave-de-prueba\nENGRAM_QWEN_GGUF={}\n",
            datos.join("models").join(MODELOS[0]).display()
        ),
    )
    .unwrap();
}

/// `texto` como cadena JSON (con sus comillas y escapes): las rutas de Windows llevan barras.
fn texto_json(texto: &str) -> String {
    escribir(&Valor::Texto(texto.to_string())).unwrap()
}

/// El `~/.claude.json` que dejó Claude Code en una máquina con la 4.x en `nodo`: la carpeta figura
/// en `projects` (por donde la encuentra el relevo aunque nadie la señale) y, con `con_servidor`,
/// el registro MCP de usuario también arranca la 4.x, como lo dejó Node.
pub fn claude_json_con_nodo(nodo: &Path, con_servidor: bool) -> String {
    let carpeta = texto_json(&nodo.to_string_lossy());
    let servidor = texto_json(&nodo.join("src").join("server.js").to_string_lossy());
    let usuario = if con_servidor {
        format!(",\"mcpServers\":{{\"engram\":{{\"command\":\"node\",\"args\":[{servidor}]}}}}")
    } else {
        String::new()
    };
    format!("{{\"projects\":{{{carpeta}:{{}}}}{usuario}}}")
}
