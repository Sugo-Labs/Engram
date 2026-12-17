//! Presentación de los informes de `engram almacen`: texto humano en español y JSON de máquina.
//!
//! Son funciones puras sobre los informes de la puerta del almacén: no abren nada ni deciden nada,
//! así que se prueban sin base de datos. El texto y el JSON son salidas ALTERNATIVAS (la misma
//! regla que `engram servicio status --json`): mezclarlas rompería el `JSON.parse` de quien
//! consuma la salida.

use crate::almacen::esquema::{CopiaPrevia, InformeEsquema, InformeVectores};
use crate::almacen::mantenimiento::{InformeReparacion, InformeVerificacion, SaludAlmacen};
use crate::almacen::{AvisoAlmacen, Espacio, ModoAlmacen, OrigenCarga};
use crate::cifra::hex_codificar;
use crate::colores::Paleta;
use crate::formato::formatear_bytes;
use crate::json::{escribir, escribir_sangrado, objeto, Valor};

fn num(n: u64) -> Valor {
    Valor::Numero(n as f64)
}

fn txt(s: &str) -> Valor {
    Valor::Texto(s.to_owned())
}

fn lista_txt(v: &[String]) -> Valor {
    Valor::Lista(v.iter().map(|s| txt(s)).collect())
}

/// Línea JSON de un valor. `escribir` solo falla con una profundidad absurda, que estos informes no
/// tienen; si pasara, se devuelve un objeto de error para no dejar la salida vacía.
pub(super) fn linea_json(v: &Valor) -> String {
    escribir(v).unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}"))
}

/// Como `linea_json` pero sangrado a dos espacios, igual que `JSON.stringify(v, null, 2)`.
pub(super) fn linea_json_sangrada(v: &Valor) -> String {
    escribir_sangrado(v).unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}"))
}

fn bytes(n: u64) -> String {
    formatear_bytes(n as f64)
}

fn modo_texto(m: ModoAlmacen) -> &'static str {
    match m {
        ModoAlmacen::SoloLectura => "solo lectura",
        ModoAlmacen::Mantenimiento => "mantenimiento",
        ModoAlmacen::Demonio => "demonio",
    }
}

fn origen_texto(o: OrigenCarga) -> &'static str {
    match o {
        OrigenCarga::Tablas => "tablas propias",
        OrigenCarga::Vec0 => "vec0 de sqlite-vec (esquema sin migrar)",
    }
}

fn avisos_json(avisos: &[AvisoAlmacen]) -> Valor {
    Valor::Lista(avisos.iter().map(|a| Valor::Texto(a.to_string())).collect())
}

fn por_espacio(valores: [u64; 2]) -> Valor {
    objeto([("trigger", num(valores[0])), ("lesson", num(valores[1]))])
}

// ── estado ──────────────────────────────────────────────────────────────────────────────

/// `estado`: texto humano.
pub(super) fn estado_texto(s: &SaludAlmacen, demonio_vivo: bool, p: &Paleta) -> String {
    let al_dia = if s.necesita_migracion {
        format!(
            "{}falta migrar{} (`engram almacen migrar`)",
            p.yellow, p.reset
        )
    } else {
        format!("{}al día{}", p.green, p.reset)
    };
    let mut t = format!("{}Almacén{} {}\n", p.bold, p.reset, s.ruta.display());
    t.push_str(&format!(
        "  esquema: {} (última conocida {}), {al_dia}\n",
        s.version_esquema, s.version_maxima
    ));
    t.push_str(&format!("  abierto en: {}\n", modo_texto(s.modo)));
    t.push_str(&format!(
        "  tamaño: {} (WAL {}, diario {})\n",
        bytes(s.bytes_base),
        bytes(s.bytes_wal),
        if s.wal_activo { "WAL" } else { "no WAL" }
    ));
    t.push_str(&format!(
        "  memorias: {} ({} activas)\n",
        s.memorias, s.memorias_activas
    ));
    t.push_str(&format!(
        "  vectores: trigger {} · lesson {} (origen: {})\n",
        s.vectores[0],
        s.vectores[1],
        origen_texto(s.origen)
    ));
    t.push_str(&format!(
        "  demonio con la base abierta: {}\n",
        if demonio_vivo { "sí" } else { "no" }
    ));
    for a in &s.avisos {
        t.push_str(&format!("  {}aviso:{} {}\n", p.yellow, p.reset, a));
    }
    t
}

