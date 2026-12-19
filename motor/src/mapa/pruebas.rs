//! Pruebas de la puerta del mapa sobre una base real de prueba (criterios 14, 15, 16, 20, 21, 23,
//! 45 y 46 de la especificación y las propiedades de tibio, frío y encendido).
//!
//! Los contadores de `incidencias` son del proceso y las pruebas corren en paralelo: se comprueba
//! que SUBEN (`>`), nunca su valor exacto, y las comparaciones de respuestas descartan esa clave.

use std::collections::BTreeSet;
use std::sync::Mutex;

use super::decision::{decidir, Decision};
use super::preparado::{Datos, Preparado};
use super::*;
use crate::almacen::grafo::{
    calcular_huella, guardar_posiciones, leer_posiciones, GrafoFuerte, MotivoDescarte, NodoMapa,
    ParEntidad, ParHermanas, ParJuntas, ParParecido, ParesEntidad, PosicionesGuardadas,
};
use crate::almacen::memorias::{alta, NuevaMemoria};
use crate::almacen::pruebas_comunes::{almacen_vacio, vector_de_semilla, Carpeta};
use crate::almacen::{meta, Almacen, IdMemoria, PERFIL_POR_DEFECTO};
use crate::cifra::Huella;
use crate::json::{escribir, Valor};
use crate::tuberia::marco::LIMITE_LINEA;

fn config() -> Config {
    Config::desde_pares(std::iter::empty::<(String, String)>())
}

fn id(n: i64) -> IdMemoria {
    IdMemoria::nuevo(n).unwrap()
}

/// Base de prueba con Sparks 1..=n: proyecto «Alfa» (resto 1), «Beta» (resto 2) o ninguno (resto
/// 0); parecido entre consecutivos, hermanas cada tres y entidad compartida cada dos.
struct Corpus {
    base: Mutex<Almacen>,
    _carpeta: Carpeta,
}

fn sql(base: &Mutex<Almacen>, sentencia: &'static str, p: &[&dyn crate::almacen::sqlite::Ligable]) {
    base.con(|a| {
        a.escribir(|t| {
            t.conexion().preparar(sentencia)?.ejecutar(p)?;
            Ok(())
        })
    })
    .unwrap();
}

fn proyecto_de(i: i64) -> Option<String> {
    match i % 3 {
        1 => Some("Alfa".to_owned()),
        2 => Some("Beta".to_owned()),
        _ => None,
    }
}

/// Añade el Spark `i` (los ids son correlativos en una base nueva) y sus relaciones con los
/// anteriores.
fn anadir(base: &Mutex<Almacen>, i: i64) {
    let m = NuevaMemoria {
        trigger: format!("spark {i}"),
        lesson: format!("lección {i}"),
        topic: (i % 4 == 0).then(|| "tema".to_owned()),
        project_scope: proyecto_de(i),
        importance: Some(0.5),
        vector: vector_de_semilla(i, PERFIL_POR_DEFECTO.dimension),
        ..NuevaMemoria::default()
    };
    let nuevo = base.con(|a| a.escribir(|t| alta(t, &m))).unwrap().id;
    assert_eq!(nuevo.valor(), i);
    for (previo, tabla) in [(1, 0), (2, 1), (3, 2)] {
        let a = i - previo;
        if a < 1 || (tabla == 1 && i % 3 != 0) || (tabla == 2 && i % 2 != 0) {
            continue;
        }
        match tabla {
            0 => sql(
                base,
                "INSERT INTO memory_semantic_edges VALUES (?1, ?2, 0.8, 1)",
                &[&a, &i],
            ),
            1 => sql(
                base,
                "INSERT INTO memory_sibling_edges (memory_id_a, memory_id_b, created_at) VALUES (?1, ?2, 1)",
                &[&a, &i],
            ),
            _ => sql(
                base,
                "INSERT INTO memory_edges VALUES (?1, ?2, 'e', 0.5, 1, 1)",
                &[&a, &i],
            ),
        }
    }
}

fn corpus(n: i64) -> Corpus {
    let carpeta = Carpeta::nueva();
    let c = Corpus {
        base: Mutex::new(almacen_vacio(&carpeta)),
        _carpeta: carpeta,
    };
    for i in 1..=n {
        anadir(&c.base, i);
    }
    c
}

