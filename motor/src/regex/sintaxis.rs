//! Análisis del patrón: texto -> árbol, con la gramática laxa de JavaScript sin `u`.
//!
//! Por qué se acepta tanta laxitud: el Anexo B de ECMAScript (modo web, el de Node) deja
//! pasar `{` y `]` sueltos, escapes de identidad de cualquier letra (`\a` = `a`), `\x`
//! o `\u` truncados como la letra literal y rangos como `[\d-x]` con el guion literal.
//! Los patrones de Engram están escritos contra ESE comportamiento, así que se
//! reproduce igual. Lo que no se implementa (retro-referencias, `\p{}`, grupos con
//! nombre, octales heredados...) falla al compilar con [`ErrorRegex::NoSoportado`]: jamás
//! se interpreta "casi igual", porque un resultado silenciosamente distinto del de Node
//! es el peor fallo posible.
//!
//! Las posiciones de error cuentan caracteres del patrón desde 0.
//!
//! Puerta pública (interna al módulo `regex`): [`Banderas`], [`leer_banderas`],
//! [`analizar`], [`Analisis`].

use super::arbol::{rango_grupos, Nodo};
use super::clases::{complemento, Clase, Rango, DIGITOS, ESPACIO, PALABRA};
use crate::error::ErrorRegex;

/// Anidamiento máximo de grupos. El análisis y el compilador recorren el árbol de forma
/// recursiva; el tope protege la pila ante un patrón hostil (los reales no pasan de 6).
const PROFUNDIDAD_MAXIMA: usize = 128;

/// Mayor contador aceptado en `{n,m}`. Cada repetición se expande en el programa, así que
/// un `a{4000000000}` agotaría la memoria; los patrones reales no pasan de 8.
const REPETICION_MAXIMA: u64 = 100_000;

/// Banderas admitidas: `i`, `g` y `m`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Banderas {
    /// `i`: comparar sin distinguir mayúsculas (pliegue de JavaScript sin `u`).
    pub ignorar_mayusculas: bool,
    /// `g`: solo afecta a `reemplazar` (el objeto no guarda `lastIndex`).
    pub global: bool,
    /// `m`: `^` y `$` también junto a terminadores de línea.
    pub multilinea: bool,
}

/// Interpreta la cadena de banderas.
///
/// Una repetida o desconocida es error de sintaxis (también en Node); `s u y d v` son
/// válidas en JavaScript pero no se implementan.
pub fn leer_banderas(texto: &str) -> Result<Banderas, ErrorRegex> {
    let mut b = Banderas::default();
    let mut vistas = String::new();
    for (i, c) in texto.chars().enumerate() {
        if vistas.contains(c) {
            return Err(ErrorRegex::Sintaxis {
                posicion: i,
                detalle: format!("bandera repetida {c:?}"),
            });
        }
        vistas.push(c);
        match c {
            'i' => b.ignorar_mayusculas = true,
            'g' => b.global = true,
            'm' => b.multilinea = true,
            's' | 'u' | 'y' | 'd' | 'v' => {
                return Err(ErrorRegex::NoSoportado {
                    posicion: i,
                    detalle: format!("la bandera {c:?} no está implementada"),
                })
            }
            _ => {
                return Err(ErrorRegex::Sintaxis {
                    posicion: i,
                    detalle: format!("bandera desconocida {c:?}"),
                })
            }
        }
    }
    Ok(b)
}

/// Resultado del análisis: el árbol y el número de grupos de captura.
#[derive(Debug)]
pub struct Analisis {
    /// Raíz del árbol.
    pub nodo: Nodo,
    /// Cantidad de grupos de captura (sin contar el 0, la coincidencia entera).
    pub num_grupos: usize,
}

/// Convierte un patrón en árbol.
pub fn analizar(patron: &str, banderas: Banderas) -> Result<Analisis, ErrorRegex> {
    let mut p = Parser {
        c: patron.chars().collect(),
        pos: 0,
        grupos: 0,
        profundidad: 0,
        i: banderas.ignorar_mayusculas,
    };
    let nodo = p.disyuncion()?;
    if p.pos < p.c.len() {
        // Solo puede quedar un `)` sin pareja: `disyuncion` consume todo lo demás.
        return Err(p.sintaxis("paréntesis de cierre sin pareja"));
    }
    Ok(Analisis {
        nodo,
        num_grupos: p.grupos,
    })
}

struct Parser {
    c: Vec<char>,
    pos: usize,
    grupos: usize,
    profundidad: usize,
    i: bool,
}

/// Lo que produce un escape: un carácter, un conjunto o una aserción de límite.
enum Escapado {
    Caracter(char),
    Conjunto(Vec<Rango>),
    Limite(bool),
}

