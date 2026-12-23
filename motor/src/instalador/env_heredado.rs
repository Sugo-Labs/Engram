//! Qué claves del `env` de una entrada MCP de la 4.x (Node) deben caer al pasarla a la 5.0.
//!
//! Causa raíz de que exista: al sustituir una entrada `engram` en forma Node por la del ejecutable,
//! el instalador conservaba el `env` que el usuario hubiera añadido (`MCP_MEMORY_DB`, rutas de
//! modelos de la 4.x…). Con `MCP_MEMORY_DB` heredada la 5.0 abría la base vieja de Node en lugar de
//! la suya, y una ruta a un modelo dentro de la carpeta 4.x ataba la instalación nueva a una carpeta
//! que el usuario puede borrar. Lo demás del `env` (claves de API, ajustes) sobrevive.
//!
//! Reglas, con una sola lista de «qué variables son rutas» (`catalogo::claves_de_ruta`, la misma
//! que usa el traslado del `.env`):
//! - `MCP_MEMORY_DB` cae siempre: la base se copia a la carpeta de datos nueva, dejarla la apuntaría
//!   a la vieja esté donde esté;
//! - cada variable de ruta del catálogo cae solo si su valor está DENTRO de la raíz 4.x; fuera de
//!   ella (un modelo compartido) se conserva.
//!
//! Aparte, `ENGRAM_ROOT` no la lee nadie del producto: cae de toda entrada nuestra, venga de Node o
//! del ejecutable.
//!
//! Puerta pública (de crate): [`depurar`], [`retirar_raiz`], [`lleva_raiz`].

use super::origen::Origen;
use crate::catalogo::claves_de_ruta;
use crate::json::{Objeto, Valor};
use crate::rutas::VARIABLE_BD;

/// Variable de entradas MCP antiguas con la raíz de la instalación; nadie del producto la lee.
const VARIABLE_RAIZ: &str = "ENGRAM_ROOT";

/// ¿Lleva `env` la variable que ya no se escribe? Una entrada correcta que la lleve aún no está al
/// día.
pub(super) fn lleva_raiz(env: &Objeto) -> bool {
    env.obtener(VARIABLE_RAIZ).is_some()
}

/// Quita de `env` esa variable. Devuelve si estaba.
pub(super) fn retirar_raiz(env: &mut Objeto) -> bool {
    env.eliminar(VARIABLE_RAIZ).is_some()
}

