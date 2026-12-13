#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Prueba DIFERENCIAL de la puntuación y el reordenado del recall contra Node.
//!
//! - `reordenado_como_stage_reorder`: `stageReorder` de `src/core/ScoringPipeline.js` importado y
//!   llamado con miles de listas al azar (empates exactos, bordes de banda, `NaN`, anchos
//!   raros, listas vacías y de uno) frente a [`reordenar`].
//! - `puntuacion_como_retrieval`: la puntuación EN LÍNEA de `Retrieval.recall()` (recencia,
//!   combinada, dual, RRF, refuerzo y su composición) no se puede importar; el generador
//!   `tests/datos/gen_recall_puntuacion.mjs` ejecuta el `recall()` REAL sobre bases sintéticas y
//!   guarda, por candidato, las entradas crudas y lo que Node calculó, en su orden final. Aquí se
//!   alimentan [`puntuar_pool`] y [`reordenar`] con esas entradas y se compara al bit (f64) y el
//!   orden. Única excepción, la z-sigmoide dual (D-88): coincide hasta pocas unidades del último
//!   bit porque la exponencial es la propia y no la de V8; se mide y se acota.
//!
//! Oráculo CONGELADO: `tests/datos/recall_puntuacion_diferencial_node.json`, grabado el 2026-12-10
//! con `congelar_llamadas.mjs` (Node 24) a partir de las entradas de esta misma prueba (semilla
//! fija). Ya no lanza `node`; tras borrarlo el JSON se mantiene como los vectores del instalador
//! (D-369): se edita a propósito revisando el diff. Plataforma: independiente.

mod comun;

const ORACULO: &str = "recall_puntuacion_diferencial_node.json";

use comun::congelado::evaluar_modulo;
use comun::recall::{entorno_comparable, entorno_de, opciones_de, ulps, COTA_ULP_ZSIGMOIDE};
use comun::Azar;
use engram_motor::almacen::id::IdMemoria;
use engram_motor::json::{leer, Objeto, Valor};
use engram_motor::recall::{
    puntuar_pool, reordenar, AjustesPuntuacion, AnclaDeRecencia, CanalDual, CanalRrf,
    EstadoPersistido, FilaPuntuable, Fusion, Llamada, OrdenDeSalida, Palancas, Reordenable,
    Reordenado,
};
use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::path::Path;

// ── Ayudantes ────────────────────────────────────────────────────────────────────────────────

/// Número de JSON (`null` = `NaN`, `"inf"`/`"-inf"` = infinitos).
fn num(v: &Valor) -> f64 {
    match v {
        Valor::Texto(t) if t == "inf" => f64::INFINITY,
        Valor::Texto(t) if t == "-inf" => f64::NEG_INFINITY,
        _ => v.como_numero().unwrap_or(f64::NAN),
    }
}

fn a_json(x: f64) -> Valor {
    if x.is_nan() {
        Valor::Nulo
    } else if x.is_infinite() {
        Valor::Texto(if x > 0.0 { "inf" } else { "-inf" }.to_string())
    } else {
        Valor::Numero(x)
    }
}

/// Igualdad al bit con lo que serializó Node: `null` es `NaN` y `JSON.stringify(-0)` es `0`.
fn mismo_bit(nuestro: f64, node: &Valor) -> bool {
    match node.como_numero() {
        None => nuestro.is_nan(),
        Some(n) => nuestro.to_bits() == n.to_bits() || (nuestro == 0.0 && n == 0.0),
    }
}

// ── Reordenado frente a `stageReorder` ───────────────────────────────────────────────────────

struct Item {
    i: usize,
    s: f64,
    p: f64,
    c: i64,
    u: i64,
}

impl Reordenable for Item {
    fn similitud(&self) -> f64 {
        self.s
    }
    fn puntuacion(&self) -> f64 {
        self.p
    }
    fn creada_ms(&self) -> i64 {
        self.c
    }
    fn actualizada_ms(&self) -> i64 {
        self.u
    }
}

const ORDENES: [&str; 4] = [
    "similarity",
    "created_at_desc",
    "created_at_asc",
    "updated_at_desc",
];

