#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Pruebas del reranker que NECESITAN el modelo y las referencias (por eso van aparte de
//! las unitarias). Variables de entorno de pruebas y su significado: ver
//! `tests/reranker_comun/mod.rs`. Si falta algo fallan diciendo qué y dónde: saltarse en silencio
//! dejaría la paridad sin verificar. Las máquinas sin esos ficheros (la integración continua) renuncian
//! a propósito con `ENGRAM_PRUEBAS_SIN_MODELOS=1` y cada prueba omitida deja un aviso `OMITIDA` por la
//! salida de error (regla: `tests/comun/sin_modelos.rs`).
//!
//! Qué se verifica, todo contra el código REAL de Node (`createRankingContext` +
//! `rankAll`, referencias de `tests/datos/gen_reranker.mjs`): ids de token de 500+ textos
//! (los 300 reales más sintéticos de esquina) y de parejas completas con sus símbolos
//! especiales; puntuaciones y, sobre todo, el ORDEN que de ellas sale (lo que consume el
//! recall); parejas largas y el criterio de «no cabe en el contexto»; camino escalar
//! frente al vectorial; determinismo entre números de hilos; uso concurrente; errores
//! tipados.

mod embeddings_comun;
mod reranker_comun;

use embeddings_comun::{sin_modelos, GGUF, REF_VECTORES};
use engram_motor::error::{ErrorModelo, ErrorReranker};
use engram_motor::inferencia::nucleos::Tope;
use engram_motor::reranker::{Opciones, Reranker};
use reranker_comun::*;
use std::sync::{Arc, OnceLock};

/// Reranker compartido por las pruebas (cargar cuesta ~0,5 s y ~650 MB: no se repite).
fn reranker() -> &'static Reranker {
    static R: OnceLock<Reranker> = OnceLock::new();
    R.get_or_init(|| Reranker::cargar(&ruta_gguf_reranker(), Opciones::default()).unwrap())
}

fn con_opciones(opciones: Opciones) -> Reranker {
    Reranker::cargar(&ruta_gguf_reranker(), opciones).unwrap()
}

/// Compara los ids de `r.textos` con los de Node y devuelve los índices que difieren.
fn textos_distintos(r: &Referencia) -> Vec<usize> {
    let rr = reranker();
    r.textos
        .iter()
        .enumerate()
        .filter(|(_, (t, ids))| rr.tokenizar(t).unwrap() != *ids)
        .map(|(i, _)| i)
        .collect()
}

#[test]
fn tokenizador_identico_a_node_en_500_textos_reales_y_sinteticos() {
    if sin_modelos::omitir_si_falta(
        "tokenizador_identico_a_node_en_500_textos_reales_y_sinteticos",
        &[GGUF_RERANKER, REF_RERANKER_REAL, REF_VECTORES],
    ) {
        return;
    }
    let (sint, real) = (referencia_sintetica(), referencia_real());
    assert_eq!(real.textos.len(), 300, "los 300 textos reales");
    assert!(
        sint.textos.len() >= 200,
        "textos sintéticos: {}",
        sint.textos.len()
    );
    let (ds, dr) = (textos_distintos(&sint), textos_distintos(&real));
    eprintln!(
        "tokenizador: {} textos sintéticos + {} reales; distintos: {} + {}",
        sint.textos.len(),
        real.textos.len(),
        ds.len(),
        dr.len()
    );
    assert!(
        ds.is_empty(),
        "sintéticos con ids distintos de Node: {ds:?}"
    );
    assert!(dr.is_empty(), "reales con ids distintos de Node: {dr:?}");
    assert!(sint.textos.len() + real.textos.len() >= 500);
}

#[test]
fn parejas_con_simbolos_especiales_identicas_a_node() {
    if sin_modelos::omitir_si_falta(
        "parejas_con_simbolos_especiales_identicas_a_node",
        &[GGUF_RERANKER, REF_RERANKER_REAL, REF_VECTORES],
    ) {
        return;
    }
    let rr = reranker();
    let mut total = 0;
    for r in [referencia_sintetica(), referencia_real()] {
        for (c, d, entrada) in &r.parejas {
            assert_eq!(
                &rr.tokenizar_pareja(c, d).unwrap(),
                entrada,
                "pareja {c:?} / {d:?}"
            );
            total += 1;
        }
    }
    eprintln!("parejas completas idénticas a Node: {total}");
    assert!(total >= 80);
}

