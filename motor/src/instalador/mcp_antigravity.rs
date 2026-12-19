//! Servidor MCP de Antigravity (`~/.gemini/config/mcp_config.json`).
//!
//! Hermano de [`super::hooks_antigravity`] (mismo directorio, misma maquinaria de fusión con copia
//! previa solo si el contenido cambia). Causa raíz de que exista: el instalador cableaba de
//! Antigravity el `GEMINI.md` y los hooks pero no este fichero, así que tras trasladar una 4.x los
//! hooks iban ya al ejecutable de la 5.0 mientras el servidor MCP seguía lanzando
//! `node …/src/server.js`: lo que se guardaba iba a la base vieja y lo que se inyectaba salía de
//! la nueva.
//!
//! Alcance deliberadamente estrecho (crear el fichero o añadir un servidor serían decisiones de
//! producto distintas): solo se SUSTITUYE una entrada de Engram que ya esté, en forma vieja de Node
//! o apuntando a otra ruta, por la de esta instalación. Fichero ausente, vacío, ilegible o sin
//! entrada de Engram: no se toca nada. Lo demás del fichero (otros servidores, otras claves, los
//! campos extra de la propia entrada como `disabled`) se conserva tal cual.
//!
//! Ninguna regla de «qué es una entrada de Engram» ni de cómo se sustituye vive aquí: es de
//! [`super::clientes_mcp`] (la misma que pasa a la 5.0 los `.mcp.json` de los proyectos y otros
//! clientes), que a su vez la pide a los dueños del `.mcp.json`. La retirada también reutiliza la
//! del `.mcp.json`.
//!
//! Puerta pública: [`RUTA_BAJO_HOME`], [`ruta_mcp_config`], [`planificar`], [`aplicar`], [`planificar_retirada`],
//! [`aplicar_retirada`].

use super::accion::{Accion, Efecto, Tipo};
use super::clientes_mcp::{self, Filtro};
use super::contexto::Contexto;
use super::entorno::Entorno;
use super::error::ErrorInstalador;
use super::mcp::{aplicar_retirada_en, planificar_retirada_en, CLAVE_ANTIGUA};
use super::ordenes_propias::CLAVE_SERVIDOR_MCP;
use super::respaldo::{examinar_json, Examen};
use crate::json::{Objeto, Valor};

/// Clave del mapa de servidores en este fichero.
const CLAVE_SERVIDORES: &str = "mcpServers";

const TITULO: &str = "Servidor MCP de Antigravity (~/.gemini/config/mcp_config.json)";

/// Partes de la ruta del `mcp_config.json` bajo el directorio personal: única definición, la usan
/// el instalador ([`ruta_mcp_config`]) y la verificación de salud (que trabaja con `Path`).
pub const RUTA_BAJO_HOME: [&str; 3] = [".gemini", "config", "mcp_config.json"];

/// Ruta del `mcp_config.json` de Antigravity: único dueño (plan, retirada y rastro de Node).
pub(super) fn ruta_mcp_config(entorno: &Entorno) -> String {
    ruta_mcp_config_en(entorno.plataforma, &entorno.home)
}

/// [`ruta_mcp_config`] sin entorno (el inventario de rastros de Node trabaja con su alcance).
pub(super) fn ruta_mcp_config_en(plataforma: crate::tuberia::Plataforma, home: &str) -> String {
    let mut partes: Vec<&str> = vec![home];
    partes.extend(RUTA_BAJO_HOME);
    super::estilo_ruta::unir(plataforma, &partes)
}

/// ¿Es `entrada` una entrada de Engram (la nuestra, en cualquiera de sus formas)?
fn es_de_engram(entrada: Option<&Valor>) -> bool {
    entrada.is_some_and(|e| Filtro::CualquieraDeEngram.admite(e))
}

/// ¿Lleva el mapa una entrada de Engram, con la clave actual o con la del nombre anterior?
fn hay_entrada_de_engram(servidores: &Objeto) -> bool {
    es_de_engram(servidores.obtener(CLAVE_SERVIDOR_MCP))
        || es_de_engram(servidores.obtener(CLAVE_ANTIGUA))
}

/// El mapa `mcpServers` del fichero, si es un objeto.
fn servidores_de(config: &Objeto) -> Option<&Objeto> {
    config
        .obtener(CLAVE_SERVIDORES)
        .and_then(Valor::como_objeto)
}