/// Quita de `env` las claves que no deben sobrevivir al paso a la 5.0. Devuelve si quitó alguna: a
/// quien escribe la entrada le basta para no dejar un `"env": {}` que el usuario no tenía; los
/// NOMBRES quitados los dice quien la escribe comparando el antes y el después.
///
/// `raiz_node` es la carpeta de la 4.x a la que apuntaba la entrada; `None` (no se pudo deducir)
/// solo retira `MCP_MEMORY_DB`, que cae sin mirar su valor.
pub(super) fn depurar(env: &mut Objeto, raiz_node: Option<&str>) -> bool {
    // La contención (`/v2/x` no está en `/v`) es de `Origen`, su único dueño.
    let raiz = raiz_node.map(Origen::de_raiz);
    let mut candidatas: Vec<&str> = vec![VARIABLE_BD];
    candidatas.extend(claves_de_ruta());
    let mut quito = false;
    for clave in candidatas {
        let cae = match env.obtener(clave) {
            None => false,
            Some(_) if clave == VARIABLE_BD => true,
            Some(Valor::Texto(v)) => raiz.as_ref().is_some_and(|r| r.contiene(v)),
            Some(_) => false,
        };
        if cae {
            env.eliminar(clave);
            quito = true;
        }
    }
    quito
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn env(pares: &[(&str, &str)]) -> Objeto {
        let mut o = Objeto::new();
        for (k, v) in pares {
            o.insertar(*k, Valor::Texto((*v).to_string()));
        }
        o
    }

    fn claves(o: &Objeto) -> Vec<&str> {
        o.iter().map(|(k, _)| k).collect()
    }

    /// Caen la base y el modelo de dentro; queda lo ajeno y el reranker de fuera.
    #[test]
    fn caen_la_base_y_las_rutas_de_dentro_y_se_conserva_el_resto() {
        let mut e = env(&[
            ("MCP_MEMORY_DB", "/v/data/memories.db"),
            ("A", "1"),
            ("ENGRAM_QWEN_GGUF", "/v/m.gguf"),
            ("ENGRAM_RERANKER_GGUF", "/m/r.gguf"),
        ]);
        assert!(depurar(&mut e, Some("/v")));
        assert_eq!(claves(&e), ["A", "ENGRAM_RERANKER_GGUF"]);
    }

    /// Trampa del prefijo: `/v2/x` no está dentro de `/v`.
    #[test]
    fn un_prefijo_de_texto_no_es_contencion() {
        let mut e = env(&[
            ("ENGRAM_QWEN_GGUF", "/v2/x.gguf"),
            ("ENGRAM_RERANKER_GGUF", "/v2"),
        ]);
        assert!(!depurar(&mut e, Some("/v")));
        assert_eq!(e.len(), 2);
    }

    /// La base cae aunque apunte fuera de la 4.x, y también si no se supo la raíz.
    #[test]
    fn la_base_cae_siempre() {
        let mut e = env(&[
            ("MCP_MEMORY_DB", "/otro/sitio.db"),
            ("ENGRAM_QWEN_GGUF", "/v/m"),
        ]);
        assert!(depurar(&mut e, None));
        assert_eq!(claves(&e), ["ENGRAM_QWEN_GGUF"]);
    }

    fn servidores_con(entrada: &str) -> Objeto {
        let v = crate::json::leer(&format!("{{\"engram\":{entrada}}}")).unwrap();
        v.como_objeto().unwrap().clone()
    }

    fn env_resultante(servidores: &Objeto) -> Vec<String> {
        servidores
            .obtener("engram")
            .and_then(|e| e.campo("env"))
            .and_then(Valor::como_objeto)
            .map(|o| o.iter().map(|(k, _)| k.to_string()).collect())
            .unwrap_or_default()
    }

    /// La llamada real: una entrada Node con la base y las rutas heredadas sale limpia.
    #[test]
    fn registrar_una_entrada_de_node_depura_su_env() {
        use crate::instalador::mcp::{registrar_en_servidores, Registro};
        let mut s = servidores_con(
            r#"{"command":"node","args":["/v/src/server.js"],"env":{"MCP_MEMORY_DB":"/v/d.db","A":"1","ENGRAM_QWEN_GGUF":"/v/m.gguf","ENGRAM_RERANKER_GGUF":"/m/r.gguf","ENGRAM_ROOT":"/v"}}"#,
        );
        let r = registrar_en_servidores(&mut s, "/n/bin/engram".into(), vec!["mcp".into()]);
        assert_eq!(r, Registro::Escrito);
        assert_eq!(env_resultante(&s), ["A", "ENGRAM_RERANKER_GGUF"]);
    }

    /// Un `env` que solo tenía lo heredado de la 4.x no deja un `"env": {}` que el usuario no tenía;
    /// uno que ya estaba vacío se queda como estaba, y una entrada sin `env` recibe el de siempre.
    #[test]
    fn un_env_que_se_vacia_al_depurar_no_se_escribe() {
        use crate::instalador::mcp::registrar_en_servidores;
        let registrar = |entrada: &str| {
            let mut s = servidores_con(entrada);
            registrar_en_servidores(&mut s, "/n/bin/engram".into(), vec!["mcp".into()]);
            s.obtener("engram").and_then(|e| e.campo("env")).cloned()
        };
        let vacio = Some(Valor::Objeto(Objeto::new()));
        assert_eq!(
            registrar(
                r#"{"command":"node","args":["/v/src/server.js"],"env":{"MCP_MEMORY_DB":"/v/d.db"}}"#
            ),
            None
        );
        assert_eq!(
            registrar(r#"{"command":"node","args":["/v/src/server.js"],"env":{}}"#),
            vacio
        );
        assert_eq!(
            registrar(r#"{"command":"node","args":["/v/src/server.js"]}"#),
            vacio
        );
    }

    /// Una entrada correcta que aún lleva `ENGRAM_ROOT` no está al día: se limpia, conserva lo
    /// demás y la segunda pasada ya no cambia nada. Si no le queda nada, sin `"env": {}`.
    #[test]
    fn la_raiz_se_retira_de_una_entrada_ya_correcta() {
        use crate::instalador::mcp::{registrar_en_servidores, Registro};
        let registrar =
            |s: &mut Objeto| registrar_en_servidores(s, "/n/bin/engram".into(), vec!["mcp".into()]);
        let mut s = servidores_con(
            r#"{"command":"/n/bin/engram","args":["mcp"],"env":{"ENGRAM_ROOT":"/n","A":"1"}}"#,
        );
        assert_eq!(registrar(&mut s), Registro::Escrito);
        assert_eq!(env_resultante(&s), ["A"]);
        assert_eq!(registrar(&mut s), Registro::SinCambios);
        let mut s = servidores_con(
            r#"{"command":"/n/bin/engram","args":["mcp"],"env":{"ENGRAM_ROOT":"/n"}}"#,
        );
        assert_eq!(registrar(&mut s), Registro::Escrito);
        assert_eq!(s.obtener("engram").and_then(|e| e.campo("env")), None);
        assert_eq!(registrar(&mut s), Registro::SinCambios);
    }

    /// Una entrada que YA es del ejecutable con otra ruta se actualiza sin tocar su `env`.
    #[test]
    fn una_entrada_ya_en_la_5_0_conserva_su_env() {
        use crate::instalador::mcp::registrar_en_servidores;
        let mut s = servidores_con(
            r#"{"command":"/otra/bin/engram","args":["mcp"],"env":{"MCP_MEMORY_DB":"/x/d.db"}}"#,
        );
        registrar_en_servidores(&mut s, "/n/bin/engram".into(), vec!["mcp".into()]);
        assert_eq!(env_resultante(&s), ["MCP_MEMORY_DB"]);
    }

    /// Windows: mayúsculas y barras invertidas no despistan. Solo allí: la contención es de
    /// `rutas::identidad`, que distingue mayúsculas donde el sistema de ficheros las distingue.
    #[cfg(windows)]
    #[test]
    fn rutas_de_windows_se_comparan_normalizadas() {
        let mut e = env(&[("ENGRAM_QWEN_GGUF", "C:\\Viejo\\Engram\\data\\m.gguf")]);
        assert!(depurar(&mut e, Some("c:/viejo/engram")));
        assert!(e.is_empty());
    }

    /// Fuera de Windows otra caja es otra ruta (`/Viejo` y `/viejo` son carpetas distintas): no cae
    /// lo que solo coincide con la raíz 4.x en las mayúsculas; con la misma caja, las barras
    /// invertidas siguen sin despistar.
    #[cfg(not(windows))]
    #[test]
    fn fuera_de_windows_las_mayusculas_distinguen_rutas() {
        let mut e = env(&[("ENGRAM_QWEN_GGUF", "C:\\Viejo\\Engram\\data\\m.gguf")]);
        assert!(!depurar(&mut e, Some("c:/viejo/engram")));
        assert_eq!(claves(&e), ["ENGRAM_QWEN_GGUF"]);
        assert!(depurar(&mut e, Some("C:/Viejo/Engram")));
        assert!(e.is_empty());
    }
}