#[test]
fn longitud_de_cada_pareja_de_los_lotes_igual_que_node() {
    if sin_modelos::omitir_si_falta(
        "longitud_de_cada_pareja_de_los_lotes_igual_que_node",
        &[GGUF_RERANKER, REF_RERANKER_REAL, REF_VECTORES],
    ) {
        return;
    }
    let rr = reranker();
    let mut total = 0;
    for r in [referencia_sintetica(), referencia_real()] {
        for caso in &r.puntuaciones {
            for (d, n) in caso.docs.iter().zip(&caso.longitudes) {
                assert_eq!(
                    rr.tokenizar_pareja(&caso.consulta, d).unwrap().len(),
                    *n,
                    "lote {}",
                    caso.etiqueta
                );
                total += 1;
            }
        }
    }
    eprintln!("longitudes de pareja idénticas a Node: {total}");
}

/// Tolerancia de puntuación en parejas largas: con cientos de tokens y una puntuación
/// cerca de la zona media de la sigmoide, un ruido de 1e-7 en las sumas se amplifica hasta
/// centésimas (misma razón que `TOLERANCIA_RUIDO`).
const LARGO_TOLERANCIA: f64 = 5e-2;

/// Tolerancia de puntuación entre implementaciones numéricas distintas (Node frente a
/// Rust, o el camino escalar frente al vectorial). Medida: máximo 3,4e-2 sobre 880
/// documentos, siempre en documentos de relevancia intermedia, donde la red de 24 capas
/// amplifica el ruido de redondeo; en puntuaciones saturadas el error es de 1e-8.
const TOLERANCIA_RUIDO: f64 = 5e-2;

/// Resultado de comparar un lote frente a Node.
struct Comparacion {
    etiqueta: String,
    longitudes: Vec<usize>,
    node: Vec<f64>,
    rust: Vec<f64>,
    error_abs: Vec<f64>,
    mismo_orden: bool,
    mismo_primero: bool,
    /// Cuánto puntúa Node de menos el primero de Rust frente a su propio primero.
    perdida_primero: f64,
    spearman: f64,
    inversion: f64,
}

fn comparar(rr: &Reranker, caso: &CasoPuntuacion) -> Option<Comparacion> {
    let node = caso.scores.as_ref()?;
    let docs: Vec<&str> = caso.docs.iter().map(String::as_str).collect();
    let rust: Vec<f64> = rr
        .puntuar(&caso.consulta, &docs)
        .unwrap()
        .iter()
        .map(|x| *x as f64)
        .collect();
    Some(Comparacion {
        etiqueta: caso.etiqueta.clone(),
        longitudes: caso.longitudes.clone(),
        node: node.clone(),
        error_abs: rust.iter().zip(node).map(|(a, b)| (a - b).abs()).collect(),
        mismo_orden: orden_desc(&rust) == orden_desc(node),
        mismo_primero: orden_desc(&rust).first() == orden_desc(node).first(),
        perdida_primero: node[orden_desc(node)[0]] - node[orden_desc(&rust)[0]],
        spearman: spearman(&rust, node),
        inversion: mayor_inversion(node, &rust),
        rust,
    })
}

/// Lotes de la referencia que son ranking de ~10 documentos (no los largos ni los de borde).
fn lotes_de_ranking(r: &Referencia) -> impl Iterator<Item = &CasoPuntuacion> {
    r.puntuaciones.iter().filter(|c| {
        c.etiqueta.starts_with("lote-sint-")
            || c.etiqueta.starts_with("lote-real-")
            || c.etiqueta.starts_with("tipico-")
    })
}

