//! Frontera de las pruebas del recall contra Node: convierte las `opciones` y el `entorno` que
//! serializó el oráculo (el `options` de `Retrieval.recall` y las variables con que se lanzó) en las
//! entradas con tipo del orquestador del motor, y lo llama. El orden de las etapas NO vive aquí: es
//! de `motor::recall::orquestador`.

use engram_motor::almacen::id::IdMemoria;
use engram_motor::almacen::memorias::por_id;
use engram_motor::almacen::{Almacen, Espacio};
use engram_motor::catalogo::entorno_de_node::{traducir, Traduccion};
use engram_motor::config::Config;
use engram_motor::error::ErrorRecall;
use engram_motor::json::{escribir, leer, Valor};
use engram_motor::recall::anclajes::umbrales_organicos;
use engram_motor::recall::{
    recuperar, refrescar_servidas, EntornoRecall, FilaRecall, OpcionesRecall, Puente,
    RespuestaRecall, VectorFijo,
};
use std::path::Path;

fn numero(o: &Valor, k: &str) -> Option<f64> {
    o.campo(k).and_then(Valor::como_numero)
}

fn texto(o: &Valor, k: &str) -> Option<String> {
    o.campo(k).and_then(Valor::como_texto).map(str::to_string)
}

fn booleano(o: &Valor, k: &str) -> Option<bool> {
    o.campo(k).and_then(Valor::como_booleano)
}

/// El entorno del caso (`caso.entorno` más la pendiente dual de `caso.pendiente`), con los umbrales
/// orgánicos de los anclajes del repositorio si están encendidos, como los lee Node.
pub fn entorno_de(caso: &Valor) -> EntornoRecall {
    entorno_en(caso, &Path::new(env!("CARGO_MANIFEST_DIR")).join("../data"))
}

/// Carpeta (dentro de `destino`) con el semilla del repositorio sin los anclajes CORTOS de D-580
/// (`*_corto`, `*_corta`): lo único que Node no conoce. Con ella el recall de Rust deriva su umbral
/// de A1/A2 como Node y la comparación es en igualdad.
pub fn anclajes_como_node(destino: &Path) -> std::path::PathBuf {
    let semilla =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../data/anchors-qwen-gguf.default.json");
    let Valor::Objeto(mut o) = leer(&std::fs::read_to_string(semilla).unwrap()).unwrap() else {
        panic!("el semilla de anclajes no es un objeto");
    };
    let cortos: Vec<String> = o
        .iter()
        .map(|(k, _)| k.to_string())
        .filter(|k| k.ends_with("_corto") || k.ends_with("_corta"))
        .collect();
    assert!(!cortos.is_empty(), "el semilla debe traer anclajes cortos");
    for k in &cortos {
        o.eliminar(k);
    }
    let dir = destino.join("anclajes-como-node");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("anchors-qwen-gguf.default.json"),
        escribir(&Valor::Objeto(o)).unwrap(),
    )
    .unwrap();
    dir
}

/// El entorno del caso tal como lo tenía Node (con la pendiente dual de `caso.pendiente`).
fn pares_de_node(caso: &Valor) -> Vec<(String, String)> {
    let mut pares: Vec<(String, String)> = caso
        .campo("entorno")
        .and_then(Valor::como_objeto)
        .unwrap()
        .iter()
        .map(|(k, v)| (k.to_string(), v.como_texto().unwrap().to_string()))
        .collect();
    if let Some(k) = caso.campo("pendiente").and_then(Valor::como_texto) {
        pares.push(("ENGRAM_DUAL_SIGMOID_K".to_string(), k.to_string()));
    }
    pares
}

/// ¿Tiene equivalente en Rust todo el entorno de Node del caso? (D-731: un `NaN` que Node
/// arrastraba o un valor fuera del rango del catálogo no lo tienen, y el caso no se compara.)
pub fn entorno_comparable(caso: &Valor) -> bool {
    pares_de_node(caso)
        .iter()
        .all(|(k, v)| traducir(k, v) != Traduccion::NoComparable)
}

/// [`entorno_de`] leyendo los anclajes de `anclajes`: permite comparar con Node en igualdad (una
/// carpeta con el semilla sin los anclajes cortos de D-580, que Node no conoce) y, aparte, medir la
/// divergencia con el semilla real.
pub fn entorno_en(caso: &Valor, anclajes: &Path) -> EntornoRecall {
    // Con el texto de mismo efecto en Rust (D-731); quien compara salta antes los casos que no lo
    // tienen ([`entorno_comparable`]).
    let pares: Vec<(String, String)> = pares_de_node(caso)
        .into_iter()
        .map(|(k, v)| match traducir(&k, &v) {
            Traduccion::Texto(t) => (k, t),
            Traduccion::NoComparable => (k, v),
        })
        .collect();
    let config = Config::desde_pares(pares);
    let organicos = umbrales_organicos(&config, anclajes);
    EntornoRecall::nuevo(config, organicos)
}