/// Planifica la sustitución. `None` (sin acción en el plan) si no hay nada que sustituir: fichero
/// ausente, vacío o ilegible, o sin entrada de Engram. Si la hay, la acción sale aunque ya apunte a
/// esta instalación (aplicarla entonces no cambia nada), para que el plan diga qué mira.
pub fn planificar(entorno: &Entorno) -> Option<Accion> {
    let ruta = ruta_mcp_config(entorno);
    match examinar_json(&ruta) {
        Ok(Examen::Objeto(config, _)) if servidores_de(&config).is_some_and(hay_entrada_de_engram) => {
            Some(Accion {
                titulo: TITULO.to_string(),
                tipo: Tipo::Fusionar,
                descripcion: "sustituir la entrada «engram» en forma vieja (Node) o con otra ruta por `<raíz>/bin/engram mcp` (idempotente; no crea el fichero ni añade el servidor si no estaba; el resto del fichero se conserva)".to_string(),
                efecto: Efecto::McpAntigravity { ruta: ruta.clone() },
                ruta,
            })
        }
        _ => None,
    }
}

/// Aplica la sustitución. No escribe si la entrada ya es la de esta instalación (copia previa y
/// escritura solo cuando el contenido cambia) ni si es ajena. La regla es la de
/// [`clientes_mcp::sustituir`], con cualquier entrada de Engram.
///
/// # Errors
///
/// [`ErrorInstalador`] si falla la copia previa o la escritura. Un fichero que falta, está vacío o
/// no es un JSON de objeto no es un error: queda como estaba.
pub fn aplicar(cx: &mut Contexto, ruta: &str) -> Result<(), ErrorInstalador> {
    clientes_mcp::sustituir(
        cx,
        ruta,
        CLAVE_SERVIDORES,
        &Filtro::CualquieraDeEngram,
        "Servidor MCP de Antigravity puesto al día (apunta al ejecutable de esta instalación).",
    )
    .map(|_| ())
}

/// Planifica la retirada de la entrada de esta instalación (inverso de [`planificar`]; misma regla
/// de «es la de esta instalación» que el `.mcp.json`). Lo de otras instalaciones o formas viejas
/// sale como «revisar a mano».
pub fn planificar_retirada(entorno: &Entorno) -> Vec<Accion> {
    let ruta = ruta_mcp_config(entorno);
    planificar_retirada_en(
        entorno,
        TITULO,
        &ruta,
        CLAVE_SERVIDORES,
        Efecto::RetirarMcpAntigravity { ruta: ruta.clone() },
    )
}

