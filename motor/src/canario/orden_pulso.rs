//! `engram pulso`: el pulso diario del bucle autoevaluable (porte de `bin/pulse.js`). Una pasada
//! barata y sin LLM que (1) re-juega el registro del canario para acreditar las victorias del
//! experimento activo del juez continuo y aplica la regla de decisión, (2) mide los KPI del día
//! (lección perdida, turnos, marcas, memorias nuevas) y (3) escribe UNA línea por día en el diario
//! (idempotente: la de hoy se reemplaza) y la imprime legible.
//!
//! El replay es la fuente de verdad de las victorias (el registro es de solo añadir): correr el
//! pulso N veces no infla nada. También gestiona los experimentos (`--crear-aa`, `--crear`,
//! `--abortar`) y ofrece `--dry-run`, la lectura pura de «qué veredicto daría la regla HOY»,
//! con la MISMA función de decisión que corre en producción (una segunda copia de la regla podría
//! divergir del pulso real).
//!
//! La exportación de telemetría federada que Node hacía aquí está retirada: no hay campo
//! `telemetry` ni línea «Telemetría:».
//!
//! Códigos de salida: 0 hecho, 1 falló una lectura o escritura, 2 error de uso, 3 la base no existe.

use std::io::Write;
use std::path::PathBuf;

use super::bucle::detectar_cadenas;
use super::registro::ms_de_ts;
use super::{abrir_base, Entorno, OPCION_LOG};
use crate::almacen::estadisticas::utilidad_por_origen;
use crate::almacen::experimentos::{
    abortar, crear, por_id, sellar_resultado, todos, Experimento, NuevoExperimento, Resultado,
};
use crate::almacen::telemetria::nuevas_desde;
use crate::almacen::ModoAlmacen;
use crate::argumentos::{Gramatica, Leidos, Opcion};
use crate::compat_js::{a_fijo_js, analizar_flotante_js, es_verdadero_js, fecha_hora_local};
use crate::hooks::canario::{CAMPO_FUENTE, FUENTE_MARCA_UTIL, FUENTE_RECALL_MANUAL};
use crate::hooks::demanda::{agregar, analizar_demanda};
use crate::json::{escribir, escribir_sangrado, leer, numero_a_texto, Objeto, Valor};
use crate::lectura_acotada::{leer_texto_laxo, TOPE_CONFIGURACION};
use crate::recall::juez::{
    contar_victorias, decidir_experimento, Experimento as ExperimentoJuez, ParametrosDelJuez,
    TipoDeExperimento,
};
use crate::transcripts::{
    carpetas_de_workspace, raiz_de_proyectos, transcripts_en, TOPE_TRANSCRIPT,
};

const MS_POR_DIA: i64 = 86_400_000;

/// Declaración de la orden: de aquí salen la lectura de argumentos y la ayuda. Sin opciones evalúa,
/// mide y escribe el diario; `--dry-run` es la lectura pura.
pub static GRAMATICA: Gramatica = Gramatica::nueva(
    "pulso",
    "pulso diario del bucle autoevaluable (A0 del roadmap frontera)",
)
.con_detalle("Sin opciones evalúa, mide los KPI y escribe el diario del día.")
.con_opciones(&[
    Opcion::valor_opcional(
        "crear-aa",
        "nombre",
        "Crea el test A/A (validación del juez).",
    ),
    Opcion::valor(
        "crear",
        "nombre",
        "Crea un A/B real (A = statu quo); pide --brazo-b.",
    ),
    Opcion::valor(
        "brazo-b",
        "json",
        "Brazo B del experimento que crea --crear.",
    ),
    Opcion::valor("abortar", "nombre", "Aborta el experimento en marcha."),
    Opcion::DRY_RUN.ocultos(&["simulacro"]),
    Opcion::JSON,
    Opcion::bandera("sin-diario", "No escribe el diario."),
    Opcion::DB,
    OPCION_LOG,
]);

/// Lo que pide la línea de órdenes.
#[derive(Default)]
struct Pedido {
    crear_aa: Option<Option<String>>,
    crear: Option<String>,
    brazo_b: Option<String>,
    abortar: Option<String>,
    simulacro: bool,
    json: bool,
    sin_diario: bool,
    db: Option<String>,
    log: Option<String>,
}

