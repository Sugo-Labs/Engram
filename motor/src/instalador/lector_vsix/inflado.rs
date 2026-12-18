//! Descompresión «deflate» (RFC 1951) propia y acotada: el método con el que los empaquetadores de
//! VSIX guardan casi todas las entradas del zip.
//!
//! Sigue la forma del decodificador de referencia `puff` de zlib (Huffman canónico decodificado bit a
//! bit, sin tablas rápidas): es corto, fácil de auditar y sobra para un `package.json`. La entrada es
//! HOSTIL (un fichero que pasa el usuario), así que:
//! - ningún índice sin comprobar (lo impone el `deny` de `clippy::indexing_slicing` del módulo);
//! - la salida tiene tope ([`inflar`] falla en cuanto lo pasaría, antes de reservar más);
//! - todo bucle avanza la lectura de la entrada o la escritura de la salida, y ambas están acotadas,
//!   de modo que una entrada maliciosa termina siempre en error, nunca en un bucle sin fin;
//! - códigos de Huffman sobresuscritos o incompletos (salvo el caso de un solo código que admite el
//!   formato), distancias que apuntan antes del inicio y longitudes fuera de tabla son error.
//!
//! Puerta pública: [`inflar`], [`ErrorInflado`].

use std::fmt;

/// Por qué no se pudo descomprimir.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorInflado {
    /// La entrada se acaba antes del último bloque.
    Truncado,
    /// La salida pasaría del tope (el tamaño declarado de la entrada del zip).
    ExcedeTope,
    /// Estructura deflate inválida; lleva qué parte.
    Corrupto(&'static str),
}

impl fmt::Display for ErrorInflado {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncado => f.write_str("los datos comprimidos están cortados"),
            Self::ExcedeTope => f.write_str("descomprimido ocupa más de lo que declara"),
            Self::Corrupto(que) => write!(f, "datos comprimidos inválidos ({que})"),
        }
    }
}

impl std::error::Error for ErrorInflado {}

/// Longitud máxima de un código de Huffman en deflate.
const MAX_BITS: usize = 15;
/// Símbolos de literal/longitud que puede declarar un bloque dinámico.
const MAX_LITERALES: usize = 286;
/// Símbolos de distancia que puede declarar un bloque dinámico.
const MAX_DISTANCIAS: usize = 30;
/// Símbolos con su longitud en un bloque fijo (los 286 y 287 existen en la tabla pero son inválidos).
const LITERALES_FIJOS: usize = 288;

/// Base y bits extra de las longitudes 257..=285.
const BASE_LONGITUD: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const EXTRA_LONGITUD: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
/// Base y bits extra de las distancias 0..=29.
const BASE_DISTANCIA: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const EXTRA_DISTANCIA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
/// Orden en que llegan las longitudes del código de longitudes de un bloque dinámico.
const ORDEN_LONGITUDES: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// Lector de bits del flujo deflate (el bit menos significativo de cada byte va primero).
struct Bits<'a> {
    datos: &'a [u8],
    /// Posición en bits; nunca pasa de `datos.len() * 8` (leer más allá es [`ErrorInflado::Truncado`]).
    pos: usize,
}

impl Bits<'_> {
    fn bit(&mut self) -> Result<u32, ErrorInflado> {
        let byte = self.datos.get(self.pos / 8).ok_or(ErrorInflado::Truncado)?;
        let b = u32::from(byte >> (self.pos % 8)) & 1;
        self.pos += 1;
        Ok(b)
    }

    /// `n` bits (n ≤ 16) como número, el primero leído en el bit bajo.
    fn bits(&mut self, n: u8) -> Result<u32, ErrorInflado> {
        (0..n).try_fold(0u32, |v, i| Ok(v | (self.bit()? << i)))
    }

    /// Salta al siguiente límite de byte (los bloques almacenados empiezan alineados).
    fn alinear(&mut self) {
        self.pos = self.pos.div_ceil(8) * 8;
    }

    /// El siguiente byte entero (tras [`Bits::alinear`]).
    fn byte(&mut self) -> Result<u8, ErrorInflado> {
        let b = self
            .datos
            .get(self.pos / 8)
            .copied()
            .ok_or(ErrorInflado::Truncado)?;
        self.pos += 8;
        Ok(b)
    }
}