#[test]
fn reordenado_como_stage_reorder() {
    let mut az = Azar::new(0x0005_C02E);
    let mut casos = Vec::new();
    for _ in 0..3000 {
        let n = match az.hasta(10) {
            0 => az.hasta(3),
            1..=7 => az.hasta(120),
            _ => 120 + az.hasta(800),
        };
        let ancho = *az.elegir(&[0.03, 0.03, 0.03, 0.05, 0.1, 0.25, 0.0, f64::NAN]);
        let pct_nan = *az.elegir(&[0, 0, 0, 3, 20]);
        let paso = if ancho.is_finite() && ancho > 0.0 {
            ancho
        } else {
            0.03
        };
        let filas: Vec<[f64; 4]> = (0..n)
            .map(|_| {
                let s = match az.hasta(4) {
                    // Bordes exactos de banda, como los calcularía cualquier llamador.
                    0 => az.hasta(34) as f64 * paso,
                    1 => az.hasta(8) as f64 / 8.0,
                    _ => az.hasta(1000) as f64 / 1000.0,
                };
                let p = if az.chance(50) {
                    az.hasta(5) as f64 / 4.0
                } else {
                    (az.siguiente() >> 11) as f64 / (1u64 << 53) as f64
                };
                let s = if az.chance(pct_nan) { f64::NAN } else { s };
                let p = if az.chance(pct_nan) { f64::NAN } else { p };
                let c = 1_780_000_000_000.0 + az.hasta(20) as f64 * 1000.0;
                let u = c + az.hasta(3) as f64 * 1000.0;
                [s, p, c, u]
            })
            .collect();
        casos.push((
            az.chance(40),
            ancho,
            az.chance(40),
            *az.elegir(&ORDENES),
            filas,
        ));
    }
    let json = Valor::Lista(
        casos
            .iter()
            .map(|(b, ancho, rr, ob, filas)| {
                Valor::Objeto(Objeto::desde_pares(vec![
                    ("b".to_string(), Valor::Booleano(*b)),
                    ("band".to_string(), a_json(*ancho)),
                    ("rr".to_string(), Valor::Booleano(*rr)),
                    ("ob".to_string(), Valor::Texto(ob.to_string())),
                    (
                        "f".to_string(),
                        Valor::Lista(
                            filas
                                .iter()
                                .map(|f| Valor::Lista(f.iter().map(|x| a_json(*x)).collect()))
                                .collect(),
                        ),
                    ),
                ]))
            })
            .collect(),
    );
    let node = evaluar_modulo(
        ORACULO,
        "src/core/ScoringPipeline.js",
        "const num = (x) => x === null ? NaN : x === 'inf' ? Infinity : x === '-inf' ? -Infinity : x;
         const filtered = caso.f.map((f, i) => ({ id: i, similarity: num(f[0]), score: num(f[1]), created_at: f[2], updated_at: f[3] }));
         const ctx = { filtered, cfg: { banded: caso.b, BAND: num(caso.band), needsRerank: caso.rr, order_by: caso.ob } };
         m.stageReorder(ctx);
         return ctx.filtered.map((r) => r.id);",
        &json,
    );
    let mut distintos = 0;
    for ((b, ancho, rr, ob, filas), esperado) in casos.iter().zip(node.como_lista().unwrap()) {
        let mut items: Vec<Item> = filas
            .iter()
            .enumerate()
            .map(|(i, f)| Item {
                i,
                s: f[0],
                p: f[1],
                c: f[2] as i64,
                u: f[3] as i64,
            })
            .collect();
        let palancas = Palancas {
            pesos: *rr,
            ..Palancas::default()
        };
        let criterio = Reordenado::elegir(
            *b,
            *ancho,
            &palancas,
            OrdenDeSalida::desde_opcion(Some(ob)).unwrap(),
        );
        reordenar(&mut items, &criterio);
        let nuestro: Vec<f64> = items.iter().map(|x| x.i as f64).collect();
        let esperado: Vec<f64> = esperado
            .como_lista()
            .unwrap()
            .iter()
            .map(|x| x.como_numero().unwrap())
            .collect();
        if nuestro != esperado {
            distintos += 1;
        }
    }
    eprintln!("stageReorder: {} casos, distintos {distintos}", casos.len());
    assert_eq!(distintos, 0);
}

// ── Puntuación frente a `Retrieval.recall()` ─────────────────────────────────────────────────

/// Una fila del pool tal como la anotó el generador (columnas de `cabecera.columnas`).
struct Fila {
    id: IdMemoria,
    distancia: f64,
    creada: i64,
    actualizada: i64,
    ultimo_recall: Option<i64>,
    ultimo_uso: Option<i64>,
    volatilidad: Option<f64>,
    importancia: Option<f64>,
    utilidad: Option<f64>,
    topic: Option<String>,
    /// La puntuación que calculamos aquí (la que lee el reordenado).
    puntuacion: f64,
    /// Fila cruda de Node.
    node: Vec<Valor>,
}

