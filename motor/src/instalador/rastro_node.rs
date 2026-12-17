//! El rastro que una instalación de Node 4.x deja en la configuración de los clientes: de qué
//! carpetas hablan sus entradas viejas. Solo LEE.
//!
//! Por qué existe: quien instala la 5.0 con una 4.x en otra carpeta no la tiene en el directorio de
//! trabajo, y el relevo no escanea el disco. Pero la 4.x cableó los clientes apuntando a sí misma
//! (`node <raíz>/src/server.js`, `node <raíz>/bin/hook-*.js`), y esas entradas siguen ahí hasta que
//! algo las sustituye: son la pista más fiable de dónde está. Este módulo las recorre con los
//! lectores que el instalador ya tiene y devuelve las raíces candidatas; si lo son de verdad lo
//! decide quien las recibe (`relevo::hallazgo`), no se valida nada aquí.
//!
//! Qué se mira (lo que el instalador ya sabe escribir y retirar), tolerando que falte o sea
//! ilegible: el `.mcp.json` y los ajustes de VS Code (`claude.mcp.servers`) del proyecto, los
//! `settings.json` de Claude Code (hooks y línea de estado), el `~/.claude.json` de usuario, y el
//! `hooks.json` y el `mcp_config.json` de Antigravity. «Proyecto» son el directorio de trabajo y el desde el que se lanzó
//! la instalación. No se escribe nada ni se escanea el disco.
//!
//! Puerta pública: [`raices_candidatas`].

use super::entorno::Entorno;
use super::estilo_ruta::norm_path;
use super::hooks_antigravity::{recoger_ordenes, ruta_hooks, CLAVE_BLOQUE};
use super::hooks_claude::rutas_de_ajustes;
use super::mcp::{leer_servidores_de_usuario, ruta_mcp_json};
use super::mcp_antigravity::ruta_mcp_config;
use super::ordenes_propias::{raiz_node_de_orden, raiz_node_de_servidor, CLAVE_SERVIDOR_MCP};
use super::respaldo::{examinar_json, Examen};
use super::vscode::{ajustes_en, CLAVE_SERVIDORES};
use crate::json::{Objeto, Valor};
use std::collections::HashSet;
use std::path::PathBuf;

/// Raíces candidatas sin repetir (la misma carpeta con otra grafía o mayúsculas cuenta una vez),
/// en el orden en que se encuentran.
#[derive(Default)]
struct Raices {
    vistas: HashSet<String>,
    orden: Vec<PathBuf>,
}

impl Raices {
    fn anadir(&mut self, raiz: Option<String>) {
        if let Some(r) = raiz {
            if self.vistas.insert(norm_path(&r)) {
                self.orden.push(PathBuf::from(r));
            }
        }
    }
}

/// El objeto JSON de `ruta`, o `None` si falta, está vacío o no se puede leer: un rastro que no
/// está no es un fallo (la mayoría de las máquinas no tienen la mayoría de estos ficheros).
fn objeto_de(ruta: &str) -> Option<Objeto> {
    match examinar_json(ruta) {
        Ok(Examen::Objeto(o, _)) => Some(o),
        Ok(Examen::Ausente | Examen::Vacio) | Err(_) => None,
    }
}

/// Anota la raíz de la entrada `engram` del mapa de servidores `servidores`.
fn desde_servidores(raices: &mut Raices, servidores: Option<&Valor>) {
    let entrada = servidores.and_then(|s| s.campo(CLAVE_SERVIDOR_MCP));
    raices.anadir(entrada.and_then(raiz_node_de_servidor));
}

/// Anota la raíz de cada orden (`command`) que hay en `valor`, a cualquier profundidad.
fn desde_ordenes(raices: &mut Raices, valor: Option<&Valor>) {
    let mut ordenes = Vec::new();
    if let Some(v) = valor {
        recoger_ordenes(v, &mut ordenes);
    }
    for orden in ordenes {
        raices.anadir(raiz_node_de_orden(orden));
    }
}