fn mapa_de(base: &Mutex<Almacen>) -> Valor {
    obtener_mapa(base, &config(), &[]).unwrap()
}

fn lista<'a>(v: &'a Valor, campo: &str) -> &'a [Valor] {
    v.campo(campo).and_then(Valor::como_lista).unwrap()
}

fn num(v: &Valor, i: usize) -> f64 {
    v.como_lista().unwrap()[i].como_numero().unwrap()
}

fn texto(v: &Valor, campo: &str) -> String {
    v.campo(campo)
        .and_then(Valor::como_texto)
        .unwrap()
        .to_owned()
}

/// La respuesta sin `incidencias`: esa clave es global del proceso y varía entre pruebas.
fn sin_incidencias(v: &Valor) -> Valor {
    let mut v = v.clone();
    if let Valor::Objeto(o) = &mut v {
        o.eliminar("incidencias");
    }
    v
}

fn guardado(base: &Mutex<Almacen>) -> Option<String> {
    base.con(|a| a.leer(|l| meta::leer(l, crate::almacen::grafo::CLAVE_DE_POSICIONES)))
        .unwrap()
}

fn fijar_guardado(base: &Mutex<Almacen>, valor: &str) {
    base.con(|a| a.escribir(|t| meta::fijar(t, crate::almacen::grafo::CLAVE_DE_POSICIONES, valor)))
        .unwrap();
}

#[test]
fn una_base_vacia_da_un_mapa_vacio_sin_fallar() {
    let c = corpus(0);
    let m = mapa_de(&c.base);
    assert!(lista(&m, "nodos").is_empty());
    assert!(lista(&m, "textos").is_empty());
    assert!(lista(&m, "proyectos").is_empty());
    assert_eq!(m.campo("recortado"), Some(&Valor::Booleano(false)));
    assert_eq!(lista(&m, "caja").len(), 6);
    let e = pares_entidad(&c.base, &texto(&m, "revision")).unwrap();
    assert!(lista(&e, "entidad").is_empty());
}

#[test]
fn criterio_20_la_respuesta_tiene_la_forma_del_apartado_7_1() {
    let c = corpus(30);
    let m = mapa_de(&c.base);
    let nodos = lista(&m, "nodos");
    let textos = lista(&m, "textos");
    let proyectos = lista(&m, "proyectos");
    assert_eq!(nodos.len(), 30);
    assert_eq!(textos.len(), nodos.len());
    let ids: Vec<f64> = nodos.iter().map(|n| num(n, 0)).collect();
    assert!(ids.windows(2).all(|w| w[0] < w[1]), "ordenado por id");
    for n in nodos {
        // `[id, x, y, z, importancia, proyecto]`.
        assert_eq!(n.como_lista().unwrap().len(), 6);
        assert_eq!(num(n, 4), 0.5, "importancia");
        let p = num(n, 5);
        assert!(p == -1.0 || (0.0..proyectos.len() as f64).contains(&p));
    }
    let [Valor::Texto(trigger), tema] = textos[3].como_lista().unwrap() else {
        panic!("textos mal formado")
    };
    assert_eq!(trigger, "spark 4");
    assert_eq!(tema, &Valor::Texto("tema".into()));
    assert_eq!(textos[0].como_lista().unwrap()[1], Valor::Nulo);
    let total: f64 = proyectos
        .iter()
        .map(|p| p.campo("n").and_then(Valor::como_numero).unwrap())
        .sum();
    assert_eq!(total, 20.0, "solo cuentan los nodos con proyecto");
    assert!(proyectos
        .iter()
        .all(|p| p.campo("encendido") == Some(&Valor::Booleano(false))));
    let rel = m.campo("relaciones").unwrap();
    for (clase, columnas, minimo) in [("parecido", 3, 29), ("hermanas", 2, 9), ("juntas", 3, 0)] {
        let pares = lista(rel, clase);
        assert!(pares.len() >= minimo, "{clase}: {}", pares.len());
        for p in pares {
            assert_eq!(p.como_lista().unwrap().len(), columnas);
            let (i, j) = (num(p, 0), num(p, 1));
            assert!(i < j && j < nodos.len() as f64, "{clase}: ({i}, {j})");
        }
    }
    assert!(rel.campo("entidad").is_none(), "la entidad va aparte");
    // Criterio 45: tres coordenadas finitas por nodo y una caja de seis números que las contiene.
    let caja: Vec<f64> = lista(&m, "caja")
        .iter()
        .map(|v| v.como_numero().unwrap())
        .collect();
    let [x0, y0, z0, x1, y1, z1] = caja[..] else {
        panic!("caja de seis números")
    };
    let mut profundidades = BTreeSet::new();
    for n in nodos {
        let (x, y, z) = (num(n, 1), num(n, 2), num(n, 3));
        assert!(x.is_finite() && y.is_finite() && z.is_finite());
        assert!(
            (x0..=x1).contains(&x) && (y0..=y1).contains(&y) && (z0..=z1).contains(&z),
            "dentro de la caja"
        );
        profundidades.insert(z.to_bits());
    }
    assert!(profundidades.len() > 1, "el mapa usa la profundidad");
    let inc = m.campo("incidencias").unwrap();
    for clave in [
        "posiciones_descartadas",
        "guardados_fallidos",
        "nodos_reiniciados",
        "rutas_ignoradas",
        "listados_truncados",
    ] {
        assert!(
            inc.campo(clave).and_then(Valor::como_numero).is_some(),
            "{clave}"
        );
    }
}