/// Código de Huffman canónico: cuántos códigos hay de cada longitud y los símbolos ordenados por
/// código.
struct Huffman {
    cuenta: [u16; MAX_BITS + 1],
    simbolos: Vec<u16>,
}

/// Cómo quedó un código al construirlo.
enum Completitud {
    /// Usa todo el espacio de códigos.
    Completo,
    /// Le sobra espacio: solo vale en los casos que admite el formato.
    Incompleto,
}

impl Huffman {
    /// Construye el código a partir de la longitud de cada símbolo (0 = sin código).
    ///
    /// # Errors
    /// [`ErrorInflado::Corrupto`] si el código está sobresuscrito (más códigos de los que caben).
    fn nuevo(longitudes: &[u8]) -> Result<(Huffman, Completitud), ErrorInflado> {
        let mut cuenta = [0u16; MAX_BITS + 1];
        for &l in longitudes {
            let c = cuenta
                .get_mut(usize::from(l))
                .ok_or(ErrorInflado::Corrupto("longitud de código"))?;
            *c += 1;
        }
        // Espacio de códigos que queda libre tras cada longitud; negativo = sobresuscrito.
        let mut libre: i32 = 1;
        for &c in cuenta.iter().skip(1) {
            libre = (libre << 1) - i32::from(c);
            if libre < 0 {
                return Err(ErrorInflado::Corrupto("código sobresuscrito"));
            }
        }
        // Primer hueco de cada longitud en la lista ordenada de símbolos.
        let mut desde = [0usize; MAX_BITS + 2];
        for l in 1..=MAX_BITS {
            let anterior = desde.get(l).copied().unwrap_or(0);
            let n = usize::from(cuenta.get(l).copied().unwrap_or(0));
            if let Some(d) = desde.get_mut(l + 1) {
                *d = anterior + n;
            }
        }
        let mut simbolos = vec![0u16; longitudes.len()];
        for (simbolo, &l) in (0u16..).zip(longitudes) {
            if l == 0 {
                continue;
            }
            let d = desde
                .get_mut(usize::from(l))
                .ok_or(ErrorInflado::Corrupto("longitud de código"))?;
            let hueco = simbolos
                .get_mut(*d)
                .ok_or(ErrorInflado::Corrupto("tabla de símbolos"))?;
            *hueco = simbolo;
            *d += 1;
        }
        // Sin ningún código (todas las longitudes a 0) cuenta como completo, igual que en `puff`: es
        // legal en un bloque que no usa distancias, y leer de él falla al decodificar.
        let sin_codigos = usize::from(cuenta.first().copied().unwrap_or(0)) == longitudes.len();
        let completitud = if libre == 0 || sin_codigos {
            Completitud::Completo
        } else {
            Completitud::Incompleto
        };
        Ok((Huffman { cuenta, simbolos }, completitud))
    }

    /// Lee un símbolo del flujo.
    ///
    /// # Errors
    /// [`ErrorInflado::Truncado`] si se acaba la entrada; [`ErrorInflado::Corrupto`] si los bits no
    /// forman ningún código (posible solo con un código incompleto).
    fn simbolo(&self, bits: &mut Bits<'_>) -> Result<u16, ErrorInflado> {
        // Código leído, primer código de la longitud en curso e índice de su primer símbolo.
        let (mut codigo, mut primero, mut indice): (i32, i32, i32) = (0, 0, 0);
        for &n in self.cuenta.iter().skip(1) {
            codigo |= i32::try_from(bits.bit()?).unwrap_or(0);
            let n = i32::from(n);
            if codigo - n < primero {
                let i = usize::try_from(indice + (codigo - primero))
                    .map_err(|_| ErrorInflado::Corrupto("código"))?;
                return self
                    .simbolos
                    .get(i)
                    .copied()
                    .ok_or(ErrorInflado::Corrupto("código"));
            }
            indice += n;
            primero = (primero + n) << 1;
            codigo <<= 1;
        }
        Err(ErrorInflado::Corrupto("código inexistente"))
    }
}

