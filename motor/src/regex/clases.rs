//! Clases de caracteres: conjuntos como rangos ordenados, con pliegue `i` y negación.
//!
//! Por qué rangos ordenados y no un `Vec<char>` ni un mapa de bits: `\W`, `[^a]` o `\S`
//! abarcan casi todo Unicode; un rango por intervalo ocupa decenas de bytes y se consulta
//! por búsqueda binaria. Para ASCII (el 99 % del texto de los hooks) hay además un mapa
//! de 128 bits resuelto al compilar, de modo que el caso común es una sola operación.
//!
//! Puerta pública: [`Clase`] y los conjuntos predefinidos [`DIGITOS`], [`PALABRA`],
//! [`ESPACIO`], [`complemento`].

use super::plegado::{canonicalizar, equivalentes};

/// Un intervalo cerrado de puntos de código.
pub type Rango = (u32, u32);

/// Último punto de código Unicode.
const MAXIMO: u32 = 0x10FFFF;

/// `\d`: solo ASCII, también con `i`.
pub const DIGITOS: &[Rango] = &[(0x30, 0x39)];

/// `\w`: solo ASCII `[A-Za-z0-9_]`, también con `i` (sin `u`, JavaScript no añade `ſ` ni `K`).
pub const PALABRA: &[Rango] = &[(0x30, 0x39), (0x41, 0x5A), (0x5F, 0x5F), (0x61, 0x7A)];

/// `\s`: WhiteSpace + LineTerminator de ECMAScript (tabulador, LF, VT, FF, CR, espacio,
/// NBSP, U+1680, U+2000 a U+200A, U+2028/2029, U+202F, U+205F, U+3000 y U+FEFF).
pub const ESPACIO: &[Rango] = &[
    (0x09, 0x0D),
    (0x20, 0x20),
    (0xA0, 0xA0),
    (0x1680, 0x1680),
    (0x2000, 0x200A),
    (0x2028, 0x2029),
    (0x202F, 0x202F),
    (0x205F, 0x205F),
    (0x3000, 0x3000),
    (0xFEFF, 0xFEFF),
];