impl FilaPuntuable for Fila {
    fn id(&self) -> IdMemoria {
        self.id
    }
    fn similitud_knn(&self) -> f64 {
        1.0 - self.distancia
    }
    fn similitud(&self) -> f64 {
        1.0 - self.distancia
    }
    fn creada_ms(&self) -> i64 {
        self.creada
    }
    fn ultimo_recall_ms(&self) -> Option<i64> {
        self.ultimo_recall
    }
    fn ultimo_uso_ms(&self) -> Option<i64> {
        self.ultimo_uso
    }
    fn volatilidad(&self) -> Option<f64> {
        self.volatilidad
    }
    fn importancia(&self) -> Option<f64> {
        self.importancia
    }
    fn utilidad(&self) -> Option<f64> {
        self.utilidad
    }
    fn topic(&self) -> Option<&str> {
        self.topic.as_deref()
    }
}

impl Reordenable for Fila {
    fn similitud(&self) -> f64 {
        1.0 - self.distancia
    }
    fn puntuacion(&self) -> f64 {
        self.puntuacion
    }
    fn creada_ms(&self) -> i64 {
        self.creada
    }
    fn actualizada_ms(&self) -> i64 {
        self.actualizada
    }
}

/// Columnas (índices de `cabecera.columnas`).
const ID: usize = 0;
const DISTANCIA: usize = 1;
const SIMILITUD: usize = 2;
const SIM_LECCION: usize = 3;
const LEX_RANK: usize = 12;
const RECENCIA: usize = 13;
const RRF: usize = 14;
const SCORE: usize = 15;
const BOOSTED: usize = 16;

/// Lo que se cuenta al comparar.
#[derive(Default, Debug)]
struct Cuenta {
    recalls: usize,
    candidatos: usize,
    exactos_distintos: usize,
    zsig_candidatos: usize,
    zsig_no_al_bit: usize,
    zsig_max_ulps: u64,
    orden_distinto: usize,
    orden_distinto_zsig: usize,
}

fn fila(celdas: &[Valor]) -> Fila {
    let entero = |i: usize| celdas[i].como_numero().map(|x| x as i64);
    Fila {
        id: IdMemoria::desde_js(celdas[ID].como_numero().unwrap()).unwrap(),
        distancia: celdas[DISTANCIA].como_numero().unwrap(),
        creada: entero(4).unwrap(),
        actualizada: entero(5).unwrap(),
        ultimo_recall: entero(6),
        ultimo_uso: entero(7),
        volatilidad: celdas[8].como_numero(),
        importancia: celdas[9].como_numero(),
        utilidad: celdas[10].como_numero(),
        topic: celdas[11].como_texto().map(str::to_string),
        puntuacion: f64::NAN,
        node: celdas.to_vec(),
    }
}