/// Salida con tope: dueña de la regla «nunca se escribe más de lo declarado».
struct Salida {
    datos: Vec<u8>,
    tope: usize,
}

impl Salida {
    fn poner(&mut self, b: u8) -> Result<(), ErrorInflado> {
        if self.datos.len() >= self.tope {
            return Err(ErrorInflado::ExcedeTope);
        }
        self.datos.push(b);
        Ok(())
    }

    /// Copia `longitud` bytes desde `distancia` atrás (pueden solaparse con lo que se escribe).
    fn repetir(&mut self, distancia: usize, longitud: usize) -> Result<(), ErrorInflado> {
        if distancia == 0 || distancia > self.datos.len() {
            return Err(ErrorInflado::Corrupto("distancia antes del inicio"));
        }
        for _ in 0..longitud {
            let i = self.datos.len() - distancia;
            let b = self
                .datos
                .get(i)
                .copied()
                .ok_or(ErrorInflado::Corrupto("distancia"))?;
            self.poner(b)?;
        }
        Ok(())
    }
}

/// Descomprime `entrada` (flujo deflate crudo, sin cabecera zlib). La salida no puede pasar de
/// `tope` bytes, que se reservan de una vez.
///
/// # Errors
/// [`ErrorInflado`] si el flujo está cortado, es inválido o su salida pasaría de `tope`; también
/// [`ErrorInflado::ExcedeTope`] si no hay memoria para reservar `tope`.
pub fn inflar(entrada: &[u8], tope: usize) -> Result<Vec<u8>, ErrorInflado> {
    let mut datos = Vec::new();
    datos
        .try_reserve_exact(tope)
        .map_err(|_| ErrorInflado::ExcedeTope)?;
    let mut salida = Salida { datos, tope };
    let mut bits = Bits {
        datos: entrada,
        pos: 0,
    };
    // Cada vuelta consume al menos los 3 bits de la cabecera del bloque: la entrada acota el bucle.
    loop {
        let ultimo = bits.bit()? == 1;
        match bits.bits(2)? {
            0 => almacenado(&mut bits, &mut salida)?,
            1 => {
                let (literales, distancias) = codigos_fijos()?;
                comprimido(&mut bits, &mut salida, &literales, &distancias)?;
            }
            2 => {
                let (literales, distancias) = codigos_dinamicos(&mut bits)?;
                comprimido(&mut bits, &mut salida, &literales, &distancias)?;
            }
            _ => return Err(ErrorInflado::Corrupto("tipo de bloque")),
        }
        if ultimo {
            return Ok(salida.datos);
        }
    }
}

/// Bloque sin comprimir: longitud, su complemento y los bytes tal cual.
fn almacenado(bits: &mut Bits<'_>, salida: &mut Salida) -> Result<(), ErrorInflado> {
    bits.alinear();
    let len = u16::from_le_bytes([bits.byte()?, bits.byte()?]);
    let nlen = u16::from_le_bytes([bits.byte()?, bits.byte()?]);
    if len != !nlen {
        return Err(ErrorInflado::Corrupto("longitud de bloque almacenado"));
    }
    for _ in 0..len {
        salida.poner(bits.byte()?)?;
    }
    Ok(())
}

/// Los códigos del bloque de tipo fijo (RFC 1951, 3.2.6).
fn codigos_fijos() -> Result<(Huffman, Huffman), ErrorInflado> {
    let literales: Vec<u8> = (0..LITERALES_FIJOS)
        .map(|s| match s {
            0..=143 => 8,
            144..=255 => 9,
            256..=279 => 7,
            _ => 8,
        })
        .collect();
    let (l, _) = Huffman::nuevo(&literales)?;
    let (d, _) = Huffman::nuevo(&[5; MAX_DISTANCIAS])?;
    Ok((l, d))
}

