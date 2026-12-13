//! `engram demanda`: sonda de demanda de captura, cerrojo 1 del triple gate de P2.3 (porte de
//! `bin/demand-probe.js`). Mide en los transcripts qué fracción de turnos tuvo un momento de
//! lección SIN un `remember` cercano: por debajo del 5 % P2.3 no entra, desde el 15 % el cerrojo
//! se abre y en medio es zona gris. Adaptador fino: la lógica es de `hooks::demanda`.
//!
//! Ventana por días (`--dias`, 30 por defecto) sobre la hora de modificación de cada transcript;
//! `--proyecto` limita a la carpeta del directorio actual y las rutas posicionales fijan los
//! transcripts concretos. Lo leído de disco es entrada no fiable: un fichero ilegible se salta.
//!
//! Códigos de salida: 0 hecho, 1 sin transcripts (o ruta explícita ilegible), 2 error de uso.

use crate::lectura_acotada::leer_texto_laxo;
use std::io::Write;
use std::path::{Path, PathBuf};

use super::Entorno;
use crate::argumentos::{Gramatica, Leidos, Opcion};
use crate::compat_js::analizar_entero_js;
use crate::hooks::demanda::{
    agregar, analizar_demanda, informe, veredicto_json, Agregado, AnalisisDemanda, Momento,
    MuestraPerdida,
};
use crate::json::{escribir_sangrado, numero_a_texto, Objeto, Valor};
use crate::transcripts::{
    carpeta_por_slug, carpetas_de_workspace, raiz_de_proyectos, transcripts_en, Transcript,
    TOPE_TRANSCRIPT,
};

const MS_POR_DIA: f64 = 86_400_000.0;

/// Declaración de la orden: de aquí salen la lectura de argumentos y la ayuda.
pub static GRAMATICA: Gramatica = Gramatica::nueva(
    "demanda",
    "sonda de demanda de captura (P2.3, cerrojo 1), cero-LLM",
)
.con_opciones(&[
    Opcion::valor("dias", "N", "Ventana de sesiones en días (por defecto 30)."),
    Opcion::valor(
        "muestras",
        "N",
        "Momentos perdidos que se enseñan (por defecto 8).",
    ),
    Opcion::bandera("proyecto", "Solo el proyecto del directorio actual."),
    Opcion::JSON,
])
.con_posicionales(
    "transcript.jsonl",
    0,
    None,
    "Transcripts concretos a analizar.",
);

/// Lo que pide la línea de órdenes. Un valor de `--dias`/`--muestras` ilegible o cero cae al
/// defecto, como el `parseInt(...) || defecto` de Node.
struct Pedido {
    dias: f64,
    muestras: f64,
    proyecto: bool,
    json: bool,
    rutas: Vec<PathBuf>,
}

fn pedido(l: &Leidos) -> Pedido {
    let entero = |valor: Option<&str>, defecto: f64| {
        let n = valor.map_or(f64::NAN, analizar_entero_js);
        if n.is_nan() || n == 0.0 {
            defecto
        } else {
            n
        }
    };
    Pedido {
        dias: entero(l.valor("dias"), 30.0).max(1.0),
        muestras: entero(l.valor("muestras"), 8.0).max(0.0),
        proyecto: l.hay("proyecto"),
        json: l.hay("json"),
        rutas: l.posicionales().iter().map(PathBuf::from).collect(),
    }
}

/// Un workspace con sus transcripts.
struct Grupo {
    nombre: String,
    ficheros: Vec<Transcript>,
}