/// ¿Admite cuantificador lo que se acaba de leer?
enum Cuantificable {
    Si,
    /// Aserción (`^ $ \b \B (?<=`): `^*` es error de sintaxis en JavaScript.
    No,
    /// `(?=...)`: JavaScript (Anexo B) lo admite; este motor no.
    Anticipacion,
}

impl Parser {
    fn sintaxis(&self, detalle: &str) -> ErrorRegex {
        ErrorRegex::Sintaxis {
            posicion: self.pos,
            detalle: detalle.to_string(),
        }
    }

    fn no_soportado(&self, posicion: usize, detalle: &str) -> ErrorRegex {
        ErrorRegex::NoSoportado {
            posicion,
            detalle: detalle.to_string(),
        }
    }

    fn actual(&self) -> Option<char> {
        self.c.get(self.pos).copied()
    }

    fn en(&self, desplazamiento: usize) -> Option<char> {
        self.c.get(self.pos + desplazamiento).copied()
    }

    fn mira(&self, c: char) -> bool {
        self.actual() == Some(c)
    }

    fn disyuncion(&mut self) -> Result<Nodo, ErrorRegex> {
        self.profundidad += 1;
        if self.profundidad > PROFUNDIDAD_MAXIMA {
            return Err(self.no_soportado(self.pos, "anidamiento de grupos demasiado profundo"));
        }
        let primera = self.alternativa()?;
        let resultado = if self.mira('|') {
            let mut ramas = vec![primera];
            while self.mira('|') {
                self.pos += 1;
                ramas.push(self.alternativa()?);
            }
            Nodo::Alternativa(ramas)
        } else {
            primera
        };
        self.profundidad -= 1;
        Ok(resultado)
    }

    fn alternativa(&mut self) -> Result<Nodo, ErrorRegex> {
        let mut items = Vec::new();
        while let Some(c) = self.actual() {
            if c == '|' || c == ')' {
                break;
            }
            items.push(self.termino()?);
        }
        Ok(match items.len() {
            0 => Nodo::Vacio,
            1 => items.remove(0),
            _ => Nodo::Secuencia(items),
        })
    }

    /// Un átomo con su cuantificador opcional.
    fn termino(&mut self) -> Result<Nodo, ErrorRegex> {
        let inicio = self.pos;
        let (atomo, cuantificable) = self.atomo()?;
        let Some((min, max, codicioso)) = self.cuantificador()? else {
            return Ok(atomo);
        };
        match cuantificable {
            Cuantificable::Si => Ok(Nodo::Repeticion {
                nodo: Box::new(atomo),
                min,
                max,
                codicioso,
            }),
            Cuantificable::No => Err(ErrorRegex::Sintaxis {
                posicion: inicio,
                detalle: "nada que repetir (cuantificador sobre una aserción)".to_string(),
            }),
            Cuantificable::Anticipacion => Err(self.no_soportado(
                inicio,
                "cuantificador sobre una anticipación (válido en JavaScript, no implementado)",
            )),
        }
    }

    /// `{n}`, `{n,}` o `{n,m}` bien formado en la posición actual: devuelve
    /// (mínimo, máximo, caracteres que ocupa). `None` si no lo es (entonces `{` es literal).
    fn llaves(&self) -> Result<Option<(u32, Option<u32>, usize)>, ErrorRegex> {
        if !self.mira('{') {
            return Ok(None);
        }
        let mut k = 1;
        let numero = |desde: usize, parser: &Parser| -> (Option<u64>, usize) {
            let mut n: Option<u64> = None;
            let mut j = desde;
            while let Some(d) = parser.en(j).and_then(|c| c.to_digit(10)) {
                n = Some(n.unwrap_or(0).saturating_mul(10).saturating_add(d as u64));
                j += 1;
            }
            (n, j)
        };
        let (min, j) = numero(k, self);
        let Some(min) = min else { return Ok(None) };
        k = j;
        let mut max = Some(min);
        if self.en(k) == Some(',') {
            let (m, j) = numero(k + 1, self);
            max = m;
            k = j;
        }
        if self.en(k) != Some('}') {
            return Ok(None);
        }
        if min > REPETICION_MAXIMA || max.is_some_and(|m| m > REPETICION_MAXIMA) {
            return Err(self.no_soportado(self.pos, "contador de repetición demasiado grande"));
        }
        if max.is_some_and(|m| m < min) {
            return Err(self.sintaxis("números fuera de orden en el cuantificador {n,m}"));
        }
        Ok(Some((min as u32, max.map(|m| m as u32), k + 1)))
    }

