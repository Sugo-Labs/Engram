//! Lector JSON estricto (RFC 8259) con errores de posición.
//!
//! Estricto a propósito: lo que `JSON.parse` rechaza aquí también se rechaza (sin
//! comas finales, sin comentarios, sin ceros a la izquierda, sin BOM, solo
//! espacio/tab/LF/CR como blancos), de modo que un documento nunca sea válido para
//! un lado de la frontera y erróneo para el otro. Las claves duplicadas y el orden
//! de las claves los resuelve [`Objeto::desde_pares`].
//!
//! Puerta pública: [`leer`].

use super::{Objeto, Valor, LIMITE_PROFUNDIDAD};
use crate::error::{ErrorJson, MotivoJson};

/// Analiza un documento JSON completo.
///
/// # Errors
///
/// [`ErrorJson`], con el desplazamiento en bytes, si el texto incumple la gramática, trae datos
/// tras el valor raíz o se anida más que [`LIMITE_PROFUNDIDAD`].
pub fn leer(texto: &str) -> Result<Valor, ErrorJson> {
    let mut lector = Lector {
        texto,
        bytes: texto.as_bytes(),
        pos: 0,
    };
    lector.blancos();
    let valor = lector.valor(0)?;
    lector.blancos();
    if lector.pos < lector.bytes.len() {
        return Err(lector.err(MotivoJson::DatosTrasValor, lector.pos));
    }
    Ok(valor)
}

