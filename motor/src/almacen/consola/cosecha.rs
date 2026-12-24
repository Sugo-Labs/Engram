//! `engram almacen cosecha [--aplicar ids] [--descartar ids] [--como-pendiente ids]
//! [--como-handoff ids] [--json] [--db ruta]`: cosecha de memoria mal guardada (porte de
//! `bin/pending-harvest.js`). Sin opciones lista los candidatos con su destino propuesto
//! (→ pendiente · → handoff · retirar) y no toca nada; la FIRMA es del dueño (`--aplicar`).
//!
//! Cáscara fina: la detección, la clasificación y la firma son de `almacen::cosecha`; aquí solo
//! se analizan argumentos, se elige el modo de apertura y se presenta.
//!
//! Códigos de salida (los de Node): 0 sin candidatos (o `--aplicar`/`--descartar` hecho), 1 hay
//! candidatos por firmar, 2 error de uso, 3 error de ejecución (incluida una base ausente).

use crate::saneado::para_terminal;
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;

use super::presentar::linea_json_sangrada;
use super::{abrir_en, resolver_ruta, Entorno};
use crate::almacen::cosecha::{
    aplicar, descartar, detectar, Candidato, Correccion, MotivoRetiro, Propuesta, Resultado,
};
use crate::almacen::ModoAlmacen;
use crate::argumentos::{ids_de_argumentos, Gramatica, Leidos, Opcion};
use crate::compat_js::{cortar_utf16, iso_desde_ms, longitud_utf16};
use crate::error::ErrorAlmacen;
use crate::json::{objeto, Valor};

const MS_POR_DIA: f64 = 86_400_000.0;

/// Filtro de un destino de propuesta.
type EsDestino = fn(&Propuesta) -> bool;

/// Argumentos ya analizados. Las listas son `None` si la opción no vino y `Some(vacía)` si vino
/// sin ningún id (error de uso).
struct Argumentos {
    aplicar: Option<Vec<i64>>,
    descartar: Option<Vec<i64>>,
    como_pendiente: Option<Vec<i64>>,
    como_handoff: Option<Vec<i64>>,
    json: bool,
    db: Option<PathBuf>,
}

/// Declaración de la suborden: de aquí salen la lectura de argumentos y la ayuda.
pub(super) static GRAMATICA: Gramatica = Gramatica::nueva(
    "almacen cosecha",
    "Cosecha de memoria mal guardada: propone pendiente, handoff o retirar; --aplicar firma.",
)
.con_detalle("Sin opciones lista los candidatos por destino (dry-run).")
.con_opciones(&[
    Opcion::lista(
        "aplicar",
        "id",
        "Firma el lote: pendiente / handoff / retirar (ids separados por comas o espacios).",
    ),
    Opcion::lista("descartar", "id", "Descarta (no re-proponer)."),
    Opcion::lista(
        "como-pendiente",
        "id",
        "Fuerza destino pendiente (corrige la heurística).",
    ),
    Opcion::lista(
        "como-handoff",
        "id",
        "Fuerza destino handoff (corrige la heurística).",
    ),
])
.con_pie(
    "Códigos de salida:
  0  OK, sin candidatos (o --aplicar/--descartar aplicado)
  1  OK, candidatos detectados (revisar)
  2  Error de argumentos
  3  Error de ejecución",
);

/// Ids de una opción de ids («1,2,3» o «1 2 3») por la lectura estricta común. `Ok(None)` si la
/// opción no vino; `Some(vacía)` si vino sin ningún id (error de uso); `Err` si algún trozo no es
/// un entero positivo exacto.
fn leer_ids(l: &Leidos, opcion: &str) -> Result<Option<Vec<i64>>, String> {
    if !l.hay(opcion) {
        return Ok(None);
    }
    ids_de_argumentos(l.valores(opcion))
        .map(Some)
        .map_err(|e| format!("--{opcion}: {e}"))
}

