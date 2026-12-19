//! Pruebas de la colocación (criterios 4 a 12 de la spec del mapa) con grafos sintéticos.

use std::collections::HashSet;
use std::time::Instant;

use super::recorte::recortar;
use super::*;
use crate::almacen::id::idm;
use crate::azar::Azar;

// ---------------------------------------------------------------------------------------------
// Generadores de grafos sintéticos
// ---------------------------------------------------------------------------------------------

/// Tamaños de los proyectos del grafo realista para 2.300 nodos (muy dispares; el mayor, 350).
const PROYECTOS: [usize; 12] = [350, 280, 200, 160, 130, 110, 90, 70, 55, 40, 30, 18];

/// Grupos ocultos (temas) entre los nodos sin proyecto: también ellos forman comunidades.
const TEMAS_SIN_PROYECTO: usize = 8;

/// Índice muestreado en proporción a los pesos acumulados `acumulado` (suma incluida).
fn muestrear(azar: &mut Azar, acumulado: &[f64]) -> usize {
    let total = acumulado.last().copied().unwrap_or(0.0);
    let r = azar.real() * total;
    acumulado
        .partition_point(|&c| c <= r)
        .min(acumulado.len().saturating_sub(1))
}

fn acumular(pesos: impl Iterator<Item = f64>) -> Vec<f64> {
    pesos
        .scan(0.0, |s, p| {
            *s += p;
            Some(*s)
        })
        .collect()
}

/// Grafo parecido al corpus real: proyectos de tamaños dispares y un tercio de nodos sin proyecto,
/// nodos muy conectados (grado esperado de 50 a 170 en un 14 % de ellos), `fuertes` pares de peso
/// 0,5 a 1 casi siempre dentro del grupo y `debiles` pares de peso hasta 0,25 repartidos a medias.
fn realista(n: usize, fuertes: usize, debiles: usize, semilla: u64) -> (Vec<Nodo>, Vec<Par>) {
    let perfil = Perfil {
        proyectos: PROYECTOS.to_vec(),
        hubs: |_| 0.14,
        afinidad_fuerte: 0.85,
        afinidad_debil: 0.5,
        debiles_por_entidad: false,
    };
    realista_con(n, fuertes, debiles, &perfil, semilla)
}

/// Cómo se reparte el grafo sintético entre proyectos.
struct Perfil {
    /// Tamaños de proyecto para 2.300 nodos (se escalan a los nodos pedidos).
    proyectos: Vec<usize>,
    /// Probabilidad de que un nodo de ese proyecto (o sin él) sea muy conectado.
    hubs: fn(Option<usize>) -> f64,
    /// Probabilidad de que un par fuerte quede dentro del grupo de su primer extremo.
    afinidad_fuerte: f64,
    /// Lo mismo para un par débil.
    afinidad_debil: f64,
    /// Si los pares débiles salen de camarillas por entidad (como en el corpus) en vez de sueltos.
    debiles_por_entidad: bool,
}

/// Tamaños de proyecto con el perfil del corpus real para 2.300 nodos: 56 proyectos con reparto de
/// Zipf (el mayor, 357; la mitad, de menos de 10 nodos), unos 1.400 nodos con proyecto.
fn proyectos_como_el_corpus() -> Vec<usize> {
    (1..=56)
        .map(|k: i32| ((357.0 / f64::from(k).powf(1.1)).round() as usize).max(1))
        .collect()
}

/// Grafo con el perfil del corpus real (ver [`proyectos_como_el_corpus`]) a escala de `n` nodos y
/// con la misma densidad de pares por nodo. Reproduce el fallo del tibio que el grafo de doce
/// proyectos no enseñaba: con la cohesión hacia la media SIMPLE de cada proyecto, muchos proyectos
/// pequeños con nodos de masa muy distinta empujan y giran el mapa entero en cada recolocación.
fn como_el_corpus(n: usize) -> (Vec<Nodo>, Vec<Par>) {
    let perfil = Perfil {
        proyectos: proyectos_como_el_corpus(),
        // Los nodos muy conectados se concentran en los tres proyectos mayores.
        hubs: |p| if p.is_some_and(|p| p < 3) { 0.35 } else { 0.06 },
        // Las relaciones cruzan proyectos a menudo: los miembros de un proyecto pequeño quedan
        // repartidos junto a los grandes con los que se relacionan.
        afinidad_fuerte: 0.6,
        afinidad_debil: 0.25,
        debiles_por_entidad: true,
    };
    realista_con(n, n * 2, n * 23 / 2, &perfil, 0x00C0_4205)
}