    fn cuantificador(&mut self) -> Result<Option<(u32, Option<u32>, bool)>, ErrorRegex> {
        let (min, max) = match self.actual() {
            Some('*') => {
                self.pos += 1;
                (0, None)
            }
            Some('+') => {
                self.pos += 1;
                (1, None)
            }
            Some('?') => {
                self.pos += 1;
                (0, Some(1))
            }
            Some('{') => match self.llaves()? {
                Some((mn, mx, largo)) => {
                    self.pos += largo;
                    (mn, mx)
                }
                None => return Ok(None),
            },
            _ => return Ok(None),
        };
        let codicioso = if self.mira('?') {
            self.pos += 1;
            false
        } else {
            true
        };
        Ok(Some((min, max, codicioso)))
    }

    fn atomo(&mut self) -> Result<(Nodo, Cuantificable), ErrorRegex> {
        let Some(c) = self.actual() else {
            return Err(self.sintaxis("fin de patrón inesperado"));
        };
        match c {
            '^' => {
                self.pos += 1;
                Ok((Nodo::Inicio, Cuantificable::No))
            }
            '$' => {
                self.pos += 1;
                Ok((Nodo::Fin, Cuantificable::No))
            }
            '.' => {
                self.pos += 1;
                Ok((Nodo::Cualquiera, Cuantificable::Si))
            }
            '(' => self.grupo(),
            '[' => {
                self.pos += 1;
                Ok((self.clase()?, Cuantificable::Si))
            }
            '\\' => {
                let inicio = self.pos;
                self.pos += 1;
                Ok(match self.escape(false, inicio)? {
                    Escapado::Caracter(x) => (Nodo::Caracter(x), Cuantificable::Si),
                    Escapado::Conjunto(r) => (
                        Nodo::Clase(Clase::nueva(r, false, self.i)),
                        Cuantificable::Si,
                    ),
                    Escapado::Limite(b) => (Nodo::Limite(b), Cuantificable::No),
                })
            }
            '*' | '+' | '?' => Err(self.sintaxis("nada que repetir")),
            '{' => {
                if self.llaves()?.is_some() {
                    Err(self.sintaxis("nada que repetir"))
                } else {
                    // Anexo B: una `{` que no forma cuantificador es un literal.
                    self.pos += 1;
                    Ok((Nodo::Caracter('{'), Cuantificable::Si))
                }
            }
            _ => {
                self.pos += 1;
                Ok((Nodo::Caracter(c), Cuantificable::Si))
            }
        }
    }

    fn grupo(&mut self) -> Result<(Nodo, Cuantificable), ErrorRegex> {
        let apertura = self.pos;
        self.pos += 1; // `(`
        let mut tipo = Tipo::Captura;
        if self.mira('?') {
            match self.en(1) {
                Some(':') => {
                    self.pos += 2;
                    tipo = Tipo::SinCaptura;
                }
                Some('=') => {
                    self.pos += 2;
                    tipo = Tipo::Anticipacion(true);
                }
                Some('!') => {
                    self.pos += 2;
                    tipo = Tipo::Anticipacion(false);
                }
                Some('<') => match self.en(2) {
                    Some('=') => {
                        self.pos += 3;
                        tipo = Tipo::Retroceso(true);
                    }
                    Some('!') => {
                        self.pos += 3;
                        tipo = Tipo::Retroceso(false);
                    }
                    _ => {
                        return Err(self.no_soportado(
                            apertura,
                            "los grupos con nombre (?<nombre>...) no están implementados",
                        ))
                    }
                },
                _ => return Err(self.sintaxis("grupo con ? desconocido")),
            }
        }
        let indice = if matches!(tipo, Tipo::Captura) {
            self.grupos += 1;
            self.grupos
        } else {
            0
        };
        let interior = self.disyuncion()?;
        if !self.mira(')') {
            return Err(self.sintaxis("falta el paréntesis de cierre"));
        }
        self.pos += 1;
        Ok(match tipo {
            Tipo::Captura => (
                Nodo::Captura {
                    indice,
                    nodo: Box::new(interior),
                },
                Cuantificable::Si,
            ),
            Tipo::SinCaptura => (interior, Cuantificable::Si),
            Tipo::Anticipacion(positiva) => (
                Nodo::Anticipacion {
                    nodo: Box::new(interior),
                    positiva,
                },
                Cuantificable::Anticipacion,
            ),
            Tipo::Retroceso(positiva) => {
                if rango_grupos(&interior).is_some() {
                    // Dentro de un retroceso JavaScript casa de derecha a izquierda, y
                    // qué captura "gana" depende de esa dirección. Sin capturas dentro
                    // basta con saber SI casa, que no depende de la dirección.
                    return Err(self.no_soportado(
                        apertura,
                        "grupos de captura dentro de un retroceso (?<=...) / (?<!...)",
                    ));
                }
                (
                    Nodo::Retroceso {
                        nodo: Box::new(interior),
                        positiva,
                    },
                    Cuantificable::No,
                )
            }
        })
    }

