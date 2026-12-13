//! Pruebas propias de la recuperación, sin oráculo: lo que el arnés diferencial no puede decir
//! porque Node no lo hace o porque depende de bases con más de 50 vectores (el pool de F-9), de
//! empates exactos (DA-1) o de reglas que el guion no recorre entero (filtros por clave de casado,
//! gates de las hermanas obsoletas, rangos de los puentes). El diferencial cubre la paridad con
//! Node; esto cubre las garantías de Rust y los bordes de cada regla.

use super::*;
use crate::almacen::ciclo::{enlazar_hermanas, superseder};
use crate::almacen::id::idm;
use crate::almacen::memorias::{alta, NuevaMemoria};
use crate::almacen::pruebas_comunes::Carpeta;
use crate::almacen::pruebas_dominio::{abrir, memoria, v, T0};
use crate::almacen::Almacen;

const MIN: i64 = 60_000;

/// Alta con metadatos y `created_at` controlado por el reloj del almacén (fijo en T0: el instante
/// se cambia con SQL directo, que es lo que haría una migración, para fijar la antigüedad).
fn alta_con(a: &mut Almacen, m: NuevaMemoria, creada: i64) -> IdMemoria {
    let id = a.escribir(|t| alta(t, &m)).unwrap().id;
    a.escribir(|t| {
        t.conexion()
            .preparar("UPDATE memories SET created_at = ?1 WHERE id = ?2")?
            .ejecutar(&[&creada, &id])?;
        Ok(())
    })
    .unwrap();
    id
}

fn con(trigger: &str, semilla: i64, sector: &str, topic: &str, alcance: &str) -> NuevaMemoria {
    NuevaMemoria {
        sector: Some(sector.into()),
        topic: Some(topic.into()),
        project_scope: Some(alcance.into()),
        ..memoria(trigger, semilla)
    }
}

fn ids(c: &[Candidato]) -> Vec<IdMemoria> {
    c.iter().map(|x| x.memoria.id).collect()
}

fn candidatos_de(a: &mut Almacen, semilla: i64, k: usize, f: &FiltrosRecall<'_>) -> Vec<Candidato> {
    a.leer(|l| candidatos(l, &v(semilla), k, f)).unwrap()
}

#[test]
fn los_candidatos_van_por_distancia_con_la_similitud_en_f64_y_el_propio_primero() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    for i in 1..=6 {
        alta_con(&mut a, memoria(&format!("m{i}"), i), T0);
    }
    let r = candidatos_de(&mut a, 3, 6, &FiltrosRecall::default());
    assert_eq!(r.len(), 6);
    assert_eq!(r[0].memoria.id, idm(3));
    assert!(r.windows(2).all(|p| p[0].distancia <= p[1].distancia));
    // `1 - distance` en f64, no en f32: es lo que hace JavaScript con el `double` de sqlite-vec.
    assert_eq!(r[1].similitud(), 1.0 - f64::from(r[1].distancia));
}

#[test]
fn los_empates_exactos_salen_por_id_ascendente() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    // Tres memorias con el MISMO vector (hay que cambiar el texto para que el hash no deduplique).
    let (x, y, z) = (
        alta_con(&mut a, memoria("a", 10), T0),
        alta_con(&mut a, memoria("b", 10), T0),
        alta_con(&mut a, memoria("c", 10), T0),
    );
    alta_con(&mut a, memoria("lejana", 11), T0);
    let r = candidatos_de(&mut a, 10, 3, &FiltrosRecall::default());
    assert_eq!(ids(&r), vec![x, y, z]);
}

