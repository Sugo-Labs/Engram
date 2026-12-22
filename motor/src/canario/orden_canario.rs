//! `engram canario`: valida el crowding sobre el registro real del hook (porte de `main` de
//! `bin/analyze-hook-log.js`). Flujo: leer el registro, separar las sondas de los turnos del hook,
//! filtrar por fecha, agregar, cruzar con el corpus (solo lectura) y pintar texto o JSON.
//!
//! El corpus solo se abre si algún agregado cita ids: sin ellos no hay nada que cruzar y la orden
//! funciona con la base ausente (igual que Node, que solo abría la base al tener ids).
//!
//! Códigos de salida: 0 hecho, 1 registro desactivado/ausente o sin turnos, 2 error de uso,
//! 3 la base necesaria no existe.

use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;

use super::bucle::{agregar_celdas, recalls_manuales, unir_tuplas};
use super::compactaciones::analizar as analizar_compactaciones;
use super::concentracion::{analizar as analizar_concentracion, clasificar_motor, Calibracion};
use super::grafo::{bandas, bandas_del_backend, canales, coocurrencia, cruzar_utilidad, Cubo};
use super::informe::{error_json, sonda_suelta, FilaDominante, Grafo, Informe};
use super::numeros::conteo;
use super::profundidad::analizar as analizar_profundidad;
use super::registro::{es_turno_del_hook, filtrar, leer_archivo, ms_de_ts};
use super::{abrir_base, Entorno, OPCION_LOG};
use crate::almacen::telemetria::{por_ids, TelemetriaMemoria};
use crate::almacen::ModoAlmacen;
use crate::argumentos::{Gramatica, Opcion};
use crate::compat_js::{analizar_entero_js, ms_desde_iso};
use crate::json::{escribir, escribir_sangrado, Valor};
use crate::recall::anclajes::{backend_activo, umbrales_del_backend};

/// Declaración de la orden: de aquí salen la lectura de argumentos y la ayuda.
pub static GRAMATICA: Gramatica = Gramatica::nueva(
    "canario",
    "mide el crowding sobre el registro real del hook",
)
.con_detalle(
    "Valida el crowding sobre el registro JSONL del hook y lo cruza con el corpus (solo lectura).",
)
.con_opciones(&[
    OPCION_LOG,
    Opcion::DB,
    Opcion::valor("top", "N", "Ids dominantes a mostrar. Por defecto 20."),
    Opcion::valor("desde", "ISO", "Solo turnos con ts >= esta fecha ISO."),
    Opcion::JSON,
    Opcion::bandera(
        "grafo",
        "Añade el grafo de co-ocurrencia (PMI) + tasa-útil por canal (Fase C).",
    ),
    Opcion::valor(
        "min-par",
        "N",
        "Co-ocurrencia mínima para el ranking PMI. Por defecto 3.",
    ),
]);

/// `parseInt(texto, 10)` con el mínimo de `Math.max(minimo, …)`: `NaN` si no es número (como en
/// Node, donde `Math.max(1, NaN)` es `NaN`); `defecto` si la opción falta o va vacía.
fn entero_con_minimo(valor: Option<&str>, minimo: f64, defecto: f64) -> f64 {
    match valor.filter(|v| !v.is_empty()) {
        None => defecto,
        Some(t) => {
            let n = analizar_entero_js(t);
            if n.is_nan() {
                n
            } else {
                n.max(minimo)
            }
        }
    }
}

/// Cuántos elementos deja `slice(0, n)`: `NaN` es 0 y lo que excede se recorta.
fn recorte(n: f64, largo: usize) -> usize {
    if n.is_nan() {
        0
    } else {
        (n.max(0.0) as usize).min(largo)
    }
}

