#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Prueba DIFERENCIAL de punta a punta del recall: el orquestador del motor
//! (`motor::recall::recuperar`) contra el `Retrieval.recall()` REAL de Node..
//!
//! `tests/datos/gen_recall_orquestador.mjs` crea con el almacén de Node dos bases completas (vectores
//! de trigger y de lesson con 6 decimales exactos, entidades, aristas semánticas, PMI en una,
//! cadenas de supersesión, dial de la profundidad en `corpus_meta`, legible en una y basura en la
//! otra) y ejecuta en cada una una SECUENCIA de recalls con refresco que recorre las palancas y los
//! valores por defecto que resuelve el entorno. Rust abre la copia inicial de cada base, repite la
//! secuencia y compara la respuesta ENTERA (cada columna de puntuación, de puente y de la memoria,
//! el orden, los anexos y el metadato `autoDepth`), los errores de opción con su mensaje y el estado
//! que el refresco deja en la tabla, al bit. Ningún aviso de degradación debe encenderse.
//!
//! Divergencias catalogadas: DA-2 en la similitud de los anexos (se emula y se acota, como en la
//! prueba de expansiones); DA-13 en la puntuación con z-sigmoide (como mucho
//! `COTA_ULP_ZSIGMOIDE` ulp, con el orden idéntico); las columnas `type`, `due_at` y `cue_kind` que la fila de un anexo de
//! Node no trae (se cuentan); y D-95, la basura en `MCP_MEMORY_DEFAULT_TOP_K` o
//! `MCP_MEMORY_DEFAULT_THRESHOLD`, con la que Node devuelve una lista vacía (`NaN`) y el motor usa
//! el valor por defecto: el caso marcado se compara con lo que Node da en el caso siguiente, el
//! mismo recall sin la variable.
//!
//! D-580 (umbral por defecto del recall, solo de Rust): el semilla del repositorio trae anclajes
//! cortos y con ellos el suelo de un recall sin `threshold` y con `ENGRAM_ORGANIC_THRESHOLDS` queda
//! muy por debajo del de Node (derivado de A1/A2 largos) y se aplica el corte relativo. Para que
//! la prueba vigile el orquestador y no esa divergencia, la comparación con Node lee los anclajes
//! del semilla SIN los cortos (`anclajes_como_node`); la divergencia la cubre aparte
//! `umbral_por_defecto_de_rust_es_mas_laxo_que_el_de_node`.
//!
//! Oráculo CONGELADO: `tests/datos/recall_orquestador_node.json`, grabado el 2026-12-10 con `congelar_bases.mjs` a partir de
//! `gen_recall_orquestador.mjs` (Node 24): la referencia que escribía el generador y sus bases como volcados que
//! `comun::congelado::cargar_bases` reconstruye en la carpeta de la prueba. Ya no lanza `node`; tras
//! borrarlo el JSON se mantiene como los vectores del instalador (D-369): se edita a propósito revisando
//! el diff. Plataforma: independiente.

mod comun;

use comun::congelado::cargar_bases;
use comun::recall::{
    anclajes_como_node, columnas_de, comparar_estado, entorno_en, intentar_recall_con,
    primera_columna_distinta, similitud_como_node, ulps, vector_de, COTA_ULP_ZSIGMOIDE,
};
use comun::{dir_temporal, Limpieza};
use engram_motor::almacen::{Almacen, Opciones};
use engram_motor::config::Config;
use engram_motor::error::ErrorRecall;
use engram_motor::json::{escribir, leer, Valor};
use engram_motor::recall::anclajes::umbrales_organicos;
use engram_motor::recall::umbrales_organicos::MARGEN_SOBRE_EL_RUIDO_CORTO;
use engram_motor::recall::RespuestaRecall;
use std::collections::BTreeMap;

/// Columnas que la fila de un anexo de Node no trae (su `SELECT` no las lee).
const AUSENTES_EN_ANEXOS: [&str; 3] = ["type", "due_at", "cue_kind"];

/// Recuento de lo comparado, para exigir cobertura al final.
#[derive(Default)]
struct Cobertura {
    filas: usize,
    anexos: usize,
    errores: usize,
    divergencias: usize,
    metas: usize,
    ausentes: usize,
    da2_max: f64,
    zsig_fuera_de_bit: usize,
    zsig_max_ulps: u64,
}

/// Lo fijo de una comparación: las columnas de Node, su marca de ausente y si la llamada puntúa con
/// z-sigmoide (DA-13).
struct Marco<'a> {
    columnas: &'a [&'a str],
    ausente: &'a Valor,
    zsigmoide: bool,
}

/// ¿Puntúa el caso con la z-sigmoide (modo dual sin `fusion: 'convex'`)?
fn con_zsigmoide(caso: &Valor) -> bool {
    caso.campo("opciones")
        .and_then(|o| o.campo("dual"))
        .is_some_and(|d| d.campo("fusion").and_then(Valor::como_texto) != Some("convex"))
}