#[test]
fn los_filtros_caen_despues_de_los_k_vecinos_y_el_pool_pierde_los_lejanos() {
    // F-9 (y F-10): Node pide `k` vecinos y filtra DESPUÉS, así que lo que queda más allá del vecino
    // `k` no llega nunca a los filtros. Con 60 vectores y k = 50 se pierden 10 aunque pasen todo.
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    for i in 1..=60 {
        alta_con(&mut a, memoria(&format!("m{i}"), i), T0);
    }
    let pool = candidatos_de(&mut a, 7, 50, &FiltrosRecall::default());
    let todos = candidatos_de(&mut a, 7, 60, &FiltrosRecall::default());
    assert_eq!((pool.len(), todos.len()), (50, 60));
    assert_eq!(ids(&pool), ids(&todos)[..50].to_vec());
    // Los diez que no entraron SÍ cumplirían un filtro que dejara pasar a todos.
    let perdidos: Vec<IdMemoria> = ids(&todos)[50..].to_vec();
    assert_eq!(perdidos.len(), 10);
    // Y un filtro estrecho solo ve lo que cayó dentro del pool: pedir una memoria perdida da vacío.
    let (mas_lejana, topic) = (perdidos[9], "unico");
    a.escribir(|t| {
        t.conexion()
            .preparar("UPDATE memories SET topic = ?1 WHERE id = ?2")?
            .ejecutar(&[&topic, &mas_lejana])?;
        Ok(())
    })
    .unwrap();
    let f = FiltrosRecall {
        topic: Some("unico"),
        ..FiltrosRecall::default()
    };
    assert!(candidatos_de(&mut a, 7, 50, &f).is_empty());
    assert_eq!(ids(&candidatos_de(&mut a, 7, 60, &f)), vec![mas_lejana]);
}

#[test]
fn sector_y_proyecto_casan_por_clave_y_el_topic_por_igualdad_del_argumento_normalizado() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let uno = alta_con(
        &mut a,
        con("uno", 1, "Cosmética", "riego-del-huerto", "SUGO-IA"),
        T0,
    );
    let dos = alta_con(&mut a, con("dos", 2, "taller", "compost", "otro"), T0);
    let sin_topic = alta_con(&mut a, memoria("tres", 3), T0);
    let buscar = |a: &mut Almacen, f: FiltrosRecall<'_>| ids(&candidatos_de(a, 1, 10, &f));
    let f = |sector, topic, alcance| FiltrosRecall {
        sector,
        topic,
        project_scope: alcance,
        ..FiltrosRecall::default()
    };
    // Otra caja y sin diacríticos: el sector y el proyecto casan por clave en los dos lados.
    assert_eq!(buscar(&mut a, f(Some("cosmetica"), None, None)), vec![uno]);
    assert_eq!(buscar(&mut a, f(None, None, Some("sugo-ia"))), vec![uno]);
    // El topic se normaliza en el argumento: «Riego del Huerto» -> «riego-del-huerto».
    assert_eq!(
        buscar(&mut a, f(None, Some("Riego del Huerto"), None)),
        vec![uno]
    );
    // Un topic que se normaliza a nada filtra y no casa con ninguna fila (ni con las sin topic).
    assert!(buscar(&mut a, f(None, Some("-"), None)).is_empty());
    // Vacío o ausente no filtra.
    let mut todos = buscar(&mut a, f(Some(""), Some(""), Some("")));
    todos.sort_unstable();
    assert_eq!(todos, vec![uno, dos, sin_topic]);
}

#[test]
fn las_supersedidas_y_el_rango_de_fechas_filtran_como_node() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let viejo = alta_con(&mut a, memoria("viejo", 1), T0 + MIN);
    let nuevo = alta_con(&mut a, memoria("nuevo", 2), T0 + 5 * MIN);
    a.escribir(|t| {
        superseder(
            t,
            viejo.valor() as f64,
            nuevo.valor() as f64,
            Some("test"),
            "manual",
        )
    })
    .unwrap();
    let activos = candidatos_de(&mut a, 1, 10, &FiltrosRecall::default());
    assert_eq!(ids(&activos), vec![nuevo]);
    let con_supersedidas = FiltrosRecall {
        incluir_supersedidas: true,
        ..FiltrosRecall::default()
    };
    assert_eq!(
        ids(&candidatos_de(&mut a, 1, 10, &con_supersedidas)).len(),
        2
    );
    // Los extremos del rango incluyen (`>=` y `<=`); un límite no finito no filtra.
    let desde = |ms: f64| FiltrosRecall {
        incluir_supersedidas: true,
        creada_desde: Some(ms),
        ..con_supersedidas
    };
    assert_eq!(
        ids(&candidatos_de(&mut a, 1, 10, &desde((T0 + 5 * MIN) as f64))),
        vec![nuevo]
    );
    assert_eq!(
        ids(&candidatos_de(&mut a, 1, 10, &desde(f64::NAN))).len(),
        2
    );
    let hasta = FiltrosRecall {
        creada_hasta: Some((T0 + MIN) as f64),
        ..con_supersedidas
    };
    assert_eq!(ids(&candidatos_de(&mut a, 1, 10, &hasta)), vec![viejo]);
}