fn pedido(l: &Leidos) -> Pedido {
    let texto = |o: &str| l.valor(o).map(str::to_owned);
    Pedido {
        crear_aa: l.hay("crear-aa").then(|| texto("crear-aa")),
        crear: texto("crear"),
        brazo_b: texto("brazo-b"),
        abortar: texto("abortar"),
        simulacro: l.hay("dry-run"),
        json: l.hay("json"),
        sin_diario: l.hay("sin-diario"),
        db: texto("db"),
        log: texto("log"),
    }
}

/// Eventos del registro de hoy (el canario por defecto o `--log`); ausente o desactivado es
/// «sin eventos», como en Node.
fn eventos_del_registro(p: &Pedido, entorno: &Entorno<'_>) -> Result<Vec<Valor>, String> {
    let ruta: Option<PathBuf> = match p.log.as_deref().filter(|v| !v.is_empty()) {
        Some(r) => Some(PathBuf::from(r)),
        None => (entorno.ruta_registro)()?,
    };
    match ruta.filter(|r| r.exists()) {
        None => Ok(Vec::new()),
        Some(r) => super::registro::leer_archivo(&r)
            .map(|reg| reg.eventos)
            .map_err(|e| e.to_string()),
    }
}

fn tipo_de(kind: &str) -> TipoDeExperimento {
    if kind == "aa" {
        TipoDeExperimento::Aa
    } else {
        TipoDeExperimento::Ab
    }
}

/// Victorias re-jugadas del experimento y la decisión de la regla sobre ellas.
fn evaluar(eventos: &[Valor], e: &Experimento) -> (f64, f64, u64, crate::recall::juez::Decision) {
    let v = contar_victorias(
        eventos,
        &ExperimentoJuez {
            id: e.id as f64,
            creado_en: e.created_at as f64,
        },
    );
    let d = decidir_experimento(
        v.a,
        v.b,
        &ParametrosDelJuez {
            p_min: e.p_min,
            n_min: e.n_min,
            n_max: e.n_max,
            tipo: tipo_de(&e.kind),
        },
    );
    (v.a as f64, v.b as f64, v.consultas, d)
}

/// KPI de lección perdida sobre los transcripts tocados desde `desde_ms`. Aproximación declarada:
/// una sesión que cruza la medianoche cuenta entera.
fn demanda_de_hoy(
    entorno: &Entorno<'_>,
    desde_ms: f64,
) -> Result<(Option<f64>, usize, usize, usize), String> {
    let mut sesiones = Vec::new();
    for dir in
        carpetas_de_workspace(&raiz_de_proyectos(&entorno.hogar)).map_err(|e| e.to_string())?
    {
        for f in transcripts_en(&dir, desde_ms).map_err(|e| e.to_string())? {
            // Un transcript a medio escribir se salta.
            if let Ok(texto) = leer_texto_laxo(&f.ruta, TOPE_TRANSCRIPT) {
                sesiones.push(analizar_demanda(&texto));
            }
        }
    }
    let agg = agregar(&sesiones);
    let pct =
        (agg.turnos > 0).then(|| analizar_flotante_js(&a_fijo_js(agg.tasa_perdida * 100.0, 1)));
    Ok((pct, agg.sesiones, agg.turnos, agg.perdidos))
}

/// Conteos del día sobre el registro: turnos del hook (sin `source`), recalls manuales y marcas.
fn conteos_de_hoy(eventos: &[Valor], desde_ms: f64) -> (usize, usize, usize) {
    let (mut hook, mut manuales, mut marcas) = (0, 0, 0);
    for ev in eventos {
        let ts = ms_de_ts(ev);
        if !ts.is_finite() || ts < desde_ms {
            continue;
        }
        let fuente = ev.campo(CAMPO_FUENTE);
        match fuente.and_then(Valor::como_texto) {
            Some(FUENTE_RECALL_MANUAL) => manuales += 1,
            Some(FUENTE_MARCA_UTIL) => {
                marcas += ev
                    .campo("marks")
                    .and_then(Valor::como_lista)
                    .map_or(0, <[Valor]>::len);
            }
            _ if !fuente.is_some_and(es_verdadero_js) => hook += 1,
            _ => {}
        }
    }
    (hook, manuales, marcas)
}