/// Grafo sintético de `n` nodos, `fuertes` pares de peso 0,5 a 1 y `debiles` de peso hasta 0,25,
/// repartido según `perfil`.
fn realista_con(
    n: usize,
    fuertes: usize,
    debiles: usize,
    perfil: &Perfil,
    semilla: u64,
) -> (Vec<Nodo>, Vec<Par>) {
    let proyectos = &perfil.proyectos;
    let hubs = perfil.hubs;
    let mut azar = Azar::nuevo(semilla);
    let escala = n as f64 / 2300.0;
    let mut etiquetas: Vec<Option<usize>> = Vec::with_capacity(n);
    for (p, &tam) in proyectos.iter().enumerate() {
        let tam = ((tam as f64 * escala) as usize).max(1);
        etiquetas.extend(std::iter::repeat_n(Some(p), tam));
    }
    etiquetas.resize(n, None);
    etiquetas.truncate(n);
    for k in (1..n).rev() {
        let r = azar.indice(k + 1);
        etiquetas.swap(k, r);
    }
    let grupo: Vec<usize> = etiquetas
        .iter()
        .map(|e| e.unwrap_or_else(|| proyectos.len() + azar.indice(TEMAS_SIN_PROYECTO)))
        .collect();
    let grado: Vec<f64> = etiquetas
        .iter()
        .map(|&e| {
            let u = azar.real();
            if azar.real() < hubs(e) {
                50.0 + 120.0 * u * u
            } else {
                1.0 + 31.0 * u
            }
        })
        .collect();
    let mut id = 0;
    let nodos: Vec<Nodo> = etiquetas
        .iter()
        .map(|&proyecto| {
            id += 1 + azar.indice(3) as i64;
            Nodo {
                id: idm(id),
                proyecto,
                importancia: 0.3 + 0.5 * azar.real(),
            }
        })
        .collect();

    let n_grupos = proyectos.len() + TEMAS_SIN_PROYECTO;
    let miembros: Vec<Vec<usize>> = (0..n_grupos)
        .map(|g| (0..n).filter(|&k| grupo[k] == g).collect())
        .collect();
    let acum_grupo: Vec<Vec<f64>> = miembros
        .iter()
        .map(|m| acumular(m.iter().map(|&k| grado[k])))
        .collect();
    let acum_total = acumular(grado.iter().copied());

    let mut vistos = HashSet::new();
    let mut pares = Vec::new();
    let debiles_sueltos = if perfil.debiles_por_entidad {
        0
    } else {
        debiles
    };
    for (cuantos, mismo_grupo, peso_min, peso_rango) in [
        (fuertes, perfil.afinidad_fuerte, 0.5, 0.5),
        (debiles_sueltos, perfil.afinidad_debil, 0.02, 0.23),
    ] {
        let objetivo = pares.len() + cuantos;
        let mut intentos = 0;
        while pares.len() < objetivo && intentos < 50 * cuantos {
            intentos += 1;
            let a = muestrear(&mut azar, &acum_total);
            let b = if azar.real() < mismo_grupo {
                let g = grupo[a];
                miembros[g][muestrear(&mut azar, &acum_grupo[g])]
            } else {
                muestrear(&mut azar, &acum_total)
            };
            let (i, j) = (a.min(b), a.max(b));
            if i != j && vistos.insert((i, j)) {
                pares.push(Par {
                    i,
                    j,
                    peso: peso_min + peso_rango * azar.real(),
                });
            }
        }
    }
    if perfil.debiles_por_entidad {
        // Como la entidad compartida real: cada entidad une por parejas a TODOS sus Sparks (una
        // camarilla), con más peso cuanto más rara. Casi todas son pequeñas y unas pocas muy
        // grandes.
        let objetivo = pares.len() + debiles;
        let mut entidades = 0;
        while pares.len() < objetivo && entidades < 10 * debiles {
            entidades += 1;
            let u = azar.real();
            let tam = 2 + (60.0 * u * u * u) as usize;
            let primero = muestrear(&mut azar, &acum_total);
            let g = grupo[primero];
            let mut socios = vec![primero];
            for _ in 1..tam {
                let s = if azar.real() < perfil.afinidad_debil {
                    miembros[g][muestrear(&mut azar, &acum_grupo[g])]
                } else {
                    muestrear(&mut azar, &acum_total)
                };
                if !socios.contains(&s) {
                    socios.push(s);
                }
            }
            let peso = (0.25 * 3.0 / socios.len() as f64).min(0.25);
            for (k, &a) in socios.iter().enumerate() {
                for &b in &socios[k + 1..] {
                    let (i, j) = (a.min(b), a.max(b));
                    if pares.len() < objetivo && vistos.insert((i, j)) {
                        pares.push(Par { i, j, peso });
                    }
                }
            }
        }
    }
    (nodos, pares)
}

/// `grupos` grupos de `tam` nodos, densos por dentro (probabilidad `p` de par, peso 0,8) y con
/// `cruces` pares sueltos de peso 0,3 entre grupos. Sin proyectos.
fn por_grupos(grupos: usize, tam: usize, p: f64, cruces: usize) -> (Vec<Nodo>, Vec<Par>) {
    let mut azar = Azar::nuevo(11);
    let n = grupos * tam;
    let nodos = (0..n)
        .map(|k| Nodo {
            id: idm(k as i64 + 1),
            proyecto: None,
            importancia: 0.5,
        })
        .collect();
    let mut pares = Vec::new();
    for i in 0..n {
        for j in i + 1..n {
            if i / tam == j / tam && azar.real() < p {
                pares.push(Par { i, j, peso: 0.8 });
            }
        }
    }
    let mut vistos: HashSet<(usize, usize)> = pares.iter().map(|p| (p.i, p.j)).collect();
    let objetivo = pares.len() + cruces;
    while pares.len() < objetivo {
        let (a, b) = (azar.indice(n), azar.indice(n));
        let (i, j) = (a.min(b), a.max(b));
        if i / tam != j / tam && vistos.insert((i, j)) {
            pares.push(Par { i, j, peso: 0.3 });
        }
    }
    pares.sort_by_key(|p| (p.i, p.j));
    (nodos, pares)
}

// ---------------------------------------------------------------------------------------------
// Medidas
// ---------------------------------------------------------------------------------------------

fn dist(a: Punto, b: Punto) -> f64 {
    a.distancia(b)
}

/// Diagonal de la caja en el espacio (la del criterio 8 en 3D).
fn diagonal([x0, y0, z0, x1, y1, z1]: [f64; 6]) -> f64 {
    dist(Punto::nuevo(x0, y0, z0), Punto::nuevo(x1, y1, z1))
}