/// Compara la respuesta del motor con las filas y el metadato de Node.
fn comparar_respuesta(
    almacen: &mut Almacen,
    r: &RespuestaRecall,
    node: &Valor,
    vector: &[f32],
    marco: &Marco<'_>,
    contexto: &str,
    cob: &mut Cobertura,
) {
    assert!(!r.avisos.alguno(), "avisos en {contexto}: {:?}", r.avisos);
    let esperado = node.campo("filas").and_then(Valor::como_lista).unwrap();
    assert_eq!(r.filas.len(), esperado.len(), "cuántas filas en {contexto}");
    for (j, (f, n)) in r.filas.iter().zip(esperado).enumerate() {
        let lugar = format!("la fila {j} de {contexto}");
        let (similitud, d) = similitud_como_node(almacen, vector, f, &lugar);
        cob.da2_max = cob.da2_max.max(d);
        // Las ausentes de Node en un anexo se cuentan y se sacan de la comparación.
        let n = n.como_lista().unwrap();
        let (mut cols, mut vals) = (Vec::new(), Vec::new());
        for (c, v) in marco.columnas.iter().zip(n) {
            if marco.zsigmoide && *c == "score" && f.puente.is_none() {
                let d = ulps(f.puntuacion.unwrap(), v.como_numero().unwrap());
                assert!(d <= COTA_ULP_ZSIGMOIDE, "DA-13: {d} ulp en {lugar}");
                cob.zsig_fuera_de_bit += usize::from(d > 0);
                cob.zsig_max_ulps = cob.zsig_max_ulps.max(d);
            } else if v == marco.ausente {
                assert!(
                    f.puente.is_some() && AUSENTES_EN_ANEXOS.contains(c),
                    "«{c}» ausente en Node fuera de un anexo en {lugar}"
                );
                cob.ausentes += 1;
            } else {
                cols.push(*c);
                vals.push(v.clone());
            }
        }
        let distinta = primera_columna_distinta(f, &vals, &cols, similitud);
        assert!(
            distinta.is_none(),
            "«{}» distinto en {lugar}: {f:?} frente a {n:?}",
            distinta.unwrap_or_default()
        );
        cob.anexos += usize::from(f.puente.is_some());
    }
    let meta = r.profundidad.as_ref().map_or(Valor::Nulo, |m| m.a_json());
    let meta_node = node.campo("auto_depth").unwrap();
    assert_eq!(
        escribir(&meta).unwrap(),
        escribir(meta_node).unwrap(),
        "autoDepth en {contexto}"
    );
    cob.metas += usize::from(!meta_node.es_nulo());
    cob.filas += r.filas.len();
}

#[test]
fn recall_de_punta_a_punta_como_el_de_node() {
    let dir = dir_temporal("recall-orquestador");
    // Declarada antes que las bases: se suelta DESPUÉS (en Windows un fichero abierto no se borra).
    let _limpieza = Limpieza(dir.clone());
    let referencia = cargar_bases("recall_orquestador_node.json", &dir);
    let columnas: Vec<String> = columnas_de(&referencia, "puntuacion")
        .into_iter()
        .chain(columnas_de(&referencia, "memoria"))
        .collect();
    let columnas: Vec<&str> = columnas.iter().map(String::as_str).collect();
    let ausente = referencia
        .campo("cabecera")
        .and_then(|c| c.campo("ausente"))
        .unwrap()
        .clone();
    let recalls = referencia
        .campo("recalls")
        .and_then(Valor::como_lista)
        .unwrap();
    let anclajes = anclajes_como_node(&dir);
    let mut bases: BTreeMap<String, Almacen> = BTreeMap::new();
    let mut cob = Cobertura::default();
    for (i, caso) in recalls.iter().enumerate() {
        let nombre = caso.campo("base").and_then(Valor::como_texto).unwrap();
        let almacen = bases.entry(nombre.to_string()).or_insert_with(|| {
            Almacen::abrir(Opciones::nuevas(dir.join(format!("{nombre}-inicial.db"))))
                .unwrap()
                .0
        });
        let contexto = format!(
            "recall {i} ({nombre}, {}): {} {}",
            caso.campo("consulta").and_then(Valor::como_texto).unwrap(),
            escribir(caso.campo("opciones").unwrap()).unwrap(),
            escribir(caso.campo("entorno").unwrap()).unwrap(),
        );
        let vector = vector_de(caso);
        let resultado = intentar_recall_con(almacen, caso, &entorno_en(caso, &anclajes));
        match caso.campo("error").and_then(Valor::como_texto) {
            Some(mensaje) => {
                match resultado {
                    Err(ErrorRecall::Opcion(e)) => {
                        assert_eq!(e.to_string(), mensaje, "mensaje en {contexto}");
                    }
                    otro => panic!("se esperaba el error «{mensaje}» en {contexto}: {otro:?}"),
                }
                cob.errores += 1;
            }
            None => {
                // D-95: la basura del entorno se compara con el caso siguiente (sin la variable).
                let node = if caso.campo("divergencia").is_some_and(|d| !d.es_nulo()) {
                    let n = caso.campo("filas").and_then(Valor::como_lista).unwrap();
                    assert!(
                        n.is_empty(),
                        "Node con basura en el entorno ya no da vacío: {contexto}"
                    );
                    cob.divergencias += 1;
                    &recalls[i + 1]
                } else {
                    caso
                };
                let r = resultado.unwrap_or_else(|e| panic!("{contexto}: {e}"));
                let marco = Marco {
                    columnas: &columnas,
                    ausente: &ausente,
                    zsigmoide: con_zsigmoide(caso),
                };
                comparar_respuesta(almacen, &r, node, &vector, &marco, &contexto, &mut cob);
            }
        }
        let estado = caso.campo("estado").and_then(Valor::como_lista).unwrap();
        comparar_estado(almacen, estado, &contexto);
    }
    eprintln!(
        "{} recalls, {} filas, {} anexos, {} errores, {} divergencias D-95, {} metas autoDepth, {} columnas ausentes en anexos, DA-2 máx {:e}, DA-13 {} puntuaciones fuera del bit (máx {} ulp)",
        recalls.len(),
        cob.filas,
        cob.anexos,
        cob.errores,
        cob.divergencias,
        cob.metas,
        cob.ausentes,
        cob.da2_max,
        cob.zsig_fuera_de_bit,
        cob.zsig_max_ulps
    );
    assert!(
        recalls.len() >= 40
            && cob.filas >= 500
            && cob.anexos >= 20
            && cob.errores == 2
            && cob.divergencias == 2
            && cob.metas >= 3
    );
}

