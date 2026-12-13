//! Dueño ÚNICO de la instalación de Node 4.x «de juguete» que fabrican las pruebas del relevo y de
//! la propuesta de `engram instalar`: clon mínimo, `.env`, un corpus con el esquema antiguo, dos
//! GGUF falsos y la identidad de la Colmena. Si cambia lo que el relevo reconoce o traslada, cambia
//! aquí y no en cada fichero de pruebas.

use engram_motor::almacen::sqlite::{Conexion, ModoApertura, ModoPuntoControl, Sincronizacion};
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
