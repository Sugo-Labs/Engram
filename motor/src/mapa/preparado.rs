//! Preparación del grafo para colocar y servir: de las lecturas crudas del almacén al grafo
//! acotado con su huella.
//!
//! Es el único sitio donde las relaciones se convierten en pesos (se los pide a `relaciones`), se
//! funden en UN par por pareja, se agrupan los proyectos (se lo pide a `proyectos`) y se calcula la
//! huella (se la pide a `almacen::grafo`). La comparten `admin.grafo` y `admin.grafoEntidad`: si
//! cada uno lo hiciera por su cuenta, la «revisión» de uno podría no coincidir con la del otro y
//! el panel recargaría para siempre.
//!
//! Los pares de entidad entran en la colocación (es su razón de ser) pero no en la respuesta
//! principal; por eso se conservan crudos y se resuelven a índices aparte.
//!
//! Puerta del módulo (solo para la puerta del mapa): [`Datos`], [`leer_datos`] y [`Preparado`].

use crate::almacen::grafo::{
    calcular_huella, leer_grafo_fuerte, leer_pares_entidad, GrafoFuerte, NodoDeHuella, NodoMapa,
    ParDeHuella, ParesEntidad,
};
use crate::almacen::{IdMemoria, Lectura};
use crate::cifra::Huella;
use crate::error::ErrorAlmacen;
use crate::mapa::colocacion::{GrafoAcotado, GrafoInvalido, Nodo, Par};
use crate::mapa::medida::{Cronometro, Tramos};
use crate::mapa::proyectos::{agrupar, Agrupacion, Proyecto};
use crate::mapa::relaciones::{
    combinar_pesos, peso_entidad, peso_hermanas, peso_juntas, peso_parecido,
};

/// Lo que se lee del almacén para preparar el mapa. Se lee TODO en un solo tramo corto del
/// cerrojo; lo demás (agrupar, pesar, fundir, huella) corre fuera.
pub(super) struct Datos {
    /// Nodos y pares de las tres clases fuertes.
    pub(super) fuerte: GrafoFuerte,
    /// Pares por entidad compartida.
    pub(super) entidad: ParesEntidad,
}

/// Lee los nodos y los pares de las cuatro clases. Solo lectura.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub(super) fn leer_datos(l: &Lectura<'_>) -> Result<Datos, ErrorAlmacen> {
    Ok(Datos {
        fuerte: leer_grafo_fuerte(l)?,
        entidad: leer_pares_entidad(l)?,
    })
}

/// Un par resuelto a índices de nodos dibujados, con `i < j`.
type ParIndexado<T> = (usize, usize, T);

/// El grafo listo para colocar, con la huella de lo que la colocación recibe y todo lo necesario
/// para componer las respuestas.
pub(super) struct Preparado {
    datos: Datos,
    agrupacion: Agrupacion,
    grafo: GrafoAcotado,
    huella: Huella,
}

impl Preparado {
    /// Agrupa los proyectos, funde las clases de relación en un par por pareja con su peso,
    /// acota el grafo (recorta a los topes) y calcula la huella sobre lo que queda.
    ///
    /// # Errors
    ///
    /// [`GrafoInvalido`] si el grafo no cumple las invariantes de la colocación (nodos sin orden
    /// de id o un peso fuera de rango): no debería ocurrir con lecturas ordenadas y pesos de
    /// `relaciones`, y se propaga en vez de asumirlo.
    #[cfg(test)]
    pub(super) fn nuevo(datos: Datos) -> Result<Self, GrafoInvalido> {
        Self::nuevo_medido(datos, &mut Tramos::default())
    }

