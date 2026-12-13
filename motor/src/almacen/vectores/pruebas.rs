//! Pruebas del índice de vectores (especificación §10, paso 5): equivalencia AL BIT con
//! sqlite-vec y propiedades de la búsqueda y de la copia en memoria.
//!
//! La referencia es `tests/datos/vecinos_node.json`, que genera `tests/datos/gen_vecinos.mjs` con
//! la extensión sqlite-vec 0.1.9 REAL: para cada consulta y cada `k` (10, 50, 2.000 y 4.096), los
//! ids, el orden y los BITS de la distancia que devuelve. Estas pruebas NO necesitan Node.
//!
//! Qué se compara y por qué así: las distancias deben ser idénticas al bit; el orden también,
//! salvo entre vectores con distancia exactamente igual, cuyo orden en sqlite-vec depende del
//! hueco que ocupan en sus trozos y se sustituye por «id ascendente» (DA-1). Por eso: (1) la
//! secuencia de bits de distancia es idéntica; (2) el conjunto de ids de cada grupo de distancia
//! igual es idéntico, salvo el último grupo, que puede quedar cortado por `k` y entonces solo se
//! exige que cada id devuelto por sqlite-vec esté en nuestro ranking completo con esa misma
//! distancia; (3) nuestro orden dentro de un grupo es por id ascendente.

use std::collections::{HashMap, HashSet};

use super::*;
use crate::almacen::id::idm;
use crate::almacen::pruebas_comunes::{leer_referencia, vector_de_semilla};
use crate::json::Valor as Json;

fn num(j: &Json) -> f64 {
    j.como_numero().unwrap()
}

/// Vector de una especificación `[semilla, dim, multiplicador, [[indice, bits_f32]...]]` (ver
/// `gen_vecinos.mjs`): la semilla, multiplicada por una potencia de dos (exacto) y con los
/// componentes sustituidos por los f32 dados.
fn vector_de(spec: &Json) -> Vec<f32> {
    let l = spec.como_lista().unwrap();
    let (semilla, dim, mult) = (num(&l[0]) as i64, num(&l[1]) as usize, num(&l[2]) as f32);
    let mut v = vector_de_semilla(semilla, dim);
    if mult != 1.0 {
        for x in &mut v {
            *x *= mult;
        }
    }
    for s in l[3].como_lista().unwrap() {
        let par = s.como_lista().unwrap();
        v[num(&par[0]) as usize] = f32::from_bits(num(&par[1]) as u32);
    }
    v
}

fn indice_de(
    dim: usize,
    trigger: &[(i64, Vec<f32>)],
    lesson: &[(i64, Vec<f32>)],
) -> IndiceVectorial {
    let mut indice = IndiceVectorial::vacio(dim);
    let mut cambios = Vec::new();
    for (e, vectores) in [(Espacio::Trigger, trigger), (Espacio::Lesson, lesson)] {
        for (id, v) in vectores {
            cambios.push(Cambio {
                espacio: e,
                id: idm(*id),
                vector: Some(v.clone()),
            });
        }
    }
    indice.aplicar(cambios);
    indice
}

fn espacio_de(nombre: &str) -> Espacio {
    match nombre {
        "trigger" => Espacio::Trigger,
        "lesson" => Espacio::Lesson,
        otro => panic!("espacio {otro}"),
    }
}

fn vectores_del_caso(caso: &Json, clave: &str) -> Vec<(i64, Vec<f32>)> {
    caso.campo(clave)
        .unwrap()
        .como_lista()
        .unwrap()
        .iter()
        .map(|e| {
            (
                num(e.campo("id").unwrap()) as i64,
                vector_de(e.campo("v").unwrap()),
            )
        })
        .collect()
}