#[test]
fn puntuaciones_y_orden_contra_node() {
    if sin_modelos::omitir_si_falta(
        "puntuaciones_y_orden_contra_node",
        &[GGUF_RERANKER, REF_RERANKER_REAL, REF_VECTORES],
    ) {
        return;
    }
    let rr = reranker();
    let (sint, real) = (referencia_sintetica(), referencia_real());
    let mut comp: Vec<Comparacion> = Vec::new();
    for r in [&sint, &real] {
        comp.extend(
            lotes_de_ranking(r)
                .filter(|c| c.scores.is_some())
                .filter_map(|c| comparar(rr, c)),
        );
    }
    let lotes = comp.len();
    let documentos: usize = comp.iter().map(|c| c.error_abs.len()).sum();
    let todos: Vec<f64> = comp
        .iter()
        .flat_map(|c| c.error_abs.iter().copied())
        .collect();
    let media = todos.iter().sum::<f64>() / todos.len() as f64;
    let maximo = todos.iter().copied().fold(0.0, f64::max);
    let iguales = comp.iter().filter(|c| c.mismo_orden).count();
    let primeros = comp.iter().filter(|c| c.mismo_primero).count();
    let dif: Vec<&Comparacion> = comp.iter().filter(|c| !c.mismo_orden).collect();
    let spearman_medio = comp.iter().map(|c| c.spearman).sum::<f64>() / lotes as f64;
    let spearman_min = comp.iter().map(|c| c.spearman).fold(1.0, f64::min);
    let inversion_max = comp.iter().map(|c| c.inversion).fold(0.0, f64::max);
    eprintln!(
        "puntuaciones: {lotes} lotes, {documentos} documentos | error absoluto medio {media:.3e}, máximo {maximo:.3e}"
    );
    eprintln!("mismo documento en primer lugar: {primeros}/{lotes}");
    eprintln!(
        "orden idéntico (posición a posición): {iguales}/{lotes} | Spearman medio {spearman_medio:.6}, mínimo {spearman_min:.6} | mayor diferencia de Node entre dos documentos invertidos {inversion_max:.3e}"
    );
    // Error por tramos de longitud, en puntuación y en LOGIT (el logit solo donde la
    // puntuación no está saturada: lejos de 0 y de 1 la sigmoide aplasta cualquier
    // diferencia y el error en puntuación miente por defecto).
    let logit = |p: f64| (p / (1.0 - p)).ln();
    for (desde, hasta) in [
        (0usize, 32usize),
        (32, 64),
        (64, 96),
        (96, 160),
        (160, 100_000),
    ] {
        let (mut e, mut el) = (Vec::new(), Vec::new());
        for c in &comp {
            for (k, n) in c.longitudes.iter().enumerate() {
                if (desde..hasta).contains(n) {
                    e.push(c.error_abs[k]);
                    if c.node[k] > 1e-4 && c.node[k] < 1.0 - 1e-4 {
                        el.push((logit(c.rust[k]) - logit(c.node[k])).abs());
                    }
                }
            }
        }
        if !e.is_empty() {
            let m = |v: &[f64]| v.iter().sum::<f64>() / v.len().max(1) as f64;
            let mx = |v: &[f64]| v.iter().copied().fold(0.0, f64::max);
            eprintln!(
                "  tokens {desde}..{hasta}: {} docs, puntuación error medio {:.3e} máx {:.3e} | logit (en {} docs no saturados) medio {:.3e} máx {:.3e}",
                e.len(), m(&e), mx(&e), el.len(), m(&el), mx(&el)
            );
        }
    }
    // Los cinco documentos con más error: sirven para saber si es ruido o un defecto.
    let mut peores: Vec<(f64, &str, f64, f64)> = comp
        .iter()
        .flat_map(|c| {
            c.node
                .iter()
                .zip(&c.rust)
                .map(move |(n, r)| ((n - r).abs(), c.etiqueta.as_str(), *n, *r))
        })
        .collect();
    peores.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (e, et, n, r) in peores.iter().take(5) {
        eprintln!("  peor: {et} Node {n:.6} Rust {r:.6} (error {e:.3e})");
    }
    for c in &dif {
        eprintln!(
            "  orden distinto en {}: Spearman {:.5}, inversión mayor {:.3e}",
            c.etiqueta, c.spearman, c.inversion
        );
    }
    assert!(lotes >= 60, "lotes comparados: {lotes}");
    assert!(maximo < TOLERANCIA_RUIDO, "error absoluto máximo {maximo}");
    // El Spearman baja por los cambios de orden entre documentos con puntuación casi 0
    // (diferencias de Node de 1e-8 a 1e-4, es decir, empates): por eso el umbral es
    // 0,995 y la garantía fuerte es el criterio de inversión de más abajo y el primer lugar.
    assert!(spearman_medio > 0.995, "Spearman medio {spearman_medio}");
    // Si Rust elige otro primero, ha de ser uno que Node puntúa prácticamente igual.
    let perdida = comp.iter().map(|c| c.perdida_primero).fold(0.0, f64::max);
    for c in comp.iter().filter(|c| !c.mismo_primero) {
        eprintln!(
            "  primero distinto en {}: Node puntúa el de Rust {:.3e} por debajo del suyo",
            c.etiqueta, c.perdida_primero
        );
    }
    assert!(
        perdida < 2.0 * maximo.max(1e-6),
        "el primero de Rust pierde {perdida} según Node"
    );
    // Todo orden distinto debe ser un empate numérico: la diferencia de Node entre los
    // dos documentos que Rust invierte tiene que ser del tamaño del error.
    assert!(
        inversion_max < 2.0 * maximo.max(1e-6),
        "una inversión de orden NO es un empate numérico: {inversion_max}"
    );
}