/// Aplica la retirada.
///
/// # Errors
///
/// [`ErrorInstalador`] si el fichero existe y no es UTF-8, no es JSON válido o su raíz no es un
/// objeto (no se escribe nada), o si falla la escritura.
pub fn aplicar_retirada(cx: &mut Contexto, ruta: &str) -> Result<(), ErrorInstalador> {
    aplicar_retirada_en(cx, ruta, CLAVE_SERVIDORES)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::instalador::consola::Consola;
    use crate::instalador::entorno::Reloj;
    use crate::instalador::ordenes_propias::servidor_mcp;
    use crate::json::leer;
    use crate::tuberia::Plataforma;
    use std::path::{Path, PathBuf};

    const VIEJA: &str = r#"{"command":"node","args":["C:\\viejo\\Engram\\src\\server.js"]}"#;

    fn base(nombre: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("engram-mcpag-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("home").join(".gemini").join("config")).unwrap();
        d
    }

    fn entorno(base: &Path) -> Entorno {
        let s = |p: &str| base.join(p).to_string_lossy().into_owned();
        Entorno {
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
            editores: crate::instalador::extension_editor::MundoEditores::de_prueba(),
            path_usuario: crate::instalador::orden_en_path::MundoPath::de_prueba(),
            exe_actual: String::new(),
            version: "0.0.0".into(),
        }
    }

    fn escribir_config(base: &Path, texto: &str) -> String {
        let ruta = ruta_mcp_config(&entorno(base));
        std::fs::write(&ruta, texto).unwrap();
        ruta
    }

    fn aplicar_en(base: &Path) {
        let e = entorno(base);
        let (mut consola, _) = Consola::en_memoria();
        aplicar(
            &mut Contexto {
                entorno: &e,
                consola: &mut consola,
            },
            &ruta_mcp_config(&e),
        )
        .unwrap();
    }

    fn respaldos(base: &Path) -> usize {
        std::fs::read_dir(base.join("home").join(".gemini").join("config"))
            .unwrap()
            .flatten()
            .filter(|f| f.file_name().to_string_lossy().contains(".bak-"))
            .count()
    }

    fn leido(ruta: &str) -> Valor {
        leer(&std::fs::read_to_string(ruta).unwrap()).unwrap()
    }

    /// Entrada vieja: se sustituye por la del ejecutable sin `env` vacío, el resto del fichero
    /// queda intacto, hay UNA copia y la segunda pasada no cambia nada ni crea otra copia.
    #[test]
    fn la_entrada_de_node_se_sustituye_y_el_resto_se_conserva() {
        let b = base("vieja");
        let ruta = escribir_config(
            &b,
            &format!(
                r#"{{"otra":{{"x":1}},"mcpServers":{{"ajeno":{{"command":"a"}},"engram":{VIEJA}}}}}"#
            ),
        );
        let e = entorno(&b);
        assert!(planificar(&e).is_some());
        aplicar_en(&b);
        let (command, args) = servidor_mcp(e.plataforma, &e.bin());
        let v = leido(&ruta);
        let entrada = v.campo("mcpServers").unwrap().campo("engram").unwrap();
        assert_eq!(
            entrada.campo("command").unwrap().como_texto(),
            Some(command.as_str())
        );
        assert_eq!(
            entrada.campo("args").unwrap().como_lista().unwrap().len(),
            args.len()
        );
        assert!(entrada.campo("env").is_none(), "no se añade un env vacío");
        assert_eq!(
            v.campo("mcpServers")
                .unwrap()
                .campo("ajeno")
                .unwrap()
                .campo("command")
                .unwrap()
                .como_texto(),
            Some("a")
        );
        assert!(v.campo("otra").is_some());
        assert_eq!(respaldos(&b), 1);
        let tras_primera = std::fs::read_to_string(&ruta).unwrap();
        aplicar_en(&b);
        assert_eq!(std::fs::read_to_string(&ruta).unwrap(), tras_primera);
        assert_eq!(respaldos(&b), 1, "la segunda pasada no respalda");
        let _ = std::fs::remove_dir_all(&b);
    }

    /// Los campos del usuario en la entrada (`disabled`) y su `env` sobreviven a la sustitución.
    #[test]
    fn los_campos_propios_de_la_entrada_se_conservan() {
        let b = base("campos");
        let ruta = escribir_config(
            &b,
            r#"{"mcpServers":{"engram":{"command":"node","args":["/v/src/server.js"],"disabled":true,"env":{"K":"1"}}}}"#,
        );
        aplicar_en(&b);
        let v = leido(&ruta);
        let entrada = v.campo("mcpServers").unwrap().campo("engram").unwrap();
        assert_eq!(entrada.campo("disabled"), Some(&Valor::Booleano(true)));
        assert!(entrada.campo("env").unwrap().campo("K").is_some());
        let _ = std::fs::remove_dir_all(&b);
    }

    /// Al pasar de la 4.x a la 5.0 el `env` pierde la base y las rutas de la carpeta vieja
    /// (`env_heredado`), pero conserva `disabled` y el resto del `env`.
    #[test]
    fn el_env_heredado_de_la_4x_se_depura_y_lo_demas_se_conserva() {
        let b = base("envviejo");
        let ruta = escribir_config(
            &b,
            r#"{"mcpServers":{"engram":{"command":"node","args":["/v/src/server.js"],"disabled":true,"env":{"K":"1","MCP_MEMORY_DB":"/v/d.db","ENGRAM_QWEN_GGUF":"/v/m.gguf"}}}}"#,
        );
        aplicar_en(&b);
        let v = leido(&ruta);
        let entrada = v.campo("mcpServers").unwrap().campo("engram").unwrap();
        assert_eq!(entrada.campo("disabled"), Some(&Valor::Booleano(true)));
        let env = entrada.campo("env").unwrap();
        assert!(env.campo("K").is_some());
        assert!(env.campo("MCP_MEMORY_DB").is_none());
        assert!(env.campo("ENGRAM_QWEN_GGUF").is_none());
        let _ = std::fs::remove_dir_all(&b);
    }

    /// La entrada con el nombre anterior del producto se migra a la clave actual.
    #[test]
    fn el_nombre_anterior_se_renombra_si_era_de_engram() {
        let b = base("antigua");
        let ruta = escribir_config(
            &b,
            &format!(r#"{{"mcpServers":{{"miura-recall":{VIEJA}}}}}"#),
        );
        aplicar_en(&b);
        let v = leido(&ruta);
        let s = v.campo("mcpServers").unwrap();
        assert!(s.campo("miura-recall").is_none());
        let command = s
            .campo("engram")
            .unwrap()
            .campo("command")
            .unwrap()
            .como_texto()
            .unwrap();
        assert!(command.contains("engram"), "{command}");
        let _ = std::fs::remove_dir_all(&b);
    }

    /// Ya apunta a esta instalación, ajeno, sin entrada, sin fichero, vacío o con JSON inválido:
    /// no se escribe ni se crea nada y el plan no lleva la acción.
    #[test]
    fn lo_que_no_hay_que_cambiar_no_se_toca() {
        let b = base("nada");
        let e = entorno(&b);
        let ruta = ruta_mcp_config(&e);
        // Sin fichero.
        assert!(planificar(&e).is_none());
        aplicar_en(&b);
        assert!(!Path::new(&ruta).exists(), "no se crea el fichero");
        let (command, args) = servidor_mcp(e.plataforma, &e.bin());
        let actual = format!(
            r#"{{"mcpServers":{{"engram":{{"command":{},"args":{}}}}}}}"#,
            crate::json::escribir(&Valor::Texto(command)).unwrap(),
            crate::json::escribir(&Valor::Lista(args.into_iter().map(Valor::Texto).collect()))
                .unwrap()
        );
        let casos = [
            actual.as_str(),
            r#"{"mcpServers":{"engram":{"command":"otro-programa","args":["x"]}}}"#,
            r#"{"mcpServers":{"solo-otro":{"command":"a"}}}"#,
            r#"{"sin":"servidores"}"#,
            "",
            "{ esto no es json",
            "[1,2]",
        ];
        for texto in casos {
            std::fs::write(&ruta, texto).unwrap();
            assert_eq!(
                planificar(&e).is_some(),
                texto == actual,
                "plan para {texto:?}"
            );
            aplicar_en(&b);
            assert_eq!(std::fs::read_to_string(&ruta).unwrap(), texto);
        }
        assert_eq!(respaldos(&b), 0);
        let _ = std::fs::remove_dir_all(&b);
    }

    /// La desinstalación quita la entrada de ESTA instalación y deja lo demás; la de otra
    /// instalación sale como «revisar a mano».
    #[test]
    fn la_retirada_quita_solo_la_entrada_propia() {
        let b = base("retirada");
        let e = entorno(&b);
        let (command, args) = servidor_mcp(e.plataforma, &e.bin());
        let propia = crate::json::escribir(&{
            let mut o = Objeto::new();
            o.insertar("command", Valor::Texto(command));
            o.insertar(
                "args",
                Valor::Lista(args.into_iter().map(Valor::Texto).collect()),
            );
            Valor::Objeto(o)
        })
        .unwrap();
        let ruta = escribir_config(
            &b,
            &format!(r#"{{"mcpServers":{{"ajeno":{{"command":"a"}},"engram":{propia}}}}}"#),
        );
        let acciones = planificar_retirada(&e);
        assert_eq!(acciones.len(), 1);
        assert_eq!(acciones[0].tipo, Tipo::Retirar);
        let (mut consola, _) = Consola::en_memoria();
        aplicar_retirada(
            &mut Contexto {
                entorno: &e,
                consola: &mut consola,
            },
            &ruta,
        )
        .unwrap();
        let v = leido(&ruta);
        assert!(v.campo("mcpServers").unwrap().campo("engram").is_none());
        assert!(v.campo("mcpServers").unwrap().campo("ajeno").is_some());
        // La forma de Node no es de esta instalación: no se toca y se enseña.
        escribir_config(&b, &format!(r#"{{"mcpServers":{{"engram":{VIEJA}}}}}"#));
        let a = planificar_retirada(&e);
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].tipo, Tipo::Manual);
        let _ = std::fs::remove_dir_all(&b);
    }
}