/// `estado`: JSON.
pub(super) fn estado_json(s: &SaludAlmacen, demonio_vivo: bool) -> Valor {
    objeto([
        ("ruta", Valor::Texto(s.ruta.display().to_string())),
        ("modo", txt(modo_texto(s.modo))),
        ("version_esquema", Valor::Numero(s.version_esquema as f64)),
        ("version_maxima", num(u64::from(s.version_maxima))),
        ("necesita_migracion", Valor::Booleano(s.necesita_migracion)),
        ("bytes_base", num(s.bytes_base)),
        ("bytes_wal", num(s.bytes_wal)),
        ("wal_activo", Valor::Booleano(s.wal_activo)),
        ("memorias", Valor::Numero(s.memorias as f64)),
        ("memorias_activas", Valor::Numero(s.memorias_activas as f64)),
        (
            "vectores",
            por_espacio([s.vectores[0] as u64, s.vectores[1] as u64]),
        ),
        (
            "origen_vectores",
            txt(match s.origen {
                OrigenCarga::Tablas => "tablas",
                OrigenCarga::Vec0 => "vec0",
            }),
        ),
        ("vec0_declaradas", Valor::Booleano(s.vec0_declaradas)),
        ("demonio_vivo", Valor::Booleano(demonio_vivo)),
        ("avisos", avisos_json(&s.avisos)),
    ])
}

// ── verificar ───────────────────────────────────────────────────────────────────────────

fn marca(ok: bool, p: &Paleta) -> String {
    if ok {
        format!("{}✓{}", p.green, p.reset)
    } else {
        format!("{}✗{}", p.red, p.reset)
    }
}

/// `verificar`: texto humano.
pub(super) fn verificacion_texto(i: &InformeVerificacion, p: &Paleta) -> String {
    let mut t = format!(
        "{}Verificación{} (esquema {}, {} ms)\n",
        p.bold, p.reset, i.version_esquema, i.milisegundos
    );
    for (nombre, c) in [
        ("integridad de SQLite", &i.integridad),
        ("integridad de FTS5", &i.fts),
    ] {
        t.push_str(&format!("  {} {nombre}\n", marca(c.correcta, p)));
        for linea in &c.detalle {
            t.push_str(&format!("      {linea}\n"));
        }
    }
    t.push_str(&format!(
        "  {} índice de vectores en memoria igual a las tablas\n",
        marca(i.indice_coherente, p)
    ));
    let aviso = |t: &mut String, texto: String| {
        t.push_str(&format!("  {}aviso:{} {texto}\n", p.yellow, p.reset));
    };
    if i.claves_ajenas_violadas > 0 {
        aviso(
            &mut t,
            format!("{} violaciones de clave ajena", i.claves_ajenas_violadas),
        );
    }
    for v in &i.vectores {
        if v.ajenos > 0 {
            aviso(
                &mut t,
                format!(
                    "{} vectores de {} sin memoria o no embebibles",
                    v.ajenos,
                    v.espacio.etiqueta()
                ),
            );
        }
        if v.malformados > 0 {
            aviso(
                &mut t,
                format!(
                    "{} vectores de {} malformados",
                    v.malformados,
                    v.espacio.etiqueta()
                ),
            );
        }
        if let Some(m) = &v.omitido {
            aviso(
                &mut t,
                format!("espacio {} sin cargar: {m}", v.espacio.etiqueta()),
            );
        }
    }
    if let Some(n) = i.sin_vector.filter(|n| *n > 0) {
        aviso(
            &mut t,
            format!("{n} memorias activas sin vector (las rellena `engram preparar`)"),
        );
    }
    t.push_str(&format!(
        "  {}\n",
        if i.es_correcto() {
            format!("{}Resultado: correcto{}", p.green, p.reset)
        } else {
            format!("{}Resultado: HAY FALLOS{}", p.red, p.reset)
        }
    ));
    t
}