/// Medianoche local de `ahora` (en ms UTC) y su fecha `YYYY-MM-DD`. El desfase se corrige una vez
/// con el de la propia medianoche: un cambio de hora ese mismo día movería la estimación.
fn medianoche_local(ahora: i64, entorno: &Entorno<'_>) -> Option<(i64, String)> {
    let local = ahora + entorno.zona.desfase_ms(ahora);
    let inicio_local = local.div_euclid(MS_POR_DIA) * MS_POR_DIA;
    let estimada = inicio_local - entorno.zona.desfase_ms(ahora);
    let medianoche = inicio_local - entorno.zona.desfase_ms(estimada);
    let fecha = fecha_hora_local(medianoche, entorno.zona)?;
    Some((medianoche, fecha.chars().take(fecha.find(' ')?).collect()))
}

/// Añade (o reemplaza) la línea de HOY en el diario: una línea, un día. Las líneas ilegibles se
/// descartan (el diario es de mejor esfuerzo) y las demás se conservan tal cual.
fn escribir_diario(ruta: &std::path::Path, hoy: &str, linea: &str) -> std::io::Result<()> {
    let mut lineas: Vec<String> = Vec::new();
    if ruta.exists() {
        let texto = leer_texto_laxo(ruta, TOPE_CONFIGURACION)?;
        for l in texto.split('\n').filter(|l| !l.is_empty()) {
            let Ok(v) = leer(l) else { continue };
            if v.es_nulo() {
                continue;
            }
            if v.campo("date").and_then(Valor::como_texto) != Some(hoy) {
                lineas.push(l.to_owned());
            }
        }
    }
    lineas.push(linea.to_owned());
    // Atómica: se reescribe el histórico ENTERO, y un corte a mitad de `fs::write` lo dejaría
    // truncado (se perderían todos los días anteriores, no solo el de hoy).
    crate::escritura_atomica::escribir(ruta, (lineas.join("\n") + "\n").as_bytes())
}

fn num(n: f64) -> String {
    numero_a_texto(n)
}

/// Ejecuta la orden con `args` (lo que sigue a `pulso`).
pub fn ejecutar(
    args: &[String],
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let pal = &entorno.paleta;
    let p = match GRAMATICA.leer(args, out, err) {
        Ok(l) => pedido(&l),
        Err(codigo) => return codigo,
    };
    if let Some(nombre) = &p.crear_aa {
        let nombre = nombre
            .clone()
            .unwrap_or_else(|| "aa-validacion-juez".to_owned());
        let alta = Alta {
            nombre: &nombre,
            brazo_b: Valor::Objeto(Objeto::new()),
            tipo: "aa",
            brazo_bruto: None,
        };
        return crear_experimento(&p, entorno, &alta, out, err);
    }
    if let Some(nombre) = &p.crear {
        let Some(bruto) = p
            .brazo_b
            .as_deref()
            .filter(|b| !b.is_empty())
            .filter(|_| !nombre.is_empty())
        else {
            let _ = writeln!(
                err,
                "Uso: --crear <nombre> --brazo-b '<json de sobrescrituras>'"
            );
            return 2;
        };
        let brazo = match leer(bruto) {
            Ok(b) => b,
            Err(e) => {
                let _ = writeln!(err, "{}✗{} --brazo-b no es JSON: {e}", pal.red, pal.reset);
                return 1;
            }
        };
        let alta = Alta {
            nombre,
            brazo_b: brazo,
            tipo: "ab",
            brazo_bruto: Some(bruto),
        };
        return crear_experimento(&p, entorno, &alta, out, err);
    }
    let modo = if p.simulacro {
        ModoAlmacen::SoloLectura
    } else {
        ModoAlmacen::Mantenimiento
    };
    let mut almacen = match abrir_base(p.db.as_deref(), modo, entorno, err) {
        Ok(a) => a,
        Err(c) => return c,
    };
    if let Some(nombre) = &p.abortar {
        return match almacen.escribir(|t| abortar(t, nombre)) {
            Ok(hubo) => {
                let _ = if hubo {
                    writeln!(out, "🛑 Experimento «{nombre}» abortado.")
                } else {
                    writeln!(out, "No hay experimento running llamado «{nombre}».")
                };
                0
            }
            Err(e) => fallo(err, "no se pudo abortar", &e.to_string()),
        };
    }
    let eventos = match eventos_del_registro(&p, entorno) {
        Ok(e) => e,
        Err(m) => return fallo(err, "no se pudo leer el registro", &m),
    };
    let filas = match almacen.leer(todos) {
        Ok(f) => f,
        Err(e) => return fallo(err, "lectura de la base falló", &e.to_string()),
    };
    if p.simulacro {
        simulacro(&filas, &eventos, &entorno.orden("pulso"), out);
        return 0;
    }
    evaluar_y_medir(&p, entorno, &mut almacen, &filas, &eventos, out, err)
}

