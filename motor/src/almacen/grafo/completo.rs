//! Lectura del grafo ENTERO para el mapa del corpus: los Sparks activos y los pares de cada clase
//! de relación entre ellos.
//!
//! Dueño del SQL de esta lectura y de nada más: qué clases existen, cuáles son fuertes, cuántas
//! veces hay que recordar juntos dos Sparks y cuánto pesa cada par son de `mapa::relaciones`, que
//! este módulo consulta. Aquí tampoco hay topes de cantidad: recortar es de la colocación.
//!
//! Nodo = fila de `memories` con `type = 'memory'` y `superseded_by IS NULL`. Es más estricto que
//! el «activa» del resto del grafo (`superseded_by IS NULL` a secas, que deja pasar pendientes y
//! preferencias): el mapa dibuja solo conocimiento, y una relación solo vale con sus dos extremos
//! entre los nodos. Las cuatro tablas guardan cada pareja una sola vez con `a < b` (`CHECK` del
//! esquema), así que no hay pares en los dos sentidos que fundir.
//!
//! La lectura de pares por entidad va aparte ([`leer_pares_entidad`]): pesa tanto como todo lo
//! demás junto y el demonio la sirve en una petición distinta.
//!
//! Puerta pública: [`leer_grafo_fuerte`], [`leer_pares_entidad`] y los tipos de su resultado.

use std::collections::HashMap;

use super::{idf_por_frecuencia, total_de_activas};
use crate::almacen::id::IdMemoria;
use crate::almacen::modelo::CampoFila;
use crate::almacen::transaccion::Lectura;
use crate::error::ErrorAlmacen;
use crate::mapa::relaciones::MINIMO_VECES_JUNTAS;

/// Predicado de «nodo del mapa» sobre el alias `$a` de `memories`: único sitio de esta regla en la
/// lectura, compartido por los nodos, las cuatro tablas de pares y la frecuencia de entidades.
macro_rules! es_nodo {
    ($a:literal) => {
        concat!($a, ".type = 'memory' AND ", $a, ".superseded_by IS NULL")
    };
}

/// Pareja de extremos de una arista: `a < b` y los dos son nodos.
macro_rules! entre_nodos {
    () => {
        concat!(
            " JOIN memories ma ON ma.id = e.memory_id_a JOIN memories mb ON mb.id = e.memory_id_b WHERE ",
            es_nodo!("ma"),
            " AND ",
            es_nodo!("mb")
        )
    };
}

/// Nodos por id ascendente.
const NODOS: &str = concat!(
    "SELECT m.id, m.importance, m.project_scope, m.trigger, m.topic FROM memories m WHERE ",
    es_nodo!("m"),
    " ORDER BY m.id"
);
/// Pares por parecido (`memory_semantic_edges`).
const PARES_PARECIDO: &str = concat!(
    "SELECT e.memory_id_a, e.memory_id_b, e.similarity FROM memory_semantic_edges e",
    entre_nodos!(),
    " ORDER BY e.memory_id_a, e.memory_id_b"
);
/// Pares de hermanas (`memory_sibling_edges`).
const PARES_HERMANAS: &str = concat!(
    "SELECT e.memory_id_a, e.memory_id_b FROM memory_sibling_edges e",
    entre_nodos!(),
    " ORDER BY e.memory_id_a, e.memory_id_b"
);
/// Pares recordados juntos (`memory_corecall`); `?1` es el mínimo de veces.
const PARES_JUNTAS: &str = concat!(
    "SELECT e.memory_id_a, e.memory_id_b, e.cooccurrence_count FROM memory_corecall e",
    entre_nodos!(),
    " AND e.cooccurrence_count >= ?1 ORDER BY e.memory_id_a, e.memory_id_b"
);
/// Filas de entidad compartida (`memory_edges`): varias por pareja, una por entidad.
const FILAS_ENTIDAD: &str = concat!(
    "SELECT e.memory_id_a, e.memory_id_b, e.entity FROM memory_edges e",
    entre_nodos!(),
    " ORDER BY e.memory_id_a, e.memory_id_b, e.entity"
);
/// En cuántos nodos aparece cada entidad (el `df` del IDF).
const FRECUENCIA_ENTIDADES: &str = concat!(
    "SELECT n.entity, COUNT(DISTINCT n.memory_id) FROM memory_entities n JOIN memories m ON m.id = n.memory_id WHERE ",
    es_nodo!("m"),
    " GROUP BY n.entity"
);