#[test]
fn una_consulta_de_otra_dimension_da_el_mensaje_de_cada_funcion_de_node() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    alta_con(&mut a, memoria("uno", 1), T0);
    let corta = [1.0_f32; 8];
    let msg = |e: ErrorAlmacen| e.to_string();
    let o = OpcionesObsoletas {
        topic: Some("x"),
        creada_referencia: Some(1.0),
        excluir: &[],
        umbral: 0.0,
        volatilidad_minima: 0.0,
        maximo: 5,
    };
    a.leer(|l| {
        assert_eq!(
            msg(candidatos(l, &corta, 5, &FiltrosRecall::default()).unwrap_err()),
            "recall: queryEmbedding debe tener 1024 dimensiones"
        );
        assert_eq!(
            msg(candidatos_similares(l, &corta, 5, None, 0.9).unwrap_err()),
            "findSimilarCandidates: queryEmbedding debe tener 1024 dimensiones"
        );
        assert_eq!(
            msg(hermanas_obsoletas(l, &corta, &o).unwrap_err()),
            "findStaleSiblings: embedding debe tener 1024 dimensiones"
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn los_duplicados_ocultan_supersedidas_y_excluido_y_cortan_por_umbral_y_top_k() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let gemela_vieja = alta_con(&mut a, memoria("vieja", 5), T0);
    let gemela_nueva = alta_con(&mut a, memoria("nueva", 5), T0 + MIN);
    let otra = alta_con(&mut a, memoria("otra", 6), T0);
    a.escribir(|t| {
        superseder(
            t,
            gemela_vieja.valor() as f64,
            gemela_nueva.valor() as f64,
            None,
            "manual",
        )
    })
    .unwrap();
    let pedir = |a: &mut Almacen, top_k, excluir, umbral| {
        a.leer(|l| candidatos_similares(l, &v(5), top_k, excluir, umbral))
            .unwrap()
    };
    // La supersedida no sale aunque su vector sea idéntico.
    let r = pedir(&mut a, 5, None, 0.99);
    assert_eq!(
        r.iter().map(|c| c.id).collect::<Vec<_>>(),
        vec![gemela_nueva]
    );
    assert_eq!(r[0].trigger, "nueva");
    // Excluir a la gemela vigente deja a ninguna con ese umbral.
    assert!(pedir(&mut a, 5, Some(gemela_nueva), 0.99).is_empty());
    // Umbral mínimo y top_k 1: solo la mejor.
    assert_eq!(pedir(&mut a, 1, None, -1.0).len(), 1);
    assert_eq!(pedir(&mut a, 5, None, -1.0).len(), 2);
    assert!(pedir(&mut a, 5, None, -1.0).iter().any(|c| c.id == otra));
}

/// Opciones de las hermanas obsoletas con la volatilidad mínima y el tope por defecto de Node.
fn opciones_de<'a>(
    topic: Option<&'a str>,
    creada: Option<f64>,
    excluir: &'a [IdMemoria],
    umbral: f64,
) -> OpcionesObsoletas<'a> {
    OpcionesObsoletas {
        topic,
        creada_referencia: creada,
        excluir,
        umbral,
        volatilidad_minima: 0.5,
        maximo: 5,
    }
}