/// Lee la descripción de los códigos de un bloque dinámico (RFC 1951, 3.2.7).
fn codigos_dinamicos(bits: &mut Bits<'_>) -> Result<(Huffman, Huffman), ErrorInflado> {
    let nlit = bits.bits(5)? as usize + 257;
    let ndist = bits.bits(5)? as usize + 1;
    let nlong = bits.bits(4)? as usize + 4;
    if nlit > MAX_LITERALES || ndist > MAX_DISTANCIAS {
        return Err(ErrorInflado::Corrupto("número de códigos"));
    }
    let mut de_longitudes = [0u8; 19];
    for &i in ORDEN_LONGITUDES.iter().take(nlong) {
        let l = de_longitudes
            .get_mut(i)
            .ok_or(ErrorInflado::Corrupto("código de longitudes"))?;
        *l = u8::try_from(bits.bits(3)?).unwrap_or(0);
    }
    // El código de longitudes tiene que ser completo: no hay caso legítimo de uno incompleto.
    let (codigo_longitudes, completitud) = Huffman::nuevo(&de_longitudes)?;
    if matches!(completitud, Completitud::Incompleto) {
        return Err(ErrorInflado::Corrupto("código de longitudes incompleto"));
    }
    let total = nlit + ndist;
    let mut longitudes: Vec<u8> = Vec::with_capacity(total);
    while longitudes.len() < total {
        let s = codigo_longitudes.simbolo(bits)?;
        let (valor, veces) = match s {
            0..=15 => (u8::try_from(s).unwrap_or(0), 1),
            16 => {
                let previa = *longitudes
                    .last()
                    .ok_or(ErrorInflado::Corrupto("repetición sin longitud previa"))?;
                (previa, 3 + bits.bits(2)? as usize)
            }
            17 => (0, 3 + bits.bits(3)? as usize),
            18 => (0, 11 + bits.bits(7)? as usize),
            _ => return Err(ErrorInflado::Corrupto("símbolo de longitudes")),
        };
        if longitudes.len() + veces > total {
            return Err(ErrorInflado::Corrupto("demasiadas longitudes"));
        }
        longitudes.resize(longitudes.len() + veces, valor);
    }
    let (lit, dist) = longitudes.split_at(nlit);
    // Sin código para el fin de bloque, el bloque no podría terminar.
    if lit.get(256).copied().unwrap_or(0) == 0 {
        return Err(ErrorInflado::Corrupto("sin fin de bloque"));
    }
    Ok((admitido(lit)?, admitido(dist)?))
}

/// Un código de literales o distancias de bloque dinámico: incompleto solo se admite si es de un
/// único código de longitud 1 (lo que permite el formato para bloques con una sola distancia).
fn admitido(longitudes: &[u8]) -> Result<Huffman, ErrorInflado> {
    let (h, completitud) = Huffman::nuevo(longitudes)?;
    if matches!(completitud, Completitud::Incompleto) {
        let usados = longitudes.iter().filter(|&&l| l != 0).count();
        let de_uno = h.cuenta.get(1).copied().unwrap_or(0);
        if usados != 1 || de_uno != 1 {
            return Err(ErrorInflado::Corrupto("código incompleto"));
        }
    }
    Ok(h)
}