fn nombre_de(ruta: &Path) -> String {
    ruta.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Localiza los grupos de transcripts según el pedido. `Err` es el mensaje ya redactado.
fn localizar(p: &Pedido, entorno: &Entorno<'_>, desde_ms: f64) -> Result<Vec<Grupo>, String> {
    if !p.rutas.is_empty() {
        let mut ficheros = Vec::new();
        for ruta in &p.rutas {
            let meta = std::fs::metadata(ruta).map_err(|e| format!("{}: {e}", ruta.display()))?;
            let mtime_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0.0, |d| d.as_secs_f64() * 1000.0);
            ficheros.push(Transcript {
                ruta: ruta.clone(),
                mtime_ms,
            });
        }
        return Ok(vec![Grupo {
            nombre: "(explícito)".to_owned(),
            ficheros,
        }]);
    }
    let raiz = raiz_de_proyectos(&entorno.hogar);
    if p.proyecto {
        let Some(dir) = carpeta_por_slug(&raiz, &entorno.cwd) else {
            return Err(format!(
                "No hay carpeta de transcripts para este proyecto bajo {}.",
                raiz.display()
            ));
        };
        let ficheros = transcripts_en(&dir, desde_ms).map_err(|e| e.to_string())?;
        return Ok(vec![Grupo {
            nombre: nombre_de(&dir),
            ficheros,
        }]);
    }
    let mut grupos = Vec::new();
    for dir in carpetas_de_workspace(&raiz).map_err(|e| e.to_string())? {
        let ficheros = transcripts_en(&dir, desde_ms).map_err(|e| e.to_string())?;
        if !ficheros.is_empty() {
            grupos.push(Grupo {
                nombre: nombre_de(&dir),
                ficheros,
            });
        }
    }
    Ok(grupos)
}

/// Ejecuta la orden con `args` (lo que sigue a `demanda`).
pub fn ejecutar(
    args: &[String],
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let p = match GRAMATICA.leer(args, out, err) {
        Ok(l) => pedido(&l),
        Err(codigo) => return codigo,
    };
    let desde_ms = (entorno.reloj)() as f64 - p.dias * MS_POR_DIA;
    let grupos = match localizar(&p, entorno, desde_ms) {
        Ok(g) => g,
        Err(m) => {
            let _ = writeln!(err, "{m}");
            return 1;
        }
    };
    if grupos.iter().all(|g| g.ficheros.is_empty()) {
        let _ = writeln!(
            err,
            "Sin transcripts .jsonl en la ventana de {} días.",
            numero_a_texto(p.dias)
        );
        return 1;
    }

    let mut por_workspace: Vec<(String, Agregado)> = Vec::new();
    let mut perdidos: Vec<(String, String, Momento)> = Vec::new();
    let mut todas: Vec<AnalisisDemanda> = Vec::new();
    for g in &grupos {
        let inicio = todas.len();
        for f in &g.ficheros {
            // Un fichero ilegible (a medio escribir) se salta.
            let Ok(texto) = leer_texto_laxo(&f.ruta, TOPE_TRANSCRIPT) else {
                continue;
            };
            let analisis = analizar_demanda(&texto);
            let sesion = nombre_de(&f.ruta).trim_end_matches(".jsonl").to_owned();
            for m in analisis.momentos.iter().filter(|m| !m.capturado) {
                perdidos.push((g.nombre.clone(), sesion.clone(), m.clone()));
            }
            todas.push(analisis);
        }
        if todas.len() > inicio {
            por_workspace.push((g.nombre.clone(), agregar(&todas[inicio..])));
        }
    }
    let total = agregar(&todas);
    // Muestra dispersa (no solo los más recientes): paso fijo sobre el total.
    let paso = ((perdidos.len() as f64 / p.muestras.max(1.0)).floor() as usize).max(1);
    let muestra: Vec<MuestraPerdida<'_>> = perdidos
        .iter()
        .enumerate()
        .filter(|(i, _)| i % paso == 0)
        .take(p.muestras as usize)
        .map(|(_, (w, s, m))| MuestraPerdida {
            workspace: w,
            sesion: s,
            momento: m,
        })
        .collect();

    if p.json {
        let mut o = Objeto::new();
        o.insertar("days", Valor::Numero(p.dias));
        o.insertar(
            "perWorkspace",
            Valor::Lista(
                por_workspace
                    .iter()
                    .map(|(w, a)| a.a_json(Some(("workspace", w))))
                    .collect(),
            ),
        );
        o.insertar("total", total.a_json(None));
        o.insertar("verdict", veredicto_json(total.tasa_perdida));
        let _ = writeln!(
            out,
            "{}",
            escribir_sangrado(&Valor::Objeto(o)).unwrap_or_default()
        );
    } else {
        let _ = writeln!(out, "{}", informe(&por_workspace, &total, &muestra));
        let _ = writeln!(
            out,
            "\n  Ventana: {} días · {} sesiones analizadas.",
            numero_a_texto(p.dias),
            total.sesiones
        );
    }
    0
}
