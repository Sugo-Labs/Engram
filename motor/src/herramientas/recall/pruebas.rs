//! El reparto «entero o índice» por la nota del reordenador, de punta a punta por la herramienta
//! `recall`: almacén real, embebedor sintético y un reordenador de doble que puntúa por palabra
//! clave del trigger (sin modelo). El planificador puro tiene sus pruebas en `formato::spark`.

use super::recall;
use crate::almacen::pruebas_comunes::Carpeta;
use crate::almacen::IdMemoria;
use crate::almacen::{Almacen, Opciones};
use crate::config::Config;
use crate::demonio::sesiones::{Ambito, Origen};
use crate::error::ErrorReranker;
use crate::herramientas::diferencial::dobles::EmbebedorSintetico;
use crate::herramientas::{
    ejecutar, Contexto, EntornoHerramientas, Herramienta, PresupuestoAuto, RepasoEnMemoria,
    Respuesta, SesionDeRender, SinColmena,
};
use crate::json::{self, Valor};
use crate::reranker::proveedor::{Puntuador, SinReranker};
use std::collections::HashSet;
use std::sync::Mutex;

/// Palabras clave de los cinco recuerdos, en el orden en que el doble las puntúa.
const CLAVES: [(&str, f32); 5] = [
    ("alfa", 0.6),
    ("beta", 0.003),
    ("gamma", 0.2),
    ("delta", 0.0001),
    ("epsilon", 0.5),
];

/// Puntúa cada documento por la palabra clave que contiene.
struct PorClave;

impl Puntuador for PorClave {
    fn puntuar(&self, _: &str, documentos: &[&str]) -> Result<Vec<f32>, ErrorReranker> {
        Ok(documentos
            .iter()
            .map(|d| {
                CLAVES
                    .iter()
                    .find(|(c, _)| d.contains(c))
                    .map_or(0.0, |(_, n)| *n)
            })
            .collect())
    }
}

struct SesionVacia;
impl SesionDeRender for SesionVacia {
    fn servidos(&self) -> HashSet<IdMemoria> {
        HashSet::new()
    }
    fn cabecera_mostrada(&self) -> bool {
        false
    }
    fn anotar(&self, _: &[IdMemoria]) {}
}

struct SinTope;
impl PresupuestoAuto for SinTope {
    fn limites(&self) -> (u32, u32) {
        (0, 0)
    }
    fn reservar(&self) -> bool {
        false
    }
    fn devolver(&self) {}
}

fn json(t: &str) -> Valor {
    json::leer(t).unwrap()
}

/// Corpus de cinco recuerdos cuyo trigger lleva su clave y una lección `leccion-<clave>`.
fn corpus(carpeta: &Carpeta) -> Mutex<Almacen> {
    let a = Almacen::abrir(Opciones::nuevas(carpeta.fichero("memories.db")))
        .unwrap()
        .0;
    let base = Mutex::new(a);
    let entorno = EntornoHerramientas::nuevo(
        &Config::desde_pares::<[(&str, &str); 0], &str, &str>([]),
        None,
        None,
    );
    let mut cx = contexto(&base, &entorno, &SinReranker);
    for (c, _) in CLAVES {
        let r = ejecutar(
            Herramienta::Remember,
            &mut cx,
            Some(&json(&format!(
                r#"{{"trigger":"riego huerto {c}","lesson":"leccion-{c}","evidence":"prueba de {c}"}}"#
            ))),
        );
        assert!(!r.es_error(), "{r:?}");
    }
    drop(cx);
    base
}

fn contexto<'a>(
    base: &'a Mutex<Almacen>,
    entorno: &'a EntornoHerramientas,
    reranker: &'a dyn Puntuador,
) -> Contexto<'a, Mutex<Almacen>> {
    static AMBITO: Ambito = Ambito::SinInformar;
    static ORIGEN: Origen = Origen {
        carpeta: None,
        cliente: None,
    };
    static PREFERENCIAS: RepasoEnMemoria = RepasoEnMemoria::nueva("prueba");
    static EXISTE: fn(&str) -> bool = |_| false;
    Contexto {
        base,
        documentos: &EmbebedorSintetico,
        consultas: &EmbebedorSintetico,
        reranker,
        colmena: &SinColmena,
        sesion: &SesionVacia,
        preferencias: &PREFERENCIAS,
        entorno,
        ambito: &AMBITO,
        origen: &ORIGEN,
        presupuesto: &SinTope,
        existe: &EXISTE,
        ahora: 1_780_000_000_000,
        efectos: Default::default(),
    }
}