/// Lo leído, con las listas de ids ya interpretadas; `Err` es el motivo de uso.
fn argumentos(l: &Leidos) -> Result<Argumentos, String> {
    let a = Argumentos {
        aplicar: leer_ids(l, "aplicar")?,
        descartar: leer_ids(l, "descartar")?,
        como_pendiente: leer_ids(l, "como-pendiente")?,
        como_handoff: leer_ids(l, "como-handoff")?,
        json: l.hay("json"),
        db: l.valor("db").map(PathBuf::from),
    };
    for (lista, nombre) in [
        (&a.aplicar, "--aplicar"),
        (&a.descartar, "--descartar"),
        (&a.como_pendiente, "--como-pendiente"),
        (&a.como_handoff, "--como-handoff"),
    ] {
        if lista.as_ref().is_some_and(Vec::is_empty) {
            let ejemplo = if nombre == "--aplicar" { "12,15" } else { "12" };
            return Err(format!(
                "{nombre} requiere al menos un id (ej. {nombre} {ejemplo})"
            ));
        }
    }
    Ok(a)
}

/// Correcciones del dueño: `--como-handoff` gana si un id está en las dos (se aplica la última).
fn correcciones(a: &Argumentos) -> HashMap<i64, Correccion> {
    let mut m = HashMap::new();
    for id in a.como_pendiente.iter().flatten() {
        m.insert(*id, Correccion::Pendiente);
    }
    for id in a.como_handoff.iter().flatten() {
        m.insert(*id, Correccion::Handoff);
    }
    m
}

/// Días aproximados de una edad en ms (`Math.max(0, Math.round(ms / 86400000))`; `round` de
/// JavaScript redondea la mitad hacia arriba).
fn dias(ms: f64) -> i64 {
    ((ms / MS_POR_DIA) + 0.5).floor().max(0.0) as i64
}

fn motivo_texto(m: MotivoRetiro) -> &'static str {
    match m {
        MotivoRetiro::Rancio => "estado rancio (edad ≥ TTL del handoff)",
        MotivoRetiro::Slot => "slot único ya lo ocupa un candidato más reciente del mismo proyecto",
        MotivoRetiro::ViveMasFresco => "el proyecto ya tiene un handoff vivo más reciente",
    }
}