    /// Como [`Preparado::nuevo`] y anota en `tramos` lo que tarda cada paso: es el único camino de
    /// preparación, así que lo medido es lo que corre.
    ///
    /// # Errors
    ///
    /// Los de [`Preparado::nuevo`].
    pub(super) fn nuevo_medido(datos: Datos, tramos: &mut Tramos) -> Result<Self, GrafoInvalido> {
        let t = Cronometro::nuevo();
        let agrupacion = agrupar(
            datos
                .fuerte
                .nodos
                .iter()
                .map(|n| n.project_scope.as_deref()),
        );
        tramos.agrupar = t.fin();
        let nodos: Vec<Nodo> = datos
            .fuerte
            .nodos
            .iter()
            .zip(&agrupacion.de_nodo)
            .map(|(n, &proyecto)| Nodo {
                id: n.id,
                proyecto,
                importancia: n.importancia,
            })
            .collect();
        let t = Cronometro::nuevo();
        let pares = fundir(pesos_crudos(&datos));
        tramos.pesos = t.fin();
        let t = Cronometro::nuevo();
        let grafo = GrafoAcotado::nuevo(nodos, pares)?;
        tramos.acotado = t.fin();
        let t = Cronometro::nuevo();
        let huella = huella_del(&grafo, &agrupacion.proyectos);
        tramos.huella = t.fin();
        Ok(Preparado {
            datos,
            agrupacion,
            grafo,
            huella,
        })
    }

    /// El grafo acotado: lo que recibe la colocación.
    pub(super) fn grafo(&self) -> &GrafoAcotado {
        &self.grafo
    }

    /// La huella de lo que recibe la colocación: la `revision` que ven los clientes.
    pub(super) fn huella(&self) -> &Huella {
        &self.huella
    }

    /// Los proyectos, ordenados como los da [`agrupar`]. Pueden incluir uno sin nodos dibujados si
    /// el recorte lo vació: los índices de los nodos apuntan a esta lista y no se reordenan.
    pub(super) fn proyectos(&self) -> &[Proyecto] {
        &self.agrupacion.proyectos
    }

    /// Lo que la lectura sabe del nodo dibujado en la posición `i` (disparador y tema).
    pub(super) fn origen(&self, i: usize) -> Option<&NodoMapa> {
        let id = self.grafo.nodos().get(i)?.id;
        // Los nodos leídos van por id ascendente: la búsqueda binaria es exacta.
        let k = self
            .datos
            .fuerte
            .nodos
            .binary_search_by_key(&id, |n| n.id)
            .ok()?;
        self.datos.fuerte.nodos.get(k)
    }

    /// Posición de un nodo entre los DIBUJADOS (los extremos de un par pueden haberse recortado).
    fn indice(&self, id: IdMemoria) -> Option<usize> {
        self.grafo.nodos().binary_search_by_key(&id, |n| n.id).ok()
    }

    /// Resuelve los dos extremos de un par; `None` si alguno no se dibuja. Los extremos llegan con
    /// `a < b` y los dibujados siguen ordenados por id, así que `i < j`.
    fn extremos(&self, a: IdMemoria, b: IdMemoria) -> Option<(usize, usize)> {
        Some((self.indice(a)?, self.indice(b)?))
    }

    /// Pares por parecido entre nodos dibujados, con la similitud ya saneada (`[0, 1]`).
    pub(super) fn parecido(&self) -> Vec<ParIndexado<f64>> {
        self.datos
            .fuerte
            .parecido
            .iter()
            .filter_map(|p| {
                let (i, j) = self.extremos(p.a, p.b)?;
                Some((i, j, peso_parecido(p.similitud)))
            })
            .collect()
    }

    /// Pares de hermanas entre nodos dibujados.
    pub(super) fn hermanas(&self) -> Vec<(usize, usize)> {
        self.datos
            .fuerte
            .hermanas
            .iter()
            .filter_map(|p| self.extremos(p.a, p.b))
            .collect()
    }

    /// Pares recordados juntos entre nodos dibujados, con sus veces.
    pub(super) fn juntas(&self) -> Vec<ParIndexado<u32>> {
        self.datos
            .fuerte
            .juntas
            .iter()
            .filter_map(|p| {
                let (i, j) = self.extremos(p.a, p.b)?;
                Some((i, j, p.veces))
            })
            .collect()
    }

