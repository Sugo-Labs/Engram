//! Patrón de fichero de una capa: un glob con TRES comodines, validado al construirlo y traducido
//! UNA vez al motor propio de expresiones regulares. Es el único sitio que sabe qué significa un
//! patrón y cómo se compara con una ruta.
//!
//! Comodines: `*` (cualquier cosa menos `/`), `**` (cualquier cosa, `/` incluida; una racha de dos o
//! más asteriscos es un solo `**`) y `?` (un carácter que no sea `/`). `**/` (con su barra) casa CERO
//! o más directorios, como en `.gitignore`. Todo lo demás es literal:
//! `.`, `+`, `(`, `[`, `{`... se escapan al traducir, de modo que un patrón nunca puede colar sintaxis
//! de expresión regular. Por la misma razón el motor traduce el patrón y no lo recibe tal cual.
//!
//! Semántica de coincidencia (decisión cerrada del encargo):
//! - siempre total, nunca parcial, y sin distinguir mayúsculas (los sistemas de ficheros de
//!   Windows y macOS no las distinguen y el cliente puede escribir la ruta con otra caja);
//! - la ruta se normaliza cambiando `\` por `/` ([`RutaNormalizada`]);
//! - un patrón SIN `/` se compara entero con el último componente de la ruta (`*.rs` casa
//!   `src/main.rs`);
//! - un patrón CON `/` se compara con la ruta entera con un `**/` implícito delante: casa si es la
//!   ruta completa o un sufijo que empieza en frontera de componente (`src/*.rs` casa
//!   `c:/p/src/a.rs` y no `c:/p/xsrc/a.rs`).
//!
//! Ejemplos de `**`: `src/**/*.php` casa `src/c.php` y `src/a/b/c.php` pero no `xsrc/c.php`; `**/*.rs`
//! casa `main.rs` en la raíz y a cualquier profundidad; `src/**` casa todo lo que cuelga de `src/`
//! (la ruta `.../src/` con la barra final y su contenido) pero NO la ruta `.../src` a secas, porque
//! tras `src` el patrón exige la `/`.
//!
//! Puerta pública: [`PatronDeFichero`], [`RutaNormalizada`] y las constantes de tope.

use super::{error_de_capas, recortado};
use crate::error::{ErrorAlmacen, ErrorRegex, MotivoCapas};
use crate::regex::Regex;

/// Longitud máxima de un patrón, en caracteres.
pub const PATRON_MAX: usize = 200;

/// Pasos máximos de una comparación. Un patrón son a lo sumo 200 caracteres y una ruta, unas
/// decenas: el motor gasta del orden de miles de pasos. El tope (muy por debajo del
/// predeterminado de 20 millones) existe para que un patrón con muchos `*` sobre una ruta hostil
/// (retroceso catastrófico) falle en milisegundos, que es lo que el freno de escritura puede
/// permitirse en cada llamada, y no se cuelgue.
pub const LIMITE_PASOS: u64 = 1_000_000;

/// Ruta con las barras unificadas (`\` pasa a `/`) y el inicio de su último componente. Existe para
/// normalizar UNA vez por consulta aunque haya muchas capas y patrones, y para que nadie compare
/// una ruta sin normalizar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RutaNormalizada {
    completa: String,
    inicio_del_fichero: usize,
}

impl RutaNormalizada {
    /// Normaliza `ruta`. No valida nada: cualquier texto es una ruta posible (viene de un hook) y
    /// uno raro simplemente no casará.
    pub fn nueva(ruta: &str) -> RutaNormalizada {
        let completa = ruta.replace('\\', "/");
        // `rfind('/')` devuelve el índice de un byte ASCII: sumarle 1 cae siempre en frontera de
        // carácter.
        let inicio_del_fichero = completa.rfind('/').map_or(0, |i| i + 1);
        RutaNormalizada {
            completa,
            inicio_del_fichero,
        }
    }

    /// La ruta entera, con `/`.
    pub fn completa(&self) -> &str {
        &self.completa
    }

    /// El último componente (el nombre del fichero); vacío si la ruta acaba en `/`.
    pub fn fichero(&self) -> &str {
        self.completa
            .get(self.inicio_del_fichero..)
            .unwrap_or_default()
    }
}

/// Un patrón de fichero válido y ya compilado. Los campos son privados porque protegen la
/// invariante «`regex` es la traducción de `texto`».
#[derive(Debug, Clone)]
pub struct PatronDeFichero {
    texto: String,
    regex: Regex,
    /// ¿Se compara con la ruta entera (el patrón lleva `/`) o solo con el nombre del fichero?
    con_barra: bool,
}