#[test]
fn criterio_14_con_la_huella_sin_cambios_no_coloca_ni_escribe() {
    let c = corpus(30);
    let primera = mapa_de(&c.base);
    let revision = Huella::leer(&texto(&primera, "revision")).unwrap();
    // Se sustituye lo guardado por otras posiciones VÁLIDAS con la misma huella: si la segunda
    // petición colocara, devolvería las suyas; si escribiera, habría machacado estas.
    let PosicionesGuardadas::Valida { posiciones, .. } =
        c.base.con(|a| a.leer(leer_posiciones)).unwrap()
    else {
        panic!("tras la primera petición hay un mapa guardado")
    };
    let movidas: Vec<_> = posiciones
        .iter()
        .map(|p| crate::almacen::grafo::Posicion {
            id: p.id,
            punto: p.punto + Punto::nuevo(500.0, -250.0, 125.0),
        })
        .collect();
    c.base
        .con(|a| a.escribir(|t| guardar_posiciones(t, &revision, &movidas)))
        .unwrap();
    let antes = guardado(&c.base);
    let segunda = mapa_de(&c.base);
    assert_eq!(guardado(&c.base), antes, "la base queda idéntica");
    let (n0, n1) = (lista(&primera, "nodos"), lista(&segunda, "nodos"));
    assert_eq!(num(&n1[0], 1), num(&n0[0], 1) + 500.0, "sirve lo guardado");
    assert_eq!(num(&n1[0], 3), num(&n0[0], 3) + 125.0, "con su profundidad");
    let tercera = mapa_de(&c.base);
    assert_eq!(sin_incidencias(&tercera), sin_incidencias(&segunda));
    assert_eq!(texto(&segunda, "revision"), texto(&primera, "revision"));
}

#[test]
fn criterio_15_un_valor_guardado_malo_se_descarta_se_cuenta_y_se_recoloca_en_frio() {
    let c = corpus(30);
    let base_buena = mapa_de(&c.base);
    let enorme = "x".repeat(9 * 1024 * 1024);
    for malo in [
        "{esto no es json".to_owned(),
        r#"{"v":99,"huella":"00","p":[]}"#.to_owned(),
        enorme,
        r#"{"v":1,"huella":"zz","p":[[1,1,1]]}"#.to_owned(),
    ] {
        fijar_guardado(&c.base, &malo);
        let antes = incidencias().posiciones_descartadas;
        let m = mapa_de(&c.base);
        assert!(
            incidencias().posiciones_descartadas > antes,
            "el descarte se cuenta ({} bytes)",
            malo.len()
        );
        assert_eq!(
            sin_incidencias(&m),
            sin_incidencias(&base_buena),
            "frío determinista"
        );
        let PosicionesGuardadas::Valida { huella, .. } =
            c.base.con(|a| a.leer(leer_posiciones)).unwrap()
        else {
            panic!("queda guardado bien")
        };
        assert_eq!(huella.to_string(), texto(&m, "revision"));
    }
}