#[test]
fn las_hermanas_obsoletas_aplican_cada_gate_de_node() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let base = |a: &mut Almacen, t: &str, s, topic: &str, vol: Option<f64>, creada: i64| {
        let m = NuevaMemoria {
            topic: Some(topic.into()),
            volatility: vol,
            ..memoria(t, s)
        };
        alta_con(a, m, creada)
    };
    let referencia = T0 + 10 * 86_400_000;
    let vieja_volatil = base(&mut a, "vieja volátil", 1, "motor", Some(0.9), T0);
    let _atemporal = base(&mut a, "atemporal", 2, "motor", Some(0.1), T0);
    let _otro_topic = base(&mut a, "otro topic", 3, "otro", Some(0.9), T0);
    let _mas_nueva = base(&mut a, "más nueva", 4, "motor", Some(0.9), referencia + MIN);
    // Sin volatilidad explícita el alta guarda 0,3 (la columna es NOT NULL): no llega a 0,5.
    let poco_volatil = base(&mut a, "poco volátil", 5, "motor", None, T0);
    let o = opciones_de;
    let pedir = |a: &mut Almacen, o: &OpcionesObsoletas<'_>| {
        a.leer(|l| hermanas_obsoletas(l, &v(1), o)).unwrap()
    };
    let r = pedir(
        &mut a,
        &o(Some("motor"), Some(referencia as f64), &[], -1.0),
    );
    // Solo huelen las del mismo topic, más viejas que la referencia y con volatilidad >= 0,5; la de
    // volatilidad por defecto (0,3) no huele.
    assert_eq!(
        r.iter().map(|h| h.id).collect::<Vec<_>>(),
        vec![vieja_volatil]
    );
    assert_eq!(r[0].edad_dias, 10.0);
    assert_eq!(r[0].volatilidad, Some(0.9));
    // Con volatilidad mínima 0, entra la de 0,3 y las atemporales (0,1) también.
    let cero = OpcionesObsoletas {
        volatilidad_minima: 0.0,
        ..o(Some("motor"), Some(referencia as f64), &[], -1.0)
    };
    let r = pedir(&mut a, &cero);
    assert!(r
        .iter()
        .any(|h| h.id == poco_volatil && h.volatilidad == Some(0.3)));
    // Excluidos, gate de topic y de referencia, y umbral alto.
    assert!(pedir(
        &mut a,
        &o(
            Some("motor"),
            Some(referencia as f64),
            &[vieja_volatil],
            0.9
        )
    )
    .is_empty());
    assert!(pedir(&mut a, &o(None, Some(referencia as f64), &[], -1.0)).is_empty());
    assert!(pedir(&mut a, &o(Some(""), Some(referencia as f64), &[], -1.0)).is_empty());
    assert!(pedir(&mut a, &o(Some("motor"), None, &[], -1.0)).is_empty());
}

#[test]
fn el_rango_lexico_usa_los_tokens_del_vocabulario_y_no_consulta_sin_ellos() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let riego = alta_con(&mut a, memoria("regar al amanecer", 1), T0);
    let horno = alta_con(&mut a, memoria("probar el horno vacío", 2), T0);
    let lexico =
        |a: &mut Almacen, texto: &str, limite| a.leer(|l| rango_lexico(l, texto, limite)).unwrap();
    assert_eq!(lexico(&mut a, "amanecer", 10), vec![riego]);
    // Acentos y mayúsculas se normalizan antes de armar la consulta; las palabras vacías y las
    // cortas (menos de 4) se descartan, así que `al` y `el` no cuentan.
    assert_eq!(lexico(&mut a, "HORNO el al", 10), vec![horno]);
    // Sin tokens significativos, sin consulta (`MATCH ''` sería un error de FTS5).
    assert!(lexico(&mut a, "el la de", 10).is_empty());
    assert!(lexico(&mut a, "", 10).is_empty());
    assert!(lexico(&mut a, "zzzzzz", 10).is_empty());
    assert_eq!(lexico(&mut a, "amanecer horno", 1).len(), 1);
}

#[test]
fn los_topics_distintos_van_en_orden_de_bytes_sin_vacios_ni_supersedidas() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let z = alta_con(&mut a, con("z", 1, "s", "zeta", "p"), T0);
    alta_con(&mut a, con("b", 2, "s", "beta", "p"), T0);
    alta_con(&mut a, con("e", 3, "s", "épsilon", "p"), T0);
    alta_con(&mut a, con("a", 4, "s", "alfa", "p"), T0);
    alta_con(&mut a, memoria("sin topic", 5), T0);
    let solo = alta_con(&mut a, con("solo", 6, "s", "solo-supersedida", "p"), T0);
    a.escribir(|t| superseder(t, solo.valor() as f64, z.valor() as f64, None, "manual"))
        .unwrap();
    let activos = a.leer(|l| topics_distintos(l, false)).unwrap();
    // `é` (0xC3 0xA9) va detrás de la `z` (0x7A) en orden de bytes: el `ORDER BY` binario de SQLite.
    assert_eq!(activos, vec!["alfa", "beta", "zeta", "épsilon"]);
    let todos = a.leer(|l| topics_distintos(l, true)).unwrap();
    assert_eq!(todos.len(), 5);
    assert!(todos.contains(&"solo-supersedida".to_owned()));
}

