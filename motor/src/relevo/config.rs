//! El `.env` de Node en la instalación nueva, con sus rutas internas puestas al día.
//!
//! Por qué hace falta: el `.env` de Node guarda claves (de API, ajustes del usuario) que deben
//! sobrevivir al relevo, pero también RUTAS ABSOLUTAS a la carpeta vieja (`use-embedder` escribe
//! `ENGRAM_QWEN_GGUF` con ruta absoluta). Copiarlo tal cual dejaría a la instalación nueva atada a
//! la de Node: si el usuario la borra, el embebedor deja de encontrar su modelo.
//!
//! Qué claves son rutas lo dice el catálogo (`Tipo::Ruta`, fuente única de las variables de
//! entorno); la edición quirúrgica del texto (conserva comentarios, orden y fin de línea) es de
//! `escritor_env`. Reglas por clave de ruta:
//! - dentro de la instalación de Node: se traduce a la equivalente en la nueva y, si resulta ser
//!   la ruta por defecto de la nueva, se retira (vuelve al defecto portable, que sobrevive a
//!   mover la instalación);
//! - fuera de ella (modelo compartido, carpeta propia del usuario): se conserva tal cual;
//! - relativa: no se toca y se avisa;
//! - `MCP_MEMORY_DB`: siempre se retira, porque el corpus se COPIA a `data/memories.db` de la
//!   nueva y dejar la variable haría que la nueva abriera (y migrara) la base original de Node.
//!
//! No se pisa un `.env` que ya exista en la nueva (puede tener cambios del usuario posteriores a un
//! primer relevo). El `.env` puede llevar claves de API: se escribe con permisos privados y su
//! contenido no se imprime nunca; los avisos nombran claves, no valores.
//!
//! Dueño también de leer la configuración de la instalación nueva ([`de_la_instalacion_nueva`]): dice
//! dónde van su corpus y sus modelos, y el plan, la copia y la propuesta de `engram instalar` la piden
//! aquí para mirar la MISMA base.
//!
//! Puerta pública: [`trasladar_env`], [`Informe`], [`de_la_instalacion_nueva`], [`base_de_la_nueva`].

use super::error::ErrorRelevo;
use super::hallazgo::InstalacionNode;
use crate::catalogo::{catalogo, Tipo};
use crate::config::{Config, TOPE_ENV};
use crate::escritor_env::{fijar_clave, retirar_clave, valor_de_clave};
use crate::escritura_atomica;
use crate::lectura_acotada::leer_acotado;
use crate::rutas::Rutas;
use std::path::{Path, PathBuf};

/// Variable que fija la ruta del corpus.
const CLAVE_BASE: &str = "MCP_MEMORY_DB";

/// Lo que hizo [`trasladar_env`], sin valores (solo nombres de clave).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Informe {
    /// ¿Se escribió el `.env` de la instalación nueva?
    pub escrito: bool,
    /// ¿Ya había uno en la nueva (no se pisó)?
    pub ya_existia: bool,
    /// Claves cuya ruta se tradujo a la instalación nueva.
    pub traducidas: Vec<String>,
    /// Claves retiradas porque valen lo mismo que el defecto de la nueva (o, la del corpus, porque
    /// se copia).
    pub retiradas: Vec<String>,
    /// Avisos para el usuario.
    pub avisos: Vec<String>,
}

/// La ruta por defecto que tendría `clave` en la instalación `nueva`, si el producto la conoce.
fn defecto_de(clave: &str, nueva: &Rutas) -> Option<PathBuf> {
    match clave {
        "ENGRAM_QWEN_GGUF" => Some(nueva.modelo_embebedor(None)),
        "ENGRAM_RERANKER_GGUF" => Some(nueva.modelo_reranker(None)),
        "ENGRAM_HOOK_LOG" => nueva.log_hook(None),
        _ => None,
    }
}

/// Claves de tipo ruta del catálogo.
fn claves_de_ruta() -> Vec<&'static str> {
    catalogo()
        .map(|c| {
            c.entradas
                .iter()
                .filter(|e| e.tipo == Tipo::Ruta)
                .map(|e| e.clave.as_str())
                .collect()
        })
        .unwrap_or_default()
}