#[test]
fn criterio_46_un_mapa_plano_guardado_se_descarta_y_se_vuelve_a_guardar_en_3d() {
    let c = corpus(30);
    let base_buena = mapa_de(&c.base);
    // Lo que guardaba el mapa plano: misma huella vigente, `v:1` y dos coordenadas por nodo.
    let revision = texto(&base_buena, "revision");
    let filas: Vec<String> = (1..=30).map(|i| format!("[{i},{i}.5,-{i}]")).collect();
    let plano = format!(
        "{{\"v\":1,\"huella\":\"{revision}\",\"p\":[{}]}}",
        filas.join(",")
    );
    fijar_guardado(&c.base, &plano);
    let antes = incidencias().posiciones_descartadas;
    let m = mapa_de(&c.base);
    assert!(incidencias().posiciones_descartadas > antes, "se cuenta");
    assert_eq!(
        sin_incidencias(&m),
        sin_incidencias(&base_buena),
        "se coloca en frío"
    );
    let nuevo = guardado(&c.base).unwrap();
    assert!(nuevo.starts_with("{\"v\":2,"), "{nuevo:.40}");
    // El siguiente arranque ya lee `v:2` y lo reutiliza tal cual, sin reescribirlo.
    assert!(matches!(
        c.base.con(|a| a.leer(leer_posiciones)).unwrap(),
        PosicionesGuardadas::Valida { .. }
    ));
    let otra = mapa_de(&c.base);
    assert_eq!(guardado(&c.base), Some(nuevo), "no reescribe lo leído");
    assert_eq!(sin_incidencias(&otra), sin_incidencias(&m));
}

#[test]
fn criterio_16_borrar_la_clave_no_rompe_nada_y_se_regenera() {
    let c = corpus(30);
    let primera = mapa_de(&c.base);
    sql(
        &c.base,
        "DELETE FROM corpus_meta WHERE key = 'mapa_posiciones'",
        &[],
    );
    assert_eq!(guardado(&c.base), None);
    let segunda = mapa_de(&c.base);
    assert_eq!(sin_incidencias(&segunda), sin_incidencias(&primera));
    assert!(guardado(&c.base).is_some(), "regenerada");
}

#[test]
fn anadir_un_spark_cambia_la_huella_y_coloca_en_tibio_sin_mover_el_resto() {
    let c = corpus(30);
    let antes = mapa_de(&c.base);
    anadir(&c.base, 31);
    let despues = mapa_de(&c.base);
    assert_ne!(texto(&antes, "revision"), texto(&despues, "revision"));
    let (n0, n1) = (lista(&antes, "nodos"), lista(&despues, "nodos"));
    assert_eq!(n1.len(), 31);
    let caja = Valor::Lista(lista(&antes, "caja").to_vec());
    let esquina = |k: usize| Punto::nuevo(num(&caja, k), num(&caja, k + 1), num(&caja, k + 2));
    let diagonal = esquina(0).distancia(esquina(3));
    let punto = |n: &Valor| Punto::nuevo(num(n, 1), num(n, 2), num(n, 3));
    let mut moves: Vec<f64> = n0
        .iter()
        .zip(n1)
        .map(|(a, b)| punto(a).distancia(punto(b)))
        .collect();
    moves.sort_by(f64::total_cmp);
    let mediana = moves[moves.len() / 2];
    assert!(
        mediana < 0.02 * diagonal,
        "mediana {mediana} frente a diagonal {diagonal}"
    );
    // Lo de la base nueva se guardó: la petición siguiente reutiliza.
    let otra = mapa_de(&c.base);
    assert_eq!(sin_incidencias(&otra), sin_incidencias(&despues));
}

#[test]
fn por_encima_del_umbral_de_nuevos_coloca_en_frio() {
    // Misma historia en dos bases: en una se coloca a 20 y se añaden 10 (33 %: frío); en la otra se
    // coloca directamente a 30 en frío. Con el frío determinista, las posiciones coinciden.
    let grande = corpus(20);
    mapa_de(&grande.base);
    for i in 21..=30 {
        anadir(&grande.base, i);
    }
    let desde_guardado = mapa_de(&grande.base);
    let directa = corpus(30);
    let en_frio = mapa_de(&directa.base);
    assert_eq!(sin_incidencias(&desde_guardado), sin_incidencias(&en_frio));
}