/// Raíces de instalaciones de Node a las que apuntan las entradas de los clientes visibles desde
/// `entorno` (su directorio personal, su directorio de trabajo y el de lanzamiento).
pub fn raices_candidatas(entorno: &Entorno) -> Vec<PathBuf> {
    let mut raices = Raices::default();
    let mut proyectos = vec![entorno.cwd.as_str()];
    if norm_path(&entorno.cwd_origen) != norm_path(&entorno.cwd) {
        proyectos.push(&entorno.cwd_origen);
    }

    // Los `settings.json` se leen una vez cada uno: el global es el mismo para todo proyecto.
    let mut ajustes = HashSet::new();
    for proyecto in &proyectos {
        if let Some(o) = objeto_de(&ruta_mcp_json(entorno, proyecto)) {
            desde_servidores(&mut raices, o.obtener("mcpServers"));
        }
        if let Some(o) = objeto_de(&ajustes_en(entorno, proyecto)) {
            desde_servidores(&mut raices, o.obtener(CLAVE_SERVIDORES));
        }
        for ruta in rutas_de_ajustes(entorno, proyecto) {
            if !ajustes.insert(norm_path(&ruta)) {
                continue;
            }
            if let Some(o) = objeto_de(&ruta) {
                desde_ordenes(&mut raices, o.obtener("hooks"));
                desde_ordenes(&mut raices, o.obtener("statusLine"));
            }
        }
    }
    // `~/.claude.json` es estado propio de Claude Code: solo se lee, como en todo el instalador.
    if let Ok(servidores) = leer_servidores_de_usuario(entorno) {
        desde_servidores(&mut raices, Some(&servidores));
    }
    // El servidor MCP de Antigravity guarda la misma entrada `node …/src/server.js` que el resto de
    // clientes: es una pista de dónde está la 4.x aunque nada más la delate.
    if let Some(o) = objeto_de(&ruta_mcp_config(entorno)) {
        desde_servidores(&mut raices, o.obtener("mcpServers"));
    }
    if let Some(o) = objeto_de(&ruta_hooks(entorno)) {
        desde_ordenes(&mut raices, o.obtener(CLAVE_BLOQUE));
    }
    raices.orden
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::instalador::entorno::{Entorno, Reloj};
    use crate::tuberia::Plataforma;
    use std::collections::HashMap;
    use std::path::Path;

    /// Entorno de juguete: `home`, `cwd` y `origen` bajo `base`, sin tocar nada real.
    fn entorno(base: &Path, origen: &Path) -> Entorno {
        let (home, cwd) = (base.join("home"), base.join("ws"));
        for d in [&home, &cwd] {
            std::fs::create_dir_all(d).unwrap();
        }
        Entorno {
            plataforma: Plataforma::actual(),
            home: home.to_string_lossy().into_owned(),
            cwd: cwd.to_string_lossy().into_owned(),
            cwd_origen: origen.to_string_lossy().into_owned(),
            raiz: base.join("raiz").to_string_lossy().into_owned(),
            variables: HashMap::new(),
            reloj: Reloj::escalonado(0, 1),
            ejecutor_claude: Box::new(|_| None),
            sonda_gpu: Box::new(crate::inferencia::dispositivo::Sondeo::default),
            editores: crate::instalador::extension_editor::MundoEditores::de_prueba(),
            exe_actual: String::new(),
            version: "5.0.0".to_string(),
        }
    }

    fn base(nombre: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("engram-rastro-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn escribir(ruta: &Path, texto: &str) {
        std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
        std::fs::write(ruta, texto).unwrap();
    }

    #[test]
    fn sin_ningun_fichero_no_hay_candidatas() {
        let b = base("vacio");
        let e = entorno(&b, &b.join("ws"));
        assert!(raices_candidatas(&e).is_empty());
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn recoge_cada_fuente_sin_repetir_y_con_la_grafia_de_cada_una() {
        let b = base("fuentes");
        let origen = b.join("origen");
        let e = entorno(&b, &origen);
        let (home, ws) = (b.join("home"), b.join("ws"));
        escribir(
            &ws.join(".mcp.json"),
            r#"{"mcpServers":{"engram":{"command":"node","args":["/n/uno/src/server.js"]},"otro":{"command":"node","args":["/n/ajeno/src/server.js"]}}}"#,
        );
        escribir(
            &origen.join(".vscode").join("settings.json"),
            r#"{"claude.mcp.servers":{"engram":{"command":"node","args":["/n/dos/src/server.js"]}}}"#,
        );
        escribir(
            &home.join(".claude").join("settings.json"),
            r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"node \"/n/tres/bin/hook-stop.js\""}]}]},"statusLine":{"type":"command","command":"node \"/n/uno/bin/statusline-engram.js\""}}"#,
        );
        escribir(
            &home.join(".claude.json"),
            r#"{"numStartups":3,"mcpServers":{"engram":{"command":"node","args":["/n/cuatro/src/server.js"]}}}"#,
        );
        escribir(
            &home.join(".gemini").join("config").join("hooks.json"),
            r#"{"engram-bootloader":{"SessionStart":[{"command":"node /n/cinco/bin/hook-antigravity-session.js"}]},"otro-plugin":{"x":[{"command":"node /n/ajeno2/bin/hook-stop.js"}]}}"#,
        );
        let hallado: Vec<String> = raices_candidatas(&e)
            .iter()
            .map(|r| r.to_string_lossy().replace('\\', "/"))
            .collect();
        // `uno` sale por dos fuentes y cuenta una vez; lo de otros servidores o plugins no cuenta.
        // Orden: por proyecto (primero el de trabajo, con los ajustes globales), luego el de origen.
        assert_eq!(
            hallado,
            ["/n/uno", "/n/tres", "/n/dos", "/n/cuatro", "/n/cinco"]
        );
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn tolera_ficheros_ilegibles_vacios_y_de_forma_inesperada() {
        let b = base("rotos");
        let e = entorno(&b, &b.join("ws"));
        let (home, ws) = (b.join("home"), b.join("ws"));
        escribir(&ws.join(".mcp.json"), "{ esto no es json");
        escribir(&ws.join(".vscode").join("settings.json"), "   ");
        escribir(&home.join(".claude.json"), "[1,2,3]");
        escribir(
            &home.join(".claude").join("settings.json"),
            r#"{"hooks":"no es un objeto","statusLine":5}"#,
        );
        // Un directorio donde se espera un fichero tampoco rompe nada.
        std::fs::create_dir_all(home.join(".gemini").join("config").join("hooks.json")).unwrap();
        assert!(raices_candidatas(&e).is_empty());
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn la_forma_nueva_de_la_5_no_es_rastro_de_node() {
        let b = base("nueva");
        let e = entorno(&b, &b.join("ws"));
        escribir(
            &b.join("ws").join(".mcp.json"),
            r#"{"mcpServers":{"engram":{"command":"/x/bin/engram","args":["mcp"]}}}"#,
        );
        assert!(raices_candidatas(&e).is_empty());
        let _ = std::fs::remove_dir_all(&b);
    }
}