/// Un Spark activo del mapa.
#[derive(Debug, Clone, PartialEq)]
pub struct NodoMapa {
    /// Identificador del Spark.
    pub id: IdMemoria,
    /// Importancia tal cual está guardada.
    pub importancia: f64,
    /// `project_scope` crudo: agrupar por clave de casado es del encendido, no de la lectura.
    pub project_scope: Option<String>,
    /// Disparador del Spark.
    pub trigger: String,
    /// Tema, si tiene.
    pub topic: Option<String>,
}

/// Par por parecido semántico, con `a < b`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParParecido {
    /// Extremo de id menor.
    pub a: IdMemoria,
    /// Extremo de id mayor.
    pub b: IdMemoria,
    /// Similitud guardada (puede no ser finita si la base está corrupta: su peso la trata).
    pub similitud: f64,
}

/// Par de hermanas, con `a < b`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParHermanas {
    /// Extremo de id menor.
    pub a: IdMemoria,
    /// Extremo de id mayor.
    pub b: IdMemoria,
}

/// Par recordado juntos al menos [`MINIMO_VECES_JUNTAS`] veces, con `a < b`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParJuntas {
    /// Extremo de id menor.
    pub a: IdMemoria,
    /// Extremo de id mayor.
    pub b: IdMemoria,
    /// Veces que resultaron útiles juntos.
    pub veces: u32,
}

/// Par por entidad compartida, con `a < b`, uno por pareja aunque compartan varias entidades.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParEntidad {
    /// Extremo de id menor.
    pub a: IdMemoria,
    /// Extremo de id mayor.
    pub b: IdMemoria,
    /// IDF de la entidad más rara que comparten (dato crudo; su peso es de `mapa::relaciones`).
    pub rareza: f64,
}

/// Nodos y pares de las clases fuertes, ordenados (nodos por id; pares por `(a, b)`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GrafoFuerte {
    /// Sparks activos por id ascendente.
    pub nodos: Vec<NodoMapa>,
    /// Pares por parecido.
    pub parecido: Vec<ParParecido>,
    /// Pares de hermanas.
    pub hermanas: Vec<ParHermanas>,
    /// Pares recordados juntos.
    pub juntas: Vec<ParJuntas>,
}

/// Pares por entidad compartida con la escala de su rareza.
#[derive(Debug, Clone, PartialEq)]
pub struct ParesEntidad {
    /// La mayor rareza posible con este corpus: el IDF de una entidad en un solo Spark, pedido a
    /// `idf_por_frecuencia`. Viaja con los pares para normalizar la rareza al convertirla en peso
    /// sin que nadie recalcule el IDF fuera de su dueño.
    pub rareza_maxima: f64,
    /// Un par por pareja, ordenados por `(a, b)`.
    pub pares: Vec<ParEntidad>,
}