/// Claves cuya lección llegó ENTERA (`L:`) en el recall, en orden de aparición.
fn enteros(texto: &str) -> Vec<&'static str> {
    texto
        .lines()
        .filter_map(|l| l.strip_prefix("L: leccion-"))
        .filter_map(|c| CLAVES.iter().map(|(k, _)| *k).find(|k| *k == c))
        .collect()
}

/// Ejecuta un recall con `args`, el entorno `env` y el reordenador `puntua` (o ninguno).
fn recall_con(base: &Mutex<Almacen>, env: &[(&str, &str)], args: &str, puntua: bool) -> String {
    let entorno = EntornoHerramientas::nuevo(&Config::desde_pares(env.iter().copied()), None, None);
    let por_clave = PorClave;
    let sin = SinReranker;
    let rr: &dyn Puntuador = if puntua { &por_clave } else { &sin };
    let mut cx = contexto(base, &entorno, rr);
    match recall(&mut cx, &json(args)) {
        Respuesta::Texto(t) => t,
        otra => panic!("recall: {otra:?}"),
    }
}

const BASE: &str =
    r#""query":"riego huerto","threshold":0.1,"top_k":10,"expand_semantic":false,"no_dedup":true"#;

fn args(extra: &str) -> String {
    format!("{{{BASE}{extra}}}")
}