impl PartialEq for PatronDeFichero {
    fn eq(&self, otro: &Self) -> bool {
        // La traducción es función del texto: comparar el texto basta (y `Regex` no es `Eq`).
        self.texto == otro.texto
    }
}

impl Eq for PatronDeFichero {}

impl PatronDeFichero {
    /// Valida `texto` y lo traduce.
    ///
    /// # Errors
    ///
    /// [`MotivoCapas::PatronInvalido`] si está vacío, pasa de [`PATRON_MAX`] caracteres o lleva
    /// `\` o caracteres de control; [`MotivoCapas::PatronNoCompila`] si el motor de expresiones
    /// regulares rechazara la traducción (no debería: la traducción solo emite sintaxis conocida).
    pub fn nuevo(texto: &str) -> Result<PatronDeFichero, ErrorAlmacen> {
        let invalido = |detalle| {
            error_de_capas(MotivoCapas::PatronInvalido {
                patron: recortado(texto),
                detalle,
            })
        };
        if texto.is_empty() {
            return Err(invalido("está vacío"));
        }
        if texto.chars().count() > PATRON_MAX {
            return Err(invalido("tiene más de 200 caracteres"));
        }
        if texto.contains('\\') {
            return Err(invalido("se escribe con `/`, no con `\\`"));
        }
        if texto.chars().any(char::is_control) {
            return Err(invalido("lleva caracteres de control"));
        }
        let con_barra = texto.contains('/');
        let regex = Regex::nueva(&traducir(texto, con_barra), "i")
            .map_err(|e| {
                error_de_capas(MotivoCapas::PatronNoCompila {
                    patron: recortado(texto),
                    detalle: e.to_string(),
                })
            })?
            .con_limite_pasos(LIMITE_PASOS);
        Ok(PatronDeFichero {
            texto: texto.to_owned(),
            regex,
            con_barra,
        })
    }

    /// El patrón tal como se escribió.
    pub fn como_texto(&self) -> &str {
        &self.texto
    }

    /// ¿Casa con `ruta`? Ver la semántica en la cabecera del módulo.
    ///
    /// # Errors
    ///
    /// [`MotivoCapas::LimiteDePasos`] si la comparación agota [`LIMITE_PASOS`] (no se pudo decidir);
    /// [`MotivoCapas::PatronNoCompila`] ante cualquier otro fallo del motor.
    pub fn casa(&self, ruta: &RutaNormalizada) -> Result<bool, ErrorAlmacen> {
        let objetivo = if self.con_barra {
            ruta.completa()
        } else {
            ruta.fichero()
        };
        self.regex.coincide(objetivo).map_err(|e| {
            error_de_capas(match e {
                ErrorRegex::LimitePasos { limite } => MotivoCapas::LimiteDePasos {
                    patron: recortado(&self.texto),
                    limite,
                },
                otro => MotivoCapas::PatronNoCompila {
                    patron: recortado(&self.texto),
                    detalle: otro.to_string(),
                },
            })
        })
    }
}

/// Glob → fuente de expresión regular, anclada de punta a punta.
///
/// Una racha de asteriscos se colapsa: `**` y `***` significan lo mismo y encadenar cuantificadores
/// idénticos solo multiplicaría el retroceso sin cambiar lo que casa.
fn traducir(glob: &str, con_barra: bool) -> String {
    // `[\s\S]` y no `.`: el punto del motor no casa terminadores de línea y «cualquier cosa» tiene
    // que incluirlos.
    let mut fuente = String::from(if con_barra { "^(?:[\\s\\S]*/)?" } else { "^" });
    let mut caracteres = glob.chars().peekable();
    while let Some(c) = caracteres.next() {
        match c {
            '*' => {
                let mut racha = 1;
                while caracteres.next_if_eq(&'*').is_some() {
                    racha += 1;
                }
                fuente.push_str(if racha == 1 {
                    "[^/]*"
                } else if caracteres.next_if_eq(&'/').is_some() {
                    // `**/` consume su barra y casa cero o más directorios: sin esto,
                    // `src/**/*.php` no casaría `src/c.php` (la barra tendría que aparecer dos
                    // veces) y `**/*.rs` no casaría `main.rs` en la raíz.
                    "(?:[\\s\\S]*/)?"
                } else {
                    "[\\s\\S]*"
                });
            }
            '?' => fuente.push_str("[^/]"),
            // Sintaxis de expresión regular: se escapa para que sea el carácter literal.
            '\\' | '^' | '$' | '.' | '|' | '+' | '(' | ')' | '[' | ']' | '{' | '}' => {
                fuente.push('\\');
                fuente.push(c);
            }
            literal => fuente.push(literal),
        }
    }
    fuente.push('$');
    fuente
}
