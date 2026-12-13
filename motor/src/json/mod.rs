//! JSON propio: tipo [`Valor`], lector estricto y escritor idéntico a `JSON.stringify`.
//!
//! Por qué es propio (decisión del dueño): Engram intercambia JSON con Node
//! (tubería del demonio, hooks, ficheros de configuración) y mientras convivan
//! ambos lados la salida debe coincidir BYTE A BYTE con `JSON.stringify`: de ello
//! dependen firmas, comparaciones de ficheros y pruebas diferenciales. Una
//! librería genérica no promete esa semántica de JavaScript (orden de claves,
//! formato de números), y aquí se controla entera.
//!
//! Semántica de JavaScript conservada a propósito:
//! - Número = `f64` con el formato de `Number.prototype.toString` ([`numero_a_texto`]).
//! - Objeto con el orden de claves de un objeto de JS: índices enteros canónicos
//!   primero y en orden numérico, el resto por inserción; clave duplicada = gana el
//!   último valor en la posición de la primera aparición ([`Objeto`]).
//!
//! Única divergencia con Node: los sustitutos UTF-16 sueltos (`\uD800` sin pareja)
//! no caben en un `String` de Rust y se leen como U+FFFD. Node los conservaría y
//! `JSON.stringify` los reescribiría como `\ud800`. La segunda, deliberada, es el
//! límite de profundidad ([`LIMITE_PROFUNDIDAD`]).
//!
//! Puerta pública: [`Valor`], [`Objeto`], [`objeto`], [`leer`], [`escribir`], [`escribir_sangrado`],
//! [`numero_a_texto`], [`LIMITE_PROFUNDIDAD`].

mod escritor;
mod lector;
mod numero;

pub use escritor::{escribir, escribir_sangrado};
pub use lector::leer;
pub use numero::numero_a_texto;

use std::collections::HashMap;

/// Anidamiento máximo (listas/objetos) que acepta [`leer`] y emite [`escribir`].
///
/// Por qué existe: lector y escritor son recursivos y un documento hostil con
/// cientos de miles de `[` agotaría la pila (abort sin posibilidad de capturar).
/// 512 cubre con holgura cualquier documento real del proyecto y cabe en la pila
/// de 2 MiB de un hilo de pruebas. Node acepta más profundidad: divergencia
/// deliberada y documentada.
pub const LIMITE_PROFUNDIDAD: usize = 512;

/// Construye un objeto JSON con las claves en el orden dado (el orden es observable en la
/// salida). Atajo común del servidor MCP, del saludo y del demonio: antes cada uno tenía el suyo.
pub fn objeto<const N: usize>(pares: [(&str, Valor); N]) -> Valor {
    let mut o = Objeto::new();
    for (clave, valor) in pares {
        o.insertar(clave, valor);
    }
    Valor::Objeto(o)
}

/// Un valor JSON con semántica de JavaScript.
#[derive(Debug, Clone, PartialEq)]
pub enum Valor {
    /// `null`.
    Nulo,
    /// `true` / `false`.
    Booleano(bool),
    /// Número (doble IEEE 754, como el `Number` de JS).
    Numero(f64),
    /// Cadena.
    Texto(String),
    /// Lista ordenada.
    Lista(Vec<Valor>),
    /// Objeto con orden de claves de JS.
    Objeto(Objeto),
}

impl Valor {
    /// Campo `nombre` si el valor es un objeto que lo tiene; `None` en otro caso.
    pub fn campo(&self, nombre: &str) -> Option<&Valor> {
        match self {
            Valor::Objeto(o) => o.obtener(nombre),
            _ => None,
        }
    }

    /// El texto si es una cadena.
    pub fn como_texto(&self) -> Option<&str> {
        match self {
            Valor::Texto(t) => Some(t),
            _ => None,
        }
    }

    /// El número si es un número.
    pub fn como_numero(&self) -> Option<f64> {
        match self {
            Valor::Numero(n) => Some(*n),
            _ => None,
        }
    }

    /// El booleano si es un booleano.
    pub fn como_booleano(&self) -> Option<bool> {
        match self {
            Valor::Booleano(b) => Some(*b),
            _ => None,
        }
    }