    /// Lee `n` dígitos hexadecimales sin consumir; `None` si no los hay.
    fn hexadecimal(&self, n: usize) -> Option<u32> {
        let mut v = 0u32;
        for k in 0..n {
            v = v * 16 + self.en(k)?.to_digit(16)?;
        }
        Some(v)
    }

    /// Escape tras la barra invertida (`self.pos` apunta al carácter siguiente a `\`).
    /// `inicio` es la posición de la barra, para los mensajes.
    fn escape(&mut self, en_clase: bool, inicio: usize) -> Result<Escapado, ErrorRegex> {
        let Some(c) = self.actual() else {
            return Err(ErrorRegex::Sintaxis {
                posicion: inicio,
                detalle: "\\ al final del patrón".to_string(),
            });
        };
        self.pos += 1;
        let conjunto = |r: &[Rango], negado: bool| {
            Escapado::Conjunto(if negado { complemento(r) } else { r.to_vec() })
        };
        Ok(match c {
            'd' => conjunto(DIGITOS, false),
            'D' => conjunto(DIGITOS, true),
            'w' => conjunto(PALABRA, false),
            'W' => conjunto(PALABRA, true),
            's' => conjunto(ESPACIO, false),
            'S' => conjunto(ESPACIO, true),
            'b' if en_clase => Escapado::Caracter('\u{8}'),
            'b' => Escapado::Limite(true),
            'B' if !en_clase => Escapado::Limite(false),
            'n' => Escapado::Caracter('\n'),
            'r' => Escapado::Caracter('\r'),
            't' => Escapado::Caracter('\t'),
            'f' => Escapado::Caracter('\u{c}'),
            'v' => Escapado::Caracter('\u{b}'),
            '0' => {
                if self.actual().is_some_and(|d| d.is_ascii_digit()) {
                    return Err(
                        self.no_soportado(inicio, "escape octal heredado (\\0 seguido de dígito)")
                    );
                }
                Escapado::Caracter('\0')
            }
            '1'..='9' => {
                return Err(self.no_soportado(
                    inicio,
                    "retro-referencia o escape octal heredado (\\1 a \\9)",
                ))
            }
            'x' => match self.hexadecimal(2) {
                Some(v) => {
                    self.pos += 2;
                    Escapado::Caracter(char::from_u32(v).unwrap_or('\u{fffd}'))
                }
                // Anexo B: `\x` sin dos hexadecimales es una `x` literal.
                None => Escapado::Caracter('x'),
            },
            'u' => match self.hexadecimal(4) {
                Some(v) => {
                    if (0xD800..=0xDFFF).contains(&v) {
                        return Err(self.no_soportado(
                            inicio,
                            "sustituto UTF-16 suelto (el motor trabaja con caracteres completos)",
                        ));
                    }
                    self.pos += 4;
                    Escapado::Caracter(char::from_u32(v).unwrap_or('\u{fffd}'))
                }
                None => Escapado::Caracter('u'),
            },
            'c' => match self.actual() {
                Some(l) if l.is_ascii_alphabetic() => {
                    self.pos += 1;
                    Escapado::Caracter(char::from_u32(l as u32 % 32).unwrap_or('\0'))
                }
                Some(l) if en_clase && (l.is_ascii_digit() || l == '_') => {
                    self.pos += 1;
                    Escapado::Caracter(char::from_u32(l as u32 % 32).unwrap_or('\0'))
                }
                // Anexo B: `\c` sin letra es una barra literal; la `c` se lee después.
                _ => {
                    self.pos -= 1;
                    Escapado::Caracter('\\')
                }
            },
            'k' => {
                return Err(self.no_soportado(
                    inicio,
                    "referencia con nombre \\k<...> (los grupos con nombre no están implementados)",
                ))
            }
            'p' | 'P' => {
                return Err(
                    self.no_soportado(inicio, "propiedades Unicode \\p{...} (no implementadas)")
                )
            }
            // Escape de identidad: cualquier otro carácter se representa a sí mismo.
            otro => Escapado::Caracter(otro),
        })
    }