fn fallo(err: &mut dyn Write, que: &str, detalle: &str) -> i32 {
    let _ = writeln!(err, "✗ {que}: {detalle}");
    1
}

/// Un experimento por crear: el brazo B ya parseado y, en un A/B, el texto con que se escribió.
struct Alta<'a> {
    nombre: &'a str,
    brazo_b: Valor,
    tipo: &'a str,
    brazo_bruto: Option<&'a str>,
}

fn crear_experimento(
    p: &Pedido,
    entorno: &Entorno<'_>,
    alta: &Alta<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let Alta {
        nombre,
        brazo_b,
        tipo,
        brazo_bruto,
    } = alta;
    let mut almacen = match abrir_base(p.db.as_deref(), ModoAlmacen::Mantenimiento, entorno, err) {
        Ok(a) => a,
        Err(c) => return c,
    };
    let vacio = Valor::Objeto(Objeto::new());
    let creado = almacen.escribir(|t| {
        crear(
            t,
            &NuevoExperimento {
                name: nombre,
                arm_a: Some(&vacio),
                arm_b: Some(brazo_b),
                kind: Some(tipo),
                ..NuevoExperimento::default()
            },
        )
    });
    let creado = match creado {
        Ok(c) => c,
        Err(e) => return fallo(err, "no se pudo crear el experimento", &e.to_string()),
    };
    if let Some(bruto) = *brazo_bruto {
        let _ = writeln!(
            out,
            "✅ Experimento creado: #{} «{}» (A = statu quo, B = {bruto}).",
            creado.id, creado.name
        );
    } else {
        let n_min = almacen
            .leer(|l| por_id(l, creado.id))
            .ok()
            .flatten()
            .map_or(f64::NAN, |e| e.n_min);
        let _ = writeln!(
            out,
            "✅ Test A/A creado: #{} «{}» (brazos idénticos).",
            creado.id, creado.name
        );
        let _ = writeln!(
            out,
            "   Si el juez declara ganador, el juez está ROTO (aa_fail). Esperado: aguantar sin promover hasta n={} (2×n_min) → aa_ok.",
            num(2.0 * n_min)
        );
    }
    let _ = writeln!(
        out,
        "   ⚠️ Reinicia el cliente para que server y hook vean el experimento."
    );
    0
}

/// `--dry-run`: el veredicto que daría la regla AHORA MISMO, sin escribir nada.
///
/// El rótulo impreso conserva el nombre antiguo: la salida es contrato con la de Node.
fn simulacro(filas: &[Experimento], eventos: &[Valor], pulso: &str, out: &mut dyn Write) {
    let _ = writeln!(out, "── Pulso --simulacro (simulacro, NO escribe nada) ──");
    if filas.is_empty() {
        let _ = writeln!(
            out,
            "  No hay experimentos. Crea el A/A: {pulso} --crear-aa"
        );
    }
    for e in filas {
        if e.status != "running" {
            let _ = writeln!(
                out,
                "  🏁 [{}] {} → ya decidido: {} (A {} · B {})",
                e.kind,
                e.name,
                e.status,
                num(e.wins_a),
                num(e.wins_b)
            );
            continue;
        }
        let (a, b, consultas, d) = evaluar(eventos, e);
        let regla = if e.kind == "aa" {
            format!("sella a n≥{} sin promoción (2×n_min)", num(2.0 * e.n_min))
        } else {
            format!(
                "promueve con n≥{} y P≥{}; se poda a n≥{}",
                num(e.n_min),
                num(e.p_min),
                num(e.n_max)
            )
        };
        // El replay del registro es la FUENTE DE VERDAD de las victorias (solo añade), pero se avisa
        // si la caché de la base discrepa: un registro rotado daría una n menor que el último
        // cómputo, y ver «n=0» sin explicación se leería como un fallo.
        let cache = if a != e.wins_a || b != e.wins_b {
            format!(
                " · ⚠️ caché en BD: A {} · B {} (¿log rotado?)",
                num(e.wins_a),
                num(e.wins_b)
            )
        } else {
            String::new()
        };
        let icono = if d.veredicto.nombre() == "running" {
            "⏳"
        } else {
            "🔎"
        };
        let _ = writeln!(
            out,
            "  {icono} [{}] {} → veredicto que daría: {}",
            e.kind,
            e.name,
            d.veredicto.nombre()
        );
        let _ = writeln!(
            out,
            "      n={} (A {} · B {} · P(B)={}) · {consultas} interleaves servidos · regla: {regla}{cache}",
            d.n, num(a), num(b), a_fijo_js(d.p_b, 4)
        );
    }
    let _ = writeln!(out, "  (para aplicarlo de verdad: {pulso})");
}

