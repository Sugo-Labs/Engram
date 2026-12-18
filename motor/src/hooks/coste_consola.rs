//! `engram coste [--last N] [<transcript.jsonl>...]` y `engram coste --arranque [--json]`: el coste
//! de contexto de Engram. Funde `bin/context-cost.js` (coste REALIZADO en transcripts) y
//! `bin/boot-cost.js` (coste ESTÁTICO del arranque).
//!
//! Cáscara fina: las cifras del transcript las da [`super::coste`], el informe
//! [`super::coste_informe`] y la medición del arranque [`super::coste_arranque`]; aquí solo se
//! analizan argumentos, se localizan los transcripts (con [`crate::transcripts`]) y se presenta.
//!
//! Sin rutas, el transcript es el más reciente del proyecto del directorio actual (no el más
//! reciente global: con dos ventanas abiertas podría ser el de la otra). Códigos de salida: 0
//! hecho, 1 falló (sin carpeta de transcripts, fichero ilegible, transcript con un bloque nulo
//! que Node no sabe analizar), 2 error de uso.
//!
//! Puerta pública: [`ejecutar_con`], [`ejecutar_proceso`], [`Entorno`].

use std::io::Write;
use std::path::{Path, PathBuf};

use super::coste::analizar_transcript;
use super::coste_arranque::{json as arranque_json, medir, texto as arranque_texto};
use super::coste_informe::{informe, Origen};
use crate::adn::{ruta_adn, Adn};
use crate::almacen::consola::abrir;
use crate::almacen::memorias::listar_por_tipo;
use crate::almacen::ModoAlmacen;
use crate::argumentos::{Gramatica, Leidos, Opcion};
use crate::colores::Paleta;
use crate::compat_js::ZonaHoraria;
use crate::config::Config;
use crate::consola::instalacion::{config_de_consola, Instalacion};
use crate::formato::preferencias::Preferencia;
use crate::json::escribir_sangrado;
use crate::lectura_acotada::leer_texto_laxo;
use crate::rutas::{directorio_personal, Rutas};
use crate::transcripts::{carpeta_por_slug, raiz_de_proyectos, transcripts_en, TOPE_TRANSCRIPT};

/// Lo que la orden toma del mundo exterior; las pruebas lo sustituyen por dobles.
pub struct Entorno<'a> {
    /// Directorio personal (de él cuelga `.claude/projects`).
    pub hogar: PathBuf,
    /// Directorio de trabajo actual.
    pub cwd: String,
    /// Zona de la hora de «última actividad».
    pub zona: ZonaHoraria,
    /// Paleta de la salida del arranque.
    pub paleta: Paleta,
    /// Raíz de instalación (genoma), solo para `--arranque`.
    pub raiz: &'a dyn Fn() -> Result<PathBuf, String>,
    /// Base por defecto, solo para `--arranque` sin `--db`.
    pub ruta_bd: &'a dyn Fn() -> Result<PathBuf, String>,
    /// Configuración ya resuelta del proceso, para abrir la base sin releer el entorno.
    pub config: &'a Config,
}

/// Declaración de la orden: de aquí salen la lectura de argumentos y la ayuda.
pub static GRAMATICA: Gramatica = Gramatica::nueva("coste", "coste de contexto de Engram")
    .con_detalle(
        "Sin rutas se usa el transcript más reciente del proyecto actual (--last N: los N más recientes).
Con --arranque da el coste estático del arranque de sesión.",
    )
    .con_opciones(&[
        Opcion::valor(
            "last",
            "N",
            "Los N transcripts más recientes del proyecto (por defecto 1).",
        ),
        Opcion::bandera(
            "arranque",
            "Coste estático del arranque de sesión (no admite transcripts).",
        ),
        Opcion::bandera("json", "Con --arranque: salida JSON."),
        Opcion::DB,
    ])
    .con_posicionales(
        "transcript.jsonl",
        0,
        None,
        "Transcripts de Claude Code cuyo coste realizado se calcula.",
    )
    .con_requiere(&[("json", &["arranque"]), ("db", &["arranque"])])
    .con_excluyentes(&[&["arranque", "last"]]);

struct Argumentos {
    arranque: bool,
    json: bool,
    ultimas: usize,
    db: Option<PathBuf>,
    rutas: Vec<PathBuf>,
}

/// Lo leído; `Err` es el motivo de uso (`--last` ilegible o `--arranque` con transcripts).
fn argumentos(l: &Leidos) -> Result<Argumentos, String> {
    let ultimas = match l.valor("last") {
        None => 1,
        Some(v) => {
            let n: i64 = v
                .parse()
                .map_err(|_| format!("`--last` no es un entero: «{v}»"))?;
            // `Math.max(1, ...)`: 0 o negativo equivalen a 1.
            usize::try_from(n.max(1)).unwrap_or(1)
        }
    };
    let a = Argumentos {
        arranque: l.hay("arranque"),
        json: l.hay("json"),
        ultimas,
        db: l.valor("db").map(PathBuf::from),
        rutas: l.posicionales().iter().map(PathBuf::from).collect(),
    };
    if a.arranque && !a.rutas.is_empty() {
        return Err("`--arranque` no admite transcripts".to_owned());
    }
    Ok(a)
}

/// Ejecuta `engram coste` con `args` (lo que sigue a `coste`) y devuelve el código de salida.
pub fn ejecutar_con(
    args: &[String],
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let a = match GRAMATICA.leer(args, out, err) {
        Ok(l) => match argumentos(&l) {
            Ok(a) => a,
            Err(m) => return GRAMATICA.rechazar(err, &m),
        },
        Err(codigo) => return codigo,
    };
    if a.arranque {
        return arranque(&a, entorno, out, err);
    }
    realizado(&a, entorno, out, err)
}