    /// Pares por entidad compartida entre nodos dibujados, con su peso.
    pub(super) fn entidad(&self) -> Vec<ParIndexado<f64>> {
        let escala = self.datos.entidad.rareza_maxima;
        self.datos
            .entidad
            .pares
            .iter()
            .filter_map(|p| {
                let (i, j) = self.extremos(p.a, p.b)?;
                Some((i, j, peso_entidad(p.rareza, escala)))
            })
            .collect()
    }
}

/// Un peso por relación, con los extremos como posiciones en la lista COMPLETA de nodos. Un
/// extremo que no esté entre los nodos no puede darse (nodos y pares salen del mismo tramo de
/// lectura y el SQL exige los dos extremos activos) y se omite en vez de asumir lo contrario.
/// Las clases entran siempre en el mismo orden: la suma de coma flotante de un par con varias
/// clases es así reproducible.
fn pesos_crudos(d: &Datos) -> Vec<(usize, usize, f64)> {
    let nodos = &d.fuerte.nodos;
    let posicion = |a, b| {
        let i = nodos.binary_search_by_key(&a, |n| n.id).ok()?;
        let j = nodos.binary_search_by_key(&b, |n| n.id).ok()?;
        Some((i, j))
    };
    let mut crudos = Vec::with_capacity(
        d.fuerte.parecido.len()
            + d.fuerte.hermanas.len()
            + d.fuerte.juntas.len()
            + d.entidad.pares.len(),
    );
    for p in &d.fuerte.parecido {
        if let Some((i, j)) = posicion(p.a, p.b) {
            crudos.push((i, j, peso_parecido(p.similitud)));
        }
    }
    for p in &d.fuerte.hermanas {
        if let Some((i, j)) = posicion(p.a, p.b) {
            crudos.push((i, j, peso_hermanas()));
        }
    }
    for p in &d.fuerte.juntas {
        if let Some((i, j)) = posicion(p.a, p.b) {
            crudos.push((i, j, peso_juntas(p.veces)));
        }
    }
    for p in &d.entidad.pares {
        if let Some((i, j)) = posicion(p.a, p.b) {
            crudos.push((i, j, peso_entidad(p.rareza, d.entidad.rareza_maxima)));
        }
    }
    crudos
}

/// Funde los pesos de una misma pareja en un solo par con [`combinar_pesos`]. La ordenación es
/// estable: dentro de una pareja se conserva el orden de las clases.
fn fundir(mut crudos: Vec<(usize, usize, f64)>) -> Vec<Par> {
    crudos.sort_by_key(|&(i, j, _)| (i, j));
    crudos
        .chunk_by(|x, y| (x.0, x.1) == (y.0, y.1))
        .filter_map(|grupo| {
            let primero = grupo.first()?;
            Some(Par {
                i: primero.0,
                j: primero.1,
                peso: combinar_pesos(grupo.iter().map(|g| g.2)),
            })
        })
        .collect()
}

/// Huella de lo que recibe la colocación: los nodos que quedan tras el recorte con su clave de
/// proyecto, y los pares con su peso.
fn huella_del(grafo: &GrafoAcotado, proyectos: &[Proyecto]) -> Huella {
    let nodos = grafo.nodos();
    let de_huella: Vec<NodoDeHuella<'_>> = nodos
        .iter()
        .map(|n| NodoDeHuella {
            id: n.id,
            proyecto: n
                .proyecto
                .and_then(|p| proyectos.get(p))
                .map(|p| p.clave.as_str()),
        })
        .collect();
    let pares: Vec<ParDeHuella> = grafo
        .pares()
        .iter()
        .filter_map(|p| {
            Some(ParDeHuella {
                a: nodos.get(p.i)?.id,
                b: nodos.get(p.j)?.id,
                peso: p.peso,
            })
        })
        .collect();
    calcular_huella(&de_huella, &pares)
}