/// Compara un recall (cada candidato y el orden final) y lo acumula en `cuenta`.
fn comparar_recall(caso: &Valor, cuenta: &mut Cuenta) {
    let o = caso.campo("opciones").unwrap();
    let opciones = opciones_de(o);
    let r = Llamada::resolver(
        &opciones,
        &entorno_de(caso),
        &EstadoPersistido::default(),
        1024,
    )
    .unwrap();
    // Orden del KNN: distancia ascendente (el generador garantiza que no se repite).
    let mut pool: Vec<Fila> = caso
        .campo("filas")
        .and_then(Valor::como_lista)
        .unwrap()
        .iter()
        .map(|f| fila(f.como_lista().unwrap()))
        .collect();
    let orden_node: Vec<IdMemoria> = pool.iter().map(|f| f.id).collect();
    pool.sort_by(|a, b| a.distancia.total_cmp(&b.distancia));

    let con_leccion: Vec<IdMemoria> = caso
        .campo("con_leccion")
        .and_then(Valor::como_lista)
        .unwrap()
        .iter()
        .map(|x| IdMemoria::desde_js(x.como_numero().unwrap()).unwrap())
        .collect();
    let similitudes_leccion: HashMap<IdMemoria, f64> = pool
        .iter()
        .filter(|f| con_leccion.contains(&f.id))
        // Sin dual Node no anota `sim_lesson` (y aquí no se usa).
        .filter_map(|f| Some((f.id, f.node[SIM_LECCION].como_numero()?)))
        .collect();
    let rangos_lexicos: HashMap<IdMemoria, NonZeroUsize> = pool
        .iter()
        .filter_map(|f| {
            let r = f.node[LEX_RANK].como_numero()?;
            Some((f.id, NonZeroUsize::new(r as usize)?))
        })
        .collect();
    let ajustes = AjustesPuntuacion {
        ahora_ms: o.campo("now").and_then(Valor::como_numero).unwrap(),
        ancla: AnclaDeRecencia::desde_desacople(r.desacople),
        pesos: r.pesos,
        dual: r.dual.map(|a| CanalDual {
            ajustes: a,
            similitudes_leccion: &similitudes_leccion,
        }),
        rrf: r.texto_rrf.map(|_| CanalRrf {
            k: r.k_rrf,
            rangos_lexicos: &rangos_lexicos,
        }),
        refuerzo: r.refuerzo.as_ref(),
    };
    let puntuaciones = puntuar_pool(&pool, &ajustes);
    // La z-sigmoide entra en la puntuación salvo que el RRF la sustituya.
    let zsig = r.dual.is_some_and(|d| d.fusion == Fusion::ZSigmoide) && r.texto_rrf.is_none();

    cuenta.recalls += 1;
    for (f, p) in pool.iter_mut().zip(&puntuaciones) {
        cuenta.candidatos += 1;
        let n = &f.node;
        let mut bien = mismo_bit(1.0 - f.distancia, &n[SIMILITUD])
            && mismo_bit(p.recencia, &n[RECENCIA])
            && p.reforzado == n[BOOSTED].como_booleano().unwrap()
            && p.rango_lexico.map(|x| x.get() as f64) == n[LEX_RANK].como_numero();
        bien &= match p.sim_leccion {
            Some(s) => mismo_bit(s, &n[SIM_LECCION]),
            None => n[SIM_LECCION].es_nulo(),
        };
        bien &= match p.rrf {
            Some(x) => mismo_bit(x, &n[RRF]),
            None => n[RRF].es_nulo(),
        };
        if zsig {
            cuenta.zsig_candidatos += 1;
            let esperado = num(&n[SCORE]);
            if !mismo_bit(p.puntuacion, &n[SCORE]) {
                cuenta.zsig_no_al_bit += 1;
                let d = ulps(p.puntuacion, esperado);
                cuenta.zsig_max_ulps = cuenta.zsig_max_ulps.max(d);
                bien &= d <= COTA_ULP_ZSIGMOIDE;
            }
        } else {
            bien &= mismo_bit(p.puntuacion, &n[SCORE]);
        }
        if !bien {
            cuenta.exactos_distintos += 1;
            if cuenta.exactos_distintos <= 3 {
                eprintln!("distinto: {:?} frente a {:?}", p, n);
            }
        }
        f.puntuacion = p.puntuacion;
    }

    reordenar(&mut pool, &r.criterio);
    let nuestro: Vec<IdMemoria> = pool.iter().map(|f| f.id).collect();
    if nuestro != orden_node {
        if zsig {
            cuenta.orden_distinto_zsig += 1;
        } else {
            cuenta.orden_distinto += 1;
        }
    }
}

#[test]
fn puntuacion_como_retrieval() {
    let ruta =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/datos/recall_puntuacion_node.json");
    let texto = std::fs::read_to_string(&ruta).unwrap_or_else(|e| {
        panic!(
            "falta {} (node motor/tests/datos/gen_recall_puntuacion.mjs): {e}",
            ruta.display()
        )
    });
    let raiz = leer(&texto).unwrap();
    let casos = raiz.campo("casos").and_then(Valor::como_lista).unwrap();
    let mut cuenta = Cuenta::default();
    let mut no_comparables = 0;
    for caso in casos {
        // D-731: sin equivalente en Rust (un `NaN` que Node arrastraba) el caso no se compara.
        if !entorno_comparable(caso) {
            no_comparables += 1;
            continue;
        }
        comparar_recall(caso, &mut cuenta);
    }
    assert!(no_comparables >= 1, "D-731 sin ejercer");
    eprintln!("{cuenta:?}");
    assert!(cuenta.candidatos >= 3000, "referencia demasiado pequeña");
    assert_eq!(cuenta.exactos_distintos, 0);
    assert_eq!(cuenta.orden_distinto, 0);
    assert_eq!(cuenta.orden_distinto_zsig, 0);
    assert!(cuenta.zsig_max_ulps <= COTA_ULP_ZSIGMOIDE);
}
