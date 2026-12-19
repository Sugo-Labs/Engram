//! Agrupación de los `project_scope` de los nodos del mapa en proyectos.
//!
//! Único dueño de «qué es un proyecto del mapa»: los ámbitos que casan por clave de casado
//! (`vocabulario::clave`, la misma con la que el motor casa ámbitos) son UNO. El nombre en pantalla
//! es la variante escrita más frecuente. Puro: sin SQL ni disco.
//!
//! Puerta pública: [`agrupar`], [`Agrupacion`] y [`Proyecto`].

use std::collections::HashMap;

use crate::vocabulario::clave::clave_de_ambito;

/// Un proyecto del corpus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proyecto {
    /// Clave de casado (sin mayúsculas ni diacríticos).
    pub clave: String,
    /// Nombre en pantalla: la variante escrita más frecuente (ante empate, la menor en orden de
    /// bytes, para que el resultado no dependa del orden de entrada).
    pub nombre: String,
    /// Número de nodos del proyecto.
    pub nodos: usize,
}

/// Resultado de agrupar.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Agrupacion {
    /// Proyectos por número de nodos descendente y, ante empate, por clave ascendente.
    pub proyectos: Vec<Proyecto>,
    /// Por cada nodo de la entrada, índice de su proyecto en `proyectos` o `None` si no tiene.
    pub de_nodo: Vec<Option<usize>>,
}

/// Cuenta de un proyecto mientras se agrupa: variantes escritas y su frecuencia.
#[derive(Default)]
struct Cuenta<'a> {
    nodos: usize,
    variantes: HashMap<&'a str, usize>,
}

impl<'a> Cuenta<'a> {
    /// La variante más frecuente; empate a la menor en orden de bytes.
    fn nombre(&self) -> &'a str {
        self.variantes
            .iter()
            .max_by(|(va, na), (vb, nb)| na.cmp(nb).then_with(|| vb.cmp(va)))
            .map_or("", |(v, _)| v)
    }
}

/// Agrupa los ámbitos de los nodos (en su orden) por clave de casado. Un ámbito ausente, vacío o
/// de solo espacios es «sin proyecto».
pub fn agrupar<'a>(ambitos: impl IntoIterator<Item = Option<&'a str>>) -> Agrupacion {
    let mut cuentas: HashMap<String, Cuenta<'a>> = HashMap::new();
    let mut claves_de_nodo: Vec<Option<String>> = Vec::new();
    for ambito in ambitos {
        let clave = clave_de_ambito(ambito);
        if let (Some(k), Some(texto)) = (&clave, ambito) {
            let c = cuentas.entry(k.clone()).or_default();
            c.nodos += 1;
            *c.variantes.entry(texto.trim()).or_insert(0) += 1;
        }
        claves_de_nodo.push(clave);
    }
    let mut proyectos: Vec<Proyecto> = cuentas
        .into_iter()
        .map(|(clave, c)| Proyecto {
            nombre: c.nombre().to_owned(),
            nodos: c.nodos,
            clave,
        })
        .collect();
    proyectos.sort_by(|a, b| b.nodos.cmp(&a.nodos).then_with(|| a.clave.cmp(&b.clave)));
    let indice: HashMap<&str, usize> = proyectos
        .iter()
        .enumerate()
        .map(|(i, p)| (p.clave.as_str(), i))
        .collect();
    let de_nodo = claves_de_nodo
        .iter()
        .map(|k| k.as_deref().and_then(|k| indice.get(k).copied()))
        .collect();
    Agrupacion { proyectos, de_nodo }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn agrupa_variantes_elige_el_nombre_mas_frecuente_y_ordena() {
        let entrada = [
            Some("Alfa"),
            Some("alfa"),
            Some("ALFA"),
            Some("alfa"),
            None,
            Some("Beta"),
            Some("  "),
            Some("BETÁ"),
            Some("Gamma"),
            Some(""),
        ];
        let g = agrupar(entrada);
        let resumen: Vec<(&str, &str, usize)> = g
            .proyectos
            .iter()
            .map(|p| (p.clave.as_str(), p.nombre.as_str(), p.nodos))
            .collect();
        assert_eq!(
            resumen,
            [
                ("alfa", "alfa", 4),
                ("beta", "BETÁ", 2),
                ("gamma", "Gamma", 1)
            ]
        );
        assert_eq!(
            g.de_nodo,
            [
                Some(0),
                Some(0),
                Some(0),
                Some(0),
                None,
                Some(1),
                None,
                Some(1),
                Some(2),
                None
            ]
        );
    }

    #[test]
    fn el_empate_de_nombre_y_de_tamano_es_determinista() {
        // Dos variantes con una aparición cada una: gana la menor en bytes («Beta» < «beta»).
        let a = agrupar([Some("beta"), Some("Beta")]);
        let b = agrupar([Some("Beta"), Some("beta")]);
        assert_eq!(a, b);
        assert_eq!(a.proyectos[0].nombre, "Beta");
        // Dos proyectos del mismo tamaño: por clave.
        let g = agrupar([Some("zeta"), Some("alfa")]);
        assert_eq!(g.proyectos[0].clave, "alfa");
        assert_eq!(g.de_nodo, [Some(1), Some(0)]);
    }

    #[test]
    fn sin_nodos_no_hay_proyectos() {
        assert_eq!(agrupar([]), Agrupacion::default());
    }
}