    /// Un elemento de clase: carácter suelto o conjunto (`\d`...).
    fn atomo_de_clase(&mut self) -> Result<Escapado, ErrorRegex> {
        let Some(c) = self.actual() else {
            return Err(self.sintaxis("clase de caracteres sin cerrar"));
        };
        if c == '\\' {
            let inicio = self.pos;
            self.pos += 1;
            return self.escape(true, inicio);
        }
        self.pos += 1;
        Ok(Escapado::Caracter(c))
    }

    /// Clase `[...]`; `self.pos` apunta tras el `[`.
    fn clase(&mut self) -> Result<Nodo, ErrorRegex> {
        let negada = if self.mira('^') {
            self.pos += 1;
            true
        } else {
            false
        };
        let mut rangos: Vec<Rango> = Vec::new();
        let anadir = |rangos: &mut Vec<Rango>, e: Escapado| {
            match e {
                Escapado::Caracter(c) => rangos.push((c as u32, c as u32)),
                Escapado::Conjunto(r) => rangos.extend(r),
                // `\b` en clase es retroceso (U+0008) y ya llega como carácter.
                Escapado::Limite(_) => {}
            }
        };
        loop {
            match self.actual() {
                None => return Err(self.sintaxis("clase de caracteres sin cerrar")),
                Some(']') => {
                    self.pos += 1;
                    break;
                }
                Some(_) => {}
            }
            let a = self.atomo_de_clase()?;
            if self.mira('-') && self.en(1).is_some_and(|c| c != ']') {
                let inicio_rango = self.pos;
                self.pos += 1;
                let b = self.atomo_de_clase()?;
                match (a, b) {
                    (Escapado::Caracter(x), Escapado::Caracter(y)) => {
                        if x > y {
                            return Err(ErrorRegex::Sintaxis {
                                posicion: inicio_rango,
                                detalle: "rango fuera de orden en la clase".to_string(),
                            });
                        }
                        rangos.push((x as u32, y as u32));
                    }
                    // Anexo B: si un extremo es un conjunto (`[\d-x]`), el guion es literal.
                    (a, b) => {
                        anadir(&mut rangos, a);
                        rangos.push(('-' as u32, '-' as u32));
                        anadir(&mut rangos, b);
                    }
                }
            } else {
                anadir(&mut rangos, a);
            }
        }
        Ok(Nodo::Clase(Clase::nueva(rangos, negada, self.i)))
    }
}

enum Tipo {
    Captura,
    SinCaptura,
    Anticipacion(bool),
    Retroceso(bool),
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn ok(p: &str) -> Analisis {
        analizar(p, Banderas::default()).unwrap()
    }

    fn err(p: &str) -> ErrorRegex {
        analizar(p, Banderas::default()).unwrap_err()
    }

    #[test]
    fn cuenta_grupos_en_orden() {
        assert_eq!(ok("(a)(?:b)((c))").num_grupos, 3);
    }

    #[test]
    fn llave_suelta_es_literal() {
        assert!(analizar("a{", Banderas::default()).is_ok());
        assert!(analizar("{x}", Banderas::default()).is_ok());
        assert!(analizar("a{,3}", Banderas::default()).is_ok());
        assert!(analizar("a{2}", Banderas::default()).is_ok());
        assert!(matches!(err("{2}"), ErrorRegex::Sintaxis { .. }));
    }

    #[test]
    fn corchete_de_cierre_suelto_es_literal() {
        assert!(analizar("a]b}", Banderas::default()).is_ok());
    }

    #[test]
    fn errores_de_sintaxis() {
        for p in [
            "(", ")", "[a", "*a", "a**", "^*", "\\", "(?x)", "a{3,2}", "[b-a]",
        ] {
            assert!(matches!(err(p), ErrorRegex::Sintaxis { .. }), "{p}");
        }
    }

    #[test]
    fn no_soportado() {
        for p in [
            "(a)\\1",
            "\\p{L}",
            "(?<n>a)",
            "(?=a)*",
            "(?<=(a))b",
            "\\k<n>",
            "\\u{41}\\ud800",
            "\\01",
        ] {
            assert!(matches!(err(p), ErrorRegex::NoSoportado { .. }), "{p}");
        }
    }

    #[test]
    fn banderas() {
        assert!(leer_banderas("gim").is_ok());
        assert!(matches!(
            leer_banderas("gg"),
            Err(ErrorRegex::Sintaxis { .. })
        ));
        assert!(matches!(
            leer_banderas("x"),
            Err(ErrorRegex::Sintaxis { .. })
        ));
        for b in ["s", "u", "y", "d", "v"] {
            assert!(matches!(
                leer_banderas(b),
                Err(ErrorRegex::NoSoportado { .. })
            ));
        }
    }
}
