//! Árbol sintáctico del patrón y los análisis estáticos que lo aceleran.
//!
//! Por qué hay análisis aquí y no en el compilador: son propiedades del patrón (cuánto
//! mide como mínimo, qué grupos contiene, con qué carácter puede empezar), no del
//! programa de máquina. El compilador las usa para omitir comprobaciones y la búsqueda
//! para saltar posiciones imposibles; ninguna cambia el resultado, solo el coste.
//!
//! Puerta pública (interna al módulo `regex`): [`Nodo`], [`Primeros`] y las funciones
//! [`longitud`], [`rango_grupos`], [`primeros`], [`prefijo_literal`].

use super::clases::{mapa_ascii_de_literal, Clase};

/// Nodo del árbol del patrón (semántica de JavaScript sin `u`).
#[derive(Debug, Clone)]
pub enum Nodo {
    /// Patrón vacío o rama vacía (`a|`).
    Vacio,
    /// Un carácter literal.
    Caracter(char),
    /// `.`: cualquiera salvo terminador de línea.
    Cualquiera,
    /// Clase de caracteres (incluye `\d`, `\w`, `\s` y sus negaciones).
    Clase(Clase),
    /// `^`.
    Inicio,
    /// `$`.
    Fin,
    /// `\b` (`true`) o `\B` (`false`).
    Limite(bool),
    /// Términos seguidos.
    Secuencia(Vec<Nodo>),
    /// Ramas de `a|b`, de izquierda a derecha (gana la primera que lleve a un acierto).
    Alternativa(Vec<Nodo>),
    /// Grupo de captura numerado desde 1 por orden de apertura.
    Captura { indice: usize, nodo: Box<Nodo> },
    /// Cuantificador: `max == None` es ilimitado.
    Repeticion {
        nodo: Box<Nodo>,
        min: u32,
        max: Option<u32>,
        codicioso: bool,
    },
    /// `(?=...)` / `(?!...)`.
    Anticipacion { nodo: Box<Nodo>, positiva: bool },
    /// `(?<=...)` / `(?<!...)` (sin capturas dentro).
    Retroceso { nodo: Box<Nodo>, positiva: bool },
}

/// Longitud mínima y máxima (en caracteres) de lo que consume un nodo.
/// `None` como máximo = no acotada.
pub fn longitud(nodo: &Nodo) -> (usize, Option<usize>) {
    match nodo {
        Nodo::Vacio
        | Nodo::Inicio
        | Nodo::Fin
        | Nodo::Limite(_)
        | Nodo::Anticipacion { .. }
        | Nodo::Retroceso { .. } => (0, Some(0)),
        Nodo::Caracter(_) | Nodo::Cualquiera | Nodo::Clase(_) => (1, Some(1)),
        Nodo::Secuencia(items) => items.iter().fold((0, Some(0)), |(mn, mx), n| {
            let (a, b) = longitud(n);
            (
                mn.saturating_add(a),
                match (mx, b) {
                    (Some(x), Some(y)) => Some(x.saturating_add(y)),
                    _ => None,
                },
            )
        }),
        Nodo::Alternativa(ramas) => {
            let mut mn = usize::MAX;
            let mut mx = Some(0usize);
            for r in ramas {
                let (a, b) = longitud(r);
                mn = mn.min(a);
                mx = match (mx, b) {
                    (Some(x), Some(y)) => Some(x.max(y)),
                    _ => None,
                };
            }
            (if mn == usize::MAX { 0 } else { mn }, mx)
        }
        Nodo::Captura { nodo, .. } => longitud(nodo),
        Nodo::Repeticion { nodo, min, max, .. } => {
            let (a, b) = longitud(nodo);
            let mn = a.saturating_mul(*min as usize);
            let mx = match (b, max) {
                (Some(0), _) => Some(0),
                (Some(y), Some(m)) => Some(y.saturating_mul(*m as usize)),
                _ => None,
            };
            (mn, mx)
        }
    }
}

/// Índices (mínimo, máximo) de los grupos de captura del subárbol; `None` si no hay.
/// Sirve para reiniciar las capturas de una vuelta de cuantificador sin tocar las demás.
pub fn rango_grupos(nodo: &Nodo) -> Option<(usize, usize)> {
    fn unir(a: Option<(usize, usize)>, b: Option<(usize, usize)>) -> Option<(usize, usize)> {
        match (a, b) {
            (Some((a1, a2)), Some((b1, b2))) => Some((a1.min(b1), a2.max(b2))),
            (x, None) => x,
            (None, y) => y,
        }
    }
    match nodo {
        Nodo::Captura { indice, nodo } => unir(Some((*indice, *indice)), rango_grupos(nodo)),
        Nodo::Secuencia(v) | Nodo::Alternativa(v) => {
            v.iter().fold(None, |acc, n| unir(acc, rango_grupos(n)))
        }
        Nodo::Repeticion { nodo, .. }
        | Nodo::Anticipacion { nodo, .. }
        | Nodo::Retroceso { nodo, .. } => rango_grupos(nodo),
        _ => None,
    }
}

/// Conjunto de primeros caracteres posibles de una coincidencia no vacía.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Primeros {
    /// Bit `n` = el carácter ASCII `n` puede iniciar una coincidencia.
    pub ascii: u128,
    /// ¿Puede iniciarla algún carácter no ASCII? (conservador: `true` ante la duda).
    pub otros: bool,
}