/// Un aviso en texto (stderr) o JSON (stdout), y el código de salida 1.
fn aviso(
    json: bool,
    p: &crate::colores::Paleta,
    mensaje: &str,
    extra: &[(&str, Valor)],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    if json {
        let _ = writeln!(
            out,
            "{}",
            escribir(&error_json(mensaje, extra)).unwrap_or_default()
        );
    } else {
        let _ = writeln!(err, "{}{mensaje}{}", p.yellow, p.reset);
    }
    1
}

/// Ejecuta la orden con `args` (lo que sigue a `canario`).
pub fn ejecutar(
    args: &[String],
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let p = &entorno.paleta;
    let a = match GRAMATICA.leer(args, out, err) {
        Ok(a) => a,
        Err(codigo) => return codigo,
    };
    let json = a.hay("json");
    let top = entero_con_minimo(a.valor("top"), 1.0, 20.0);
    let ruta = match a.valor("log").filter(|v| !v.is_empty()) {
        Some(r) => Some(PathBuf::from(r)),
        None => match (entorno.ruta_registro)() {
            Ok(r) => r,
            Err(m) => {
                let _ = writeln!(err, "{}✗{} {m}", p.red, p.reset);
                return 1;
            }
        },
    };
    let Some(ruta) = ruta else {
        let m = "Canary desactivado (ENGRAM_HOOK_LOG=off). Pásalo con --log <ruta> si quieres analizar otro log.";
        return aviso(json, p, m, &[], out, err);
    };
    let nombre = ruta.display().to_string();
    if !ruta.exists() {
        let m = format!(
            "El log \"{nombre}\" aún no existe. El hook lo creará en el primer turno con actividad."
        );
        return aviso(
            json,
            p,
            &m,
            &[("log", Valor::Texto(nombre)), ("turns", conteo(0))],
            out,
            err,
        );
    }
    let registro = match leer_archivo(&ruta) {
        Ok(r) => r,
        Err(e) => {
            let _ = writeln!(
                err,
                "{}✗{} no se pudo leer el registro: {e}",
                p.red, p.reset
            );
            return 1;
        }
    };
    let sonda = recalls_manuales(&registro.eventos);
    let turnos = filtrar(&registro.eventos, es_turno_del_hook);
    let filtrados: Vec<&Valor> = match a.valor("desde").filter(|v| !v.is_empty()) {
        None => turnos,
        Some(d) => {
            let Some(desde) = ms_desde_iso(d) else {
                let _ = writeln!(
                    err,
                    "{}--desde no es una fecha ISO válida:{} {d}",
                    p.red, p.reset
                );
                return 2;
            };
            // `Date.parse(ev.ts) >= desde`: un `ts` ilegible da NaN y no pasa el filtro.
            turnos
                .into_iter()
                .filter(|e| ms_de_ts(e) >= desde as f64)
                .collect()
        }
    };
    if filtrados.is_empty() {
        let m = "No hay turnos en el log (tras el filtro). Deja que el hook acumule prompts reales y vuelve a ejecutar.";
        // Con sonda presente los recalls manuales SÍ se reportan aunque el hook aún no tenga
        // turnos (las primeras semanas el agente recuerda antes de que arranque el canario).
        if sonda.total > 0 {
            if json {
                let mut o = crate::json::Objeto::new();
                o.insertar("log", Valor::Texto(nombre));
                o.insertar("turns", conteo(0));
                o.insertar("skipped", conteo(registro.omitidas));
                o.insertar("manual_recall_probe", sonda.a_json());
                let _ = writeln!(out, "{}", escribir(&Valor::Objeto(o)).unwrap_or_default());
            } else {
                let _ = writeln!(err, "{}{m}{}", p.yellow, p.reset);
                let _ = write!(out, "{}", sonda_suelta(p, &sonda));
            }
            return 0;
        }
        return aviso(
            json,
            p,
            m,
            &[
                ("log", Valor::Texto(nombre)),
                ("turns", conteo(0)),
                ("skipped", conteo(registro.omitidas)),
            ],
            out,
            err,
        );
    }

    let cal = Calibracion::desde_config(entorno.config);
    let analisis = analizar_concentracion(&filtrados, &cal);
    let min_par = entero_con_minimo(a.valor("min-par"), 2.0, 3.0);
    let cooc = coocurrencia(&filtrados, min_par, recorte(top, usize::MAX));
    let cn = canales(&filtrados);
    let backend = backend_activo(entorno.config);
    let umbrales = (entorno.dir_datos)().and_then(|d| umbrales_del_backend(&backend, &d));
    let bandas_def = bandas_del_backend(umbrales.as_ref());
    let bd = bandas(&filtrados, &bandas_def, &backend);
    let profundidad = analizar_profundidad(&filtrados);
    let compactaciones = analizar_compactaciones(&filtrados);

    let n_top = recorte(top, analisis.por_id.len());
    let con_grafo = a.hay("grafo") && !json;
    // Todos los ids que hay que cruzar con el corpus, de una vez: una sola lectura coherente.
    let mut ids: Vec<f64> = analisis.por_id[..n_top].iter().map(|s| s.id).collect();
    for (_, c) in cn.cubos.iter().chain(bd.cubos.iter()) {
        ids.extend_from_slice(&c.ids);
    }
    ids.extend_from_slice(&profundidad.ids_disparados);
    if con_grafo {
        ids.extend(cooc.por_pmi.iter().flat_map(|q| [q.a, q.b]));
    }
    let filas: HashMap<i64, TelemetriaMemoria> = if ids.is_empty() {
        HashMap::new()
    } else {
        let mut almacen = match abrir_base(a.valor("db"), ModoAlmacen::SoloLectura, entorno, err) {
            Ok(al) => al,
            Err(c) => return c,
        };
        match almacen.leer_coherente(|l| por_ids(l, &ids)) {
            Ok(f) => f,
            Err(e) => {
                let _ = writeln!(err, "{}✗ cruce con la base falló:{} {e}", p.red, p.reset);
                return 1;
            }
        }
    };
    let cruzar = |cubos: &[(String, Cubo)]| -> Vec<(String, _)> {
        cubos
            .iter()
            .map(|(k, c)| (k.clone(), cruzar_utilidad(c, &filas)))
            .collect()
    };
    let dominantes: Vec<FilaDominante> = analisis.por_id[..n_top]
        .iter()
        .map(|s| {
            let fila = filas.get(&(s.id as i64)).cloned();
            let motor = clasificar_motor(s, fila.as_ref().map(|f| f.importance), &cal);
            FilaDominante {
                stat: s.clone(),
                fila,
                motor,
            }
        })
        .collect();
    let profundidad_util = cruzar_utilidad(
        &Cubo {
            inyecciones: profundidad.disparos,
            ids: profundidad.ids_disparados.clone(),
        },
        &filas,
    );
    let union = unir_tuplas(&registro.eventos);
    let (celdas, totales) = agregar_celdas(&union.tuplas);
    let informe = Informe {
        ruta_registro: nombre,
        omitidas: registro.omitidas,
        top,
        dominantes,
        profundidad,
        profundidad_util,
        compactaciones,
        grafo: Grafo {
            canales_util: cruzar(&cn.cubos),
            bandas_util: cruzar(&bd.cubos),
            bandas_def,
            triggers: if con_grafo { filas } else { HashMap::new() },
            cooc,
            canales: cn,
            bandas: bd,
        },
        sonda,
        bucle: (
            celdas,
            totales,
            union.marcas_totales,
            union.marcas_sin_atribuir,
        ),
        cal,
        analisis,
    };
    if json {
        let _ = writeln!(
            out,
            "{}",
            escribir_sangrado(&informe.a_json()).unwrap_or_default()
        );
        return 0;
    }
    let _ = write!(out, "{}", informe.a_texto(p, entorno.zona, a.hay("grafo")));
    0
}