/// Una línea del resumen de experimentos (JSON del diario y del pulso).
struct Resumen {
    nombre: String,
    kind: String,
    status: String,
    wins_a: f64,
    wins_b: f64,
    p_b: Option<f64>,
    n: Option<u64>,
    consultas: Option<u64>,
}

impl Resumen {
    fn a_json(&self) -> Valor {
        let mut o = Objeto::new();
        o.insertar("name", Valor::Texto(self.nombre.clone()));
        o.insertar("kind", Valor::Texto(self.kind.clone()));
        o.insertar("status", Valor::Texto(self.status.clone()));
        o.insertar("winsA", Valor::Numero(self.wins_a));
        o.insertar("winsB", Valor::Numero(self.wins_b));
        o.insertar("pB", self.p_b.map_or(Valor::Nulo, Valor::Numero));
        if let Some(n) = self.n {
            o.insertar("n", Valor::Numero(n as f64));
        }
        if let Some(q) = self.consultas {
            o.insertar("queries", Valor::Numero(q as f64));
        }
        Valor::Objeto(o)
    }
}

fn evaluar_y_medir(
    p: &Pedido,
    entorno: &Entorno<'_>,
    almacen: &mut crate::almacen::Almacen,
    filas: &[Experimento],
    eventos: &[Valor],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let ahora = (entorno.reloj)();
    let Some((medianoche, hoy)) = medianoche_local(ahora, entorno) else {
        return fallo(err, "fecha local fuera de rango", "Invalid time value");
    };
    let desde = medianoche as f64;

    // Sellado de los experimentos en marcha (una sola transacción: todo o nada).
    let sellado = almacen.escribir(|t| {
        let mut resumenes = Vec::new();
        for e in filas {
            if e.status != "running" {
                resumenes.push(Resumen {
                    nombre: e.name.clone(),
                    kind: e.kind.clone(),
                    status: e.status.clone(),
                    wins_a: e.wins_a,
                    wins_b: e.wins_b,
                    p_b: e.p_b,
                    n: None,
                    consultas: None,
                });
                continue;
            }
            let (a, b, consultas, d) = evaluar(eventos, e);
            let r = sellar_resultado(
                t,
                e.id,
                &Resultado {
                    wins_a: a,
                    wins_b: b,
                    p_b: d.p_b,
                    veredicto: d.veredicto.nombre(),
                },
            )?;
            resumenes.push(Resumen {
                nombre: e.name.clone(),
                kind: e.kind.clone(),
                status: r.status.to_owned(),
                wins_a: a,
                wins_b: b,
                p_b: Some(analizar_flotante_js(&a_fijo_js(d.p_b, 4))),
                n: Some(d.n),
                consultas: Some(consultas),
            });
        }
        Ok(resumenes)
    });
    let resumenes = match sellado {
        Ok(r) => r,
        Err(e) => return fallo(err, "no se pudo sellar el experimento", &e.to_string()),
    };

    let (perdida, sesiones, turnos, perdidos) = match demanda_de_hoy(entorno, desde) {
        Ok(d) => d,
        Err(m) => return fallo(err, "no se pudieron leer los transcripts", &m),
    };
    let (hook, manuales, marcas) = conteos_de_hoy(eventos, desde);
    // Juez de A4 (multi-hop agéntico): cadenas de recalls encadenados del día y cuántas acabaron en
    // marca útil. Si los puentes y adn-033 funcionan ambas suben; si en ~2 semanas no se mueven,
    // el render solo no basta.
    let cadenas = detectar_cadenas(eventos, desde);
    let leido =
        almacen.leer_coherente(|l| Ok((nuevas_desde(l, medianoche)?, utilidad_por_origen(l)?)));
    let (nuevas, origenes) = match leido {
        Ok(x) => x,
        Err(e) => return fallo(err, "lectura de la base falló", &e.to_string()),
    };

    let mut o = Objeto::new();
    o.insertar("date", Valor::Texto(hoy.clone()));
    o.insertar(
        "lost_lesson_pct",
        perdida.map_or(Valor::Nulo, Valor::Numero),
    );
    o.insertar("demand_sessions", Valor::Numero(sesiones as f64));
    o.insertar("demand_turns", Valor::Numero(turnos as f64));
    o.insertar("hook_turns", Valor::Numero(hook as f64));
    o.insertar("manual_recalls", Valor::Numero(manuales as f64));
    o.insertar("marks", Valor::Numero(marcas as f64));
    o.insertar("recall_chains", Valor::Numero(cadenas.cadenas as f64));
    o.insertar("chains_marked", Valor::Numero(cadenas.marcadas as f64));
    o.insertar("new_memories", Valor::Numero(nuevas.total as f64));
    o.insertar("anchored", Valor::Numero(nuevas.ancladas as f64));
    o.insertar(
        "origin_useful",
        Valor::Lista(origenes.iter().map(|x| x.a_json()).collect()),
    );
    o.insertar(
        "experiments",
        Valor::Lista(resumenes.iter().map(Resumen::a_json).collect()),
    );
    let entrada = Valor::Objeto(o);

    let diario = match (entorno.ruta_diario)() {
        Ok(d) => d,
        Err(m) => return fallo(err, "no se localizó el diario", &m),
    };
    if !p.sin_diario {
        let linea = escribir(&entrada).unwrap_or_default();
        if let Err(e) = escribir_diario(&diario, &hoy, &linea) {
            return fallo(err, "no se pudo escribir el diario", &e.to_string());
        }
    }
    if p.json {
        let _ = writeln!(out, "{}", escribir_sangrado(&entrada).unwrap_or_default());
        return 0;
    }
    let _ = writeln!(out, "── Pulse {hoy} ──");
    let perdida_txt =
        perdida.map_or_else(|| "sin sesiones".to_owned(), |x| format!("{} %", num(x)));
    let _ = writeln!(
        out,
        "  Lección perdida hoy: {perdida_txt} ({perdidos}/{turnos} turnos, {sesiones} sesiones)"
    );
    let _ = writeln!(
        out,
        "  Actividad: {hook} turnos hook · {manuales} recalls manuales · {marcas} marcas · {} memorias nuevas ({} ⚓)",
        nuevas.total, nuevas.ancladas
    );
    let _ = writeln!(
        out,
        "  Multi-hop (A4): {} cadena{} de recalls · {} con marca útil al final{}",
        cadenas.cadenas,
        if cadenas.cadenas == 1 { "" } else { "s" },
        cadenas.marcadas,
        if cadenas.mayor >= 2 {
            format!(" · mayor: {} saltos", cadenas.mayor)
        } else {
            String::new()
        }
    );
    if origenes.len() > 1 {
        let f: Vec<String> = origenes
            .iter()
            .map(|x| format!("{} {}/{}", x.origin, x.marked, x.n))
            .collect();
        let _ = writeln!(
            out,
            "  Tasa-útil por origin (corpus, marcadas/activas): {}",
            f.join(" · ")
        );
    }
    if resumenes.is_empty() {
        let _ = writeln!(
            out,
            "  Experimentos: ninguno. Crea el A/A: {}",
            entorno.orden("pulso --crear-aa")
        );
    }
    for e in &resumenes {
        let icono = match e.status.as_str() {
            "running" => "⏳",
            "judge_broken" => "🚨",
            _ => "🏁",
        };
        let cola = if e.status == "running" {
            format!(
                "n={} (A {} · B {} · P(B)={})",
                num(e.wins_a + e.wins_b),
                num(e.wins_a),
                num(e.wins_b),
                e.p_b.map_or_else(|| "null".to_owned(), num)
            )
        } else {
            format!(
                "decidido: {} (A {} · B {})",
                e.status,
                num(e.wins_a),
                num(e.wins_b)
            )
        };
        let _ = writeln!(out, "  {icono} [{}] {} → {cola}", e.kind, e.nombre);
    }
    if !p.sin_diario {
        let _ = writeln!(out, "  Journal: {}", diario.display());
    }
    0
}
