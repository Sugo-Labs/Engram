//! La forma JSON de las respuestas del mapa (apartados 7.1 y 7.2 de la especificación).
//!
//! Único dueño de esa forma. No calcula nada: pone en JSON lo que le entrega la puerta del mapa.
//! Pesos y similitudes se sirven redondeados a milésimas (con el redondeo del dueño de las
//! posiciones): al pintar no se distingue más y la respuesta de entidad, con decenas de miles de
//! pares, pesa mucho menos.

use std::collections::BTreeSet;

use super::incidencias::Incidencias;
use super::preparado::Preparado;
use crate::almacen::grafo::redondear_milesimas;
use crate::json::{objeto, Valor};
use crate::mapa::colocacion::Punto;
use crate::mapa::relaciones::ClaseRelacion;

fn numero(x: f64) -> Valor {
    Valor::Numero(x)
}

fn indice(i: usize) -> Valor {
    Valor::Numero(i as f64)
}

/// Respuesta de `admin.grafo`. `puntos` son las posiciones YA redondeadas a milésimas, una por
/// nodo dibujado y en su orden, y `caja` la de esos mismos puntos: así el mapa es idéntico antes y
/// después de guardarlo y ningún punto queda fuera de su caja por el redondeo.
pub(super) fn mapa(
    p: &Preparado,
    puntos: &[Punto],
    caja: [f64; 6],
    encendidos: &BTreeSet<String>,
    incidencias: &Incidencias,
) -> Valor {
    let nodos = p.grafo().nodos();
    let mut cuentas = vec![0usize; p.proyectos().len()];
    let mut filas = Vec::with_capacity(nodos.len());
    let mut textos = Vec::with_capacity(nodos.len());
    for (i, (n, pt)) in nodos.iter().zip(puntos).enumerate() {
        if let Some(c) = n.proyecto.and_then(|k| cuentas.get_mut(k)) {
            *c += 1;
        }
        let proyecto = n.proyecto.map_or(-1.0, |k| k as f64);
        // `[id, x, y, z, importancia, proyecto]` (apartado 21 de la especificación).
        filas.push(Valor::Lista(vec![
            n.id.a_json(),
            numero(pt.x),
            numero(pt.y),
            numero(pt.z),
            numero(n.importancia),
            numero(proyecto),
        ]));
        // Cada nodo dibujado sale de la lectura: el vacío es inalcanzable y se prefiere a perder
        // la correspondencia de índices entre `nodos` y `textos`.
        let (disparador, tema) = p.origen(i).map_or((String::new(), None), |o| {
            (o.trigger.clone(), o.topic.clone())
        });
        textos.push(Valor::Lista(vec![
            Valor::Texto(disparador),
            tema.map_or(Valor::Nulo, Valor::Texto),
        ]));
    }
    let proyectos = p
        .proyectos()
        .iter()
        .zip(&cuentas)
        .map(|(proyecto, &n)| {
            objeto([
                ("nombre", Valor::Texto(proyecto.nombre.clone())),
                ("n", indice(n)),
                (
                    "encendido",
                    Valor::Booleano(encendidos.contains(&proyecto.clave)),
                ),
            ])
        })
        .collect();
    let parecido = p
        .parecido()
        .into_iter()
        .map(|(i, j, s)| Valor::Lista(vec![indice(i), indice(j), numero(redondear_milesimas(s))]))
        .collect();
    let hermanas = p
        .hermanas()
        .into_iter()
        .map(|(i, j)| Valor::Lista(vec![indice(i), indice(j)]))
        .collect();
    let juntas = p
        .juntas()
        .into_iter()
        .map(|(i, j, veces)| Valor::Lista(vec![indice(i), indice(j), numero(f64::from(veces))]))
        .collect();
    objeto([
        ("revision", Valor::Texto(p.huella().to_string())),
        ("nodos", Valor::Lista(filas)),
        ("textos", Valor::Lista(textos)),
        ("proyectos", Valor::Lista(proyectos)),
        (
            "relaciones",
            objeto([
                (ClaseRelacion::Parecido.nombre(), Valor::Lista(parecido)),
                (ClaseRelacion::Hermanas.nombre(), Valor::Lista(hermanas)),
                (ClaseRelacion::Juntas.nombre(), Valor::Lista(juntas)),
            ]),
        ),
        ("caja", Valor::Lista(caja.into_iter().map(numero).collect())),
        ("recortado", Valor::Booleano(p.grafo().recortado())),
        ("incidencias", incidencias.a_json()),
    ])
}

/// Respuesta de `admin.grafoEntidad` con la revisión vigente.
pub(super) fn entidad(p: &Preparado) -> Valor {
    let pares = p
        .entidad()
        .into_iter()
        .map(|(i, j, w)| Valor::Lista(vec![indice(i), indice(j), numero(redondear_milesimas(w))]))
        .collect();
    objeto([
        ("revision", Valor::Texto(p.huella().to_string())),
        (ClaseRelacion::Entidad.nombre(), Valor::Lista(pares)),
    ])
}

/// Respuesta de `admin.grafoEntidad` cuando la revisión pedida ya no es la vigente.
pub(super) fn caducado() -> Valor {
    objeto([("caducado", Valor::Booleano(true))])
}