fn mediana(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn media(v: &[f64]) -> f64 {
    v.iter().sum::<f64>() / v.len() as f64
}

fn grafo(nodos: Vec<Nodo>, pares: Vec<Par>) -> GrafoAcotado {
    GrafoAcotado::nuevo(nodos, pares).unwrap()
}

/// Las tres coordenadas como bits (para comparar posiciones exactas).
fn bits(p: &Punto) -> [u64; 3] {
    p.coordenadas().map(f64::to_bits)
}

/// Criterio 5: finitas, sin dos en el mismo punto y dentro de la caja.
fn comprobar_salida(c: &Colocacion, n: usize) {
    assert_eq!(c.posiciones.len(), n);
    let [x0, y0, z0, x1, y1, z1] = c.caja;
    for p in &c.posiciones {
        assert!(p.coordenadas().iter().all(|v| v.is_finite()));
        assert!(x0 <= p.x && p.x <= x1 && y0 <= p.y && p.y <= y1 && z0 <= p.z && p.z <= z1);
    }
    let distintos: HashSet<[u64; 3]> = c.posiciones.iter().map(bits).collect();
    assert_eq!(distintos.len(), n, "dos nodos en el mismo punto");
}

/// Separación de los proyectos en volumen: distancia media de un nodo al centro de su proyecto
/// entre la distancia media entre los centros de los proyectos de al menos `minimo` nodos. Sobre
/// una bola uniforme los centros caen todos cerca del origen y el cociente pasa de 1; cuanto más
/// bajo, mejor se distinguen las zonas.
fn separacion(pos: &[Punto], nodos: &[Nodo], minimo: usize) -> f64 {
    let n_proyectos = nodos
        .iter()
        .filter_map(|n| n.proyecto)
        .max()
        .map_or(0, |m| m + 1);
    let mut sumas = vec![(Punto::ORIGEN, 0usize); n_proyectos];
    for (p, n) in pos.iter().zip(nodos) {
        if let Some(k) = n.proyecto {
            sumas[k].0 += *p;
            sumas[k].1 += 1;
        }
    }
    let centro: Vec<Option<Punto>> = sumas
        .iter()
        .map(|&(s, c)| (c > 0).then(|| s / c as f64))
        .collect();
    let al_centro: Vec<f64> = pos
        .iter()
        .zip(nodos)
        .filter_map(|(p, n)| Some(p.distancia(centro[n.proyecto?]?)))
        .collect();
    let grandes: Vec<Punto> = sumas
        .iter()
        .zip(&centro)
        .filter(|((_, c), _)| *c >= minimo)
        .filter_map(|(_, c)| *c)
        .collect();
    let mut entre = Vec::new();
    for (k, a) in grandes.iter().enumerate() {
        for b in &grandes[k + 1..] {
            entre.push(a.distancia(*b));
        }
    }
    media(&al_centro) / media(&entre)
}

/// Media de la distancia entre nodos relacionados y entre nodos sin relación (todas las parejas).
fn distancias_relacion(pos: &[Punto], pares: &[Par]) -> (f64, f64) {
    let rel: HashSet<(usize, usize)> = pares.iter().map(|p| (p.i, p.j)).collect();
    let (mut sr, mut nr, mut sn, mut nn) = (0.0, 0, 0.0, 0);
    for i in 0..pos.len() {
        for j in i + 1..pos.len() {
            let d = dist(pos[i], pos[j]);
            if rel.contains(&(i, j)) {
                sr += d;
                nr += 1;
            } else {
                sn += d;
                nn += 1;
            }
        }
    }
    (sr / nr as f64, sn / nn as f64)
}

/// Media de la distancia entre nodos del mismo proyecto y de proyectos distintos (sin contar los
/// que no tienen proyecto).
fn distancias_proyecto(pos: &[Punto], nodos: &[Nodo]) -> (f64, f64) {
    let (mut si, mut ni, mut sx, mut nx) = (0.0, 0, 0.0, 0);
    for i in 0..pos.len() {
        for j in i + 1..pos.len() {
            let (Some(a), Some(b)) = (nodos[i].proyecto, nodos[j].proyecto) else {
                continue;
            };
            let d = dist(pos[i], pos[j]);
            if a == b {
                si += d;
                ni += 1;
            } else {
                sx += d;
                nx += 1;
            }
        }
    }
    (si / ni as f64, sx / nx as f64)
}

/// Lo que mide el escenario de estabilidad (criterios 8 y 9).
struct Estabilidad {
    /// Mediana de lo que se mueven los nodos que ya estaban.
    mediana: f64,
    /// Percentil 90 de ese movimiento.
    p90: f64,
    /// Diagonal del mapa previo.
    diagonal: f64,
    /// Por cada nodo nuevo: (distancia media a sus vecinos, distancia media a todos los demás).
    nuevos: Vec<(f64, f64)>,
    /// Tiempo de la colocación en frío del mapa previo y de la recolocación en tibio.
    t_frio: f64,
    t_tibio: f64,
    previa: Colocacion,
    tibia: Colocacion,
}

/// Coloca en frío el grafo sin sus tres últimos nodos con relaciones, guarda las posiciones
/// redondeadas a tres decimales, añade esos tres nodos y recoloca en tibio.
fn estabilidad(nodos: &[Nodo], pares: &[Par], ajustes: &Ajustes) -> Estabilidad {
    let n = nodos.len();
    let con_pares: HashSet<usize> = pares.iter().flat_map(|p| [p.i, p.j]).collect();
    let nuevos: Vec<usize> = (0..n)
        .rev()
        .filter(|k| con_pares.contains(k))
        .take(3)
        .collect();
    let mut nuevo_indice = vec![None; n];
    let mut viejos = Vec::new();
    for k in 0..n {
        if !nuevos.contains(&k) {
            nuevo_indice[k] = Some(viejos.len());
            viejos.push(nodos[k]);
        }
    }
    let pares_viejos: Vec<Par> = pares
        .iter()
        .filter_map(|p| {
            Some(Par {
                i: nuevo_indice[p.i]?,
                j: nuevo_indice[p.j]?,
                peso: p.peso,
            })
        })
        .collect();
    let g_viejo = grafo(viejos.clone(), pares_viejos);
    let inicio = Instant::now();
    let previa = colocar_en_frio(&g_viejo, ajustes).unwrap();
    let t_frio = inicio.elapsed().as_secs_f64();
    let previas: Vec<PosicionPrevia> = viejos
        .iter()
        .zip(redondear(&previa.posiciones))
        .map(|(nodo, punto)| PosicionPrevia { id: nodo.id, punto })
        .collect();

    let g = grafo(nodos.to_vec(), pares.to_vec());
    let inicio = Instant::now();
    let tibia = colocar_en_tibio(&g, &previas, ajustes).unwrap();
    let t_tibio = inicio.elapsed().as_secs_f64();
    assert_eq!(tibia.contadores.nuevos, 3);

    let movimientos: Vec<f64> = (0..n)
        .filter_map(|k| nuevo_indice[k].map(|v| dist(tibia.posiciones[k], previas[v].punto)))
        .collect();
    let datos_nuevos = nuevos
        .iter()
        .map(|&k| {
            let vecinos: Vec<f64> = pares
                .iter()
                .filter_map(|p| match (p.i == k, p.j == k) {
                    (true, _) => Some(p.j),
                    (_, true) => Some(p.i),
                    _ => None,
                })
                .map(|v| dist(tibia.posiciones[k], tibia.posiciones[v]))
                .collect();
            let todos: Vec<f64> = (0..n)
                .filter(|&v| v != k)
                .map(|v| dist(tibia.posiciones[k], tibia.posiciones[v]))
                .collect();
            (media(&vecinos), media(&todos))
        })
        .collect();
    let mut ordenados = movimientos.clone();
    ordenados.sort_by(f64::total_cmp);
    Estabilidad {
        mediana: mediana(movimientos),
        p90: ordenados[ordenados.len() * 9 / 10],
        diagonal: diagonal(previa.caja),
        nuevos: datos_nuevos,
        t_frio,
        t_tibio,
        previa,
        tibia,
    }
}

// ---------------------------------------------------------------------------------------------
// Criterios
// ---------------------------------------------------------------------------------------------

/// Grafo realista de tamaño medio para la batería normal (en depuración el de 2.300 tarda).
fn realista_medio() -> (Vec<Nodo>, Vec<Par>) {
    realista(400, 870, 4520, 0x0005_1000)
}

#[test]
fn criterio_4_dos_colocaciones_en_frio_son_identicas_bit_a_bit() {
    let (nodos, pares) = realista_medio();
    let g = grafo(nodos, pares);
    let a = colocar_en_frio(&g, &Ajustes::default()).unwrap();
    let b = colocar_en_frio(&g, &Ajustes::default()).unwrap();
    let todos = |c: &Colocacion| -> Vec<[u64; 3]> { c.posiciones.iter().map(bits).collect() };
    assert_eq!(todos(&a), todos(&b));
    assert_eq!(a.caja.map(f64::to_bits), b.caja.map(f64::to_bits));
}

#[test]
fn criterio_5_finitas_distintas_y_dentro_de_la_caja() {
    let (nodos, pares) = realista_medio();
    let n = nodos.len();
    let c = colocar_en_frio(&grafo(nodos, pares), &Ajustes::default()).unwrap();
    comprobar_salida(&c, n);
    assert_eq!(c.contadores, Contadores::default());
}

#[test]
fn criterio_6_los_relacionados_quedan_a_menos_de_la_mitad() {
    let (nodos, pares) = por_grupos(6, 25, 0.3, 15);
    let c = colocar_en_frio(&grafo(nodos, pares.clone()), &Ajustes::default()).unwrap();
    let (rel, sin) = distancias_relacion(&c.posiciones, &pares);
    eprintln!(
        "criterio 6: relacionados {rel:.2}, sin relación {sin:.2}, razón {:.3}",
        rel / sin
    );
    assert!(rel < 0.5 * sin, "relacionados {rel}, sin relación {sin}");
}

#[test]
fn criterio_7_la_cohesion_junta_los_proyectos() {
    // Relaciones al azar e independientes del proyecto (ruido débil que cruza proyectos): sin
    // cohesión, los proyectos quedan mezclados; solo ella puede agruparlos.
    let mut azar = Azar::nuevo(7);
    let nodos: Vec<Nodo> = (0..120)
        .map(|k| Nodo {
            id: idm(k + 1),
            proyecto: Some(k as usize % 4),
            importancia: 0.5,
        })
        .collect();
    let mut vistos = HashSet::new();
    let mut pares = Vec::new();
    while pares.len() < 60 {
        let (a, b) = (azar.indice(120), azar.indice(120));
        if a != b && vistos.insert((a.min(b), a.max(b))) {
            pares.push(Par {
                i: a.min(b),
                j: a.max(b),
                peso: 0.3,
            });
        }
    }
    let g = grafo(nodos.clone(), pares);
    let con = colocar_en_frio(&g, &Ajustes::default()).unwrap();
    let sin = colocar_en_frio(
        &g,
        &Ajustes {
            cohesion: 0.0,
            ..Ajustes::default()
        },
    )
    .unwrap();
    let (dentro, fuera) = distancias_proyecto(&con.posiciones, &nodos);
    let (dentro0, fuera0) = distancias_proyecto(&sin.posiciones, &nodos);
    eprintln!(
        "criterio 7: con cohesión {dentro:.2} / {fuera:.2} = {:.3}; sin cohesión {:.3}",
        dentro / fuera,
        dentro0 / fuera0
    );
    assert!(dentro < fuera);
    assert!(dentro / fuera < dentro0 / fuera0);
}

#[test]
fn en_volumen_los_proyectos_forman_zonas_y_no_una_bola_uniforme() {
    let (nodos, pares) = realista_medio();
    let c = colocar_en_frio(&grafo(nodos.clone(), pares), &Ajustes::default()).unwrap();
    let s = separacion(&c.posiciones, &nodos, 20);
    eprintln!("separación (al centro del proyecto / entre centros de proyectos >= 20): {s:.3}");
    // En una bola uniforme los centros de proyecto caen juntos cerca del origen y el cociente
    // pasa de 1; en el plano con cohesión 0,05 rondaba 0,23 con el grafo del tamaño real.
    assert!(s < 0.5, "separación {s}");
    // Y el mapa ocupa las tres dimensiones: la caja no es plana.
    let [x0, y0, z0, x1, y1, z1] = c.caja;
    let lados = [x1 - x0, y1 - y0, z1 - z0];
    let mayor = lados.iter().copied().fold(0.0, f64::max);
    assert!(lados.iter().all(|&l| l > 0.3 * mayor), "lados {lados:?}");
}

#[test]
fn criterios_8_y_9_estabilidad_y_nodos_nuevos_en_grafo_medio() {
    let (nodos, pares) = realista_medio();
    let e = estabilidad(&nodos, &pares, &Ajustes::default());
    eprintln!(
        "criterio 8 (400 nodos): mediana {:.4} = {:.3} % de la diagonal {:.1}; p90 {:.3} %",
        e.mediana,
        100.0 * e.mediana / e.diagonal,
        e.diagonal,
        100.0 * e.p90 / e.diagonal
    );
    assert!(e.mediana < 0.02 * e.diagonal);
    for (vecinos, todos) in &e.nuevos {
        eprintln!("criterio 9: a sus vecinos {vecinos:.2}, a todos {todos:.2}");
        assert!(vecinos < todos);
    }
    comprobar_salida(&e.tibia, nodos.len());
}

// ---------------------------------------------------------------------------------------------
// Estabilidad a lo largo de muchas recolocaciones (grafo con el perfil del corpus real)
// ---------------------------------------------------------------------------------------------

/// Nodos de prueba para el perfil del corpus real en la batería normal (en depuración, el de 2.300
/// tarda minutos).
const NODOS_COMO_EL_CORPUS: usize = 600;

/// Las posiciones como se guardan: redondeadas a milésimas (con el redondeo de su dueño).
fn redondear(puntos: &[Punto]) -> Vec<Punto> {
    puntos
        .iter()
        .map(|p| p.con_cada(crate::almacen::grafo::redondear_milesimas))
        .collect()
}

/// Posiciones previas de todos los nodos salvo los índices de `olvidar`.
fn previas_sin(nodos: &[Nodo], puntos: &[Punto], olvidar: &[usize]) -> Vec<PosicionPrevia> {
    nodos
        .iter()
        .zip(puntos)
        .enumerate()
        .filter(|(k, _)| !olvidar.contains(k))
        .map(|(_, (n, &punto))| PosicionPrevia { id: n.id, punto })
        .collect()
}

/// Mediana y percentil 90 de lo que se mueve cada nodo de `antes` a `despues` (sin los de
/// `excluir`), en % de `diagonal`.
fn movimiento(antes: &[Punto], despues: &[Punto], excluir: &[usize], diagonal: f64) -> (f64, f64) {
    let mut v: Vec<f64> = antes
        .iter()
        .zip(despues)
        .enumerate()
        .filter(|(k, _)| !excluir.contains(k))
        .map(|(_, (&a, &b))| 100.0 * dist(a, b) / diagonal)
        .collect();
    v.sort_by(f64::total_cmp);
    (v[v.len() / 2], v[v.len() * 9 / 10])
}

/// Tres índices distintos para la recolocación `k`, repartidos por el grafo.
fn tres_de(k: usize, n: usize) -> Vec<usize> {
    let mut v = Vec::with_capacity(3);
    let mut m = 0;
    while v.len() < 3 {
        let i = (k * 7_919 + m * 104_729 + 13) % n;
        if !v.contains(&i) {
            v.push(i);
        }
        m += 1;
    }
    v
}

/// Coloca en frío y encadena `rondas` recolocaciones en tibio, cada una partiendo de lo guardado
/// por la anterior (redondeado) y olvidando tres posiciones distintas (la puerta los ve como
/// nodos nuevos). Devuelve, tras cada ronda, mediana y p90 de lo que se ha movido cada nodo
/// respecto al mapa INICIAL, en % de su diagonal (sin contar los tres recién recolocados).
fn deriva(nodos: &[Nodo], pares: &[Par], ajustes: &Ajustes, rondas: usize) -> Vec<(f64, f64)> {
    let g = grafo(nodos.to_vec(), pares.to_vec());
    let p0 = redondear(&colocar_en_frio(&g, ajustes).unwrap().posiciones);
    let diag = diagonal(caja(&p0));
    let mut p = p0.clone();
    (1..=rondas)
        .map(|k| {
            let olvidar = tres_de(k, nodos.len());
            let c = colocar_en_tibio(&g, &previas_sin(nodos, &p, &olvidar), ajustes).unwrap();
            comprobar_salida(&c, nodos.len());
            p = redondear(&c.posiciones);
            movimiento(&p0, &p, &olvidar, diag)
        })
        .collect()
}

/// Recolocar en tibio sin ningún cambio en el grafo, partiendo de lo guardado: (mediana, p90) en %
/// de la diagonal.
fn sin_cambios(nodos: &[Nodo], pares: &[Par], ajustes: &Ajustes) -> (f64, f64) {
    let g = grafo(nodos.to_vec(), pares.to_vec());
    let p0 = redondear(&colocar_en_frio(&g, ajustes).unwrap().posiciones);
    let c = colocar_en_tibio(&g, &previas_sin(nodos, &p0, &[]), ajustes).unwrap();
    assert_eq!(c.contadores.nuevos, 0);
    movimiento(&p0, &c.posiciones, &[], diagonal(caja(&p0)))
}

#[test]
fn tibio_sin_cambios_en_el_grafo_apenas_mueve_el_mapa() {
    let (nodos, pares) = como_el_corpus(NODOS_COMO_EL_CORPUS);
    let (mediana, p90) = sin_cambios(&nodos, &pares, &Ajustes::default());
    eprintln!("tibio sin cambios: mediana {mediana:.4} %, p90 {p90:.4} % de la diagonal");
    assert!(mediana < 0.05, "mediana {mediana} %");
}

#[test]
fn tibio_con_tres_nuevos_deja_quieto_el_resto() {
    let (nodos, pares) = como_el_corpus(NODOS_COMO_EL_CORPUS);
    let e = estabilidad(&nodos, &pares, &Ajustes::default());
    let (mediana, p90) = (100.0 * e.mediana / e.diagonal, 100.0 * e.p90 / e.diagonal);
    eprintln!("tibio con tres nuevos: mediana {mediana:.4} %, p90 {p90:.4} % de la diagonal");
    assert!(mediana < 0.3, "mediana {mediana} %");
    assert!(p90 < 1.0, "p90 {p90} %");
    for (vecinos, todos) in &e.nuevos {
        assert!(vecinos < todos, "a sus vecinos {vecinos}, a todos {todos}");
    }
}

#[test]
fn la_deriva_de_veinte_recolocaciones_es_pequena_y_no_lineal() {
    let (nodos, pares) = como_el_corpus(NODOS_COMO_EL_CORPUS);
    let d = deriva(&nodos, &pares, &Ajustes::default(), 20);
    for k in [1, 5, 10, 20] {
        let (mediana, p90) = d[k - 1];
        eprintln!("deriva tras {k:>2}: mediana {mediana:.4} %, p90 {p90:.4} % de la diagonal");
    }
    let (m10, m20) = (d[9].0, d[19].0);
    assert!(m20 < 2.0, "mediana a las veinte {m20} %");
    // En línea recta, la mediana a las veinte sería el doble de la de a las diez.
    assert!(m20 < 1.8 * m10, "a las diez {m10} %, a las veinte {m20} %");
}

#[test]
fn criterio_11_recorta_a_veinte_mil_y_lo_declara() {
    // Importancia creciente con el id salvo el nodo 7, el menos importante: es el que sale.
    let nodos: Vec<Nodo> = (1..=TOPE_NODOS as i64 + 1)
        .map(|id| Nodo {
            id: idm(id),
            proyecto: None,
            importancia: if id == 7 { -1.0 } else { 0.5 },
        })
        .collect();
    let pares = vec![
        Par {
            i: 4,
            j: 5,
            peso: 0.5,
        },
        Par {
            i: 5,
            j: 6,
            peso: 0.5,
        },
    ];
    let g = grafo(nodos, pares);
    assert!(g.recortado());
    assert_eq!(g.nodos().len(), TOPE_NODOS);
    assert_eq!(
        g.recorte(),
        Recorte {
            nodos_descartados: 1,
            pares_descartados: 1
        }
    );
    assert!(g.nodos().iter().all(|n| n.id != idm(7)));
    // El par de los ids 6 y 7 cae con el nodo 7; el de los ids 5 y 6 queda, en las mismas
    // posiciones porque están antes del hueco.
    assert_eq!(
        g.pares(),
        [Par {
            i: 4,
            j: 5,
            peso: 0.5
        }]
    );
}

#[test]
fn el_recorte_de_pares_se_queda_con_los_mas_pesados_y_reindexa() {
    let nodos: Vec<Nodo> = (1..=5)
        .map(|id| Nodo {
            id: idm(id),
            proyecto: None,
            importancia: id as f64,
        })
        .collect();
    let par = |i, j, peso| Par { i, j, peso };
    let pares = vec![
        par(0, 1, 0.9),
        par(1, 2, 0.2),
        par(2, 3, 0.5),
        par(3, 4, 0.5),
        par(2, 4, 0.7),
    ];
    // Tope de 4 nodos: sale el id 1 (el menos importante) y con él el par 0-1.
    let (n, p, r) = recortar(nodos.clone(), pares.clone(), 4, 2);
    assert_eq!(
        n.iter().map(|n| n.id.valor()).collect::<Vec<_>>(),
        [2, 3, 4, 5]
    );
    // Entre los cuatro restantes, los dos más pesados (0,7 y, a igualdad de 0,5, el de posiciones
    // menores), en su orden de llegada y reindexados.
    assert_eq!(p, vec![par(1, 2, 0.5), par(1, 3, 0.7)]);
    assert_eq!(
        r,
        Recorte {
            nodos_descartados: 1,
            pares_descartados: 3
        }
    );
    let (n, p, r) = recortar(nodos.clone(), pares.clone(), 5, 5);
    assert_eq!((n, p, r), (nodos, pares, Recorte::default()));
}

#[test]
fn criterio_11_sin_panico_con_cero_uno_y_sin_relaciones() {
    let ajustes = Ajustes::default();
    for n in [0usize, 1, 2, 50] {
        let nodos: Vec<Nodo> = (0..n)
            .map(|k| Nodo {
                id: idm(k as i64 + 1),
                proyecto: Some(k % 3),
                importancia: 0.5,
            })
            .collect();
        let g = grafo(nodos.clone(), Vec::new());
        let frio = colocar_en_frio(&g, &ajustes).unwrap();
        comprobar_salida(&frio, n);
        let previas: Vec<PosicionPrevia> = nodos
            .iter()
            .zip(&frio.posiciones)
            .map(|(nodo, &punto)| PosicionPrevia { id: nodo.id, punto })
            .collect();
        let tibio = colocar_en_tibio(&g, &previas, &ajustes).unwrap();
        comprobar_salida(&tibio, n);
        let solo_tibio = colocar_en_tibio(&g, &[], &ajustes).unwrap();
        comprobar_salida(&solo_tibio, n);
    }
    let vacio = colocar_en_frio(&grafo(Vec::new(), Vec::new()), &ajustes).unwrap();
    assert_eq!(vacio.caja, [0.0; 6]);
}

#[test]
fn la_validacion_rechaza_entradas_malas() {
    let nodo = |id, importancia| Nodo {
        id: idm(id),
        proyecto: None,
        importancia,
    };
    let par = |i, j, peso| Par { i, j, peso };
    let dos = vec![nodo(1, 0.5), nodo(2, 0.5)];
    assert_eq!(
        GrafoAcotado::nuevo(vec![nodo(2, 0.5), nodo(2, 0.5)], vec![]),
        Err(GrafoInvalido::NodosDesordenados { posicion: 1 })
    );
    assert_eq!(
        GrafoAcotado::nuevo(vec![nodo(1, f64::NAN)], vec![]),
        Err(GrafoInvalido::ImportanciaNoFinita { posicion: 0 })
    );
    for malo in [par(1, 0, 0.5), par(0, 0, 0.5), par(0, 2, 0.5)] {
        assert_eq!(
            GrafoAcotado::nuevo(dos.clone(), vec![malo]),
            Err(GrafoInvalido::ParFueraDeRango { posicion: 0 })
        );
    }
    for peso in [-0.1, 1.1, f64::NAN, f64::INFINITY] {
        assert_eq!(
            GrafoAcotado::nuevo(dos.clone(), vec![par(0, 1, peso)]),
            Err(GrafoInvalido::PesoNoValido { posicion: 0 })
        );
    }
    let g = grafo(dos, vec![]);
    for ajustes in [
        Ajustes {
            gravedad: 0.0,
            ..Ajustes::default()
        },
        Ajustes {
            cohesion: -1.0,
            ..Ajustes::default()
        },
        Ajustes {
            apertura: f64::NAN,
            ..Ajustes::default()
        },
        Ajustes {
            pasos_frio: TOPE_PASOS + 1,
            ..Ajustes::default()
        },
    ] {
        assert!(colocar_en_frio(&g, &ajustes).is_err());
    }
}

#[test]
fn en_tibio_se_ignoran_ids_ajenos_y_se_cuentan_las_previas_no_finitas() {
    let nodos: Vec<Nodo> = (1..=4)
        .map(|id| Nodo {
            id: idm(id),
            proyecto: Some(0),
            importancia: 0.5,
        })
        .collect();
    let pares = vec![Par {
        i: 0,
        j: 3,
        peso: 1.0,
    }];
    let g = grafo(nodos, pares);
    let previa = |id, x, y, z| PosicionPrevia {
        id: idm(id),
        punto: Punto::nuevo(x, y, z),
    };
    let previas = [
        previa(1, 10.0, 10.0, 10.0),
        previa(2, 0.0, 0.0, f64::NAN),
        previa(3, 0.0, 0.0, 1e12),
        previa(99, 5.0, 5.0, 5.0),
    ];
    let c = colocar_en_tibio(
        &g,
        &previas,
        &Ajustes {
            pasos_tibio: 0,
            ..Ajustes::default()
        },
    )
    .unwrap();
    assert_eq!(c.contadores.previas_descartadas, 2);
    // Los ids 2, 3 y 4 entran como nuevos: el 4 junto a su vecino (id 1) y los otros dos en el
    // centro de su proyecto, que es el mismo punto; el desvío por id los separa.
    assert_eq!(c.contadores.nuevos, 3);
    assert_eq!(c.posiciones[0], Punto::nuevo(10.0, 10.0, 10.0));
    for k in 1..4 {
        assert!(dist(c.posiciones[k], c.posiciones[0]) < 3.0);
    }
    comprobar_salida(&c, 4);
}

#[test]
fn dos_previas_en_el_mismo_punto_se_separan() {
    let nodos: Vec<Nodo> = (1..=2)
        .map(|id| Nodo {
            id: idm(id),
            proyecto: None,
            importancia: 0.5,
        })
        .collect();
    let g = grafo(nodos, vec![]);
    let punto = Punto::nuevo(3.0, 4.0, 5.0);
    let previas = [
        PosicionPrevia { id: idm(1), punto },
        PosicionPrevia { id: idm(2), punto },
    ];
    let c = colocar_en_tibio(&g, &previas, &Ajustes::default()).unwrap();
    comprobar_salida(&c, 2);
}

#[test]
fn la_posicion_de_partida_depende_solo_del_id() {
    let p = arranque::partida(idm(1234), 100.0);
    assert_eq!(p, arranque::partida(idm(1234), 100.0));
    assert_ne!(p, arranque::partida(idm(1235), 100.0));
    assert!(p.coordenadas().iter().all(|v| v.abs() <= 100.0));
    // Las tres coordenadas se usan: el arranque llena el cubo, no un plano.
    assert!(p.z != 0.0);
    let zs: Vec<f64> = (1..=200)
        .map(|id| arranque::partida(idm(id), 100.0).z)
        .collect();
    assert!(zs.iter().any(|&z| z > 50.0) && zs.iter().any(|&z| z < -50.0));
}

// ---------------------------------------------------------------------------------------------
// Medidas con el tamaño del corpus real (criterio 10, y 5 y 8 sobre el mismo grafo)
// ---------------------------------------------------------------------------------------------

#[test]
#[ignore = "medición de tiempos: depende de la máquina; lanzar con --release -- --ignored --nocapture"]
fn criterio_10_medidas_con_el_tamano_del_corpus_real() {
    let (nodos, pares) = realista(2300, 5000, 26000, 0x0005_1000);
    let n = nodos.len();
    let mut grado = vec![0usize; n];
    for p in &pares {
        grado[p.i] += 1;
        grado[p.j] += 1;
    }
    let fuertes = pares.iter().filter(|p| p.peso >= 0.5).count();
    eprintln!(
        "grafo: {n} nodos, {} pares ({fuertes} fuertes, {} débiles), grado máximo {}, {} nodos con grado > 50, {} sin proyecto",
        pares.len(),
        pares.len() - fuertes,
        grado.iter().max().unwrap(),
        grado.iter().filter(|&&g| g > 50).count(),
        nodos.iter().filter(|n| n.proyecto.is_none()).count()
    );

    let ajustes = Ajustes::default();
    let e = estabilidad(&nodos, &pares, &ajustes);
    // Una segunda medida de cada tiempo: la primera paga la memoria en frío del proceso.
    let e2 = estabilidad(&nodos, &pares, &ajustes);
    eprintln!(
        "criterio 10: frío {:.1} ms y {:.1} ms; tibio {:.1} ms y {:.1} ms",
        1000.0 * e.t_frio,
        1000.0 * e2.t_frio,
        1000.0 * e.t_tibio,
        1000.0 * e2.t_tibio
    );
    eprintln!(
        "criterio 8: mediana {:.4} = {:.3} % de la diagonal {:.1}; p90 {:.3} %",
        e.mediana,
        100.0 * e.mediana / e.diagonal,
        e.diagonal,
        100.0 * e.p90 / e.diagonal
    );
    for (vecinos, todos) in &e.nuevos {
        eprintln!("criterio 9: a sus vecinos {vecinos:.2}, a todos {todos:.2}");
    }
    comprobar_salida(&e.previa, n - 3);
    comprobar_salida(&e.tibia, n);

    // Calidad del dibujo sobre el mapa completo (tibio).
    let pos = &e.tibia.posiciones;
    let radios: Vec<f64> = pos.iter().map(|p| p.norma()).collect();
    let mut ordenados = radios.clone();
    ordenados.sort_by(f64::total_cmp);
    let rmax = ordenados[n - 1];
    let pct = |q: usize| ordenados[n * q / 100] / rmax;
    eprintln!(
        "dibujo: radio/rmax p10 {:.2}, p50 {:.2}, p90 {:.2} (bola uniforme: 0,46, 0,79, 0,97)",
        pct(10),
        pct(50),
        pct(90)
    );
    let muy: Vec<f64> = (0..n)
        .filter(|&k| grado[k] > 50)
        .map(|k| radios[k])
        .collect();
    let resto: Vec<f64> = (0..n)
        .filter(|&k| grado[k] <= 50)
        .map(|k| radios[k])
        .collect();
    eprintln!(
        "dibujo: radio medio de los muy conectados {:.1} frente al resto {:.1}",
        media(&muy),
        media(&resto)
    );
    let [x0, y0, z0, x1, y1, z1] = e.tibia.caja;
    let mut ocupadas = HashSet::new();
    for p in pos {
        let casilla = |v: f64, a: f64, b: f64| (((v - a) / (b - a)) * 10.0).min(9.0) as usize;
        ocupadas.insert((
            casilla(p.x, x0, x1),
            casilla(p.y, y0, y1),
            casilla(p.z, z0, z1),
        ));
    }
    eprintln!(
        "dibujo: ocupación de la caja en rejilla 10x10x10: {} de 1000 casillas",
        ocupadas.len()
    );
    eprintln!(
        "dibujo: separación (al centro del proyecto / entre centros de proyectos >= 50) {:.3}",
        separacion(pos, &nodos, 50)
    );
    let mut azar = Azar::nuevo(3);
    let sin_relacion: Vec<f64> = (0..20_000)
        .map(|_| dist(pos[azar.indice(n)], pos[azar.indice(n)]))
        .collect();
    let d_fuertes: Vec<f64> = pares
        .iter()
        .filter(|p| p.peso >= 0.5)
        .map(|p| dist(pos[p.i], pos[p.j]))
        .collect();
    let d_debiles: Vec<f64> = pares
        .iter()
        .filter(|p| p.peso < 0.5)
        .map(|p| dist(pos[p.i], pos[p.j]))
        .collect();
    eprintln!(
        "dibujo: distancia media de pares fuertes {:.1}, débiles {:.1}, parejas al azar {:.1}",
        media(&d_fuertes),
        media(&d_debiles),
        media(&sin_relacion)
    );
    let (dentro, fuera) = distancias_proyecto(pos, &nodos);
    eprintln!(
        "dibujo: distancia media dentro del proyecto {dentro:.1}, entre proyectos {fuera:.1}"
    );

    assert!(e.mediana < 0.02 * e.diagonal);
    assert!(e2.t_frio < 1.0, "frío {} s", e2.t_frio);
    assert!(e2.t_tibio < 0.150, "tibio {} s", e2.t_tibio);

    // Las tres propiedades de estabilidad con el perfil del corpus real a su tamaño.
    let (nodos, pares) = como_el_corpus(2300);
    let (mediana, p90) = sin_cambios(&nodos, &pares, &ajustes);
    eprintln!("perfil del corpus, tibio sin cambios: mediana {mediana:.4} %, p90 {p90:.4} %");
    let e = estabilidad(&nodos, &pares, &ajustes);
    eprintln!(
        "perfil del corpus, tres nuevos: mediana {:.4} %, p90 {:.4} %; frío {:.1} ms, tibio {:.1} ms",
        100.0 * e.mediana / e.diagonal,
        100.0 * e.p90 / e.diagonal,
        1000.0 * e.t_frio,
        1000.0 * e.t_tibio
    );
    let d = deriva(&nodos, &pares, &ajustes, 20);
    for k in [5, 10, 20] {
        let (m, p) = d[k - 1];
        eprintln!("perfil del corpus, deriva tras {k:>2}: mediana {m:.4} %, p90 {p:.4} %");
    }
    assert!(mediana < 0.05);
    assert!(100.0 * e.mediana / e.diagonal < 0.3 && 100.0 * e.p90 / e.diagonal < 1.0);
    assert!(d[19].0 < 2.0 && d[19].0 < 1.8 * d[9].0);
}