/// Pasa el `.env` de `vieja` a `<nueva>/.env`. `ahora_ms` fecha los comentarios de las claves
/// retiradas (inyectable).
///
/// # Errors
/// [`ErrorRelevo::Io`] si el `.env` de origen no se puede leer o el de destino no se puede
/// escribir. El origen no se modifica.
pub fn trasladar_env(
    vieja: &InstalacionNode,
    nueva: &Path,
    ahora_ms: i64,
) -> Result<Informe, ErrorRelevo> {
    let mut informe = Informe::default();
    let destino = Rutas::desde_raiz(nueva).archivo_env();
    if destino.exists() {
        informe.ya_existia = true;
        return Ok(informe);
    }
    let origen = vieja.rutas().archivo_env();
    if !origen.is_file() {
        return Ok(informe);
    }
    let bytes = match leer_acotado(&origen, TOPE_ENV) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::FileTooLarge => {
            informe.avisos.push(
                "el .env de Node es demasiado grande para ser uno: no se ha traído".to_string(),
            );
            return Ok(informe);
        }
        Err(e) => return Err(ErrorRelevo::io("no se pudo leer", &origen, &e)),
    };
    // Estricto, no lossy: este `.env` lleva claves de API y una sustitución silenciosa de bytes
    // no UTF-8 por U+FFFD las alteraría sin avisar. Se rechaza con un error que lo dice.
    let mut texto = String::from_utf8(bytes).map_err(|_| ErrorRelevo::Io {
        operacion: "no se pudo leer".to_string(),
        ruta: origen.display().to_string(),
        detalle: "el .env no es UTF-8 válido: no se traslada para no alterar sus valores"
            .to_string(),
    })?;
    let nueva_rutas = Rutas::desde_raiz(nueva);

    for clave in claves_de_ruta() {
        let Some(valor) = valor_de_clave(&texto, clave).filter(|v| !v.is_empty()) else {
            continue;
        };
        if clave == CLAVE_BASE {
            if vieja.contiene(&valor).is_none() {
                informe.avisos.push(format!(
                    "{clave} apuntaba fuera de la instalación de Node: el corpus se copia igualmente a la carpeta de datos nueva y la variable se retira"
                ));
            }
            texto = retirar_clave(&texto, clave, ahora_ms);
            informe.retiradas.push(clave.to_string());
            continue;
        }
        match vieja.contiene(&valor) {
            Some(relativa) => {
                // Se compara como `Path` (no como texto): `a` y `a/b` son la misma ruta en Windows.
                let equivalente = nueva.join(&relativa);
                if defecto_de(clave, &nueva_rutas).as_deref() == Some(equivalente.as_path()) {
                    texto = retirar_clave(&texto, clave, ahora_ms);
                    informe.retiradas.push(clave.to_string());
                } else {
                    texto = fijar_clave(&texto, clave, &equivalente.to_string_lossy(), ahora_ms);
                    informe.traducidas.push(clave.to_string());
                }
            }
            None if !Path::new(&valor).is_absolute() => informe.avisos.push(format!(
                "{clave} lleva una ruta relativa: no se ha tocado, revísala"
            )),
            None => {}
        }
    }

    escritura_atomica::escribir_privado(&destino, texto.as_bytes())
        .map_err(|e| ErrorRelevo::io("no se pudo escribir", &destino, &e))?;
    informe.escrito = true;
    Ok(informe)
}

/// La configuración de la instalación nueva en `destino`: solo su `.env` (si lo hay), nunca el del
/// proceso ni el de Node.
///
/// # Errors
/// [`ErrorRelevo::Io`] si el `.env` existe y no se puede leer: seguir con la configuración a medias
/// copiaría el corpus a la ruta por defecto en vez de a la que ese `.env` dice.
pub fn de_la_instalacion_nueva(destino: &Path) -> Result<Config, ErrorRelevo> {
    let env = Rutas::desde_raiz(destino).archivo_env();
    let mut cfg = Config::desde_pares::<_, &str, &str>([]);
    cfg.cargar_env(&env).map_err(|e| ErrorRelevo::Io {
        operacion: "no se pudo leer".to_string(),
        ruta: env.display().to_string(),
        detalle: e.to_string(),
    })?;
    Ok(cfg)
}