/// Las opciones de Node con tipo, con la traducción única del motor
/// ([`OpcionesRecall::desde_js`]).
pub fn opciones_de(o: &Valor) -> OpcionesRecall {
    OpcionesRecall::desde_js(o.como_objeto().unwrap())
}

/// El vector de la consulta del caso.
pub fn vector_de(caso: &Valor) -> Vec<f32> {
    caso.campo("vector")
        .and_then(Valor::como_lista)
        .unwrap()
        .iter()
        .map(|x| x.como_numero().unwrap() as f32)
        .collect()
}

/// `Retrieval.recall(vector, caso.opciones)` con `caso.entorno`, por el orquestador del motor. El
/// reloj es `opciones.now`; los casos que no lo fijan no dependen de él (sin pesos la recencia no
/// puntúa y van sin refresco), y entonces vale 0.
pub fn intentar_recall(
    almacen: &mut Almacen,
    caso: &Valor,
) -> Result<RespuestaRecall, ErrorRecall> {
    intentar_recall_con(almacen, caso, &entorno_de(caso))
}

/// [`intentar_recall`] con un entorno ya montado (ver [`entorno_en`]).
pub fn intentar_recall_con(
    almacen: &mut Almacen,
    caso: &Valor,
    entorno: &EntornoRecall,
) -> Result<RespuestaRecall, ErrorRecall> {
    let o = caso.campo("opciones").unwrap();
    let ahora = numero(o, "now").unwrap_or(0.0) as i64;
    let opciones = opciones_de(o);
    let mut r = recuperar(
        almacen,
        &VectorFijo(&vector_de(caso)),
        "",
        &opciones,
        entorno,
        ahora,
    )?;
    // D-730: el motor ya no cuenta la exposición; la cuenta quien sirve. Node la contaba dentro de
    // `Retrieval.recall` sobre todas las primarias devueltas, que es exactamente servirlo todo.
    refrescar_servidas(almacen, &mut r.filas, &opciones, entorno, ahora)?;
    Ok(r)
}

/// [`intentar_recall`] de un caso que no puede fallar.
pub fn recall_de(almacen: &mut Almacen, caso: &Valor) -> RespuestaRecall {
    intentar_recall(almacen, caso).unwrap()
}

/// La similitud de un anexo como la calcula Node (DA-2): cada componente del vector almacenado
/// redondeado a 6 decimales (`%f` de `vec_to_json`) y el producto en `f64`, de 0 a `n - 1`.
pub fn similitud_de_anexo_como_node(consulta: &[f32], vector: &[f32]) -> f64 {
    consulta.iter().zip(vector).fold(0.0, |s, (q, v)| {
        let v6: f64 = format!("{:.6}", f64::from(*v)).parse().unwrap();
        s + f64::from(*q) * v6
    })
}

/// La similitud que Node dio a la fila `f`: la del motor en el primario; en un anexo, la emulada
/// con DA-2, tras comprobar que la del motor dista de ella menos que la cota del redondeo a 6
/// decimales (`5e-7 · Σ|consulta[i]|`). Devuelve también esa distancia (0 en el primario).
pub fn similitud_como_node(
    almacen: &mut Almacen,
    consulta: &[f32],
    f: &FilaRecall,
    contexto: &str,
) -> (Option<f64>, f64) {
    if f.puente.is_none() {
        return (f.similitud, 0.0);
    }
    let id = f.memoria.id;
    let almacenado = almacen
        .leer(|l| Ok(l.vector(Espacio::Trigger, id)))
        .unwrap()
        .unwrap();
    let como_node = similitud_de_anexo_como_node(consulta, &almacenado);
    let cota = 5e-7 * consulta.iter().map(|q| f64::from(q.abs())).sum::<f64>();
    let d = (f.similitud.unwrap() - como_node).abs();
    assert!(d <= cota, "DA-2 fuera de cota ({d} > {cota}) en {contexto}");
    (Some(como_node), d)
}

/// Cota de la divergencia DA-13 (D-88, aceptada por el dueño): la z-sigmoide usa `exp_f64` y no
/// la exponencial de V8, y su puntuación puede separarse de Node como mucho estos ulp (medido:
/// 150 de 784 no salen al bit, con un máximo de 4). Todo lo demás se exige al bit y el orden
/// final, idéntico.
pub const COTA_ULP_ZSIGMOIDE: u64 = 4;

/// Distancia en unidades del último bit entre dos dobles del mismo signo.
pub fn ulps(a: f64, b: f64) -> u64 {
    (a.to_bits() as i64 - b.to_bits() as i64).unsigned_abs()
}

