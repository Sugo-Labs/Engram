//! Motor de expresiones regulares con la semántica de JavaScript (sin bandera `u`).
//!
//! Por qué es propio (decisión del dueño: cero dependencias de terceros): los hooks y el
//! motor de Engram usan unas 150 expresiones escritas para JavaScript. Al portar cada
//! módulo, las triviales pasan a operaciones de texto y el resto usa este motor, que debe
//! dar EXACTAMENTE el mismo resultado que Node: misma coincidencia (gana la primera rama
//! por la izquierda, no la más larga), mismas capturas, mismo `replace`.
//!
//! Qué reproduce de JavaScript: alternancia y cuantificadores codiciosos/perezosos,
//! capturas que se reinician en cada vuelta, rechazo de vueltas vacías, `\w`/`\b`/`\d`
//! solo ASCII, `\s` de ECMAScript, `.` sin terminadores de línea, `^`/`$` con y sin `m`,
//! pliegue de la bandera `i` de JavaScript sin `u` ([`plegado`]), anticipaciones
//! `(?=)`/`(?!)` y retrocesos `(?<=)`/`(?<!)` sin capturas dentro, y la gramática laxa del
//! Anexo B (`{` suelto, `\x` truncado...).
//!
//! Regla de oro: lo que no se implementa (retro-referencias, `\p{}`, grupos con nombre,
//! banderas `s u y d v`, capturas dentro de un retroceso, cuantificador sobre una
//! anticipación) falla al compilar con [`ErrorRegex::NoSoportado`] y su posición. Jamás se
//! devuelve un resultado distinto del de Node en silencio.
//!
//! Divergencias aceptadas y fijadas por pruebas:
//! - El motor trabaja con caracteres Unicode completos, no con unidades UTF-16. Con un
//!   carácter de fuera del plano básico (emojis), `.` o `[^a]` casan el carácter entero
//!   donde JavaScript sin `u` casaría media pareja de sustitutos; los índices son bytes
//!   UTF-8, no unidades UTF-16; un escape `\uD83D` suelto se rechaza.
//! - El objeto no guarda `lastIndex`: es inmutable y compartible entre hilos. La bandera `g`
//!   solo cambia [`Regex::reemplazar`]; para recorrer coincidencias se usa
//!   [`Regex::todas`] o [`Regex::buscar_desde`].
//! - Un patrón con grupos con nombre da error (en `src/` y `bin/` no hay ninguno), así que
//!   `$<nombre>` en las plantillas es siempre texto literal, como en JavaScript sin ellos.
//!
//! Frenos: cada búsqueda trae un presupuesto de pasos ([`LIMITE_PASOS_PREDETERMINADO`],
//! ajustable con [`Regex::con_limite_pasos`]); al agotarse devuelve
//! [`ErrorRegex::LimitePasos`] en lugar de colgarse (bloqueo catastrófico).
//!
//! Puerta pública: [`Regex`], [`Coincidencia`], [`LIMITE_PASOS_PREDETERMINADO`],
//! [`plegado::canonicalizar`] y [`clases`] (conjuntos predefinidos, útiles a las pruebas).

mod arbol;
pub mod clases;
mod compilador;
mod ejecutor;
pub mod plegado;
mod reemplazo;
mod sintaxis;

use crate::error::ErrorRegex;
use arbol::{prefijo_literal, primeros, Nodo};
use compilador::{compilar, Programa};
use ejecutor::{buscar, Plan, SIN_VALOR};
use sintaxis::{analizar, leer_banderas, Banderas};

/// Presupuesto de pasos por búsqueda. Un paso es una instrucción ejecutada; el hardware
/// actual hace del orden de 100 millones por segundo, de modo que el tope corta un
/// bloqueo catastrófico en una fracción de segundo y deja de sobra para los patrones
/// reales (el peor medido sobre textos de unos KB gasta decenas de miles de pasos).
pub const LIMITE_PASOS_PREDETERMINADO: u64 = 20_000_000;