#[test]
fn parejas_largas_y_limite_del_contexto_como_node() {
    if sin_modelos::omitir_si_falta(
        "parejas_largas_y_limite_del_contexto_como_node",
        &[GGUF_RERANKER],
    ) {
        return;
    }
    // Node (batchSize 512) puntúa solo el último tramo de 512: para compararse con él
    // hace falta `lote: 512`; con la secuencia entera las parejas de más de 512 tokens
    // dan OTRA puntuación (ver `Opciones::lote`).
    let rr = &con_opciones(Opciones {
        lote: 512,
        ..Opciones::default()
    });
    let sint = referencia_sintetica();
    assert_eq!(rr.opciones().contexto, sint.contexto);
    let mut hechos = 0;
    let mut peor: f64 = 0.0;
    for caso in sint
        .puntuaciones
        .iter()
        .filter(|c| c.etiqueta.starts_with("largo-") || c.etiqueta == "lote-con-uno-que-no-cabe")
    {
        let docs: Vec<&str> = caso.docs.iter().map(String::as_str).collect();
        let r = rr.puntuar(&caso.consulta, &docs);
        match (&caso.scores, &caso.error) {
            (Some(node), None) => {
                let rust = r.unwrap_or_else(|e| panic!("{}: {e}", caso.etiqueta));
                let err = (rust[0] as f64 - node[0]).abs();
                eprintln!(
                    "{}: {} tokens, Node {:.6} Rust {:.6} (error {err:.2e}), Node {} ms",
                    caso.etiqueta, caso.longitudes[0], node[0], rust[0], caso.ms_node
                );
                peor = peor.max(err);
            }
            (None, Some(_)) => {
                // Node rechaza el lote entero: Rust también, y por el mismo criterio.
                let max = caso.longitudes.iter().copied().max().unwrap();
                assert!(max >= sint.contexto, "{}", caso.etiqueta);
                match r {
                    Err(ErrorReranker::ParejaExcedeContexto {
                        tokens, contexto, ..
                    }) => {
                        assert_eq!((tokens, contexto), (max, sint.contexto));
                        eprintln!("{}: {max} tokens, rechazado como Node", caso.etiqueta);
                    }
                    otro => panic!(
                        "{}: se esperaba ParejaExcedeContexto, {otro:?}",
                        caso.etiqueta
                    ),
                }
            }
            _ => panic!("referencia incoherente en {}", caso.etiqueta),
        }
        hechos += 1;
    }
    assert!(hechos >= 11, "casos largos comprobados: {hechos}");
    assert!(
        peor < LARGO_TOLERANCIA,
        "error máximo en parejas largas {peor}"
    );
}

#[test]
fn entradas_vacias_y_de_borde_como_node() {
    if sin_modelos::omitir_si_falta("entradas_vacias_y_de_borde_como_node", &[GGUF_RERANKER]) {
        return;
    }
    let rr = reranker();
    let sint = referencia_sintetica();
    let mut hechos = 0;
    for caso in sint
        .puntuaciones
        .iter()
        .filter(|c| c.etiqueta.starts_with("vacios-"))
    {
        let docs: Vec<&str> = caso.docs.iter().map(String::as_str).collect();
        let rust = rr.puntuar(&caso.consulta, &docs).unwrap();
        let node = caso.scores.as_ref().expect("Node puntúa los vacíos");
        for (a, b) in rust.iter().zip(node) {
            assert!(
                (*a as f64 - b).abs() < TOLERANCIA_RUIDO,
                "{}: {a} vs {b}",
                caso.etiqueta
            );
        }
        hechos += 1;
    }
    assert_eq!(hechos, 4);
    // Lista vacía de documentos: lista vacía.
    assert!(rr.puntuar("consulta", &[]).unwrap().is_empty());
}