struct Lector<'a> {
    texto: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl Lector<'_> {
    fn err(&self, motivo: MotivoJson, posicion: usize) -> ErrorJson {
        ErrorJson { motivo, posicion }
    }

    /// Error por el carácter actual: fin de documento si no queda nada, y
    /// "datos tras el valor" no se distingue aquí porque lo decide el llamador.
    fn error_en_pos(&self) -> ErrorJson {
        match self.texto[self.pos..].chars().next() {
            Some(c) => self.err(MotivoJson::CaracterInesperado(c), self.pos),
            None => self.err(MotivoJson::FinInesperado, self.pos),
        }
    }

    fn blancos(&mut self) {
        while matches!(self.bytes.get(self.pos), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn valor(&mut self, profundidad: usize) -> Result<Valor, ErrorJson> {
        match self.bytes.get(self.pos) {
            None => Err(self.err(MotivoJson::FinInesperado, self.pos)),
            Some(b'{') => self.objeto(profundidad),
            Some(b'[') => self.lista(profundidad),
            Some(b'"') => Ok(Valor::Texto(self.cadena()?)),
            Some(b't') => self.literal("true", Valor::Booleano(true)),
            Some(b'f') => self.literal("false", Valor::Booleano(false)),
            Some(b'n') => self.literal("null", Valor::Nulo),
            Some(b'-' | b'0'..=b'9') => self.numero(),
            Some(_) => Err(self.error_en_pos()),
        }
    }

    fn literal(&mut self, palabra: &str, valor: Valor) -> Result<Valor, ErrorJson> {
        for (i, esperado) in palabra.bytes().enumerate() {
            match self.bytes.get(self.pos + i) {
                Some(&b) if b == esperado => {}
                _ => {
                    self.pos += i;
                    return Err(self.error_en_pos());
                }
            }
        }
        self.pos += palabra.len();
        Ok(valor)
    }

    /// Gramática: `-? (0 | [1-9][0-9]*) (. [0-9]+)? ([eE] [+-]? [0-9]+)?`.
    fn numero(&mut self) -> Result<Valor, ErrorJson> {
        let inicio = self.pos;
        if self.bytes.get(self.pos) == Some(&b'-') {
            self.pos += 1;
        }
        match self.bytes.get(self.pos) {
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => self.digitos(),
            _ => return Err(self.err(MotivoJson::NumeroInvalido, self.pos)),
        }
        if self.bytes.get(self.pos) == Some(&b'.') {
            self.pos += 1;
            self.digitos_obligatorios()?;
        }
        if matches!(self.bytes.get(self.pos), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.bytes.get(self.pos), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            self.digitos_obligatorios()?;
        }
        // La rutina de la biblioteca estándar redondea correctamente (como V8):
        // el mismo texto da el mismo doble. Desborda a infinito, igual que JS.
        self.texto[inicio..self.pos]
            .parse::<f64>()
            .map(Valor::Numero)
            .map_err(|_| self.err(MotivoJson::NumeroInvalido, inicio))
    }

    fn digitos(&mut self) {
        while matches!(self.bytes.get(self.pos), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
    }

    fn digitos_obligatorios(&mut self) -> Result<(), ErrorJson> {
        if !matches!(self.bytes.get(self.pos), Some(b'0'..=b'9')) {
            return Err(self.err(MotivoJson::NumeroInvalido, self.pos));
        }
        self.digitos();
        Ok(())
    }

    /// Cadena. Se copian tramos enteros entre escapes: las fronteras son bytes
    /// ASCII (`"`, `\`, controles), así que siempre caen en límite de carácter UTF-8.
    fn cadena(&mut self) -> Result<String, ErrorJson> {
        self.pos += 1; // comilla de apertura
        let mut salida = String::new();
        let mut tramo = self.pos;
        loop {
            match self.bytes.get(self.pos) {
                None => return Err(self.err(MotivoJson::FinInesperado, self.pos)),
                Some(b'"') => {
                    salida.push_str(&self.texto[tramo..self.pos]);
                    self.pos += 1;
                    return Ok(salida);
                }
                Some(b'\\') => {
                    salida.push_str(&self.texto[tramo..self.pos]);
                    self.pos += 1;
                    self.escape(&mut salida)?;
                    tramo = self.pos;
                }
                Some(&b) if b < 0x20 => {
                    return Err(self.err(MotivoJson::ControlEnCadena, self.pos));
                }
                Some(_) => self.pos += 1,
            }
        }
    }

    fn escape(&mut self, salida: &mut String) -> Result<(), ErrorJson> {
        let Some(&c) = self.bytes.get(self.pos) else {
            return Err(self.err(MotivoJson::FinInesperado, self.pos));
        };
        self.pos += 1;
        match c {
            b'"' => salida.push('"'),
            b'\\' => salida.push('\\'),
            b'/' => salida.push('/'),
            b'b' => salida.push('\u{8}'),
            b'f' => salida.push('\u{c}'),
            b'n' => salida.push('\n'),
            b'r' => salida.push('\r'),
            b't' => salida.push('\t'),
            b'u' => {
                let alto = self.hex4()?;
                salida.push(self.escape_unicode(alto)?);
            }
            _ => return Err(self.err(MotivoJson::EscapeInvalido, self.pos - 1)),
        }
        Ok(())
    }

    /// Resuelve un `\uXXXX` ya leido. Un sustituto alto seguido de `\u` + sustituto
    /// bajo forma una pareja (carácter fuera del plano básico); cualquier sustituto
    /// suelto no cabe en `String` y se sustituye por U+FFFD (única divergencia con Node).
    fn escape_unicode(&mut self, unidad: u32) -> Result<char, ErrorJson> {
        if (0xD800..0xDC00).contains(&unidad)
            && self.bytes.get(self.pos) == Some(&b'\\')
            && self.bytes.get(self.pos + 1) == Some(&b'u')
        {
            let guardado = self.pos;
            self.pos += 2;
            let bajo = self.hex4()?;
            if (0xDC00..0xE000).contains(&bajo) {
                let escalar = 0x10000 + ((unidad - 0xD800) << 10) + (bajo - 0xDC00);
                return Ok(char::from_u32(escalar).unwrap_or('\u{FFFD}'));
            }
            // No era la pareja: se deja el segundo escape para que se procese solo.
            self.pos = guardado;
        }
        Ok(char::from_u32(unidad).unwrap_or('\u{FFFD}'))
    }

    fn hex4(&mut self) -> Result<u32, ErrorJson> {
        let mut valor = 0u32;
        for _ in 0..4 {
            let digito = match self.bytes.get(self.pos) {
                Some(&b) => (b as char).to_digit(16),
                None => return Err(self.err(MotivoJson::FinInesperado, self.pos)),
            };
            let Some(d) = digito else {
                return Err(self.err(MotivoJson::EscapeInvalido, self.pos));
            };
            valor = valor * 16 + d;
            self.pos += 1;
        }
        Ok(valor)
    }

    fn lista(&mut self, profundidad: usize) -> Result<Valor, ErrorJson> {
        if profundidad >= LIMITE_PROFUNDIDAD {
            return Err(self.err(MotivoJson::ProfundidadExcedida, self.pos));
        }
        self.pos += 1;
        let mut elementos = Vec::new();
        self.blancos();
        if self.bytes.get(self.pos) == Some(&b']') {
            self.pos += 1;
            return Ok(Valor::Lista(elementos));
        }
        loop {
            self.blancos();
            elementos.push(self.valor(profundidad + 1)?);
            self.blancos();
            match self.bytes.get(self.pos) {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(Valor::Lista(elementos));
                }
                _ => return Err(self.error_en_pos()),
            }
        }
    }

    fn objeto(&mut self, profundidad: usize) -> Result<Valor, ErrorJson> {
        if profundidad >= LIMITE_PROFUNDIDAD {
            return Err(self.err(MotivoJson::ProfundidadExcedida, self.pos));
        }
        self.pos += 1;
        let mut pares = Vec::new();
        self.blancos();
        if self.bytes.get(self.pos) == Some(&b'}') {
            self.pos += 1;
            return Ok(Valor::Objeto(Objeto::new()));
        }
        loop {
            self.blancos();
            if self.bytes.get(self.pos) != Some(&b'"') {
                return Err(self.error_en_pos());
            }
            let clave = self.cadena()?;
            self.blancos();
            if self.bytes.get(self.pos) != Some(&b':') {
                return Err(self.error_en_pos());
            }
            self.pos += 1;
            self.blancos();
            let valor = self.valor(profundidad + 1)?;
            pares.push((clave, valor));
            self.blancos();
            match self.bytes.get(self.pos) {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(Valor::Objeto(Objeto::desde_pares(pares)));
                }
                _ => return Err(self.error_en_pos()),
            }
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn ok(s: &str) -> Valor {
        leer(s).unwrap()
    }

    #[test]
    fn escalares() {
        assert_eq!(ok(" null "), Valor::Nulo);
        assert_eq!(ok("true"), Valor::Booleano(true));
        assert_eq!(ok("false"), Valor::Booleano(false));
        assert_eq!(ok("-0"), Valor::Numero(-0.0));
        assert_eq!(ok("1.5e3"), Valor::Numero(1500.0));
        assert_eq!(ok("1E+2"), Valor::Numero(100.0));
        assert_eq!(ok("1e999"), Valor::Numero(f64::INFINITY));
        assert_eq!(ok("\"\""), Valor::Texto(String::new()));
    }

    #[test]
    fn escapes_y_unicode() {
        assert_eq!(
            ok(r#""a\n\t\"\\\/\b\f\r""#),
            Valor::Texto("a\n\t\"\\/\u{8}\u{c}\r".into())
        );
        assert_eq!(ok(r#""\u00e9\u00E9""#), Valor::Texto("\u{e9}\u{e9}".into()));
        assert_eq!(ok(r#""\ud83d\ude00""#), Valor::Texto("\u{1F600}".into()));
        assert_eq!(
            ok("\"\u{1F600} \u{2028}\""),
            Valor::Texto("\u{1F600} \u{2028}".into())
        );
    }

    #[test]
    fn sustitutos_sueltos_dan_fffd() {
        assert_eq!(ok(r#""\ud800""#), Valor::Texto("\u{FFFD}".into()));
        assert_eq!(ok(r#""\udc00""#), Valor::Texto("\u{FFFD}".into()));
        assert_eq!(ok(r#""\ud800x""#), Valor::Texto("\u{FFFD}x".into()));
        // Alto + alto + bajo: el primero queda suelto, los otros dos forman pareja.
        assert_eq!(
            ok(r#""\ud800\ud83d\ude00""#),
            Valor::Texto("\u{FFFD}\u{1F600}".into())
        );
        // Alto + escape que no es sustituto bajo: ambos se procesan por separado.
        assert_eq!(ok(r#""\ud800\u0041""#), Valor::Texto("\u{FFFD}A".into()));
    }

    #[test]
    fn estructuras_y_orden_de_claves() {
        let v = ok(r#"{"b":1,"2":2,"a":3,"1":4,"b":5}"#);
        let claves: Vec<&str> = v.como_objeto().unwrap().iter().map(|(k, _)| k).collect();
        assert_eq!(claves, ["1", "2", "b", "a"]);
        assert_eq!(v.campo("b"), Some(&Valor::Numero(5.0)));
        assert_eq!(ok("[]"), Valor::Lista(vec![]));
        assert_eq!(ok("{ }"), Valor::Objeto(Objeto::new()));
        assert_eq!(ok("[1, [2], {\"x\": null}]").como_lista().unwrap().len(), 3);
    }

    #[test]
    fn invalidos() {
        for malo in [
            "",
            " ",
            "nul",
            "tru",
            "falsy",
            "+1",
            "01",
            "-",
            "1.",
            ".5",
            "1e",
            "1e+",
            "--1",
            "0x10",
            "[1,]",
            "[,1]",
            "[1 2]",
            "{\"a\":1,}",
            "{a:1}",
            "{\"a\" 1}",
            "{\"a\":}",
            "'a'",
            "\"a",
            "\"\\x\"",
            "\"\\u12\"",
            "\"\\u12g4\"",
            "\"a\nb\"",
            "\"\t\"",
            "[",
            "{",
            "{\"a\":1",
            "1 2",
            "[] x",
            "\u{feff}1",
            "NaN",
            "Infinity",
            "// c\n1",
            "[1]]",
        ] {
            assert!(leer(malo).is_err(), "debería rechazar {malo:?}");
        }
    }

    #[test]
    fn posicion_del_error() {
        let e = leer("[1, x]").unwrap_err();
        assert_eq!(e.posicion, 4);
        assert_eq!(e.motivo, MotivoJson::CaracterInesperado('x'));
        assert_eq!(leer("[1,").unwrap_err().motivo, MotivoJson::FinInesperado);
        assert_eq!(
            leer("\"a\u{1}\"").unwrap_err().motivo,
            MotivoJson::ControlEnCadena
        );
    }

    #[test]
    fn limite_de_profundidad() {
        let justo = format!(
            "{}{}",
            "[".repeat(LIMITE_PROFUNDIDAD),
            "]".repeat(LIMITE_PROFUNDIDAD)
        );
        assert!(leer(&justo).is_ok());
        let pasado = format!(
            "{}{}",
            "[".repeat(LIMITE_PROFUNDIDAD + 1),
            "]".repeat(LIMITE_PROFUNDIDAD + 1)
        );
        assert_eq!(
            leer(&pasado).unwrap_err().motivo,
            MotivoJson::ProfundidadExcedida
        );
        let enorme = "[".repeat(1_000_000);
        assert_eq!(
            leer(&enorme).unwrap_err().motivo,
            MotivoJson::ProfundidadExcedida
        );
    }
}