/// Terminadores de línea de ECMAScript: LF, CR, U+2028 y U+2029.
/// Los comparten `.`, `^` y `$` (con `m`); un solo sitio evita que diverjan.
pub fn es_terminador_de_linea(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// ¿Está `cp` en alguno de los rangos ordenados y disjuntos? Único recorrido de las tablas de
/// clases: el conjunto compilado y los predicados sueltos buscan igual.
fn en_rangos(rangos: &[Rango], cp: u32) -> bool {
    rangos
        .binary_search_by(|&(a, b)| {
            if cp < a {
                std::cmp::Ordering::Greater
            } else if cp > b {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

/// `\w` de JavaScript sin `u` (base también de `\b`), derivado de [`PALABRA`]: la tabla es la
/// única fuente, así el predicado de `\b` y la clase `\w` no pueden diverger.
pub fn es_caracter_de_palabra(c: char) -> bool {
    en_rangos(PALABRA, c as u32)
}

/// `\s` de JavaScript, derivado de [`ESPACIO`]. Es el dueño de la decisión que `trim` y el colapso
/// de espacios toman de `compat_js::es_espacio_js`, que le delega.
pub fn es_espacio(c: char) -> bool {
    en_rangos(ESPACIO, c as u32)
}

/// Complemento de un conjunto de rangos ordenados y fusionados, sobre todo Unicode.
pub fn complemento(rangos: &[Rango]) -> Vec<Rango> {
    let mut salida = Vec::with_capacity(rangos.len() + 1);
    let mut siguiente = 0u32;
    for &(a, b) in rangos {
        if a > siguiente {
            salida.push((siguiente, a - 1));
        }
        siguiente = b + 1;
    }
    if siguiente <= MAXIMO {
        salida.push((siguiente, MAXIMO));
    }
    salida
}

/// Ordena y fusiona intervalos solapados o contiguos.
fn normalizar(mut rangos: Vec<Rango>) -> Vec<Rango> {
    rangos.sort_unstable();
    let mut salida: Vec<Rango> = Vec::with_capacity(rangos.len());
    for (a, b) in rangos {
        match salida.last_mut() {
            Some(ultimo) if a <= ultimo.1.saturating_add(1) => ultimo.1 = ultimo.1.max(b),
            _ => salida.push((a, b)),
        }
    }
    salida
}

/// Conjunto de caracteres ya compilado.
#[derive(Debug, Clone)]
pub struct Clase {
    rangos: Vec<Rango>,
    negada: bool,
    ignorar_mayusculas: bool,
    /// Resultado final (negación y pliegue incluidos) para los 128 primeros puntos.
    ascii: u128,
}

impl Clase {
    /// Crea la clase y resuelve su mapa ASCII.
    ///
    /// `ignorar_mayusculas` aplica la regla de JavaScript: `ch` casa si EXISTE un miembro
    /// `a` del conjunto con `Canonicalize(a) == Canonicalize(ch)`; la negación se aplica
    /// DESPUÉS (por eso `[^a]` con `i` rechaza `A`).
    pub fn nueva(rangos: Vec<Rango>, negada: bool, ignorar_mayusculas: bool) -> Clase {
        let mut clase = Clase {
            rangos: normalizar(rangos),
            negada,
            ignorar_mayusculas,
            ascii: 0,
        };
        for cp in 0..128u32 {
            if let Some(c) = char::from_u32(cp) {
                if clase.coincide_lento(c) {
                    clase.ascii |= 1u128 << cp;
                }
            }
        }
        clase
    }

    /// Clase de un solo conjunto predefinido (`\d`, `\W`...), sin negar.
    pub fn desde_rangos(rangos: &[Rango], ignorar_mayusculas: bool) -> Clase {
        Clase::nueva(rangos.to_vec(), false, ignorar_mayusculas)
    }

    /// Mapa de bits de los 128 primeros caracteres (bit `n` = el carácter `n` casa).
    pub fn mapa_ascii(&self) -> u128 {
        self.ascii
    }

    /// ¿Puede casar algún carácter no ASCII? Conservador: sirve al filtro de primer carácter.
    pub fn admite_no_ascii(&self) -> bool {
        // Con `i`, un no ASCII nunca se iguala a un ASCII (regla de Canonicalize), así que
        // basta mirar si el conjunto tiene algún miembro fuera de ASCII (o es negado).
        self.negada || self.rangos.iter().any(|&(_, b)| b >= 0x80)
    }

    fn contiene(&self, cp: u32) -> bool {
        en_rangos(&self.rangos, cp)
    }

    fn coincide_lento(&self, c: char) -> bool {
        let hay = if self.ignorar_mayusculas {
            equivalentes(c).into_iter().any(|e| self.contiene(e as u32))
        } else {
            self.contiene(c as u32)
        };
        hay != self.negada
    }

    /// ¿El carácter pertenece a la clase?
    pub fn coincide(&self, c: char) -> bool {
        let cp = c as u32;
        if cp < 128 {
            return (self.ascii >> cp) & 1 == 1;
        }
        self.coincide_lento(c)
    }
}

/// Mapa ASCII de un literal con pliegue `i` (los ASCII solo se igualan entre ASCII).
pub fn mapa_ascii_de_literal(c: char, ignorar_mayusculas: bool) -> u128 {
    let mut mapa = 0u128;
    for cp in 0..128u32 {
        if let Some(x) = char::from_u32(cp) {
            let igual = if ignorar_mayusculas {
                canonicalizar(x) == canonicalizar(c)
            } else {
                x == c
            };
            if igual {
                mapa |= 1u128 << cp;
            }
        }
    }
    mapa
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn los_predicados_salen_de_las_tablas() {
        for cp in 0..=MAXIMO {
            let Some(c) = char::from_u32(cp) else {
                continue;
            };
            assert_eq!(
                es_caracter_de_palabra(c),
                c.is_ascii_alphanumeric() || c == '_'
            );
            // La regla original de `trim`: espacio de Rust salvo NEL, más la marca de orden de bytes.
            assert_eq!(
                es_espacio(c),
                (c.is_whitespace() && c != '\u{85}') || c == '\u{FEFF}'
            );
        }
    }

    #[test]
    fn complemento_de_digitos() {
        let c = complemento(DIGITOS);
        assert_eq!(c, vec![(0, 0x2F), (0x3A, MAXIMO)]);
        assert_eq!(complemento(&c), DIGITOS.to_vec());
    }

    #[test]
    fn normaliza_solapes() {
        let c = Clase::nueva(vec![(5, 9), (1, 3), (4, 4), (8, 20)], false, false);
        assert_eq!(c.rangos, vec![(1, 20)]);
    }

    #[test]
    fn negacion_se_aplica_tras_el_pliegue() {
        let c = Clase::nueva(vec![(b'a' as u32, b'a' as u32)], true, true);
        assert!(!c.coincide('A'));
        assert!(!c.coincide('a'));
        assert!(c.coincide('b'));
    }

    #[test]
    fn eses_largas_no_casan_con_s() {
        let c = Clase::nueva(vec![(b's' as u32, b's' as u32)], false, true);
        assert!(c.coincide('S'));
        assert!(!c.coincide('ſ'));
    }

    #[test]
    fn no_ascii_con_pliegue() {
        let c = Clase::nueva(vec![('é' as u32, 'é' as u32)], false, true);
        assert!(c.coincide('É'));
        assert!(!c.coincide('e'));
    }
}
