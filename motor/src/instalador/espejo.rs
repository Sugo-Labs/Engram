//! Acción del espejo de preferencias (`~/.claude/engram-preferences.md`): volcar al fichero que
//! importa el `CLAUDE.md` global las preferencias del corpus de ESTA instalación.
//!
//! Dueños: el contenido, el dueño del fichero y la escritura atómica son de
//! [`crate::espejo_preferencias`]; la lectura de las preferencias, de
//! [`leer_conjunto`]; la ruta de la base, de [`Rutas`]. Aquí solo se ordena la secuencia de
//! Node (`init-engram.js`, acción 9) con sus mensajes.
//!
//! Invariantes:
//! - Instalar el espejo ES habilitarlo: el interruptor se fuerza a `1` en la configuración de la
//!   acción, aunque el `.env` recién sembrado aún no esté en el entorno del proceso.
//! - La base se abre SOLO al aplicar (abrir crea y migra, así que planificar o simular no pueden
//!   tocarla). Si no se deja abrir y NO hay espejo, se escribe vacío (el primer arranque de una
//!   sesión lo reconcilia con el corpus real); si ya hay uno, no se toca y se avisa.
//! - `forzar`: instalar es el acto deliberado de fijar la base y la única vía que sustituye un
//!   espejo declarado por otro corpus (el runtime nunca lo hace).
//!
//! Divergencia con Node (D-250): la carpeta de datos que falte se crea (Node no la creaba y un
//! `MCP_MEMORY_DB` en una carpeta inexistente caía al espejo vacío).
//!
//! Puerta pública: [`planificar`], [`aplicar`], [`planificar_retirada`].

use super::accion::{Accion, Efecto, Tipo};
use super::bloques::BASENAME_ESPEJO;
use super::consola::Nivel;
use super::contexto::Contexto;
use super::entorno::Entorno;
use super::error::ErrorInstalador;
use super::respaldo::leer_texto_laxo;
use crate::almacen::preferencias::{leer_conjunto, Conjunto};
use crate::almacen::{Almacen, ModoAlmacen, Opciones};
use crate::compat_js::ahora_ms;
use crate::config::Config;
use crate::espejo_preferencias::{corpus_del_proceso, es_de_alguno_de, Espejo, Sincronizacion};
use crate::rutas::Rutas;
use std::path::{Path, PathBuf};

/// La acción del plan: `crear` si el espejo no existe, `fusionar` si sí.
pub fn planificar(entorno: &Entorno) -> Accion {
    let ruta = entorno.unir(&[&entorno.home, ".claude", BASENAME_ESPEJO]);
    let tipo = if Path::new(&ruta).exists() {
        Tipo::Fusionar
    } else {
        Tipo::Crear
    };
    Accion {
        titulo: "Espejo de preferencias (~/.claude/engram-preferences.md)".to_string(),
        tipo,
        descripcion: "volcar las preferencias del corpus al espejo que importa CLAUDE.md (regenerable; sin backup)".to_string(),
        efecto: Efecto::Espejo,
        ruta,
    }
}

/// Configuración de la acción: el entorno del proceso con el interruptor encendido y el
/// directorio personal del instalador (para que el espejo caiga donde el plan dijo).
fn configuracion(entorno: &Entorno) -> Config {
    let mut pares: Vec<(String, String)> = entorno
        .variables
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    pares.push(("ENGRAM_PREFS_MIRROR".into(), "1".into()));
    if entorno.variable("ENGRAM_PREFS_MIRROR_HOME").is_none() {
        pares.push(("ENGRAM_PREFS_MIRROR_HOME".into(), entorno.home.clone()));
    }
    Config::desde_pares(pares)
}

/// El conjunto de preferencias del corpus en `ruta_bd`, abriéndolo (crea y migra) en mantenimiento.
fn leer_preferencias(ruta_bd: &Path) -> Result<Conjunto, String> {
    if let Some(dir) = ruta_bd.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let mut o = Opciones::nuevas(ruta_bd);
    o.modo = ModoAlmacen::Mantenimiento;
    o.reloj = ahora_ms;
    let (mut almacen, _) = Almacen::abrir(o).map_err(|e| e.to_string())?;
    almacen.leer(leer_conjunto).map_err(|e| e.mensaje_cliente())
}

/// Ruta de la base según el entorno (`resolveDbPath`).
fn ruta_de_la_base(entorno: &Entorno, config: &Config) -> PathBuf {
    Rutas::desde_raiz(&entorno.raiz).base_de(config)
}

/// Ids de corpus con los que PUDO escribirse el espejo de esta instalación: el del entorno del
/// instalador (como lo calcula [`aplicar`]) y el del demonio, que además lee el `.env` de la raíz
/// (`MCP_MEMORY_DB` ahí cambia de base). Dos candidatos y no uno porque el espejo lo reescribe
/// cualquiera de los dos, y reconocer solo uno dejaría sin quitar el que escribió el otro.
fn candidatos_de_corpus(entorno: &Entorno) -> Vec<String> {
    let mut con_env = configuracion(entorno);
    let _ = con_env.cargar_env(&Rutas::desde_raiz(&entorno.raiz).archivo_env());
    [configuracion(entorno), con_env]
        .iter()
        .filter_map(|c| {
            corpus_del_proceso(&ruta_de_la_base(entorno, c))
                .ok()
                .flatten()
        })
        .collect()
}