#[test]
fn el_reparto_sigue_la_nota_y_el_orden_no_cambia() {
    let c = Carpeta::nueva();
    let base = corpus(&c);
    let con = |env: &[(&str, &str)], extra: &str| {
        recall_con(
            &base,
            env,
            &args(&format!(r#","rerank":true{extra}"#)),
            true,
        )
    };
    // Orden del reordenador: alfa 0,6 · epsilon 0,5 · gamma 0,2 · beta 0,003 · delta 0,0001.
    assert_eq!(enteros(&con(&[], "")), ["alfa", "epsilon", "gamma"]);
    // Umbral alto: solo el primero y lo que lo alcanza.
    assert_eq!(
        enteros(&con(&[("ENGRAM_RERANK_FULL_MIN", "0.55")], "")),
        ["alfa"]
    );
    // Borde 0: todos con nota, hasta el tope de 5.
    assert_eq!(
        enteros(&con(&[("ENGRAM_RERANK_FULL_MIN", "0")], "")).len(),
        5
    );
    // Dial inválido: rige el de fábrica.
    assert_eq!(
        enteros(&con(&[("ENGRAM_RERANK_FULL_MIN", "9")], "")),
        ["alfa", "epsilon", "gamma"]
    );
    // El primero va entero aunque su nota no llegue al umbral.
    let t = con(&[("ENGRAM_RERANK_FULL_MIN", "1")], "");
    assert_eq!(enteros(&t), ["alfa"]);
    // Tope por entorno y por preset: nunca más enteros que él.
    assert_eq!(
        enteros(&con(&[("ENGRAM_FULL_LIMIT", "2")], "")),
        ["alfa", "epsilon"]
    );
    // El preset `low` fija un techo de 2 enteros, no una cuota. `top_k` y `threshold` ya van
    // fijados en BASE y `adaptive:false` bloquea el corte adaptativo del preset (que recortaría
    // el pool a tres por similitud), así que el pool son los cinco recuerdos.
    let bajo = r#","effort":"low","adaptive":false"#;
    assert_eq!(enteros(&con(&[], bajo)), ["alfa", "epsilon"]);
    // Con un umbral alto solo llega entero el primero: una cuota por posición daría dos.
    assert_eq!(
        enteros(&con(&[("ENGRAM_RERANK_FULL_MIN", "0.55")], bajo)),
        ["alfa"]
    );
    // `full_limit` explícito manda por posición (cuota): los dos primeros, sin mirar la nota.
    assert_eq!(
        enteros(&con(&[], r#","full_limit":2"#)),
        ["alfa", "epsilon"]
    );
    // `full_limit: 0` = todos enteros.
    assert_eq!(enteros(&con(&[], r#","full_limit":0"#)).len(), 5);
}

#[test]
fn sin_reordenador_el_reparto_es_por_posicion_como_siempre() {
    let c = Carpeta::nueva();
    let base = corpus(&c);
    let sin = |env: &[(&str, &str)], extra: &str| recall_con(&base, env, &args(extra), false);
    // Cupo de fábrica (5): con cinco recuerdos, todos enteros.
    assert_eq!(enteros(&sin(&[], "")).len(), 5);
    // Cuota por posición: los N primeros, y la cola anunciada como siempre.
    let t = sin(&[("ENGRAM_FULL_LIMIT", "2")], "");
    assert_eq!(enteros(&t).len(), 2);
    assert!(t.contains("Cola asociativa"), "{t}");
    // `rerank:false` con la compuerta abierta tampoco puntúa: mismo texto que sin reordenador.
    let con_false = recall_con(
        &base,
        &[("ENGRAM_RERANKER", "1"), ("ENGRAM_FULL_LIMIT", "2")],
        &args(r#","rerank":false"#),
        true,
    );
    assert_eq!(con_false, t);
}

/// Los candidatos por palabras, encendidos de serie, por la herramienta: la memoria que solo casa por una palabra de su lección
/// entra si el reordenador la da por pertinente; las demás añadidas no salen.
#[test]
fn los_candidatos_por_palabras_entran_solo_si_convencen() {
    let c = Carpeta::nueva();
    let base = corpus(&c);
    let pide = |env: &[(&str, &str)], puntua: bool| {
        let args = r#"{"query":"riego huerto alfa leccion-epsilon","threshold":0.1,"top_k":2,"rerank":true,"full_limit":0,"expand_semantic":false,"no_dedup":true}"#;
        recall_con(&base, env, args, puntua)
    };
    let apagado = [("ENGRAM_RERANK_POOL", "2"), ("ENGRAM_RERANK_WORDS", "0")];
    let encendido = [("ENGRAM_RERANK_POOL", "2")];
    assert_eq!(enteros(&pide(&apagado, true)), ["alfa", "beta"]);
    assert_eq!(enteros(&pide(&encendido, true)), ["alfa", "epsilon"]);
    // Sin reordenador no hay quien las avale: la respuesta es la de siempre.
    assert_eq!(pide(&encendido, false), pide(&apagado, false));
}

/// Una memoria que llega por palabras y también es vecina en el grafo de la primera sale una sola vez.
#[test]
fn la_que_llega_por_palabras_y_por_el_grafo_sale_una_vez() {
    let c = Carpeta::nueva();
    let base = corpus(&c);
    let entorno = EntornoHerramientas::nuevo(
        &Config::desde_pares::<[(&str, &str); 0], &str, &str>([]),
        None,
        None,
    );
    let mut cx = contexto(&base, &entorno, &SinReranker);
    for id in [1, 5] {
        let r = ejecutar(
            Herramienta::Correct,
            &mut cx,
            Some(&json(&format!(r#"{{"id":{id},"entities":["Acequia"]}}"#))),
        );
        assert!(!r.es_error(), "{r:?}");
    }
    drop(cx);
    let veces = |palabras: &str| {
        let env = [
            ("ENGRAM_RERANK_POOL", "2"),
            ("ENGRAM_RERANK_WORDS", palabras),
        ];
        let args = r#"{"query":"riego huerto alfa leccion-epsilon","threshold":0.1,"top_k":2,"rerank":true,"expand_entities":true,"expand_semantic":false,"no_dedup":true}"#;
        let texto = recall_con(&base, &env, args, true);
        texto.matches("T: riego huerto epsilon").count()
    };
    assert_eq!(veces("0"), 1, "es vecina de la primera");
    assert_eq!(veces("5"), 1);
}