/// Expresión regular compilada. Inmutable: no tiene `lastIndex`.
#[derive(Debug, Clone)]
pub struct Regex {
    patron: String,
    banderas: Banderas,
    programa: Programa,
    num_grupos: usize,
    plan: Plan,
    limite_pasos: u64,
}

/// Una coincidencia: rangos en bytes UTF-8 sobre el texto buscado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coincidencia<'t> {
    texto: &'t str,
    /// Pares (inicio, fin) por grupo, índice 0 = coincidencia entera; `SIN_VALOR` = no participó.
    ranuras: Vec<usize>,
}

impl<'t> Coincidencia<'t> {
    /// Byte donde empieza la coincidencia.
    pub fn inicio(&self) -> usize {
        self.ranuras[0]
    }

    /// Byte donde termina (exclusivo).
    pub fn fin(&self) -> usize {
        self.ranuras[1]
    }

    /// Rango en bytes de la coincidencia entera.
    pub fn rango(&self) -> std::ops::Range<usize> {
        self.inicio()..self.fin()
    }

    /// Texto casado.
    pub fn texto(&self) -> &'t str {
        &self.texto[self.rango()]
    }

    /// Lo que hay antes de la coincidencia (`` $` `` en las plantillas de `replace`).
    pub fn antes(&self) -> &'t str {
        &self.texto[..self.inicio()]
    }

    /// Lo que hay después de la coincidencia (`$'` en las plantillas).
    pub fn despues(&self) -> &'t str {
        &self.texto[self.fin()..]
    }

    /// Número de grupos de captura (sin contar el 0).
    pub fn num_grupos(&self) -> usize {
        self.ranuras.len() / 2 - 1
    }

    /// Rango en bytes del grupo `i` (0 = entera); `None` si no existe o no participó.
    pub fn rango_grupo(&self, i: usize) -> Option<std::ops::Range<usize>> {
        let a = *self.ranuras.get(2 * i)?;
        let b = *self.ranuras.get(2 * i + 1)?;
        if a == SIN_VALOR || b == SIN_VALOR {
            None
        } else {
            Some(a..b)
        }
    }

    /// Texto del grupo `i` (0 = entera); `None` si no existe o no participó.
    pub fn grupo(&self, i: usize) -> Option<&'t str> {
        self.rango_grupo(i).map(|r| &self.texto[r])
    }
}

/// ¿Toda coincidencia empieza forzosamente en la posición 0? (`^` sin `m` al frente.)
fn ancla_al_inicio(nodo: &Nodo) -> bool {
    match nodo {
        Nodo::Inicio => true,
        Nodo::Secuencia(items) => items.first().is_some_and(ancla_al_inicio),
        Nodo::Captura { nodo, .. } => ancla_al_inicio(nodo),
        Nodo::Alternativa(ramas) => ramas.iter().all(ancla_al_inicio),
        _ => false,
    }
}

impl Regex {
    /// Compila `patron` con `banderas` (`i`, `g`, `m` en cualquier orden).
    ///
    /// # Errors
    ///
    /// [`ErrorRegex::Sintaxis`] si Node también rechazaría el patrón o las banderas;
    /// [`ErrorRegex::NoSoportado`] si es válido en JavaScript pero el motor no lo implementa.
    pub fn nueva(patron: &str, banderas: &str) -> Result<Regex, ErrorRegex> {
        let banderas = leer_banderas(banderas)?;
        let analisis = analizar(patron, banderas)?;
        let programa = compilar(&analisis.nodo, analisis.num_grupos, banderas)?;
        let plan = Plan {
            // Con `i` el prefijo ya no es una cadena fija (la `a` casa con `A`).
            prefijo: if banderas.ignorar_mayusculas {
                String::new()
            } else {
                prefijo_literal(&analisis.nodo)
            },
            primeros: primeros(&analisis.nodo, banderas.ignorar_mayusculas),
            ancla_inicio: !banderas.multilinea && ancla_al_inicio(&analisis.nodo),
        };
        Ok(Regex {
            patron: patron.to_string(),
            banderas,
            programa,
            num_grupos: analisis.num_grupos,
            plan,
            limite_pasos: LIMITE_PASOS_PREDETERMINADO,
        })
    }