/// Compara lo nuestro con lo de sqlite-vec para un `k` (ver la cabecera). Devuelve cuántos
/// grupos de distancia igual con más de un id se han comprobado, para saber que los empates se
/// ejercitan de verdad.
fn comparar(
    nuestros: &[Vecino],
    completo: &HashMap<i64, u32>,
    referencia: &[f64],
    etiqueta: &str,
) -> usize {
    assert_eq!(nuestros.len() * 2, referencia.len(), "{etiqueta}: longitud");
    let ref_pares: Vec<(i64, u32)> = referencia
        .chunks(2)
        .map(|p| (p[0] as i64, p[1] as u32))
        .collect();
    // (1) mismos bits de distancia, en el mismo orden.
    let bits_nuestros: Vec<u32> = nuestros.iter().map(|v| v.distancia.to_bits()).collect();
    let bits_ref: Vec<u32> = ref_pares.iter().map(|p| p.1).collect();
    assert_eq!(bits_nuestros, bits_ref, "{etiqueta}: bits de distancia");
    // (2) grupos de distancia exactamente igual.
    let mut grupos_con_empate = 0;
    let mut i = 0;
    while i < nuestros.len() {
        let mut j = i;
        while j < nuestros.len() && bits_ref[j] == bits_ref[i] {
            j += 1;
        }
        let nuestros_ids: Vec<i64> = nuestros[i..j].iter().map(|v| v.id.valor()).collect();
        // (3) dentro del grupo, id ascendente (DA-1).
        assert!(
            nuestros_ids.windows(2).all(|w| w[0] < w[1]),
            "{etiqueta}: empate no ordenado por id"
        );
        if j - i > 1 {
            grupos_con_empate += 1;
        }
        let ultimo = j == nuestros.len();
        if ultimo {
            for (id, bits) in &ref_pares[i..j] {
                assert_eq!(
                    completo.get(id),
                    Some(bits),
                    "{etiqueta}: id {id} del último grupo"
                );
            }
        } else {
            let mut a = nuestros_ids;
            let mut b: Vec<i64> = ref_pares[i..j].iter().map(|p| p.0).collect();
            a.sort_unstable();
            b.sort_unstable();
            assert_eq!(a, b, "{etiqueta}: ids de un grupo de distancia igual");
        }
        i = j;
    }
    grupos_con_empate
}

#[test]
fn los_vecinos_salen_identicos_al_bit_a_los_de_sqlite_vec() {
    let r = leer_referencia("vecinos_node.json");
    let ks: Vec<usize> = r
        .campo("ks")
        .unwrap()
        .como_lista()
        .unwrap()
        .iter()
        .map(|k| num(k) as usize)
        .collect();
    assert_eq!(ks, [10, 50, 2000, 4096]);
    let mut comprobadas = 0;
    let mut con_empate = 0;
    for caso in r.campo("casos").unwrap().como_lista().unwrap() {
        let nombre = caso.campo("nombre").unwrap().como_texto().unwrap();
        let dim = num(caso.campo("dim").unwrap()) as usize;
        let trigger = vectores_del_caso(caso, "trigger");
        let lesson = vectores_del_caso(caso, "lesson");
        let indice = indice_de(dim, &trigger, &lesson);
        assert_eq!(
            (indice.len(Espacio::Trigger), indice.len(Espacio::Lesson)),
            (trigger.len(), lesson.len())
        );
        for (n, q) in caso
            .campo("consultas")
            .unwrap()
            .como_lista()
            .unwrap()
            .iter()
            .enumerate()
        {
            let e = espacio_de(q.campo("espacio").unwrap().como_texto().unwrap());
            let consulta = vector_de(q.campo("v").unwrap());
            let tamano = indice.len(e);
            // Ranking completo propio: id -> bits, para el último grupo cortado por k.
            let todos = indice.vecinos(e, &consulta, tamano, None, &[]).unwrap();
            assert_eq!(todos.len(), tamano);
            let completo: HashMap<i64, u32> = todos
                .iter()
                .map(|v| (v.id.valor(), v.distancia.to_bits()))
                .collect();
            for k in &ks {
                let clave = k.to_string();
                let referencia: Vec<f64> = q
                    .campo("resultados")
                    .unwrap()
                    .campo(&clave)
                    .unwrap()
                    .como_lista()
                    .unwrap()
                    .iter()
                    .map(num)
                    .collect();
                let nuestros = indice.vecinos(e, &consulta, *k, None, &[]).unwrap();
                assert_eq!(nuestros.len(), (*k).min(tamano));
                con_empate += comparar(
                    &nuestros,
                    &completo,
                    &referencia,
                    &format!("{nombre} consulta {n} k={k}"),
                );
                comprobadas += 1;
            }
        }
    }
    // 18 + 6 + 4 + 4 consultas por 4 valores de k.
    assert_eq!(comprobadas, 32 * 4);
    // Que los empates y los casi empates se ejercitan de verdad: sin ellos la prueba sería más débil.
    assert!(con_empate > 50, "solo {con_empate} grupos con empate");
}