fn ids_texto(ids: &[crate::almacen::IdMemoria]) -> String {
    ids.iter()
        .map(|i| format!("#{}", i.valor()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Texto del dry-run: candidatos AGRUPADOS por destino, con el porqué corto de cada uno.
/// `cosechar` es cómo se teclea `engram almacen cosecha` en este equipo.
fn texto_candidatos(candidatos: &[Candidato], cosechar: &str) -> String {
    let mut o: Vec<String> = vec![
        String::new(),
        "📋 SUGO Engram — cosecha de memoria mal guardada en el corpus".to_owned(),
        "═".repeat(64),
        String::new(),
    ];
    if candidatos.is_empty() {
        o.push("  ✓ Ningún Spark parece memoria mal guardada. El corpus está limpio.".to_owned());
        o.push(String::new());
        return o.join("\n");
    }
    let cuenta = |f: EsDestino| candidatos.iter().filter(|c| f(&c.propuesta)).count();
    let pendientes = cuenta(|p| matches!(p, Propuesta::Pendiente(_)));
    let handoffs = cuenta(|p| matches!(p, Propuesta::Handoff(_)));
    let retiros = cuenta(|p| matches!(p, Propuesta::Retirar(_)));
    o.push(format!(
        "  Candidatos detectados: {}  (→ pendiente {pendientes} · → handoff {handoffs} · retirar {retiros})",
        candidatos.len()
    ));
    o.push(String::new());
    let grupos: [(&str, EsDestino); 3] = [
        ("→ pendiente", |p| matches!(p, Propuesta::Pendiente(_))),
        ("→ handoff", |p| matches!(p, Propuesta::Handoff(_))),
        ("retirar (rancio)", |p| matches!(p, Propuesta::Retirar(_))),
    ];
    for (etiqueta, es) in grupos {
        let grupo: Vec<&Candidato> = candidatos.iter().filter(|c| es(&c.propuesta)).collect();
        if grupo.is_empty() {
            continue;
        }
        o.push(format!("◆ {etiqueta}  ({})", grupo.len()));
        o.push("─".repeat(40));
        for c in grupo {
            let forzada = match &c.propuesta {
                Propuesta::Pendiente(p) => p.forzada,
                Propuesta::Handoff(p) => p.forzada,
                Propuesta::Retirar(_) => false,
            };
            let fecha = &iso_desde_ms(c.creada)[..10];
            o.push(format!(
                "  #{}  ·  {fecha}{}{}{}",
                c.id.valor(),
                c.topic
                    .as_deref()
                    .filter(|t| !t.is_empty())
                    .map_or(String::new(), |t| format!(
                        "  ·  topic: {}",
                        para_terminal(t)
                    )),
                c.ambito
                    .as_deref()
                    .filter(|t| !t.is_empty())
                    .map_or(String::new(), |t| format!("  ·  {}", para_terminal(t))),
                if forzada {
                    "  ·  (forzado por el dueño)"
                } else {
                    ""
                }
            ));
            o.push(format!("    T: {}", para_terminal(&c.trigger)));
            let larga = longitud_utf16(&c.lesson) > 160;
            o.push(format!(
                "    L: {}{}",
                para_terminal(cortar_utf16(&c.lesson, 0, 160)),
                if larga { "…" } else { "" }
            ));
            match &c.propuesta {
                Propuesta::Pendiente(p) => {
                    o.push(format!(
                        "    porqué: acción diferida · action «{}» · cue {}{}",
                        para_terminal(&p.accion),
                        para_terminal(p.cue),
                        p.pista_fecha.as_deref().map_or(String::new(), |h| format!(
                            " (menciona «{}»)",
                            para_terminal(h)
                        ))
                    ));
                    if p.leccion_recortada {
                        o.push(format!(
                            "    ⚠ lesson de {} chars: se recortará a 500 con elipsis",
                            longitud_utf16(&c.lesson)
                        ));
                    }
                }
                Propuesta::Handoff(p) => {
                    o.push(format!(
                        "    porqué: estado de sesión ({}) · edad ~{} d < TTL · resumen «{}»",
                        para_terminal(p.senal.as_deref().unwrap_or("null")),
                        dias(p.edad_ms),
                        para_terminal(&p.resumen)
                    ));
                    if p.detalle_recortado {
                        o.push(format!(
                            "    ⚠ detalle >{} chars: se recortará al tope del handoff con elipsis",
                            longitud_utf16(&p.detalle) - 1
                        ));
                    }
                }
                Propuesta::Retirar(p) => {
                    o.push(format!(
                        "    porqué: {}{} · edad ~{} d",
                        motivo_texto(p.motivo),
                        p.senal
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .map_or(String::new(), |s| format!(" · señal {}", para_terminal(s))),
                        dias(p.edad_ms)
                    ));
                }
            }
            if !c.cadena.is_empty() {
                o.push(format!(
                    "    🔗 cabeza de cadena de supersede: --aplicar retirará también {} eslabón(es) ({})",
                    c.cadena.len(),
                    ids_texto(&c.cadena)
                ));
            }
        }
        o.push(String::new());
    }
    o.extend([
        "Cómo actuar".to_owned(),
        "───────────".to_owned(),
        format!("  · Firma el lote (mixto):    {cosechar} --aplicar <id>[,<id>…]"),
        "    (por candidato: crea la pendiente/handoff o retira el rancio, + borra el Spark; atómico)."
            .to_owned(),
        format!("  · Descarta los que NO lo son: {cosechar} --descartar <id>[,<id>…]"),
    ]);
    o.extend(
        [
            "    (no se volverán a proponer).",
            "  · Corrige la heurística:      --como-pendiente <id> / --como-handoff <id> (combínalo con --aplicar).",
            "  · El plazo (cue time) NO se parsea aquí: la pendiente nace event y, si hace falta hora,",
            "    la pones después con `pending edit`. El juez eres TÚ (como supersede/topics).",
            "",
        ]
        .map(str::to_owned),
    );
    o.join("\n")
}

/// Texto del `--aplicar`: qué se hizo con cada id firmado.
fn texto_aplicados(rs: &[Resultado]) -> String {
    let (mut p, mut h, mut r) = (0, 0, 0);
    for x in rs {
        match x {
            Resultado::Pendiente { .. } => p += 1,
            Resultado::Handoff { .. } => h += 1,
            Resultado::Retirado { .. } => r += 1,
        }
    }
    let mut t = format!(
        "\n✅ Cosechados {} Spark(s) (→ pendiente {p} · → handoff {h} · retirados {r}):\n",
        rs.len()
    );
    for x in rs {
        let cadena = match x {
            Resultado::Pendiente {
                viejo,
                nuevo,
                accion,
                pista_fecha,
                cadena,
            } => {
                t.push_str(&format!(
                    "   #{} → 📋 #{} · {accion}\n",
                    viejo.valor(),
                    nuevo.valor()
                ));
                if let Some(h) = pista_fecha.as_deref().filter(|h| !h.is_empty()) {
                    t.push_str(&format!(
                        "       ⏰ menciona «{h}»: si quieres plazo, pending edit {} (cue time + due_at)\n",
                        nuevo.valor()
                    ));
                }
                cadena
            }
            Resultado::Handoff {
                viejo,
                nuevo,
                resumen,
                cadena,
            } => {
                t.push_str(&format!(
                    "   #{} → 🔄 #{} (handoff) · {resumen}\n",
                    viejo.valor(),
                    nuevo.valor()
                ));
                cadena
            }
            Resultado::Retirado {
                viejo,
                motivo,
                cadena,
            } => {
                t.push_str(&format!(
                    "   #{} → 🗑  retirado ({})\n",
                    viejo.valor(),
                    motivo_texto(*motivo)
                ));
                cadena
            }
        };
        if !cadena.is_empty() {
            t.push_str(&format!(
                "       🔗 eslabones históricos retirados en cascada: {}\n",
                ids_texto(cadena)
            ));
        }
    }
    t.push('\n');
    t
}

/// Ejecuta la orden.
pub(super) fn ejecutar(
    l: &Leidos,
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let p = &entorno.paleta;
    let a = match argumentos(l) {
        Ok(a) => a,
        Err(m) => return GRAMATICA.rechazar(err, &m),
    };
    let ruta = match resolver_ruta(a.db.as_deref(), entorno, err) {
        Ok(r) => r,
        // Un fallo de entorno (base ausente) es de ejecución, no de uso: el 3 de Node.
        Err(_) => return 3,
    };
    match trabajar(&a, &ruta, entorno, out) {
        Ok(codigo) => codigo,
        Err(e) => {
            let _ = writeln!(err, "{}[cosecha] error:{} {e}", p.red, p.reset);
            3
        }
    }
}

fn trabajar(
    a: &Argumentos,
    ruta: &std::path::Path,
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
) -> Result<i32, ErrorAlmacen> {
    let ahora = (entorno.reloj)();
    let ttl = entorno.ttl_handoff_ms;
    let correcciones = correcciones(a);
    // Prioridad de Node: descartar, luego aplicar, luego listar.
    if let Some(ids) = &a.descartar {
        let (mut almacen, _) = abrir_en(ruta, ModoAlmacen::Mantenimiento, entorno)?;
        let total = almacen.escribir(|t| descartar(t, ids))?;
        let _ = if a.json {
            let v = objeto([
                (
                    "skipped",
                    Valor::Lista(ids.iter().map(|n| Valor::Numero(*n as f64)).collect()),
                ),
                ("total_skipped", Valor::Numero(total.len() as f64)),
            ]);
            writeln!(out, "{}", linea_json_sangrada(&v))
        } else {
            write!(
                out,
                "\n✅ Descartados {} id(s); no se volverán a proponer (total descartados: {}).\n\n",
                ids.len(),
                total.len()
            )
        };
        return Ok(0);
    }
    if let Some(ids) = &a.aplicar {
        let (mut almacen, _) = abrir_en(ruta, ModoAlmacen::Mantenimiento, entorno)?;
        let rs = aplicar(
            &mut almacen,
            ids,
            ahora,
            ttl,
            &correcciones,
            entorno.documentos,
        )?;
        let _ = if a.json {
            let v = objeto([(
                "applied",
                Valor::Lista(rs.iter().map(Resultado::a_json).collect()),
            )]);
            writeln!(out, "{}", linea_json_sangrada(&v))
        } else {
            write!(out, "{}", texto_aplicados(&rs))
        };
        return Ok(0);
    }
    let (mut almacen, _) = abrir_en(ruta, ModoAlmacen::SoloLectura, entorno)?;
    let candidatos = almacen.leer(|l| detectar(l, ahora, ttl, &correcciones))?;
    let _ = if a.json {
        let v = objeto([(
            "candidates",
            Valor::Lista(candidatos.iter().map(Candidato::a_json).collect()),
        )]);
        writeln!(out, "{}", linea_json_sangrada(&v))
    } else {
        let cosechar = entorno.orden("almacen cosecha");
        write!(out, "{}", texto_candidatos(&candidatos, &cosechar))
    };
    Ok(i32::from(!candidatos.is_empty()))
}