impl Primeros {
    /// ¿Puede `c` iniciar una coincidencia?
    pub fn admite(&self, c: char) -> bool {
        let cp = c as u32;
        if cp < 128 {
            (self.ascii >> cp) & 1 == 1
        } else {
            self.otros
        }
    }

    fn unir(self, otro: Primeros) -> Primeros {
        Primeros {
            ascii: self.ascii | otro.ascii,
            otros: self.otros || otro.otros,
        }
    }
}

const NINGUNO: Primeros = Primeros {
    ascii: 0,
    otros: false,
};

/// Primeros caracteres posibles del nodo y si puede casar vacío.
fn primeros_de(nodo: &Nodo, ignorar_mayusculas: bool) -> (Primeros, bool) {
    match nodo {
        Nodo::Caracter(c) => (
            Primeros {
                ascii: mapa_ascii_de_literal(*c, ignorar_mayusculas),
                otros: !c.is_ascii(),
            },
            false,
        ),
        Nodo::Cualquiera => {
            // LF y CR son los únicos terminadores ASCII; U+2028/2029 caen en `otros`.
            let ascii = !(1u128 << 10) & !(1u128 << 13);
            (Primeros { ascii, otros: true }, false)
        }
        Nodo::Clase(c) => (
            Primeros {
                ascii: c.mapa_ascii(),
                otros: c.admite_no_ascii(),
            },
            false,
        ),
        // Aserciones: no consumen. Ignorarlas es conservador (solo restringen más).
        Nodo::Vacio
        | Nodo::Inicio
        | Nodo::Fin
        | Nodo::Limite(_)
        | Nodo::Anticipacion { .. }
        | Nodo::Retroceso { .. } => (NINGUNO, true),
        Nodo::Secuencia(items) => {
            let mut conjunto = NINGUNO;
            for n in items {
                let (p, vacio) = primeros_de(n, ignorar_mayusculas);
                conjunto = conjunto.unir(p);
                if !vacio {
                    return (conjunto, false);
                }
            }
            (conjunto, true)
        }
        Nodo::Alternativa(ramas) => {
            let mut conjunto = NINGUNO;
            let mut vacio = false;
            for r in ramas {
                let (p, v) = primeros_de(r, ignorar_mayusculas);
                conjunto = conjunto.unir(p);
                vacio |= v;
            }
            (conjunto, vacio)
        }
        Nodo::Captura { nodo, .. } => primeros_de(nodo, ignorar_mayusculas),
        Nodo::Repeticion { nodo, min, .. } => {
            let (p, v) = primeros_de(nodo, ignorar_mayusculas);
            (p, v || *min == 0)
        }
    }
}

/// Filtro de primer carácter del patrón entero; `None` si puede casar vacío
/// (entonces TODA posición, incluido el final del texto, es candidata).
pub fn primeros(nodo: &Nodo, ignorar_mayusculas: bool) -> Option<Primeros> {
    let (p, vacio) = primeros_de(nodo, ignorar_mayusculas);
    if vacio {
        None
    } else {
        Some(p)
    }
}

/// Texto literal con el que DEBE empezar toda coincidencia (vacío si no hay).
/// Solo se usa sin `i`: con pliegue el prefijo ya no es una cadena fija.
pub fn prefijo_literal(nodo: &Nodo) -> String {
    let mut salida = String::new();
    match nodo {
        Nodo::Caracter(c) => salida.push(*c),
        Nodo::Captura { nodo, .. } => return prefijo_literal(nodo),
        Nodo::Secuencia(items) => {
            for n in items {
                match n {
                    Nodo::Caracter(c) => salida.push(*c),
                    // Una aserción de ancho cero no altera el texto que sigue.
                    Nodo::Inicio | Nodo::Fin | Nodo::Limite(_) => {}
                    Nodo::Captura { .. } => {
                        salida.push_str(&prefijo_literal(n));
                        break;
                    }
                    _ => break,
                }
            }
        }
        _ => {}
    }
    salida
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn c(x: char) -> Nodo {
        Nodo::Caracter(x)
    }

    #[test]
    fn longitudes() {
        let n = Nodo::Secuencia(vec![
            c('a'),
            Nodo::Repeticion {
                nodo: Box::new(c('b')),
                min: 2,
                max: Some(4),
                codicioso: true,
            },
        ]);
        assert_eq!(longitud(&n), (3, Some(5)));
        let m = Nodo::Repeticion {
            nodo: Box::new(c('b')),
            min: 0,
            max: None,
            codicioso: true,
        };
        assert_eq!(longitud(&m), (0, None));
    }

    #[test]
    fn primeros_de_alternativa() {
        let n = Nodo::Alternativa(vec![c('a'), c('b')]);
        let p = primeros(&n, false).unwrap();
        assert!(p.admite('a') && p.admite('b') && !p.admite('c') && !p.admite('é'));
        assert!(primeros(&Nodo::Vacio, false).is_none());
    }

    #[test]
    fn prefijo() {
        let n = Nodo::Secuencia(vec![c('a'), c('b'), Nodo::Cualquiera, c('z')]);
        assert_eq!(prefijo_literal(&n), "ab");
    }
}