/// `verificar`: JSON.
pub(super) fn verificacion_json(i: &InformeVerificacion) -> Valor {
    let comprobacion = |c: &crate::almacen::mantenimiento::Comprobacion| {
        objeto([
            ("correcta", Valor::Booleano(c.correcta)),
            ("detalle", lista_txt(&c.detalle)),
        ])
    };
    let espacio = |e: Espacio| {
        let v = &i.vectores[usize::from(e == Espacio::Lesson)];
        objeto([
            ("cargados", num(v.cargados)),
            ("ajenos", num(v.ajenos)),
            ("malformados", num(v.malformados)),
            ("omitido", v.omitido.as_deref().map_or(Valor::Nulo, txt)),
        ])
    };
    objeto([
        ("correcto", Valor::Booleano(i.es_correcto())),
        ("version_esquema", Valor::Numero(i.version_esquema as f64)),
        ("integridad", comprobacion(&i.integridad)),
        ("fts", comprobacion(&i.fts)),
        ("claves_ajenas_violadas", num(i.claves_ajenas_violadas)),
        ("indice_coherente", Valor::Booleano(i.indice_coherente)),
        (
            "vectores",
            objeto([
                ("trigger", espacio(Espacio::Trigger)),
                ("lesson", espacio(Espacio::Lesson)),
            ]),
        ),
        (
            "sin_vector",
            i.sin_vector
                .map_or(Valor::Nulo, |n| Valor::Numero(n as f64)),
        ),
        (
            "huellas",
            Valor::Lista(
                i.huellas
                    .iter()
                    .map(|h| {
                        objeto([
                            ("tabla", txt(h.tabla)),
                            ("filas", num(h.filas)),
                            ("huella", Valor::Texto(hex_codificar(&h.huella))),
                        ])
                    })
                    .collect(),
            ),
        ),
        ("milisegundos", num(i.milisegundos)),
    ])
}

// ── copia ───────────────────────────────────────────────────────────────────────────────

/// `copia`: texto humano.
pub(super) fn copia_texto(c: &CopiaPrevia, p: &Paleta) -> String {
    format!(
        "{}✓{} copia verificada en {}\n  tamaño: {} · SHA-256: {} · {} ms\n",
        p.green,
        p.reset,
        c.ruta.display(),
        bytes(c.bytes),
        c.sha256,
        c.milisegundos
    )
}

/// `copia`: JSON.
pub(super) fn copia_json(c: &CopiaPrevia) -> Valor {
    objeto([
        ("ruta", Valor::Texto(c.ruta.display().to_string())),
        ("bytes", num(c.bytes)),
        ("sha256", txt(&c.sha256)),
        ("bytes_origen", num(c.bytes_origen)),
        ("milisegundos", num(c.milisegundos)),
    ])
}

// ── migrar ──────────────────────────────────────────────────────────────────────────────

fn vectores_texto(v: &InformeVectores) -> String {
    let mut t = String::new();
    for e in &v.espacios {
        t.push_str(&format!(
            "    {}: leídos {}, copiados {}, huérfanos descartados {}, no embebibles {}, inválidos {}{}\n",
            e.espacio.etiqueta(),
            e.leidos,
            e.copiados,
            e.huerfanos,
            e.no_embebibles,
            e.invalidos,
            e.omitido.as_deref().map_or(String::new(), |m| format!(" (omitido: {m})"))
        ));
    }
    t.push_str(&format!(
        "    vec0 retiradas {}, tablas sombra retiradas {}\n",
        v.vec0_retiradas, v.sombras_retiradas
    ));
    t
}