/// Igualdad con lo que serializó Node: números al bit (salvo el signo del cero, que JSON no
/// distingue en la práctica), lo demás por igualdad.
pub fn iguales(nuestro: &Valor, node: &Valor) -> bool {
    match (nuestro, node) {
        (Valor::Numero(a), Valor::Numero(b)) => {
            a.to_bits() == b.to_bits() || (*a == 0.0 && *b == 0.0)
        }
        _ => nuestro == node,
    }
}

/// La columna `c` de la fila de Node para la fila `f` del motor (el nombre de la propiedad del
/// objeto de Node; ausente = `null`). `similitud` es la que se compara (DA-2 emulada en un anexo,
/// ver [`similitud_como_node`]); la distancia de un anexo sale de ella, como en Node. Lo que no es
/// de puntuación ni de puente es una columna de la memoria.
pub fn columna(f: &FilaRecall, c: &str, similitud: Option<f64>) -> Valor {
    let numero = |x: Option<f64>| x.map_or(Valor::Nulo, Valor::Numero);
    let texto = |x: Option<&str>| x.map_or(Valor::Nulo, |t| Valor::Texto(t.to_string()));
    let (entidad, compartidas, idf, similitud_puente) = match &f.puente {
        Some(Puente::Entidad {
            entidad,
            compartidas,
            idf,
        }) => (
            Some(entidad.as_str()),
            Some(*compartidas as f64),
            *idf,
            None,
        ),
        Some(Puente::Semantico { similitud }) => (None, None, None, Some(*similitud)),
        None => (None, None, None, None),
    };
    match c {
        "id" => Valor::Numero(f.memoria.id.valor() as f64),
        "distance" if f.puente.is_some() => numero(similitud.map(|s| 1.0 - s)),
        "distance" => numero(f.distancia),
        "similarity" => numero(similitud),
        "sim_lesson" => numero(f.sim_leccion),
        "recency_score" => numero(f.recencia),
        "rrf_score" => numero(f.rrf),
        "lex_rank" => numero(f.rango_lexico.map(|r| r.get() as f64)),
        "score" => numero(f.puntuacion),
        "topic_boosted" => Valor::Booleano(f.reforzado),
        "reached_by" => texto(f.alcance),
        "bridge_entity" => texto(entidad),
        "shared_entities" => numero(compartidas),
        "bridge_idf" => numero(idf),
        "bridge_similarity" => numero(similitud_puente),
        "in_primary_topk" => f.en_top_k_primario.map_or(Valor::Nulo, Valor::Booleano),
        "supersede_chain" => f.cadena.as_ref().map_or(Valor::Nulo, |c| c.a_json()),
        _ => f
            .memoria
            .a_json()
            .campo(c)
            .cloned()
            .unwrap_or_else(|| panic!("columna desconocida: {c}")),
    }
}

/// Primera columna de `columnas` en que la fila del motor difiere de la de Node `n`.
pub fn primera_columna_distinta<'c>(
    f: &FilaRecall,
    n: &[Valor],
    columnas: &[&'c str],
    similitud: Option<f64>,
) -> Option<&'c str> {
    columnas
        .iter()
        .zip(n)
        .find(|(c, v)| !iguales(&columna(f, c, similitud), v))
        .map(|(c, _)| *c)
}

/// Los nombres de columna de la cabecera del oráculo (`cabecera.<clave>`).
pub fn columnas_de(referencia: &Valor, clave: &str) -> Vec<String> {
    referencia
        .campo("cabecera")
        .and_then(|c| c.campo(clave))
        .and_then(Valor::como_lista)
        .unwrap()
        .iter()
        .map(|c| c.como_texto().unwrap().to_string())
        .collect()
}

/// Compara el estado de la tabla que dejó Node (`[id, recall_count, last_recalled_at,
/// last_seen_at, interaction_richness]` por fila) con el del almacén del motor.
pub fn comparar_estado(almacen: &mut Almacen, estado: &[Valor], contexto: &str) {
    let numero = |x: Option<f64>| x.map_or(Valor::Nulo, Valor::Numero);
    almacen
        .leer(|l| {
            for fila in estado {
                let n = fila.como_lista().unwrap();
                let id = IdMemoria::nuevo(n[0].como_numero().unwrap() as i64).unwrap();
                let m = por_id(l, id)?.unwrap();
                let nuestro = [
                    numero(m.recall_count),
                    numero(m.last_recalled_at.map(|t| t as f64)),
                    numero(m.last_seen_at.map(|t| t as f64)),
                    numero(m.interaction_richness),
                ];
                let bien = nuestro.iter().zip(&n[1..]).all(|(a, b)| iguales(a, b));
                assert!(
                    bien,
                    "estado de la memoria {id:?} tras {contexto}: {m:?} frente a {n:?}"
                );
            }
            Ok(())
        })
        .unwrap();
}