/// Transcripts a analizar: los dados, o los `n` más recientes del proyecto actual.
fn objetivos(a: &Argumentos, entorno: &Entorno<'_>) -> Result<Vec<(PathBuf, i64)>, String> {
    let mtime = |ruta: &Path| -> Result<i64, String> {
        let m = std::fs::metadata(ruta).map_err(|e| format!("{}: {e}", ruta.display()))?;
        let t = m
            .modified()
            .map_err(|e| format!("{}: {e}", ruta.display()))?;
        let ms = t
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        Ok(i64::try_from(ms).unwrap_or(0))
    };
    if !a.rutas.is_empty() {
        return a.rutas.iter().map(|r| Ok((r.clone(), mtime(r)?))).collect();
    }
    let raiz = raiz_de_proyectos(&entorno.hogar);
    let Some(dir) = carpeta_por_slug(&raiz, &entorno.cwd) else {
        return Err(format!(
            "No hay carpeta de transcripts para este proyecto bajo {}.\nPasa la ruta del .jsonl a mano: engram coste <ruta.jsonl>",
            raiz.display()
        ));
    };
    let lista = transcripts_en(&dir, 0.0).map_err(|e| e.to_string())?;
    if lista.is_empty() {
        return Err(format!("Sin transcripts .jsonl en {}.", dir.display()));
    }
    Ok(lista
        .into_iter()
        .take(a.ultimas)
        // `mtimeMs` fraccionario: la fecha local trunca a segundos, así que basta el ms entero.
        .map(|t| (t.ruta, t.mtime_ms as i64))
        .collect())
}

fn realizado(
    a: &Argumentos,
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let objetivos = match objetivos(a, entorno) {
        Ok(o) => o,
        Err(m) => {
            let _ = writeln!(err, "{m}");
            return 1;
        }
    };
    for (ruta, mtime_ms) in objetivos {
        let texto = match leer_texto_laxo(&ruta, TOPE_TRANSCRIPT) {
            Ok(t) => t,
            Err(e) => {
                let _ = writeln!(err, "{}: {e}", ruta.display());
                return 1;
            }
        };
        let Some(est) = analizar_transcript(&texto) else {
            let _ = writeln!(
                err,
                "{}: el transcript lleva un bloque nulo y no se puede analizar",
                ruta.display()
            );
            return 1;
        };
        let texto = ruta.display().to_string();
        let origen = Origen {
            ruta: &texto,
            mtime_ms,
        };
        let _ = writeln!(out, "{}", informe(&est, Some(&origen), entorno.zona));
    }
    0
}

fn arranque(
    a: &Argumentos,
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let adn = match (entorno.raiz)()
        .map_err(|m| m.to_string())
        .and_then(|r| Adn::cargar(&ruta_adn(&r)).map_err(|e| e.to_string()))
    {
        Ok(adn) => adn,
        Err(m) => {
            let _ = writeln!(err, "✗ {m}");
            return 1;
        }
    };
    let (prefs, error) = preferencias(a, entorno);
    let medido = medir(&adn, &prefs, error);
    if a.json {
        return match escribir_sangrado(&arranque_json(&medido)) {
            Ok(t) => {
                let _ = writeln!(out, "{t}");
                0
            }
            Err(e) => {
                let _ = writeln!(err, "✗ {e}");
                1
            }
        };
    }
    let _ = writeln!(out, "{}", arranque_texto(&medido, &entorno.paleta));
    0
}

/// Preferencias activas de la base, o el fallo al leerlas (que no aborta: se informa). Una base
/// que no existe es «sin preferencias» y NO se crea (`openDatabase` de Node la creaba vacía).
fn preferencias(a: &Argumentos, entorno: &Entorno<'_>) -> (Vec<Preferencia>, Option<String>) {
    let ruta = match a.db.clone().map_or_else(|| (entorno.ruta_bd)(), Ok) {
        Ok(r) => r,
        Err(m) => return (Vec::new(), Some(m)),
    };
    if !ruta.is_file() {
        return (Vec::new(), None);
    }
    let leidas = abrir(&ruta, ModoAlmacen::SoloLectura, entorno.config)
        .and_then(|(mut almacen, _)| almacen.leer(|l| listar_por_tipo(l, "preference")));
    match leidas {
        Ok(f) => (
            f.into_iter()
                .map(|m| Preferencia {
                    id: m.id,
                    trigger: m.trigger,
                    leccion: m.lesson,
                })
                .collect(),
            None,
        ),
        Err(e) => (Vec::new(), Some(e.to_string())),
    }
}

/// Punto de entrada del ejecutable: cablea el entorno real y devuelve el código de salida.
pub fn ejecutar_proceso(args: &[String]) -> i32 {
    // Causa raíz: sin el `.env` de la instalación, una base fijada solo ahí no se veía (ver
    // `config_de_consola`).
    let config = config_de_consola(
        Config::desde_proceso(),
        Instalacion::detectar().as_ref(),
        &mut std::io::stderr(),
    );
    let raiz = || {
        Rutas::detectar()
            .map(|r| r.raiz().to_path_buf())
            .map_err(|e| e.to_string())
    };
    let ruta_bd = || Rutas::base_de_la_instalacion(&config).map_err(|e| e.to_string());
    let entorno = Entorno {
        hogar: PathBuf::from(directorio_personal(&config).unwrap_or_default()),
        cwd: std::env::current_dir()
            .map(|d| d.display().to_string())
            .unwrap_or_default(),
        zona: ZonaHoraria::Sistema,
        paleta: Paleta::del_proceso(&config),
        raiz: &raiz,
        ruta_bd: &ruta_bd,
        config: &config,
    };
    ejecutar_con(
        args,
        &entorno,
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    )
}
