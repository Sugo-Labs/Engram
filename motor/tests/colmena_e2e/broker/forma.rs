//! Forma del contrato en JSON (los `typeof` y las expresiones regulares del `.mjs`) y el mapa con
//! orden de inserción de un `Map` de JS: lo que comparten el estado, las preguntas y el relé.

use engram_motor::json::{Objeto, Valor};

/// Texto JSON.
pub fn t(texto: &str) -> Valor {
    Valor::Texto(texto.to_owned())
}

/// Objeto con los campos en orden; los `None` se omiten (el `undefined` que `JSON.stringify` no
/// escribe: los campos que el `.mjs` copia tal cual del mensaje recibido).
pub fn campos<const N: usize>(pares: [(&str, Option<Valor>); N]) -> Valor {
    let mut o = Objeto::new();
    for (clave, valor) in pares {
        if let Some(valor) = valor {
            o.insertar(clave, valor);
        }
    }
    Valor::Objeto(o)
}

/// `typeof x === 'string'`, no vacío y de como mucho `max` bytes UTF-8.
pub fn es_texto(x: Option<&Valor>, max: usize) -> bool {
    x.and_then(Valor::como_texto)
        .is_some_and(|s| !s.is_empty() && s.len() <= max)
}

/// `/^[A-Za-z0-9_-]{n}$/`: base64url sin relleno de longitud exacta.
pub fn es_base64url_de(x: Option<&Valor>, n: usize) -> bool {
    x.and_then(Valor::como_texto).is_some_and(|s| {
        s.len() == n
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    })
}

/// El texto de `x`, o "" (las claves de mapas que el `.mjs` arma con plantillas).
pub fn texto_o_vacio(x: Option<&Valor>) -> &str {
    x.and_then(Valor::como_texto).unwrap_or("")
}

/// Mapa con el orden de inserción de un `Map` de JS: la audiencia, las sesiones y las preguntas
/// se recorren en ese orden, como en el `.mjs`. Las tallas de prueba son pequeñas: lineal basta.
pub struct MapaEnOrden<V>(Vec<(String, V)>);

impl<V> MapaEnOrden<V> {
    pub fn nuevo() -> MapaEnOrden<V> {
        MapaEnOrden(Vec::new())
    }

    pub fn obtener(&self, clave: &str) -> Option<&V> {
        self.0.iter().find(|(c, _)| c == clave).map(|(_, v)| v)
    }

    pub fn obtener_mut(&mut self, clave: &str) -> Option<&mut V> {
        self.0.iter_mut().find(|(c, _)| c == clave).map(|(_, v)| v)
    }

    /// Pone `valor`; si la clave ya estaba, en su sitio (como `Map.set`).
    pub fn poner(&mut self, clave: String, valor: V) {
        match self.obtener_mut(&clave) {
            Some(v) => *v = valor,
            None => self.0.push((clave, valor)),
        }
    }

    pub fn quitar(&mut self, clave: &str) -> Option<V> {
        let i = self.0.iter().position(|(c, _)| c == clave)?;
        Some(self.0.remove(i).1)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &V)> {
        self.0.iter().map(|(c, v)| (c.as_str(), v))
    }

    pub fn valores(&self) -> impl Iterator<Item = &V> {
        self.0.iter().map(|(_, v)| v)
    }

    /// Las claves de ahora (para recorrer mientras se quita).
    pub fn claves(&self) -> Vec<String> {
        self.0.iter().map(|(c, _)| c.clone()).collect()
    }
}