    /// Los elementos si es una lista.
    pub fn como_lista(&self) -> Option<&[Valor]> {
        match self {
            Valor::Lista(l) => Some(l),
            _ => None,
        }
    }

    /// El objeto si es un objeto.
    pub fn como_objeto(&self) -> Option<&Objeto> {
        match self {
            Valor::Objeto(o) => Some(o),
            _ => None,
        }
    }

    /// Cierto si es `null`.
    pub fn es_nulo(&self) -> bool {
        matches!(self, Valor::Nulo)
    }
}

/// Objeto JSON que conserva el orden de claves de un objeto de JavaScript.
///
/// El orden (índices canónicos ascendentes, luego inserción) se garantiza por
/// construcción: el campo es privado y solo se escribe por [`Objeto::insertar`]
/// y [`Objeto::desde_pares`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Objeto {
    entradas: Vec<(String, Valor)>,
}

/// Si `clave` es un índice de array canónico de JS (`"0"` o dígitos sin cero
/// inicial, con valor menor que 2^32 - 1), devuelve su valor numérico.
///
/// Por qué 2^32 - 1 como tope: V8 solo trata como elementos ordenados los
/// índices hasta 2^32 - 2; "4294967295" ya es una clave de texto normal.
fn indice_canonico(clave: &str) -> Option<u32> {
    let b = clave.as_bytes();
    if b.is_empty() || b.len() > 10 || !b.iter().all(u8::is_ascii_digit) {
        return None;
    }
    if b.len() > 1 && b[0] == b'0' {
        return None;
    }
    clave.parse::<u32>().ok().filter(|&n| n != u32::MAX)
}

impl Objeto {
    /// Objeto vacío.
    pub fn new() -> Self {
        Self::default()
    }

    /// Construye desde pares en orden de aparición aplicando la semántica de JS:
    /// duplicadas colapsan (valor del último, posición del primero) y los índices
    /// canónicos pasan delante, en orden numérico. Coste lineal con una tabla
    /// auxiliar, para que un documento con muchas claves no sea cuadrático.
    pub fn desde_pares(pares: Vec<(String, Valor)>) -> Self {
        let mut unicas: Vec<(String, Valor)> = Vec::with_capacity(pares.len());
        let mut posicion: HashMap<String, usize> = HashMap::with_capacity(pares.len());
        for (clave, valor) in pares {
            match posicion.get(&clave) {
                Some(&i) => unicas[i].1 = valor,
                None => {
                    posicion.insert(clave.clone(), unicas.len());
                    unicas.push((clave, valor));
                }
            }
        }
        let (mut indices, otras): (Vec<_>, Vec<_>) = unicas
            .into_iter()
            .partition(|(k, _)| indice_canonico(k).is_some());
        indices.sort_by_key(|(k, _)| indice_canonico(k));
        indices.extend(otras);
        Self { entradas: indices }
    }

    /// Inserta o reemplaza `clave` respetando el orden de JS. Lineal: pensada para
    /// construir objetos pequeños a mano; el lector usa [`Objeto::desde_pares`].
    pub fn insertar(&mut self, clave: impl Into<String>, valor: Valor) {
        let clave = clave.into();
        if let Some(e) = self.entradas.iter_mut().find(|(k, _)| *k == clave) {
            e.1 = valor;
            return;
        }
        match indice_canonico(&clave) {
            Some(n) => {
                // Los índices forman un prefijo ordenado: se inserta tras los menores.
                let pos = self
                    .entradas
                    .iter()
                    .take_while(|(k, _)| indice_canonico(k).is_some_and(|m| m < n))
                    .count();
                self.entradas.insert(pos, (clave, valor));
            }
            None => self.entradas.push((clave, valor)),
        }
    }

    /// Valor de `clave`, si existe.
    pub fn obtener(&self, clave: &str) -> Option<&Valor> {
        self.entradas
            .iter()
            .find(|(k, _)| k == clave)
            .map(|(_, v)| v)
    }

    /// Valor de `clave` para modificarlo en sitio, si existe.
    pub fn obtener_mut(&mut self, clave: &str) -> Option<&mut Valor> {
        self.entradas
            .iter_mut()
            .find(|(k, _)| k == clave)
            .map(|(_, v)| v)
    }