    /// Cambia el presupuesto de pasos por búsqueda (por defecto [`LIMITE_PASOS_PREDETERMINADO`]).
    pub fn con_limite_pasos(mut self, limite: u64) -> Regex {
        self.limite_pasos = limite;
        self
    }

    /// Patrón original.
    pub fn patron(&self) -> &str {
        &self.patron
    }

    /// Número de grupos de captura (sin contar el 0).
    pub fn num_grupos(&self) -> usize {
        self.num_grupos
    }

    /// ¿Lleva la bandera `g`? Solo cambia [`Regex::reemplazar`].
    pub fn es_global(&self) -> bool {
        self.banderas.global
    }

    /// Equivale a `re.test(texto)` sin `lastIndex`: ¿hay alguna coincidencia?
    ///
    /// # Errors
    ///
    /// [`ErrorRegex::LimitePasos`] si la búsqueda agota su presupuesto de pasos.
    pub fn coincide(&self, texto: &str) -> Result<bool, ErrorRegex> {
        Ok(self.buscar(texto)?.is_some())
    }

    /// Expresión CONSTANTE compilada una sola vez por proceso en la `celda` estática del
    /// llamador. `None` solo si el patrón fuese inválido, cosa que las pruebas de cada llamador
    /// descartan; ellos lo tratan como «no casa».
    ///
    /// Por qué aquí: la memoización con `OnceLock` de una expresión constante la necesita cada
    /// módulo que compila una (hoy más de diez); una sola puerta evita el drift de copias.
    pub fn constante(
        celda: &'static std::sync::OnceLock<Option<Regex>>,
        patron: &str,
        banderas: &str,
    ) -> Option<&'static Regex> {
        celda
            .get_or_init(|| Regex::nueva(patron, banderas).ok())
            .as_ref()
    }

    /// Primera coincidencia del texto (equivale a `exec` desde 0).
    ///
    /// # Errors
    ///
    /// [`ErrorRegex::LimitePasos`] si la búsqueda agota su presupuesto de pasos.
    pub fn buscar<'t>(&self, texto: &'t str) -> Result<Option<Coincidencia<'t>>, ErrorRegex> {
        self.buscar_desde(texto, 0)
    }

    /// Primera coincidencia que empiece en `byte_inicio` o después (equivale a `exec` con
    /// `lastIndex`, no pegajoso). `byte_inicio` debe ser un límite de carácter; el contexto
    /// anterior sigue visible para `\b`, `^` con `m` y los retrocesos.
    ///
    /// # Errors
    ///
    /// [`ErrorRegex::LimitePasos`] si la búsqueda agota su presupuesto de pasos.
    pub fn buscar_desde<'t>(
        &self,
        texto: &'t str,
        byte_inicio: usize,
    ) -> Result<Option<Coincidencia<'t>>, ErrorRegex> {
        Ok(self.buscar_medido(texto, byte_inicio)?.0)
    }

    /// Como [`Regex::buscar_desde`] pero devuelve también los pasos gastados del
    /// presupuesto: sirve para calibrar el tope con patrones y textos reales.
    ///
    /// # Errors
    ///
    /// [`ErrorRegex::LimitePasos`] si la búsqueda agota su presupuesto de pasos.
    pub fn buscar_medido<'t>(
        &self,
        texto: &'t str,
        byte_inicio: usize,
    ) -> Result<(Option<Coincidencia<'t>>, u64), ErrorRegex> {
        if !texto.is_char_boundary(byte_inicio) {
            return Err(ErrorRegex::PosicionInvalida {
                posicion: byte_inicio,
            });
        }
        let r = buscar(
            &self.programa,
            &self.plan,
            texto,
            byte_inicio,
            self.limite_pasos,
        )?;
        Ok((
            r.ranuras.map(|ranuras| Coincidencia { texto, ranuras }),
            r.pasos,
        ))
    }

    /// Todas las coincidencias sucesivas (el bucle `exec` con `g`, o `matchAll`).
    ///
    /// Tras una coincidencia vacía se avanza un carácter, como JavaScript, para no repetirla.
    /// El presupuesto de pasos se aplica a cada búsqueda por separado.
    ///
    /// # Errors
    ///
    /// [`ErrorRegex::LimitePasos`] si alguna búsqueda agota su presupuesto de pasos.
    pub fn todas<'t>(&self, texto: &'t str) -> Result<Vec<Coincidencia<'t>>, ErrorRegex> {
        let mut salida = Vec::new();
        let mut pos = 0;
        while pos <= texto.len() {
            let Some(m) = self.buscar_desde(texto, pos)? else {
                break;
            };
            pos = if m.fin() == m.inicio() {
                m.fin() + texto[m.fin()..].chars().next().map_or(1, char::len_utf8)
            } else {
                m.fin()
            };
            salida.push(m);
        }
        Ok(salida)
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn re(p: &str, b: &str) -> Regex {
        Regex::nueva(p, b).unwrap()
    }

    fn casa(p: &str, b: &str, t: &str) -> Option<String> {
        re(p, b).buscar(t).unwrap().map(|m| m.texto().to_string())
    }

    #[test]
    fn la_primera_rama_gana_no_la_mas_larga() {
        assert_eq!(casa("a|ab", "", "ab").as_deref(), Some("a"));
        assert_eq!(casa("(?:a|ab)c", "", "abc").as_deref(), Some("abc"));
    }

    #[test]
    fn codicioso_y_perezoso() {
        assert_eq!(casa("a+", "", "aaa").as_deref(), Some("aaa"));
        assert_eq!(casa("a+?", "", "aaa").as_deref(), Some("a"));
        assert_eq!(casa("<.*>", "", "<a><b>").as_deref(), Some("<a><b>"));
        assert_eq!(casa("<.*?>", "", "<a><b>").as_deref(), Some("<a>"));
        assert_eq!(casa("a{2,3}", "", "aaaa").as_deref(), Some("aaa"));
        assert_eq!(casa("a{2,3}?", "", "aaaa").as_deref(), Some("aa"));
    }

    #[test]
    fn capturas_se_reinician_por_vuelta() {
        let r = re("(a|(b))+", "");
        let m = r.buscar("ba").unwrap().unwrap();
        assert_eq!(m.texto(), "ba");
        assert_eq!(m.grupo(1), Some("a"));
        assert_eq!(m.grupo(2), None);
    }

    #[test]
    fn vuelta_vacia_se_rechaza() {
        // En JS `/(a*)*b/` sobre "b" deja el grupo 1 sin valor, no vacío.
        let m = re("(a*)*b", "").buscar("b").unwrap().unwrap();
        assert_eq!(m.grupo(1), None);
        // Pero `(a*)+` obliga una vuelta, que sí puede ser vacía.
        let m = re("(a*)+", "").buscar("b").unwrap().unwrap();
        assert_eq!(m.grupo(1), Some(""));
    }

    #[test]
    fn palabra_y_limites_son_ascii() {
        assert_eq!(casa(r"\w+", "", "ñandú abc").as_deref(), Some("and"));
        assert!(re(r"\bé", "").buscar("é").unwrap().is_none());
        assert!(re(r"\w", "i").buscar("ſ").unwrap().is_none());
    }

    #[test]
    fn punto_y_anclas() {
        assert!(!re(".", "").coincide("\n").unwrap());
        assert!(!re(".", "").coincide("\u{2028}").unwrap());
        assert!(re("a$", "").coincide("a").unwrap());
        assert!(!re("a$", "").coincide("a\n").unwrap());
        assert!(re("a$", "m").coincide("a\nb").unwrap());
        assert!(re("^b", "m").coincide("a\nb").unwrap());
        assert!(!re("^b", "").coincide("a\nb").unwrap());
    }

    #[test]
    fn anticipaciones() {
        assert_eq!(casa("a(?=b)", "", "ac ab").as_deref(), Some("a"));
        assert_eq!(
            re("a(?=b)", "").buscar("ac ab").unwrap().unwrap().inicio(),
            3
        );
        assert_eq!(
            re("a(?!b)", "").buscar("ab ac").unwrap().unwrap().inicio(),
            3
        );
        // Las capturas de una anticipación positiva sobreviven.
        let m = re("(?=(a+))a", "").buscar("aaa").unwrap().unwrap();
        assert_eq!(m.grupo(1), Some("aaa"));
    }

    #[test]
    fn retrocesos() {
        let r = re(r"(?<=[.!?…])\s+", "");
        let m = r.buscar("hola. adios").unwrap().unwrap();
        assert_eq!(m.inicio(), 5);
        assert!(re("(?<!a)b", "").coincide("cb").unwrap());
        assert!(!re("(?<!a)b", "").coincide("ab").unwrap());
        assert!(re("(?<=ab+)c", "").coincide("abbbc").unwrap());
    }

    /// Lo acotado es el PRESUPUESTO DE PASOS, no los segundos: el ejecutor cuenta pasos y corta al
    /// pasarse, así que la aserción va sobre ese corte (el error trae el límite que se agotó). Una
    /// cota de reloj decidía la prueba por la carga de la máquina (con la máquina cargada 1 s se
    /// pasaba aun cortando bien) y no distinguía un corte por pasos de una búsqueda lenta.
    #[test]
    fn bloqueo_catastrofico_devuelve_error() {
        let r = re("(a+)+$", "");
        let t = format!("{}b", "a".repeat(40));
        match r.buscar(&t) {
            Err(ErrorRegex::LimitePasos { limite }) => {
                assert_eq!(limite, LIMITE_PASOS_PREDETERMINADO);
            }
            otro => panic!("debía agotar el presupuesto de pasos: {otro:?}"),
        }
        // Con un presupuesto menor el corte llega antes y lo dice con SU límite: el límite del
        // error es el de la búsqueda, no una constante.
        let corto = re("(a+)+$", "").con_limite_pasos(1_000);
        assert!(matches!(
            corto.buscar(&t),
            Err(ErrorRegex::LimitePasos { limite: 1_000 })
        ));
    }

    /// La pila de retroceso tiene su propio tope: un texto enorme con una alternancia repetida la
    /// llenaría de marcas (memoria) mucho antes de agotar los pasos.
    #[test]
    fn la_pila_de_retroceso_esta_acotada() {
        let r = re("(?:a|b)*c", "").con_limite_pasos(u64::MAX);
        let t = "a".repeat(5_000_000);
        assert!(matches!(r.buscar(&t), Err(ErrorRegex::LimitePasos { .. })));
    }

    #[test]
    fn posicion_en_mitad_de_caracter_es_error() {
        assert!(matches!(
            re("a", "").buscar_desde("é", 1),
            Err(ErrorRegex::PosicionInvalida { .. })
        ));
    }

    #[test]
    fn divergencia_documentada_con_emojis() {
        // JavaScript sin `u` casaría media pareja de sustitutos; el motor, el emoji entero.
        let m = re(".", "").buscar("😀").unwrap().unwrap();
        assert_eq!(m.texto(), "😀");
    }

    #[test]
    fn todas_avanza_tras_vacia() {
        let n = re("a*", "").todas("baac").unwrap();
        let v: Vec<&str> = n.iter().map(|m| m.texto()).collect();
        assert_eq!(v, vec!["", "aa", "", ""]);
    }

    #[test]
    fn caso_sin_distinguir_mayusculas() {
        assert_eq!(casa("straße", "i", "STRAßE").as_deref(), Some("STRAßE"));
        assert!(!re("ß", "i").coincide("SS").unwrap());
        assert!(re("é", "i").coincide("É").unwrap());
        assert!(!re("k", "i").coincide("\u{212A}").unwrap());
    }
}