/// Datos de un bloque comprimido (fijo o dinámico) hasta su fin de bloque.
fn comprimido(
    bits: &mut Bits<'_>,
    salida: &mut Salida,
    literales: &Huffman,
    distancias: &Huffman,
) -> Result<(), ErrorInflado> {
    // Cada vuelta lee al menos un bit de la entrada: la entrada acota el bucle.
    loop {
        let s = literales.simbolo(bits)?;
        match s {
            0..=255 => salida.poner(u8::try_from(s).unwrap_or(0))?,
            256 => return Ok(()),
            _ => {
                let i = usize::from(s - 257);
                let (Some(&base), Some(&extra)) = (BASE_LONGITUD.get(i), EXTRA_LONGITUD.get(i))
                else {
                    return Err(ErrorInflado::Corrupto("símbolo de longitud"));
                };
                let longitud = usize::from(base) + bits.bits(extra)? as usize;
                let d = usize::from(distancias.simbolo(bits)?);
                let (Some(&base), Some(&extra)) = (BASE_DISTANCIA.get(d), EXTRA_DISTANCIA.get(d))
                else {
                    return Err(ErrorInflado::Corrupto("símbolo de distancia"));
                };
                let distancia = usize::from(base) + bits.bits(extra)? as usize;
                salida.repetir(distancia, longitud)?;
            }
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// `{"version":"5.1.0"}` comprimido con un bloque FIJO (lo produce zlib para textos cortos).
    const FIJO: [u8; 21] = [
        0xab, 0x56, 0x2a, 0x4b, 0x2d, 0x2a, 0xce, 0xcc, 0xcf, 0x53, 0xb2, 0x52, 0x32, 0xd5, 0x33,
        0xd4, 0x33, 0x50, 0xaa, 0x05, 0x00,
    ];

    #[test]
    fn bloque_fijo() {
        assert_eq!(inflar(&FIJO, 100).unwrap(), br#"{"version":"5.1.0"}"#);
    }

    #[test]
    fn bloque_dinamico_con_referencias_atras() {
        let (comprimido, claro) = super::super::fabrica::DINAMICO;
        assert_eq!(comprimido.first().map(|b| (b >> 1) & 3), Some(2));
        assert_eq!(inflar(comprimido, 4096).unwrap(), claro.as_bytes());
    }

    #[test]
    fn bloque_almacenado() {
        // Último bloque, tipo 0, LEN 3 y su complemento, y los bytes.
        let flujo = [0x01, 0x03, 0x00, 0xfc, 0xff, b'a', b'b', b'c'];
        assert_eq!(inflar(&flujo, 3).unwrap(), b"abc");
        // Complemento erróneo.
        let malo = [0x01, 0x03, 0x00, 0xfc, 0xfe, b'a', b'b', b'c'];
        assert!(matches!(inflar(&malo, 3), Err(ErrorInflado::Corrupto(_))));
    }

    #[test]
    fn el_tope_corta_antes_de_pasarse() {
        assert_eq!(inflar(&FIJO, 18), Err(ErrorInflado::ExcedeTope));
        assert_eq!(inflar(&FIJO, 19).unwrap().len(), 19);
    }

    #[test]
    fn cortado_o_vacio_es_truncado() {
        assert_eq!(inflar(&[], 10), Err(ErrorInflado::Truncado));
        assert_eq!(
            inflar(FIJO.get(..10).unwrap(), 100),
            Err(ErrorInflado::Truncado)
        );
    }

    #[test]
    fn tipo_de_bloque_reservado_es_error() {
        assert_eq!(
            inflar(&[0x07], 10),
            Err(ErrorInflado::Corrupto("tipo de bloque"))
        );
    }

    /// Una distancia que apunta antes del primer byte escrito es error, no un índice fuera.
    #[test]
    fn distancia_antes_del_inicio_es_error() {
        let mut s = Salida {
            datos: Vec::new(),
            tope: 10,
        };
        assert!(matches!(s.repetir(1, 3), Err(ErrorInflado::Corrupto(_))));
        s.poner(b'x').unwrap();
        s.repetir(1, 3).unwrap();
        assert_eq!(s.datos, b"xxxx");
    }

    /// Ningún flujo, por raro que sea, provoca un pánico: cada byte alterado del bloque dinámico
    /// termina en `Ok` o en error.
    #[test]
    fn bytes_alterados_nunca_rompen() {
        let (comprimido, _) = super::super::fabrica::DINAMICO;
        for i in 0..comprimido.len() {
            for x in [0x01u8, 0x10, 0x80, 0xff] {
                let mut m = comprimido.to_vec();
                if let Some(b) = m.get_mut(i) {
                    *b ^= x;
                }
                let _ = inflar(&m, 4096);
            }
        }
    }
}