#[test]
fn la_decision_sigue_la_politica_de_huella_y_proporcion() {
    let h0 = calcular_huella(&[], &[]);
    let h1 = calcular_huella(
        &[crate::almacen::grafo::NodoDeHuella {
            id: id(1),
            proyecto: None,
        }],
        &[],
    );
    let pos = |n: i64| crate::almacen::grafo::Posicion {
        id: id(n),
        punto: Punto::nuevo(n as f64, 0.0, -(n as f64)),
    };
    let valida = |huella, hasta: i64| PosicionesGuardadas::Valida {
        huella,
        posiciones: (1..=hasta).map(pos).collect(),
    };
    let ids = |hasta: i64| (1..=hasta).map(id).collect::<Vec<_>>();
    assert!(
        matches!(decidir(valida(h0, 10), &h0, &ids(10)), Decision::Reutilizar(p) if p.len() == 10)
    );
    assert!(matches!(decidir(valida(h1, 10), &h0, &ids(10)), Decision::Tibio(p) if p.len() == 10));
    // 2 nuevos de 12 (16,7 %): tibio. 3 de 13 (23 %): frío.
    assert!(matches!(decidir(valida(h1, 10), &h0, &ids(12)), Decision::Tibio(p) if p.len() == 10));
    assert_eq!(decidir(valida(h1, 10), &h0, &ids(13)), Decision::Frio(None));
    // Justo en el 20 % (2 de 10) todavía es tibio: el umbral es «más de».
    assert!(matches!(
        decidir(valida(h1, 8), &h0, &ids(10)),
        Decision::Tibio(_)
    ));
    // Un id guardado que ya no existe se ignora.
    assert!(matches!(decidir(valida(h1, 10), &h0, &ids(9)), Decision::Tibio(p) if p.len() == 9));
    assert_eq!(
        decidir(PosicionesGuardadas::Ausente, &h0, &ids(3)),
        Decision::Frio(None)
    );
    assert_eq!(
        decidir(
            PosicionesGuardadas::Descartada(MotivoDescarte::Version),
            &h0,
            &ids(3)
        ),
        Decision::Frio(Some(MotivoDescarte::Version))
    );
}

#[test]
fn el_encendido_llega_a_los_proyectos_y_sin_carpetas_no_se_enciende_nada() {
    let c = corpus(30);
    let raiz = Carpeta::nueva();
    std::fs::create_dir_all(raiz.fichero("ALFA")).unwrap();
    let carpetas = vec![raiz.ruta().to_string_lossy().into_owned()];
    let m = obtener_mapa(&c.base, &config(), &carpetas).unwrap();
    let encendido = |m: &Valor, nombre: &str| {
        lista(m, "proyectos")
            .iter()
            .find(|p| p.campo("nombre") == Some(&Valor::Texto(nombre.into())))
            .and_then(|p| p.campo("encendido").cloned())
            .unwrap()
    };
    assert_eq!(encendido(&m, "Alfa"), Valor::Booleano(true));
    assert_eq!(encendido(&m, "Beta"), Valor::Booleano(false));
    let sin = obtener_mapa(&c.base, &config(), &[]).unwrap();
    assert_eq!(encendido(&sin, "Alfa"), Valor::Booleano(false));
    // Las rutas relativas se ignoran y se cuentan.
    let antes = incidencias().rutas_ignoradas;
    obtener_mapa(&c.base, &config(), &["relativa/ruta".to_owned()]).unwrap();
    assert!(incidencias().rutas_ignoradas > antes);
}

#[test]
fn criterio_21_la_entidad_con_revision_vieja_caduca_y_con_la_vigente_da_los_pares() {
    let c = corpus(30);
    let m = mapa_de(&c.base);
    let vieja = texto(&m, "revision");
    let e = pares_entidad(&c.base, &vieja).unwrap();
    assert_eq!(texto(&e, "revision"), vieja);
    let pares = lista(&e, "entidad");
    assert!(!pares.is_empty());
    for p in pares {
        let (i, j, w) = (num(p, 0), num(p, 1), num(p, 2));
        assert!(
            i < j && j < 30.0 && (0.0..=0.25).contains(&w),
            "({i}, {j}, {w})"
        );
    }
    anadir(&c.base, 31);
    let caducada = pares_entidad(&c.base, &vieja).unwrap();
    assert_eq!(caducada.campo("caducado"), Some(&Valor::Booleano(true)));
    assert!(caducada.campo("entidad").is_none());
    let basura = pares_entidad(&c.base, "no es una huella").unwrap();
    assert_eq!(basura.campo("caducado"), Some(&Valor::Booleano(true)));
    // La revisión de `admin.grafoEntidad` es la de `admin.grafo`, no otra.
    let nueva = mapa_de(&c.base);
    let vigente = pares_entidad(&c.base, &texto(&nueva, "revision")).unwrap();
    assert!(vigente.campo("caducado").is_none());
}