/// Lee los nodos y los pares de las tres clases fuertes (parecido, hermanas y recordados juntos).
/// Solo lectura; sin topes de cantidad.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite o una celda no tiene el tipo esperado.
pub fn leer_grafo_fuerte(l: &Lectura<'_>) -> Result<GrafoFuerte, ErrorAlmacen> {
    let c = l.conexion();
    let nodos = c.preparar(NODOS)?.filas(&[], |f| {
        Ok(NodoMapa {
            id: IdMemoria::leer(f, 0)?,
            importancia: f.numero(1)?,
            project_scope: f.opcional(2, |f, i| Ok(f.texto(i)?.to_owned()))?,
            trigger: f.texto(3)?.to_owned(),
            topic: f.opcional(4, |f, i| Ok(f.texto(i)?.to_owned()))?,
        })
    })?;
    let parecido = c.preparar(PARES_PARECIDO)?.filas(&[], |f| {
        Ok(ParParecido {
            a: IdMemoria::leer(f, 0)?,
            b: IdMemoria::leer(f, 1)?,
            similitud: f.numero(2)?,
        })
    })?;
    let hermanas = c.preparar(PARES_HERMANAS)?.filas(&[], |f| {
        Ok(ParHermanas {
            a: IdMemoria::leer(f, 0)?,
            b: IdMemoria::leer(f, 1)?,
        })
    })?;
    let juntas = c
        .preparar(PARES_JUNTAS)?
        .filas(&[&MINIMO_VECES_JUNTAS], |f| {
            Ok(ParJuntas {
                a: IdMemoria::leer(f, 0)?,
                b: IdMemoria::leer(f, 1)?,
                // Un contador negativo no existe (`DEFAULT 1` y solo se incrementa), pero es dato
                // leído: se satura en vez de envolver.
                veces: u32::try_from(f.entero(2)?).unwrap_or(u32::MAX),
            })
        })?;
    Ok(GrafoFuerte {
        nodos,
        parecido,
        hermanas,
        juntas,
    })
}