/// D-580: sin `threshold` y con anclajes orgánicos, Rust deriva el suelo de los anclajes cortos del
/// semilla (A1c.p95 + margen) y Node de los largos, así que Rust deja pasar más. Cada caso de esa
/// clase se ejecuta sobre una copia limpia de la base con ambos juegos de anclajes y se exige que
/// el suelo de Rust sea el de D-580, que Rust nunca devuelva un primario por debajo de él y que en
/// algún caso devuelva más filas que con los anclajes de Node (ahí Node da 0).
#[test]
fn umbral_por_defecto_de_rust_es_mas_laxo_que_el_de_node() {
    let dir = dir_temporal("recall-orquestador-d580");
    let _limpieza = Limpieza(dir.clone());
    let referencia = cargar_bases("recall_orquestador_node.json", &dir);
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../data");
    let como_node = anclajes_como_node(&dir);
    let organico = Config::desde_pares([("ENGRAM_ORGANIC_THRESHOLDS", "1")]);
    let suelo = umbrales_organicos(&organico, &repo).unwrap().recall.base;
    let semilla =
        leer(&std::fs::read_to_string(repo.join("anchors-qwen-gguf.default.json")).unwrap())
            .unwrap();
    let a1c_p95 = semilla
        .campo("A1c_ruido_corto")
        .and_then(|a| a.campo("p95"))
        .and_then(Valor::como_numero)
        .unwrap();
    assert!(
        (suelo - (a1c_p95 + MARGEN_SOBRE_EL_RUIDO_CORTO)).abs() < 1e-9,
        "suelo {suelo}"
    );
    let (mut casos, mut con_mas) = (0, 0);
    let recalls = referencia
        .campo("recalls")
        .and_then(Valor::como_lista)
        .unwrap();
    for (i, caso) in recalls.iter().enumerate() {
        let entorno = caso.campo("entorno").unwrap();
        if entorno.campo("ENGRAM_ORGANIC_THRESHOLDS").is_none()
            || caso
                .campo("opciones")
                .and_then(|o| o.campo("threshold"))
                .is_some()
            || caso.campo("error").and_then(Valor::como_texto).is_some()
        {
            continue;
        }
        let nombre = caso.campo("base").and_then(Valor::como_texto).unwrap();
        let mut filas = [0usize; 2];
        for (k, anclajes) in [&como_node, &repo].into_iter().enumerate() {
            let copia = dir.join(format!("{nombre}-{i}-{k}.db"));
            std::fs::copy(dir.join(format!("{nombre}-inicial.db")), &copia).unwrap();
            let mut almacen = Almacen::abrir(Opciones::nuevas(copia)).unwrap().0;
            let r = intentar_recall_con(&mut almacen, caso, &entorno_en(caso, anclajes)).unwrap();
            for f in r.filas.iter().filter(|f| k == 1 && f.puente.is_none()) {
                assert!(
                    f.similitud.is_some_and(|s| s >= suelo),
                    "bajo el suelo D-580 en recall {i}"
                );
            }
            filas[k] = r.filas.len();
        }
        casos += 1;
        con_mas += usize::from(filas[1] > filas[0]);
    }
    assert!(
        casos >= 2 && con_mas >= 1,
        "casos {casos}, con más filas {con_mas}"
    );
}