#[test]
fn camino_escalar_frente_al_vectorial() {
    if sin_modelos::omitir_si_falta("camino_escalar_frente_al_vectorial", &[GGUF_RERANKER]) {
        return;
    }
    let sint = referencia_sintetica();
    let vectorial = reranker();
    let escalar = con_opciones(Opciones {
        tope: Tope::Escalar,
        ..Opciones::default()
    });
    assert_eq!(escalar.nivel(), "escalar");
    let mut maximo: f64 = 0.0;
    let mut ordenes = 0;
    let casos: Vec<&CasoPuntuacion> = lotes_de_ranking(&sint)
        .filter(|c| c.scores.is_some())
        .take(8)
        .collect();
    for caso in &casos {
        let docs: Vec<&str> = caso.docs.iter().map(String::as_str).collect();
        let a = vectorial.puntuar(&caso.consulta, &docs).unwrap();
        let b = escalar.puntuar(&caso.consulta, &docs).unwrap();
        for (x, y) in a.iter().zip(&b) {
            maximo = maximo.max((*x as f64 - *y as f64).abs());
        }
        let (a64, b64): (Vec<f64>, Vec<f64>) = (
            a.iter().map(|x| *x as f64).collect(),
            b.iter().map(|x| *x as f64).collect(),
        );
        if orden_desc(&a64) == orden_desc(&b64) {
            ordenes += 1;
        }
    }
    eprintln!(
        "escalar ({}) frente a vectorial ({}): {} lotes, diferencia máxima {maximo:.3e}, mismo orden {ordenes}/{}",
        escalar.nivel(),
        vectorial.nivel(),
        casos.len(),
        casos.len()
    );
    // El orden de las sumas cambia entre niveles; el ruido resultante debe ser mucho
    // menor que la distancia a Node.
    assert!(
        maximo < TOLERANCIA_RUIDO,
        "diferencia escalar/vectorial {maximo}"
    );
    // El orden puede cambiar solo entre documentos casi empatados; la prueba exige que
    // coincida en casi todos los lotes (el resto se examina con los empates en la prueba
    // contra Node).
    assert!(
        ordenes + 1 >= casos.len(),
        "órdenes distintos: {}",
        casos.len() - ordenes
    );
}

#[test]
fn resultado_independiente_del_numero_de_hilos() {
    if sin_modelos::omitir_si_falta(
        "resultado_independiente_del_numero_de_hilos",
        &[GGUF_RERANKER],
    ) {
        return;
    }
    let sint = referencia_sintetica();
    let caso = lotes_de_ranking(&sint).next().unwrap();
    let docs: Vec<&str> = caso.docs.iter().map(String::as_str).collect();
    let de_referencia = reranker().puntuar(&caso.consulta, &docs).unwrap();
    for hilos in [1usize, 3, 7] {
        let r = con_opciones(Opciones {
            hilos,
            ..Opciones::default()
        });
        assert_eq!(
            r.puntuar(&caso.consulta, &docs).unwrap(),
            de_referencia,
            "hilos={hilos}"
        );
    }
}

/// Puntuar un lote entero (las parejas comparten las pasadas por las capas lineales) debe dar
/// bit a bit lo mismo que puntuar cada pareja sola. Con una pareja más larga que el tope de
/// una pasada en medio, para ejercitar el corte de las pasadas.
#[test]
fn el_lote_en_pasadas_comunes_da_lo_mismo_que_pareja_a_pareja() {
    if sin_modelos::omitir_si_falta(
        "el_lote_en_pasadas_comunes_da_lo_mismo_que_pareja_a_pareja",
        &[GGUF_RERANKER],
    ) {
        return;
    }
    let sint = referencia_sintetica();
    let caso = lotes_de_ranking(&sint).next().unwrap();
    let largo = "palabra repetida de relleno ".repeat(260);
    let mut docs: Vec<&str> = caso.docs.iter().map(String::as_str).collect();
    docs.insert(docs.len() / 2, &largo);
    docs.push("");
    let juntas = reranker().puntuar(&caso.consulta, &docs).unwrap();
    assert_eq!(juntas.len(), docs.len());
    for (i, doc) in docs.iter().enumerate() {
        let sola = reranker().puntuar(&caso.consulta, &[*doc]).unwrap();
        assert_eq!(
            juntas[i].to_bits(),
            sola[0].to_bits(),
            "pareja {i}: en lote {} y sola {}",
            juntas[i],
            sola[0]
        );
    }
}