/// Lee los pares por entidad compartida: uno por pareja de nodos, con la rareza de la entidad más
/// rara que comparten. La rareza reutiliza `idf_por_frecuencia` y `total_de_activas` de
/// `entidades.rs`; la frecuencia se cuenta sobre los nodos del mapa. Devuelve además la rareza
/// máxima posible (`idf_por_frecuencia(N, Some(1))`) como escala del peso.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite o una celda no tiene el tipo esperado.
pub fn leer_pares_entidad(l: &Lectura<'_>) -> Result<ParesEntidad, ErrorAlmacen> {
    let c = l.conexion();
    let total_activas = total_de_activas(l)?;
    let frecuencias: HashMap<String, i64> = c
        .preparar(FRECUENCIA_ENTIDADES)?
        .filas(&[], |f| Ok((f.texto(0)?.to_owned(), f.entero(1)?)))?
        .into_iter()
        .collect();
    let filas = c.preparar(FILAS_ENTIDAD)?.filas(&[], |f| {
        Ok((
            IdMemoria::leer(f, 0)?,
            IdMemoria::leer(f, 1)?,
            f.texto(2)?.to_owned(),
        ))
    })?;
    let mut pares: Vec<ParEntidad> = Vec::new();
    // Las filas llegan ordenadas por pareja: las de una misma pareja son contiguas y se pliegan
    // en un solo par con la rareza máxima.
    for (a, b, entidad) in filas {
        let rareza = idf_por_frecuencia(total_activas, frecuencias.get(&entidad).copied());
        match pares.last_mut() {
            Some(p) if p.a == a && p.b == b => p.rareza = p.rareza.max(rareza),
            _ => pares.push(ParEntidad { a, b, rareza }),
        }
    }
    Ok(ParesEntidad {
        rareza_maxima: idf_por_frecuencia(total_activas, Some(1)),
        pares,
    })
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::ciclo::superseder;
    use crate::almacen::esquema::huella::huellas_de_tablas;
    use crate::almacen::memorias::alta;
    use crate::almacen::pendientes::{guardar_preferencia, insertar_pendiente, NuevaPendiente};
    use crate::almacen::pruebas_comunes::Carpeta;
    use crate::almacen::pruebas_dominio::{abrir, memoria, v};
    use crate::almacen::Almacen;

    /// Corpus de prueba: Sparks 1 a 5, el 6 sustituido por el 5, una pendiente y una preferencia,
    /// con relaciones de las cuatro clases que tocan también a esos tres extremos no válidos.
    struct Corpus {
        a: Almacen,
        _c: Carpeta,
        pendiente: IdMemoria,
        preferencia: IdMemoria,
        sustituido: IdMemoria,
    }

    fn sql(a: &mut Almacen, sentencia: &'static str, p: &[&dyn crate::almacen::sqlite::Ligable]) {
        a.escribir(|t| {
            t.conexion().preparar(sentencia)?.ejecutar(p)?;
            Ok(())
        })
        .unwrap();
    }

    fn corpus() -> Corpus {
        let c = Carpeta::nueva();
        let mut a = abrir(&c);
        let mut ids = Vec::new();
        for i in 1..=6_i64 {
            let mut m = memoria(&format!("spark {i}"), i);
            m.importance = Some(0.5);
            // Entidad `x` en 1, 2 y 3; `y` solo en 1 y 2 (más rara).
            m.entidades = match i {
                1 | 2 => vec!["x".into(), "y".into()],
                3 => vec!["x".into()],
                _ => Vec::new(),
            };
            m.project_scope = (i == 1).then(|| "Proyecto".to_owned());
            m.topic = (i == 2).then(|| "tema".to_owned());
            ids.push(a.escribir(|t| alta(t, &m)).unwrap().id);
        }
        let sustituido = ids[5];
        a.escribir(|t| superseder(t, 6.0, 5.0, None, "manual"))
            .unwrap();
        let vp = v(90);
        let pendiente = a
            .escribir(|t| {
                insertar_pendiente(
                    t,
                    &NuevaPendiente {
                        trigger: "pendiente",
                        cue_kind: "event",
                        vector: &vp,
                        ..NuevaPendiente::default()
                    },
                )
            })
            .unwrap()
            .id;
        let preferencia = a
            .escribir(|t| guardar_preferencia(t, "preferencia", "lección de preferencia"))
            .unwrap()
            .id;
        let (p, f) = (pendiente, preferencia);
        let ahora: i64 = 1;
        // Parecido: válido (1,2), (2,3); no válidos: con el sustituido, la pendiente y la preferencia.
        for (x, y, s) in [(1, 2, 0.8), (2, 3, 0.7)] {
            sql(
                &mut a,
                "INSERT INTO memory_semantic_edges VALUES (?1, ?2, ?3, ?4)",
                &[&x, &y, &s, &ahora],
            );
        }
        for (x, y) in [(1, sustituido.valor()), (1, p.valor()), (2, f.valor())] {
            sql(
                &mut a,
                "INSERT INTO memory_semantic_edges VALUES (?1, ?2, 0.9, 1)",
                &[&x, &y],
            );
        }
        // Hermanas.
        sql(&mut a, "INSERT INTO memory_sibling_edges (memory_id_a, memory_id_b, created_at) VALUES (2, 3, 1)", &[]);
        sql(&mut a, "INSERT INTO memory_sibling_edges (memory_id_a, memory_id_b, created_at) VALUES (3, 6, 1)", &[]);
        // Recordados juntos: (1,2) una vez no entra; (2,3) dos y (3,4) cinco entran; con preferencia, no.
        for (x, y, n) in [(1, 2, 1), (2, 3, 2), (3, 4, 5), (3, f.valor(), 9)] {
            sql(
                &mut a,
                "INSERT INTO memory_corecall VALUES (?1, ?2, ?3, 1)",
                &[&x, &y, &n],
            );
        }
        // Entidad: (1,2) por dos entidades; (1,3) por `x`; con sustituido y pendiente, no.
        for (x, y, e) in [
            (1, 2, "x"),
            (1, 2, "y"),
            (1, 3, "x"),
            (1, 6, "x"),
            (1, p.valor(), "x"),
        ] {
            sql(
                &mut a,
                "INSERT INTO memory_edges VALUES (?1, ?2, ?3, 0.5, 1, 1)",
                &[&x, &y, &e],
            );
        }
        Corpus {
            a,
            _c: c,
            pendiente,
            preferencia,
            sustituido,
        }
    }

    fn id(n: i64) -> IdMemoria {
        IdMemoria::nuevo(n).unwrap()
    }

    #[test]
    fn solo_hay_sparks_activos_como_nodos_y_como_extremos() {
        let mut k = corpus();
        let g = k.a.leer(leer_grafo_fuerte).unwrap();
        let ids: Vec<i64> = g.nodos.iter().map(|n| n.id.valor()).collect();
        assert_eq!(ids, [1, 2, 3, 4, 5]);
        assert_eq!(g.nodos[0].project_scope.as_deref(), Some("Proyecto"));
        assert_eq!(g.nodos[1].topic.as_deref(), Some("tema"));
        assert_eq!(g.nodos[2].project_scope, None);
        assert_eq!(g.nodos[0].trigger, "spark 1");
        let prohibidos = [k.pendiente, k.preferencia, k.sustituido];
        let extremos = g
            .parecido
            .iter()
            .flat_map(|p| [p.a, p.b])
            .chain(g.hermanas.iter().flat_map(|p| [p.a, p.b]))
            .chain(g.juntas.iter().flat_map(|p| [p.a, p.b]));
        for e in extremos {
            assert!(!prohibidos.contains(&e), "{e} no es un nodo");
        }
        let parecido: Vec<(i64, i64)> = g
            .parecido
            .iter()
            .map(|p| (p.a.valor(), p.b.valor()))
            .collect();
        assert_eq!(parecido, [(1, 2), (2, 3)]);
        assert!((g.parecido[0].similitud - 0.8).abs() < 1e-12);
        assert_eq!(g.hermanas, [ParHermanas { a: id(2), b: id(3) }]);
        let pe = k.a.leer(leer_pares_entidad).unwrap();
        let pares: Vec<(i64, i64)> = pe
            .pares
            .iter()
            .map(|p| (p.a.valor(), p.b.valor()))
            .collect();
        assert_eq!(pares, [(1, 2), (1, 3)]);
    }

    #[test]
    fn recordados_juntos_exige_el_minimo_de_veces() {
        let mut k = corpus();
        let g = k.a.leer(leer_grafo_fuerte).unwrap();
        assert_eq!(
            g.juntas,
            [
                ParJuntas {
                    a: id(2),
                    b: id(3),
                    veces: 2
                },
                ParJuntas {
                    a: id(3),
                    b: id(4),
                    veces: 5
                },
            ]
        );
    }

    #[test]
    fn entidad_compartida_da_un_par_por_pareja_con_la_rareza_de_la_mas_rara() {
        let mut k = corpus();
        let pe = k.a.leer(leer_pares_entidad).unwrap();
        assert_eq!(pe.pares.len(), 2, "(1,2) comparte x e y y cuenta una vez");
        let rareza = |n: u32| {
            pe.pares
                .iter()
                .find(|p| p.b.valor() == i64::from(n))
                .unwrap()
                .rareza
        };
        // `y` está en 2 nodos y `x` en 3: la pareja (1,2) toma el IDF de `y`; (1,3) solo tiene `x`.
        assert!(rareza(2) > rareza(3));
        let n = k.a.leer(total_de_activas).unwrap();
        assert!((rareza(2) - idf_por_frecuencia(n, Some(2))).abs() < 1e-12);
        assert!((rareza(3) - idf_por_frecuencia(n, Some(3))).abs() < 1e-12);
        // La escala del peso nunca queda por debajo de la rareza de un par.
        assert!(pe.pares.iter().all(|p| pe.rareza_maxima >= p.rareza));
        assert!((pe.rareza_maxima - idf_por_frecuencia(n, Some(1))).abs() < 1e-12);
    }

    #[test]
    fn la_lectura_no_modifica_la_base() {
        let mut k = corpus();
        let antes = k.a.leer(|l| huellas_de_tablas(l.conexion())).unwrap();
        k.a.leer(leer_grafo_fuerte).unwrap();
        k.a.leer(leer_pares_entidad).unwrap();
        let despues = k.a.leer(|l| huellas_de_tablas(l.conexion())).unwrap();
        assert_eq!(antes, despues);
    }

    #[test]
    fn una_base_sin_sparks_da_un_grafo_vacio() {
        let c = Carpeta::nueva();
        let mut a = abrir(&c);
        assert_eq!(a.leer(leer_grafo_fuerte).unwrap(), GrafoFuerte::default());
        assert!(a.leer(leer_pares_entidad).unwrap().pares.is_empty());
    }
}