/// Ruta de la base de la instalación nueva en `destino` según su `.env` (o la de por defecto).
///
/// # Errors
/// Los de [`de_la_instalacion_nueva`].
pub fn base_de_la_nueva(destino: &Path) -> Result<PathBuf, ErrorRelevo> {
    de_la_instalacion_nueva(destino).map(|cfg| Rutas::desde_raiz(destino).base_de(&cfg))
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;
    use crate::relevo::hallazgo::{buscar, pruebas::fabricar, Pistas};

    fn nodo_con_env(c: &Carpeta, env: &str) -> InstalacionNode {
        let nodo = c.fichero("nodo");
        fabricar(&nodo, "4.22.1");
        std::fs::write(nodo.join(".env"), env).unwrap();
        buscar(&Pistas {
            indicada: Some(nodo),
            ..Pistas::default()
        })
        .encontradas
        .remove(0)
    }

    #[test]
    fn las_rutas_de_node_se_traducen_o_se_retiran_y_lo_demas_se_conserva_con_crlf_y_comentarios() {
        let c = Carpeta::nueva();
        let nueva = c.fichero("nueva");
        std::fs::create_dir_all(&nueva).unwrap();
        // Se construye con la raíz real (canónica) para que la prueba valga en Windows y en Unix.
        let probe = nodo_con_env(&c, "");
        let r = probe.raiz().to_string_lossy().into_owned();
        let env = format!(
            "# mis ajustes\r\nGEMINI_API_KEY=secreto-que-no-debe-salir\r\nENGRAM_QWEN_GGUF={r}/data/models/Qwen3-Embedding-0.6B-Q8_0.gguf\r\nENGRAM_HOOK_LOG={r}/data/registro-propio.log\r\nENGRAM_TELEMETRY_DIR=/otra/telemetria-retirada\r\nENGRAM_RERANKER_GGUF=/compartido/fuera/reranker.gguf\r\nMCP_MEMORY_DB={r}/data/memories.db\r\nMIURA_RECALL_TOPK=7\r\n"
        );
        let nodo = nodo_con_env(&c, &env);
        let inf = trasladar_env(&nodo, &nueva, 0).unwrap();
        assert!(inf.escrito && !inf.ya_existia);
        assert_eq!(inf.retiradas, ["ENGRAM_QWEN_GGUF", "MCP_MEMORY_DB"]);
        assert_eq!(inf.traducidas, ["ENGRAM_HOOK_LOG"]);
        // Una clave retirada del catálogo (D-732) ya no es ruta conocida: viaja tal cual, sin
        // fallar ni traducirse (nadie la lee).
        assert!(salida_tal_cual(
            &nueva,
            "ENGRAM_TELEMETRY_DIR=/otra/telemetria-retirada"
        ));
        let salida = std::fs::read_to_string(nueva.join(".env")).unwrap();
        assert!(salida.contains("# mis ajustes\r\n"), "comentarios y CRLF");
        assert!(salida.contains("GEMINI_API_KEY=secreto-que-no-debe-salir"));
        assert!(
            salida.contains("MIURA_RECALL_TOPK=7"),
            "la migración MIURA es del instalador"
        );
        assert!(salida.contains("ENGRAM_RERANKER_GGUF=/compartido/fuera/reranker.gguf"));
        let n = nueva.to_string_lossy().replace('\\', "/");
        assert!(
            salida
                .replace('\\', "/")
                .contains(&format!("ENGRAM_HOOK_LOG={n}/data/registro-propio.log")),
            "{salida}"
        );
        // Ninguna ruta activa conserva la carpeta vieja.
        let activas: Vec<&str> = salida
            .lines()
            .filter(|l| !l.trim_start().starts_with('#'))
            .collect();
        assert!(
            !activas
                .iter()
                .any(|l| l.replace('\\', "/").contains(&r.replace('\\', "/"))),
            "{activas:?}"
        );
        // El informe nunca lleva valores.
        let texto = format!("{inf:?}");
        assert!(!texto.contains("secreto"));
        // El `.env` de origen no cambia.
        assert_eq!(
            std::fs::read_to_string(nodo.raiz().join(".env")).unwrap(),
            env
        );
    }

    #[test]
    fn un_env_ya_existente_en_la_nueva_no_se_pisa_y_sin_env_de_origen_no_se_hace_nada() {
        let c = Carpeta::nueva();
        let nueva = c.fichero("nueva");
        std::fs::create_dir_all(&nueva).unwrap();
        std::fs::write(nueva.join(".env"), "PROPIO=1\n").unwrap();
        let nodo = nodo_con_env(&c, "OTRA=2\n");
        let inf = trasladar_env(&nodo, &nueva, 0).unwrap();
        assert!(inf.ya_existia && !inf.escrito);
        assert_eq!(
            std::fs::read_to_string(nueva.join(".env")).unwrap(),
            "PROPIO=1\n"
        );

        let c2 = Carpeta::nueva();
        let nodo = nodo_con_env(&c2, "");
        std::fs::remove_file(nodo.raiz().join(".env")).unwrap();
        let nueva2 = c2.fichero("nueva");
        let inf = trasladar_env(&nodo, &nueva2, 0).unwrap();
        assert_eq!(inf, Informe::default());
        assert!(!nueva2.join(".env").exists());
    }

    /// ¿El `.env` escrito en `nueva` lleva `linea` tal cual?
    fn salida_tal_cual(nueva: &Path, linea: &str) -> bool {
        std::fs::read_to_string(nueva.join(".env"))
            .unwrap()
            .lines()
            .any(|l| l == linea)
    }

    #[test]
    fn una_ruta_relativa_se_avisa_sin_tocarla_y_la_base_fuera_de_node_avisa() {
        let c = Carpeta::nueva();
        let nueva = c.fichero("nueva");
        std::fs::create_dir_all(&nueva).unwrap();
        let nodo = nodo_con_env(
            &c,
            "ENGRAM_HOOK_LOG=relativa/registro.log\nMCP_MEMORY_DB=/otro/sitio/memories.db\n",
        );
        let inf = trasladar_env(&nodo, &nueva, 0).unwrap();
        assert_eq!(inf.avisos.len(), 2, "{:?}", inf.avisos);
        assert!(std::fs::read_to_string(nueva.join(".env"))
            .unwrap()
            .contains("ENGRAM_HOOK_LOG=relativa/registro.log"));
    }
}