// ── Propiedades ───────────────────────────────────────────────────────────────────────────

/// xorshift64 con semilla fija: las secuencias al azar son reproducibles.
struct Azar(u64);

impl Azar {
    fn siguiente(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn hasta(&mut self, n: usize) -> usize {
        (self.siguiente() % n as u64) as usize
    }
    /// Vector de enteros pequeños (de -2 a 2): muchos empates y vectores idénticos; nunca nulo.
    fn vector(&mut self, dim: usize) -> Vec<f32> {
        let mut v: Vec<f32> = (0..dim).map(|_| self.hasta(5) as f32 - 2.0).collect();
        if v.iter().all(|x| *x == 0.0) {
            v[self.hasta(dim)] = 1.0;
        }
        v
    }
}

/// Lo que debe devolver la búsqueda: todas las distancias con la referencia escalar, ordenadas
/// por `(distancia, id)`.
fn esperado(
    modelo: &HashMap<i64, Vec<f32>>,
    consulta: &[f32],
    k: usize,
    admitidos: Option<&HashSet<i64>>,
) -> Vec<(i64, u32)> {
    let mut todos: Vec<(f32, i64)> = modelo
        .iter()
        .filter(|(id, _)| admitidos.is_none_or(|a| a.contains(id)))
        .map(|(id, v)| (distancia_plana(v, consulta), *id))
        .collect();
    todos.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    todos.truncate(k);
    todos.into_iter().map(|(d, id)| (id, d.to_bits())).collect()
}

fn como_pares(v: &[Vecino]) -> Vec<(i64, u32)> {
    v.iter()
        .map(|x| (x.id.valor(), x.distancia.to_bits()))
        .collect()
}

#[test]
fn el_resultado_coincide_con_ordenar_todas_las_distancias_con_y_sin_prefiltro() {
    let mut azar = Azar(0x9E37_79B9_7F4A_7C15);
    for _ in 0..300 {
        let dim = 1 + azar.hasta(20);
        let n = azar.hasta(40);
        let modelo: HashMap<i64, Vec<f32>> = (0..n)
            .map(|_| ((azar.hasta(1000) as i64) + 1, azar.vector(dim)))
            .collect();
        let vectores: Vec<(i64, Vec<f32>)> = modelo.iter().map(|(i, v)| (*i, v.clone())).collect();
        let indice = indice_de(dim, &vectores, &[]);
        let consulta = azar.vector(dim);
        let admitidos: HashSet<i64> = modelo
            .keys()
            .copied()
            .filter(|_| azar.hasta(2) == 0)
            .collect();
        let admitidos_ids: HashSet<IdMemoria> = admitidos.iter().map(|i| idm(*i)).collect();
        for k in [0, 1, 3, 10, modelo.len(), modelo.len() + 5] {
            let sin = indice
                .vecinos(Espacio::Trigger, &consulta, k, None, &[])
                .unwrap();
            assert_eq!(sin.len(), k.min(modelo.len()), "min(k, n)");
            assert_eq!(como_pares(&sin), esperado(&modelo, &consulta, k, None));
            let con = indice
                .vecinos(Espacio::Trigger, &consulta, k, Some(&admitidos_ids), &[])
                .unwrap();
            // Con prefiltro: filtrar y luego ordenar, y `min(k, admitidos)`.
            assert_eq!(con.len(), k.min(admitidos.len()));
            assert_eq!(
                como_pares(&con),
                esperado(&modelo, &consulta, k, Some(&admitidos))
            );
        }
        // El otro espacio queda intacto.
        assert!(indice.esta_vacio(Espacio::Lesson));
    }
}

#[test]
fn con_cambios_pendientes_la_busqueda_ve_lo_mismo_que_tras_aplicarlos_y_luego_el_indice_es_el_reconstruido(
) {
    let mut azar = Azar(0xD1B5_4A32_D192_ED03);
    for _ in 0..10_000 {
        let dim = 1 + azar.hasta(6);
        let mut modelo: HashMap<i64, Vec<f32>> = HashMap::new();
        let mut indice = IndiceVectorial::vacio(dim);
        // Dos tandas: la primera construye el índice confirmado; la segunda queda PENDIENTE.
        for tanda in 0..2 {
            let mut cambios = Vec::new();
            for _ in 0..azar.hasta(25) {
                let id = (azar.hasta(30) as i64) + 1;
                if azar.hasta(4) == 0 {
                    cambios.push(Cambio {
                        espacio: Espacio::Trigger,
                        id: idm(id),
                        vector: None,
                    });
                    modelo.remove(&id);
                } else {
                    let v = azar.vector(dim);
                    cambios.push(Cambio {
                        espacio: Espacio::Trigger,
                        id: idm(id),
                        vector: Some(v.clone()),
                    });
                    modelo.insert(id, v);
                }
            }
            if tanda == 0 {
                indice.aplicar(cambios);
                continue;
            }
            let consulta = azar.vector(dim);
            let admitidos: HashSet<i64> = modelo
                .keys()
                .copied()
                .filter(|_| azar.hasta(2) == 0)
                .collect();
            let admitidos_ids: HashSet<IdMemoria> = admitidos.iter().map(|i| idm(*i)).collect();
            for k in [1, 5, 100] {
                let visto = indice
                    .vecinos(Espacio::Trigger, &consulta, k, None, &cambios)
                    .unwrap();
                assert_eq!(como_pares(&visto), esperado(&modelo, &consulta, k, None));
                let filtrado = indice
                    .vecinos(
                        Espacio::Trigger,
                        &consulta,
                        k,
                        Some(&admitidos_ids),
                        &cambios,
                    )
                    .unwrap();
                assert_eq!(
                    como_pares(&filtrado),
                    esperado(&modelo, &consulta, k, Some(&admitidos))
                );
            }
            for id in 1..=30 {
                assert_eq!(
                    indice.vector(Espacio::Trigger, idm(id), &cambios),
                    modelo.get(&id).cloned()
                );
            }
            // Confirmada la transacción, el índice vivo es el que se reconstruye desde cero.
            indice.aplicar(cambios);
        }
        let vectores: Vec<(i64, Vec<f32>)> = modelo.iter().map(|(i, v)| (*i, v.clone())).collect();
        assert!(indice.equivale(&indice_de(dim, &vectores, &[])));
        assert_eq!(indice.len(Espacio::Trigger), modelo.len());
    }
}

#[test]
fn los_bloques_dan_los_mismos_bits_que_la_referencia_escalar_con_vectores_reales() {
    // Componentes de f32 completos (no enteros pequeños): el orden de suma importa de verdad.
    let dim = 37;
    let vectores: Vec<(i64, Vec<f32>)> = (1..=29)
        .map(|id| (id, vector_de_semilla(id * 977 + 1, dim)))
        .collect();
    let indice = indice_de(dim, &vectores, &[]);
    let consulta = vector_de_semilla(123_457, dim);
    let todos = indice
        .vecinos(Espacio::Trigger, &consulta, 100, None, &[])
        .unwrap();
    assert_eq!(todos.len(), 29);
    for v in todos {
        let (_, guardado) = &vectores[(v.id.valor() - 1) as usize];
        assert_eq!(
            v.distancia.to_bits(),
            distancia_plana(guardado, &consulta).to_bits()
        );
    }
}

#[test]
fn las_bajas_rellenan_el_hueco_con_el_ultimo_y_el_bloque_vacio_se_libera() {
    let dim = 5;
    let v = |s: i64| vector_de_semilla(s, dim);
    let mut indice = indice_de(dim, &(1..=17).map(|i| (i, v(i))).collect::<Vec<_>>(), &[]);
    let antes = indice.bytes();
    let baja = |id: IdMemoria| Cambio {
        espacio: Espacio::Trigger,
        id,
        vector: None,
    };
    indice.aplicar(vec![
        baja(idm(3)),
        baja(idm(17)),
        baja(idm(16)),
        baja(idm(999)),
    ]);
    assert_eq!(indice.len(Espacio::Trigger), 14);
    // Con 14 vectores sobra el tercer bloque (17 vectores ocupaban 3 bloques; 14, dos).
    assert!(indice.bytes() < antes);
    for id in [1, 2, 4, 15] {
        assert_eq!(indice.vector(Espacio::Trigger, idm(id), &[]), Some(v(id)));
    }
    assert!(!indice.contiene(Espacio::Trigger, idm(3)));
    // Y se puede volver a dar de alta el mismo id y el vacío total deja un índice usable.
    indice.aplicar((1..=17).map(|i| baja(idm(i))).collect());
    assert!(indice.esta_vacio(Espacio::Trigger));
    assert!(indice
        .vecinos(Espacio::Trigger, &v(1), 5, None, &[])
        .unwrap()
        .is_empty());
    indice.aplicar(vec![Cambio {
        espacio: Espacio::Trigger,
        id: idm(3),
        vector: Some(v(3)),
    }]);
    assert_eq!(indice.vector(Espacio::Trigger, idm(3), &[]), Some(v(3)));
}

#[test]
fn una_consulta_o_un_vector_invalidos_se_rechazan_con_error_tipado() {
    let indice = indice_de(4, &[(1, vec![1.0, 0.0, 0.0, 0.0])], &[]);
    let motivo = |r: Result<Vec<Vecino>, ErrorAlmacen>| match r {
        Err(ErrorAlmacen::Vector { motivo, id, .. }) => (motivo, id),
        otro => panic!("se esperaba Vector, hay {otro:?}"),
    };
    let nula = indice.vecinos(Espacio::Trigger, &[0.0; 4], 3, None, &[]);
    assert_eq!(motivo(nula), (MotivoVector::NormaNula, None));
    let corta = indice.vecinos(Espacio::Trigger, &[1.0; 3], 3, None, &[]);
    assert_eq!(
        motivo(corta).0,
        MotivoVector::Dimension {
            esperada: 4,
            encontrada: 3
        }
    );
    let nan = indice.vecinos(Espacio::Lesson, &[1.0, f32::NAN, 0.0, 0.0], 3, None, &[]);
    assert_eq!(motivo(nan).0, MotivoVector::NoFinito);
    let enorme = indice.vecinos(Espacio::Lesson, &[1.0e30; 4], 3, None, &[]);
    assert_eq!(motivo(enorme).0, MotivoVector::NormaDesbordada);
    // k = 0 es una consulta válida con resultado vacío, no un error.
    assert!(indice
        .vecinos(Espacio::Trigger, &[1.0, 0.0, 0.0, 0.0], 0, None, &[])
        .unwrap()
        .is_empty());
    assert!(validar(Espacio::Trigger, Some(idm(7)), &[3.0, 4.0], 2).is_ok_and(|n| n == 25.0));
}

#[test]
fn vecinos_de_incluye_al_propio_y_sin_vector_no_hay_vecinos() {
    let dim = 8;
    let vectores: Vec<(i64, Vec<f32>)> = (1..=10)
        .map(|i| (i, vector_de_semilla(i * 31, dim)))
        .collect();
    let indice = indice_de(dim, &vectores, &[]);
    let vecinos = indice
        .vecinos_de(Espacio::Trigger, idm(4), 3, None, &[])
        .unwrap();
    assert_eq!(vecinos.len(), 3);
    // Como `MATCH (SELECT embedding ...)` de sqlite-vec: el propio es el primero, a distancia ~0.
    assert_eq!(vecinos[0].id, idm(4));
    assert!(vecinos[0].distancia.abs() < 1e-6);
    assert!(indice
        .vecinos_de(Espacio::Trigger, idm(99), 3, None, &[])
        .unwrap()
        .is_empty());
    assert!(indice
        .vecinos_de(Espacio::Lesson, idm(4), 3, None, &[])
        .unwrap()
        .is_empty());
}