/// ¿Cambió algo la migración? Distingue «ya estaba al día» (segunda ejecución) de un trabajo hecho.
pub(super) fn migracion_sin_cambios(e: &InformeEsquema) -> bool {
    e.migraciones.is_empty()
        && e.absorcion.is_none()
        && e.completado.as_ref().is_none_or(|c| c.es_vacio())
}

/// `migrar`: texto humano.
pub(super) fn migracion_texto(e: &InformeEsquema, p: &Paleta) -> String {
    if migracion_sin_cambios(e) {
        return format!(
            "{}✓{} el esquema ya estaba en la versión {}: no hay nada que hacer\n",
            p.green, p.reset, e.version_final
        );
    }
    let mut t = format!(
        "{}✓{} esquema {} → {}\n",
        p.green, p.reset, e.version_inicial, e.version_final
    );
    if let Some(c) = &e.copia_previa {
        t.push_str(&format!(
            "  copia previa: {} ({}, SHA-256 {})\n",
            c.ruta.display(),
            bytes(c.bytes),
            c.sha256
        ));
    }
    for (n, nombre, m) in &e.migraciones {
        t.push_str(&format!(
            "  migración {n} «{nombre}»: {} filas tocadas\n",
            m.filas_tocadas
        ));
        if let Some(v) = &m.vectores {
            t.push_str(&vectores_texto(v));
        }
    }
    if let Some(a) = &e.absorcion {
        t.push_str("  vectores absorbidos de vec0 recreadas por un Engram 4.x:\n");
        t.push_str(&vectores_texto(a));
    }
    if let Some(c) = &e.cierre {
        t.push_str(&format!(
            "  tras compactar: {} · claves ajenas violadas {} · informe {}\n",
            bytes(c.bytes_despues),
            c.claves_ajenas_violadas,
            c.ruta_informe.display()
        ));
        for a in &c.avisos {
            t.push_str(&format!("  {}aviso:{} {a}\n", p.yellow, p.reset));
        }
    }
    t
}

fn vectores_json(v: &InformeVectores) -> Valor {
    Valor::Lista(
        v.espacios
            .iter()
            .map(|e| {
                objeto([
                    ("espacio", txt(e.espacio.etiqueta())),
                    ("leidos", num(e.leidos)),
                    ("copiados", num(e.copiados)),
                    ("huerfanos", num(e.huerfanos)),
                    ("no_embebibles", num(e.no_embebibles)),
                    ("invalidos", num(e.invalidos)),
                    ("omitido", e.omitido.as_deref().map_or(Valor::Nulo, txt)),
                ])
            })
            .collect(),
    )
}

/// `migrar`: JSON.
pub(super) fn migracion_json(e: &InformeEsquema) -> Valor {
    objeto([
        ("sin_cambios", Valor::Booleano(migracion_sin_cambios(e))),
        ("version_inicial", num(u64::from(e.version_inicial))),
        ("version_final", num(u64::from(e.version_final))),
        (
            "migraciones",
            Valor::Lista(
                e.migraciones
                    .iter()
                    .map(|(n, nombre, m)| {
                        objeto([
                            ("numero", num(u64::from(*n))),
                            ("nombre", txt(nombre)),
                            ("filas_tocadas", num(m.filas_tocadas)),
                            (
                                "vectores",
                                m.vectores.as_ref().map_or(Valor::Nulo, vectores_json),
                            ),
                        ])
                    })
                    .collect(),
            ),
        ),
        (
            "copia_previa",
            e.copia_previa.as_ref().map_or(Valor::Nulo, copia_json),
        ),
        (
            "cierre",
            e.cierre.as_ref().map_or(Valor::Nulo, |c| {
                objeto([
                    ("bytes_despues", num(c.bytes_despues)),
                    ("claves_ajenas_violadas", num(c.claves_ajenas_violadas)),
                    (
                        "huella_entidades_igual",
                        Valor::Booleano(c.huella_entidades_igual),
                    ),
                    ("avisos", lista_txt(&c.avisos)),
                    (
                        "ruta_informe",
                        Valor::Texto(c.ruta_informe.display().to_string()),
                    ),
                ])
            }),
        ),
        (
            "absorcion",
            e.absorcion.as_ref().map_or(Valor::Nulo, vectores_json),
        ),
    ])
}

