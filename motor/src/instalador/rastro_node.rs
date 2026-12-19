//! El rastro que una instalación de Node 4.x deja en la configuración de los clientes: de qué
//! carpetas hablan sus entradas viejas. Solo LEE.
//!
//! Por qué existe: quien instala la 5.0 con una 4.x en otra carpeta no la tiene en el directorio de
//! trabajo, y el relevo no escanea el disco. Pero la 4.x cableó los clientes apuntando a sí misma
//! (`node <raíz>/src/server.js`, `node <raíz>/bin/hook-*.js`), y esas entradas siguen ahí hasta que
//! algo las sustituye: son la pista más fiable de dónde está. Si lo son de verdad lo decide quien
//! las recibe (`relevo::hallazgo`), no se valida nada aquí.
//!
//! Qué se mira es del inventario único de entradas en forma Node ([`super::inventario_node`]), el
//! mismo que usan el instalador para pasarlas a la 5.0 y la salud para avisar: así lo que el relevo
//! encuentra es lo mismo que luego se cambia o se avisa.
//!
//! Además de las raíces, la base que alguna entrada pasa en su `env` (`MCP_MEMORY_DB`): la 4.x la
//! antepone a su `.env`, así que el relevo, que solo lee el `.env`, copiaría otra base.
//!
//! Puerta pública: [`raices_candidatas`], [`pistas_de_clientes`], [`PistasDeClientes`],
//! [`BaseEnCliente`].

use super::entorno::Entorno;
use super::inventario_node::{inventariar, Alcance};
use std::path::PathBuf;

/// Una entrada de cliente que lanza una 4.x con su propia base en el `env`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseEnCliente {
    /// Raíz de la 4.x que lanza.
    pub raiz: PathBuf,
    /// Valor de `MCP_MEMORY_DB`, tal cual.
    pub base: String,
    /// Fichero de configuración donde está la entrada.
    pub fichero: String,
}

/// Lo que el relevo saca de la configuración de los clientes, de un solo recorrido.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PistasDeClientes {
    /// Ver [`raices_candidatas`].
    pub raices: Vec<PathBuf>,
    /// Entradas que pasan `MCP_MEMORY_DB` no vacía en su `env`, en orden de recorrido.
    pub bases_en_env: Vec<BaseEnCliente>,
}

/// Raíces de instalaciones de Node a las que apuntan las entradas de los clientes visibles desde
/// `entorno` (su directorio personal, su directorio de trabajo, el de lanzamiento y los proyectos
/// que conoce Claude Code), sin repetir y en el orden en que se encuentran.
pub fn raices_candidatas(entorno: &Entorno) -> Vec<PathBuf> {
    pistas_de_clientes(entorno).raices
}

/// Las [`PistasDeClientes`] visibles desde `entorno` (el mismo alcance que [`raices_candidatas`]).
pub fn pistas_de_clientes(entorno: &Entorno) -> PistasDeClientes {
    let inventario = inventariar(&Alcance::de_entorno(entorno));
    let bases_en_env = inventario
        .rastros
        .iter()
        .filter_map(|r| {
            let base = r.base_en_env.as_deref().map(str::trim)?;
            (!base.is_empty()).then(|| BaseEnCliente {
                raiz: PathBuf::from(&r.raiz),
                base: base.to_string(),
                fichero: r.ruta.clone(),
            })
        })
        .collect();
    PistasDeClientes {
        raices: inventario.raices(),
        bases_en_env,
    }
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
            nombre_corto: Box::new(|_| None),
            editores: crate::instalador::extension_editor::MundoEditores::de_prueba(),
            path_usuario: crate::instalador::orden_en_path::MundoPath::de_prueba(),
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

    #[test]
    fn la_base_que_una_entrada_pasa_en_su_env_se_recoge_con_su_fichero() {
        let b = base("env");
        let e = entorno(&b, &b.join("ws"));
        let (home, ws) = (b.join("home"), b.join("ws"));
        escribir(
            &ws.join(".mcp.json"),
            r#"{"mcpServers":{"engram":{"command":"node","args":["/n/uno/src/server.js"],"env":{"MCP_MEMORY_DB":"/otra/base.db"}}}}"#,
        );
        // Vacía o sin `env`: no cuenta.
        escribir(
            &home.join(".claude.json"),
            r#"{"mcpServers":{"engram":{"command":"node","args":["/n/dos/src/server.js"],"env":{"MCP_MEMORY_DB":"  "}}}}"#,
        );
        let p = pistas_de_clientes(&e);
        assert_eq!(p.raices.len(), 2);
        assert_eq!(
            p.bases_en_env,
            [BaseEnCliente {
                raiz: PathBuf::from("/n/uno"),
                base: "/otra/base.db".to_string(),
                fichero: ws.join(".mcp.json").to_string_lossy().into_owned(),
            }]
        );
        let _ = std::fs::remove_dir_all(&b);
    }
}