/// Planifica la retirada del espejo (inverso de [`planificar`]): se borra solo si su cabecera
/// declara como dueño el corpus de esta instalación; en otro caso sale como «revisar a mano».
pub fn planificar_retirada(entorno: &Entorno) -> Option<Accion> {
    let ruta = entorno.unir(&[&entorno.home, ".claude", BASENAME_ESPEJO]);
    let titulo = "Espejo de preferencias (~/.claude/engram-preferences.md)";
    if !Path::new(&ruta).exists() {
        return None;
    }
    let texto = leer_texto_laxo(&ruta);
    Some(if es_de_alguno_de(&texto, &candidatos_de_corpus(entorno)) {
        Accion {
            titulo: titulo.to_string(),
            tipo: Tipo::Borrar,
            descripcion: "borrar el espejo generado por esta instalación (se regenera desde el corpus, que no se toca)".to_string(),
            efecto: Efecto::Borrar { ruta: ruta.clone() },
            ruta,
        }
    } else {
        Accion::manual(
            titulo,
            &ruta,
            "su cabecera no declara como dueño el corpus de esta instalación (de otra instalación o ajeno): no se borra",
        )
    })
}

/// Aplica la acción.
///
/// # Errors
/// Nunca falla por la base (sin corpus legible se deja el espejo existente o se crea vacío); un fallo de escritura del espejo se
/// informa como aviso, como en Node.
pub fn aplicar(cx: &mut Contexto) -> Result<(), ErrorInstalador> {
    let config = configuracion(cx.entorno);
    let ruta_bd = ruta_de_la_base(cx.entorno, &config);
    // Dueño del espejo = el corpus de ESTA instalación, calculado de la ruta resuelta y no de la
    // base abierta: se tiene aunque la base aún no se deje abrir.
    let corpus = corpus_del_proceso(&ruta_bd).ok().flatten();
    let Some(espejo) = Espejo::desde_config(&config) else {
        return Ok(());
    };
    let preferencias = match leer_preferencias(&ruta_bd) {
        Ok(p) => p,
        // Sin poder leer el corpus no se sabe qué preferencias hay: un espejo existente (lo que
        // el usuario tiene cargado en todos sus proyectos) no se sustituye por uno vacío y
        // forzado. Solo si no hay espejo se crea vacío, para que el primer arranque lo rellene.
        Err(motivo) if espejo.ruta().exists() => {
            cx.consola.log(
                Nivel::Aviso,
                &format!(
                    "espejo no tocado: corpus no legible ({motivo}); revisa la base y repite la instalación"
                ),
            );
            return Ok(());
        }
        Err(motivo) => {
            cx.consola.log(
                Nivel::Info,
                &format!(
                    "espejo: corpus no legible aún ({motivo}); se escribe vacío y el primer arranque lo reconcilia"
                ),
            );
            Conjunto::vacio()
        }
    };
    match espejo.sincronizar(&preferencias, corpus.as_deref(), true) {
        Sincronizacion::Escrito | Sincronizacion::SinCambios => {}
        Sincronizacion::Desactivado => cx.consola.log(Nivel::Aviso, "espejo no escrito: disabled"),
        Sincronizacion::OtroCorpus { dueno, .. } => cx.consola.log(
            Nivel::Aviso,
            &format!("espejo no escrito: otro_corpus ({dueno})"),
        ),
        Sincronizacion::Fallo(e) => cx
            .consola
            .log(Nivel::Aviso, &format!("espejo no escrito: {e}")),
    }
    Ok(())
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::instalador::consola::Consola;
    use crate::instalador::entorno::Reloj;
    use crate::tuberia::Plataforma;
    use std::collections::HashMap;

    /// Entorno en una carpeta temporal con una base que NO es SQLite (el corpus no abre).
    fn entorno_con_corpus_roto(nombre: &str) -> (Entorno, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("engram-espejo-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".claude")).unwrap();
        let base = dir.join("corpus.db");
        std::fs::write(&base, b"esto no es una base SQLite, ni de lejos").unwrap();
        let d = dir.to_string_lossy().into_owned();
        let entorno = Entorno {
            plataforma: Plataforma::actual(),
            home: d.clone(),
            cwd: d.clone(),
            cwd_origen: d.clone(),
            raiz: d.clone(),
            variables: HashMap::from([(
                "MCP_MEMORY_DB".to_string(),
                base.to_string_lossy().into_owned(),
            )]),
            reloj: Reloj::escalonado(1_700_000_000_000, 1000),
            ejecutor_claude: Box::new(|_| None),
            sonda_gpu: Box::new(Default::default),
            nombre_corto: Box::new(|_| None),
            editores: crate::instalador::extension_editor::MundoEditores::de_prueba(),
            path_usuario: crate::instalador::orden_en_path::MundoPath::de_prueba(),
            exe_actual: String::new(),
            version: "0.0.0".into(),
        };
        (entorno, dir)
    }

    #[test]
    fn corpus_ilegible_no_pisa_el_espejo_existente_y_avisa() {
        let (entorno, dir) = entorno_con_corpus_roto("existente");
        let ruta = dir.join(".claude").join(BASENAME_ESPEJO);
        std::fs::write(&ruta, "preferencias del usuario").unwrap();
        let (mut consola, salida) = Consola::en_memoria();
        aplicar(&mut Contexto {
            entorno: &entorno,
            consola: &mut consola,
        })
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(&ruta).unwrap(),
            "preferencias del usuario"
        );
        assert!(
            salida.texto().contains("espejo no tocado"),
            "{}",
            salida.texto()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corpus_ilegible_sin_espejo_previo_lo_crea_vacio() {
        let (entorno, dir) = entorno_con_corpus_roto("nuevo");
        let ruta = dir.join(".claude").join(BASENAME_ESPEJO);
        let (mut consola, _) = Consola::en_memoria();
        aplicar(&mut Contexto {
            entorno: &entorno,
            consola: &mut consola,
        })
        .unwrap();
        assert!(ruta.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