    /// `delete objeto[clave]`: quita la clave y devuelve su valor (el resto conserva su orden).
    pub fn eliminar(&mut self, clave: &str) -> Option<Valor> {
        let pos = self.entradas.iter().position(|(k, _)| k == clave)?;
        Some(self.entradas.remove(pos).1)
    }

    /// Pares en el orden de un objeto de JS.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Valor)> {
        self.entradas.iter().map(|(k, v)| (k.as_str(), v))
    }

    /// Número de claves.
    pub fn len(&self) -> usize {
        self.entradas.len()
    }

    /// Cierto si no tiene claves.
    pub fn is_empty(&self) -> bool {
        self.entradas.is_empty()
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn indices_canonicos() {
        assert_eq!(indice_canonico("0"), Some(0));
        assert_eq!(indice_canonico("10"), Some(10));
        assert_eq!(indice_canonico("4294967294"), Some(4_294_967_294));
        assert_eq!(indice_canonico("4294967295"), None);
        assert_eq!(indice_canonico("01"), None);
        assert_eq!(indice_canonico(""), None);
        assert_eq!(indice_canonico("-1"), None);
        assert_eq!(indice_canonico("1.5"), None);
        assert_eq!(indice_canonico("99999999999"), None);
    }

    #[test]
    fn orden_de_js_en_desde_pares() {
        let o = Objeto::desde_pares(vec![
            ("b".into(), Valor::Nulo),
            ("10".into(), Valor::Nulo),
            ("a".into(), Valor::Booleano(true)),
            ("2".into(), Valor::Nulo),
            ("b".into(), Valor::Numero(1.0)),
        ]);
        let claves: Vec<&str> = o.iter().map(|(k, _)| k).collect();
        assert_eq!(claves, ["2", "10", "b", "a"]);
        assert_eq!(o.obtener("b"), Some(&Valor::Numero(1.0)));
    }

    #[test]
    fn insertar_mantiene_orden() {
        let mut o = Objeto::new();
        o.insertar("x", Valor::Nulo);
        o.insertar("5", Valor::Nulo);
        o.insertar("1", Valor::Nulo);
        o.insertar("x", Valor::Booleano(false));
        let claves: Vec<&str> = o.iter().map(|(k, _)| k).collect();
        assert_eq!(claves, ["1", "5", "x"]);
        assert_eq!(o.len(), 3);
        assert!(!o.is_empty());
    }

    #[test]
    fn modificar_y_eliminar_en_sitio() {
        let mut o = Objeto::new();
        o.insertar("a", Valor::Numero(1.0));
        o.insertar("b", Valor::Nulo);
        o.insertar("c", Valor::Nulo);
        if let Some(v) = o.obtener_mut("a") {
            *v = Valor::Booleano(true);
        }
        assert_eq!(o.obtener("a"), Some(&Valor::Booleano(true)));
        assert_eq!(o.eliminar("b"), Some(Valor::Nulo));
        assert_eq!(o.eliminar("b"), None);
        let claves: Vec<&str> = o.iter().map(|(k, _)| k).collect();
        assert_eq!(claves, ["a", "c"]);
        o.insertar("b", Valor::Nulo);
        let claves: Vec<&str> = o.iter().map(|(k, _)| k).collect();
        assert_eq!(claves, ["a", "c", "b"]);
    }

    #[test]
    fn accesores() {
        let v = leer(r#"{"a":"t","n":2,"b":true,"l":[1],"o":{},"z":null}"#).unwrap();
        assert_eq!(v.campo("a").and_then(Valor::como_texto), Some("t"));
        assert_eq!(v.campo("n").and_then(Valor::como_numero), Some(2.0));
        assert_eq!(v.campo("b").and_then(Valor::como_booleano), Some(true));
        assert_eq!(
            v.campo("l").and_then(Valor::como_lista).map(<[Valor]>::len),
            Some(1)
        );
        assert!(v
            .campo("o")
            .and_then(Valor::como_objeto)
            .is_some_and(Objeto::is_empty));
        assert!(v.campo("z").is_some_and(Valor::es_nulo));
        assert!(v.campo("ausente").is_none());
        assert!(Valor::Nulo.campo("a").is_none());
        assert!(Valor::Nulo.como_texto().is_none());
    }
}