// ── reparar ─────────────────────────────────────────────────────────────────────────────

/// `reparar`, fase de vectores sueltos: texto humano.
pub(super) fn reparacion_sueltos_texto(r: &InformeReparacion, p: &Paleta) -> String {
    let verbo = if r.simulado {
        "retiraría"
    } else {
        "retirados"
    };
    let mut t = format!(
        "{}Reparación{}{}\n",
        p.bold,
        p.reset,
        if r.simulado {
            " (simulación, no se escribe nada)"
        } else {
            ""
        }
    );
    for e in &r.espacios {
        t.push_str(&format!(
            "  {}: {verbo} {} vectores sin memoria o no embebibles y {} malformados\n",
            e.espacio.etiqueta(),
            e.ajenos,
            e.malformados
        ));
    }
    if r.total_retirado() == 0 {
        t.push_str(&format!(
            "  {}✓{} no hay vectores sueltos\n",
            p.green, p.reset
        ));
    }
    t
}

/// `reparar`, fase del corpus (`runRepair`): el bloque de `bin/repair.js`, byte a byte (cabecera,
/// una línea por acción y el resumen). `corpus` es el informe `{dryRun, repaired, summary}` de la
/// herramienta `repair`.
fn reparacion_corpus_texto(corpus: &Valor) -> String {
    let simulado = corpus.campo("dryRun") == Some(&Valor::Booleano(true));
    let mut t = format!(
        "\n  SUGO Engram — repair{}\n\n",
        if simulado { " (dry-run)" } else { "" }
    );
    for accion in corpus
        .campo("repaired")
        .and_then(Valor::como_lista)
        .unwrap_or(&[])
    {
        let detalle = accion
            .campo("detail")
            .and_then(Valor::como_texto)
            .unwrap_or("");
        t.push_str(&format!("  · {detalle}\n"));
    }
    let resumen = corpus
        .campo("summary")
        .and_then(Valor::como_texto)
        .unwrap_or("");
    t.push_str(&format!("\n  {resumen}\n\n"));
    t
}

/// `reparar`: texto humano (vectores sueltos y, tras ellos, el bloque de `repair.js`).
pub(super) fn reparacion_texto(r: &InformeReparacion, corpus: &Valor, p: &Paleta) -> String {
    reparacion_sueltos_texto(r, p) + &reparacion_corpus_texto(corpus)
}

/// `reparar`: JSON. Las claves de la fase de vectores sueltos no cambian; `reparacion` cuelga el
/// informe de la fase del corpus tal cual lo devuelve la herramienta `repair`.
pub(super) fn reparacion_json(r: &InformeReparacion, corpus: &Valor) -> Valor {
    let espacio = |i: usize| {
        objeto([
            ("ajenos", num(r.espacios[i].ajenos)),
            ("malformados", num(r.espacios[i].malformados)),
        ])
    };
    objeto([
        ("simulado", Valor::Booleano(r.simulado)),
        ("total_retirado", num(r.total_retirado())),
        ("trigger", espacio(0)),
        ("lesson", espacio(1)),
        ("sin_vector", Valor::Numero(r.sin_vector as f64)),
        ("reparacion", corpus.clone()),
    ])
}