/// Tres memorias con entidades: `rara` en dos de ellas (peso alto) y `comun` en todas las del
/// corpus (IDF 0, un hub).
fn corpus_de_puentes(a: &mut Almacen) -> (IdMemoria, IdMemoria, IdMemoria) {
    let m = |a: &mut Almacen, t: &str, s, entidades: &[&str]| {
        let n = NuevaMemoria {
            entidades: entidades.iter().map(|e| (*e).to_owned()).collect(),
            ..memoria(t, s)
        };
        alta_con(a, n, T0)
    };
    let x = m(a, "x", 1, &["comun", "rara"]);
    let y = m(a, "y", 2, &["comun", "rara"]);
    let z = m(a, "z", 3, &["comun", "exclusiva"]);
    // Corpus de relleno para que `rara` sea rara de verdad (IDF = ln(N / df) > 0,7).
    for i in 4..=12 {
        m(a, &format!("relleno {i}"), i, &["comun"]);
    }
    (x, y, z)
}

#[test]
fn los_puentes_por_entidad_descuentan_los_hubs_y_la_hermana_gana_a_la_entidad() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let (x, y, z) = corpus_de_puentes(&mut a);
    let opciones = OpcionesPuentes::default();
    let p = a.leer(|l| puentes(l, &[x, y, z], &opciones)).unwrap();
    // `comun` está en todo el corpus: IDF 0, no puentea; `rara` une a x e y.
    assert_eq!(p.pares.len(), 1);
    assert_eq!((p.pares[0].a, p.pares[0].b), (x, y));
    assert_eq!(p.pares[0].tipo, TipoPuente::Entidad);
    assert_eq!(p.pares[0].etiqueta, "comparten «rara»");
    // Hacia fuera: `exclusiva` solo tiene a z (dentro del resultado), así que no hay memorias fuera.
    assert!(p.hacia_fuera.iter().all(|s| s.entidad != "exclusiva"));

    // Una hermana entre los mismos dos gana a la entidad y trae su similitud con dos decimales.
    a.escribir(|t| enlazar_hermanas(t, x.valor() as f64, y.valor() as f64, Some(0.456), None))
        .unwrap();
    let p = a.leer(|l| puentes(l, &[y, x], &opciones)).unwrap();
    assert_eq!(p.pares.len(), 1, "un solo par: la fuente más fuerte");
    assert_eq!(p.pares[0].tipo, TipoPuente::Hermana);
    assert_eq!(p.pares[0].etiqueta, "hermanas related_to (sim 0.46)");
    assert_eq!(p.pares[0].peso, 0.456);
}

#[test]
fn los_puentes_hacia_fuera_nombran_la_entidad_y_cuantas_memorias_esperan() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let (x, y, _z) = corpus_de_puentes(&mut a);
    let p = a
        .leer(|l| puentes(l, &[x], &OpcionesPuentes::default()))
        .unwrap();
    // Con un solo resultado no hay aristas entre resultados, pero sí puentes: `rara` lleva a `y`.
    assert!(p.pares.is_empty());
    assert_eq!(p.hacia_fuera.len(), 1);
    assert_eq!(p.hacia_fuera[0].entidad, "rara");
    assert_eq!(p.hacia_fuera[0].otros, 1);
    // IDF redondeado a tres decimales: ln(12 / 2).
    assert_eq!(p.hacia_fuera[0].idf, 1.792);
    // Los topes a cero lo vacían todo; sin ids, nada; los ids repetidos cuentan una vez.
    let cero = OpcionesPuentes {
        max_pares: 0,
        max_hacia_fuera: 0,
        semillas: 3,
    };
    assert_eq!(
        a.leer(|l| puentes(l, &[x, y], &cero)).unwrap(),
        Puentes::default()
    );
    assert_eq!(
        a.leer(|l| puentes(l, &[], &OpcionesPuentes::default()))
            .unwrap(),
        Puentes::default()
    );
    assert_eq!(
        a.leer(|l| puentes(l, &[x, x, x], &OpcionesPuentes::default()))
            .unwrap(),
        p
    );
}