#[test]
fn uso_concurrente_da_lo_mismo_que_en_serie() {
    if sin_modelos::omitir_si_falta("uso_concurrente_da_lo_mismo_que_en_serie", &[GGUF_RERANKER]) {
        return;
    }
    let sint = referencia_sintetica();
    let caso = lotes_de_ranking(&sint).next().unwrap();
    let docs: Vec<String> = caso.docs.clone();
    let consulta = caso.consulta.clone();
    let esperado = {
        let d: Vec<&str> = docs.iter().map(String::as_str).collect();
        reranker().puntuar(&consulta, &d).unwrap()
    };
    let compartido = Arc::new(con_opciones(Opciones {
        hilos: 3,
        ..Opciones::default()
    }));
    let manejadores: Vec<_> = (0..4)
        .map(|_| {
            let (r, c, d) = (Arc::clone(&compartido), consulta.clone(), docs.clone());
            std::thread::spawn(move || {
                let v: Vec<&str> = d.iter().map(String::as_str).collect();
                r.puntuar(&c, &v).unwrap()
            })
        })
        .collect();
    for m in manejadores {
        assert_eq!(m.join().unwrap(), esperado);
    }
}

#[test]
fn errores_tipados_de_carga() {
    if sin_modelos::omitir_si_falta("errores_tipados_de_carga", &[GGUF_RERANKER]) {
        return;
    }
    let ruta = ruta_gguf_reranker();
    let invalida = |o: Opciones| {
        matches!(
            Reranker::cargar(&ruta, o),
            Err(ErrorReranker::Modelo(ErrorModelo::OpcionInvalida { .. }))
        )
    };
    assert!(invalida(Opciones {
        hilos: 0,
        ..Opciones::default()
    }));
    assert!(invalida(Opciones {
        contexto: 4,
        ..Opciones::default()
    }));
    assert!(invalida(Opciones {
        contexto: 8193,
        ..Opciones::default()
    }));
    assert!(matches!(
        Reranker::cargar(&ruta.with_extension("no-existe"), Opciones::default()),
        Err(ErrorReranker::Modelo(ErrorModelo::Inferencia(_)))
    ));
}

#[test]
fn un_embedding_no_se_acepta_como_reranker() {
    if sin_modelos::omitir_si_falta("un_embedding_no_se_acepta_como_reranker", &[GGUF]) {
        return;
    }
    // El GGUF de Qwen3-Embedding de las pruebas de embeddings no es un reranker BERT.
    let qwen = embeddings_comun::ruta_gguf();
    assert!(matches!(
        Reranker::cargar(&qwen, Opciones::default()),
        Err(ErrorReranker::Modelo(
            ErrorModelo::ModeloNoSoportado { .. } | ErrorModelo::Inferencia(_)
        ))
    ));
}

#[test]
fn el_lote_solo_cambia_las_parejas_de_mas_de_lote_tokens() {
    if sin_modelos::omitir_si_falta(
        "el_lote_solo_cambia_las_parejas_de_mas_de_lote_tokens",
        &[GGUF_RERANKER],
    ) {
        return;
    }
    let sint = referencia_sintetica();
    let como_node = con_opciones(Opciones {
        lote: 512,
        ..Opciones::default()
    });
    let puntuar = |r: &Reranker, etiqueta: &str| {
        let c = sint
            .puntuaciones
            .iter()
            .find(|c| c.etiqueta == etiqueta)
            .unwrap();
        let docs: Vec<&str> = c.docs.iter().map(String::as_str).collect();
        r.puntuar(&c.consulta, &docs).unwrap()[0]
    };
    // 500 tokens caben en un tramo: mismo resultado con y sin troceo.
    assert_eq!(
        puntuar(&como_node, "largo-500"),
        puntuar(reranker(), "largo-500")
    );
    // 800 tokens: el troceo de Node puntúa solo el último tramo y da otra cosa.
    let (troceado, entero) = (
        puntuar(&como_node, "largo-800"),
        puntuar(reranker(), "largo-800"),
    );
    eprintln!("largo-800: troceado como Node {troceado:.6}, secuencia entera {entero:.6}");
    assert!((troceado - entero).abs() > 0.1);
}