/// Generador congruencial: las pruebas necesitan datos sintéticos reproducibles, no calidad.
fn siguiente(s: &mut u64) -> u64 {
    *s = s
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    *s >> 33
}

fn pares_unicos(n: usize, cuantos: usize, semilla: &mut u64) -> BTreeSet<(usize, usize)> {
    let mut set = BTreeSet::new();
    while set.len() < cuantos {
        let (a, b) = (
            siguiente(semilla) as usize % n,
            siguiente(semilla) as usize % n,
        );
        if a != b {
            set.insert((a.min(b), a.max(b)));
        }
    }
    set
}

#[test]
fn criterio_23_las_respuestas_del_tamano_real_caben_en_el_tope_de_la_tuberia() {
    const N: usize = 2_300;
    let mut s = 7_u64;
    let nodos: Vec<NodoMapa> = (1..=N as i64)
        .map(|i| NodoMapa {
            id: id(i),
            importancia: 0.5,
            project_scope: Some(format!("Proyecto sintético número {}", i % 40)),
            trigger: format!("{i:>6} ").repeat(25).chars().take(150).collect(),
            topic: Some("tema-sintetico-de-prueba".to_owned()),
        })
        .collect();
    let par = |(a, b): (usize, usize)| (id(a as i64 + 1), id(b as i64 + 1));
    let fuertes = pares_unicos(N, 5_600, &mut s);
    let mut it = fuertes.iter().copied();
    let parecido = it
        .by_ref()
        .take(4_000)
        .map(|p| ParParecido {
            a: par(p).0,
            b: par(p).1,
            similitud: 0.8123456789,
        })
        .collect();
    let hermanas = it
        .by_ref()
        .take(950)
        .map(|p| ParHermanas {
            a: par(p).0,
            b: par(p).1,
        })
        .collect();
    let juntas = it
        .map(|p| ParJuntas {
            a: par(p).0,
            b: par(p).1,
            veces: 2 + (siguiente(&mut s) % 9) as u32,
        })
        .collect();
    let entidad = pares_unicos(N, 26_000, &mut s)
        .into_iter()
        .map(|p| ParEntidad {
            a: par(p).0,
            b: par(p).1,
            rareza: 3.123456789,
        })
        .collect();
    let datos = Datos {
        fuerte: GrafoFuerte {
            nodos,
            parecido,
            hermanas,
            juntas,
        },
        entidad: ParesEntidad {
            rareza_maxima: 7.0,
            pares: entidad,
        },
    };
    let p = Preparado::nuevo(datos).unwrap();
    assert!(!p.grafo().recortado());
    // Posiciones con la anchura de dígitos de un mapa real (miles, tres decimales).
    let puntos: Vec<Punto> = (0..N)
        .map(|i| {
            Punto::nuevo(
                -1234.567 + i as f64 * 1.001,
                987.654 - i as f64 * 0.999,
                -567.891 + i as f64 * 0.503,
            )
        })
        .collect();
    let encendidos: BTreeSet<String> = BTreeSet::new();
    let principal = respuesta::mapa(&p, &puntos, caja(&puntos), &encendidos, &incidencias());
    let entidad = respuesta::entidad(&p);
    let (a, b) = (
        escribir(&principal).unwrap().len(),
        escribir(&entidad).unwrap().len(),
    );
    eprintln!(
        "criterio 23: admin.grafo {a} bytes, admin.grafoEntidad {b} bytes (tope {LIMITE_LINEA})"
    );
    assert!(a < LIMITE_LINEA && b < LIMITE_LINEA);
    assert_eq!(lista(&entidad, "entidad").len(), 26_000);
}
