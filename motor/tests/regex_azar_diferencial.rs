//! Patrones AL AZAR dentro de la gramatica soportada, contra Node.
//!
//! 20.000 patrones pequenos (profundidad acotada, textos de hasta 11 caracteres: un patron
//! con cuantificadores anidados cuesta a Node 0,3 s con 17 y el motor agota su tope de pasos;
//! no es una diferencia de resultado sino de presupuesto. Cuantificadores anidados a lo sumo
//! dos veces para que Node no se cuelgue) con 8 entradas cada uno, banderas `i`/`m`
//! al azar. Para cada texto se compara `exec` (texto, prefijo, grupos), todas las
//! coincidencias, `replace` con y sin `g` y `split`. Semilla fija. El alfabeto mezcla
//! ASCII con las letras donde el pliegue de `i` de JavaScript tiene excepciones
//! (`ß`, `ſ`, signo Kelvin, sigmas, digrafos, `İ`, `ı`...) y terminadores de linea.
//!
//! Oráculo CONGELADO: `tests/datos/regex_azar_diferencial_node.json`, grabado el 2026-12-10 con `congelar_llamadas.mjs`
//! (Node 24) a partir de las entradas de esta misma prueba (semilla fija `0x5EED_2026_1128`, la misma en cada pasada). Ya no lanza `node`; tras borrarlo el
//! JSON se mantiene como los vectores del instalador (D-369): se edita a propósito revisando el diff.
//! Plataforma: independiente.

mod comun;
mod regex_comun;

use comun::Azar;
use regex_comun::{diferencial_por_lotes, Caso};

const ALFABETO: [&str; 38] = [
    "a", "b", "c", "A", "B", "C", "k", "K", "1", "2", "_", " ", "-", ".", "!", "é", "É", "ñ", "Ñ",
    "ß", "ſ", "\u{212a}", "σ", "ς", "Σ", "ǆ", "ǅ", "Ǆ", "İ", "ı", "µ", "Μ", "ÿ", "Ÿ", "\n", "\r",
    "\u{2028}", "\u{a0}",
];

/// Rangos de clase: ASCII y bloques con caracteres de pliegue especial.
const RANGOS: [(&str, &str); 10] = [
    ("a", "z"),
    ("A", "Z"),
    ("0", "9"),
    ("a", "k"),
    ("B", "K"),
    ("é", "ü"),
    ("\u{100}", "\u{17f}"),
    ("\u{370}", "\u{3ff}"),
    ("\u{1c4}", "\u{1cc}"),
    ("\u{2100}", "\u{213f}"),
];

struct Generador<'a> {
    azar: &'a mut Azar,
    /// Literales usados: base de los textos de prueba.
    literales: Vec<String>,
}

impl Generador<'_> {
    fn literal_fuera_de_clase(&mut self) -> String {
        let c = *self.azar.elegir(&ALFABETO);
        self.literales.push(c.to_string());
        if c == "." {
            "\\.".to_string()
        } else {
            c.to_string()
        }
    }

    fn escape_de_clase(&mut self) -> &'static str {
        self.azar
            .elegir(&["\\d", "\\w", "\\s", "\\D", "\\W", "\\S"])
    }

    fn clase(&mut self) -> String {
        let mut s = String::from("[");
        if self.azar.chance(30) {
            s.push('^');
        }
        let n = self.azar.hasta(4);
        for k in 0..=n {
            match self.azar.hasta(10) {
                0..=3 => {
                    let c = *self.azar.elegir(&ALFABETO);
                    self.literales.push(c.to_string());
                    s.push_str(&match c {
                        "-" => "\\-".to_string(),
                        "." => ".".to_string(),
                        otro => otro.to_string(),
                    });
                }
                4..=6 => {
                    let (a, b) = *self.azar.elegir(&RANGOS);
                    self.literales.push(a.to_string());
                    self.literales.push(b.to_string());
                    s.push_str(a);
                    s.push('-');
                    s.push_str(b);
                }
                7 | 8 => s.push_str(self.escape_de_clase()),
                _ => {
                    // Guion literal en el borde de la clase (Anexo B) o al lado de un escape.
                    if k == 0 {
                        s.push('-');
                    } else {
                        s.push_str("\\d-x");
                    }
                }
            }
        }
        s.push(']');
        s
    }

    fn cuantificador(&mut self) -> String {
        let mut q = match self.azar.hasta(7) {
            0 | 1 => "*".to_string(),
            2 | 3 => "+".to_string(),
            4 => "?".to_string(),
            5 => format!("{{{}}}", self.azar.hasta(4)),
            _ => {
                let a = self.azar.hasta(3);
                if self.azar.chance(40) {
                    format!("{{{a},}}")
                } else {
                    format!("{{{a},{}}}", a + self.azar.hasta(3))
                }
            }
        };
        if self.azar.chance(30) {
            q.push('?');
        }
        q
    }

    /// `cuant`: cuantificadores anidados que envuelven este punto; con 2 no se permiten mas,
    /// para que Node (que tambien retrocede) no tarde con textos de 14 caracteres.
    /// `capturas`: false dentro de un retroceso (el motor no las soporta alli).
    fn atomo(&mut self, prof: usize, cuant: usize, capturas: bool) -> (String, bool) {
        // (el segundo valor del resultado indica si admite cuantificador)
        let tope = if prof >= 3 { 7 } else { 12 };
        match self.azar.hasta(tope) {
            0..=2 => (self.literal_fuera_de_clase(), true),
            3 => (".".to_string(), true),
            4 => (self.escape_de_clase().to_string(), true),
            5 => (self.clase(), true),
            6 => match self.azar.hasta(8) {
                0 => ("^".to_string(), false),
                1 => ("$".to_string(), false),
                2 => ("\\b".to_string(), false),
                3 => ("\\B".to_string(), false),
                4 => ("\\n".to_string(), true),
                5 => ("\\x41".to_string(), true),
                6 => ("\\u00e9".to_string(), true),
                _ => (
                    self.azar
                        .elegir(&["\\a", "\\/", "{x", "}", "]", "\\-", "\\cJ", "\\x4"])
                        .to_string(),
                    false,
                ),
            },
            7 | 8 => {
                let interior = self.disyuncion(prof + 1, cuant, capturas);
                if capturas && self.azar.chance(60) {
                    (format!("({interior})"), true)
                } else {
                    (format!("(?:{interior})"), true)
                }
            }
            9 => {
                let interior = self.disyuncion(prof + 1, cuant, capturas);
                (
                    format!(
                        "(?{}{interior})",
                        if self.azar.chance(50) { '=' } else { '!' }
                    ),
                    false,
                )
            }
            _ => {
                let interior = self.disyuncion(prof + 1, cuant, false);
                (
                    format!(
                        "(?<{}{interior})",
                        if self.azar.chance(50) { '=' } else { '!' }
                    ),
                    false,
                )
            }
        }
    }

    fn termino(&mut self, prof: usize, cuant: usize, capturas: bool) -> String {
        let quiere = cuant < 2 && self.azar.chance(35);
        let (atomo, cuantificable) = self.atomo(prof, cuant + usize::from(quiere), capturas);
        // Dentro de un retroceso (capturas == false) no se cuantifican grupos: el motor prueba
        // cada inicio posible hacia delante y un cuerpo con cuantificadores anidados cuesta
        // exponencialmente mas que el recorrido hacia atras de V8 (limite de pasos, no un
        // resultado distinto). Los retrocesos con cuantificadores simples si se cubren.
        let es_grupo = atomo.starts_with('(');
        if quiere && cuantificable && (capturas || !es_grupo) {
            format!("{atomo}{}", self.cuantificador())
        } else {
            atomo
        }
    }

    fn secuencia(&mut self, prof: usize, cuant: usize, capturas: bool) -> String {
        let n = 1 + self.azar.hasta(if prof == 0 { 5 } else { 3 });
        (0..n)
            .map(|_| self.termino(prof, cuant, capturas))
            .collect()
    }

    fn disyuncion(&mut self, prof: usize, cuant: usize, capturas: bool) -> String {
        let ramas = if self.azar.chance(25) {
            2 + self.azar.hasta(2)
        } else {
            1
        };
        (0..ramas)
            .map(|_| {
                if self.azar.chance(6) {
                    String::new()
                } else {
                    self.secuencia(prof, cuant, capturas)
                }
            })
            .collect::<Vec<_>>()
            .join("|")
    }
}

fn texto_al_azar(azar: &mut Azar, literales: &[String]) -> String {
    let n = azar.hasta(12);
    let mut t = String::new();
    for _ in 0..n {
        if !literales.is_empty() && azar.chance(70) {
            t.push_str(azar.elegir(literales));
        } else {
            t.push_str(azar.elegir(&ALFABETO));
        }
    }
    t
}

#[test]
fn veinte_mil_patrones_al_azar_coinciden_con_node() {
    let mut azar = Azar::new(0x5EED_2026_1128);
    let mut casos = Vec::with_capacity(20_000);
    for n in 0..20_000 {
        let mut g = Generador {
            azar: &mut azar,
            literales: Vec::new(),
        };
        let patron = g.disyuncion(0, 0, true);
        let literales = std::mem::take(&mut g.literales);
        let banderas = match azar.hasta(10) {
            0..=3 => "i",
            4 => "m",
            5 => "im",
            _ => "",
        };
        let textos = (0..8)
            .map(|_| texto_al_azar(&mut azar, &literales))
            .collect();
        casos.push(Caso {
            origen: format!("azar#{n}"),
            patron,
            banderas: banderas.to_string(),
            textos,
            plantillas: vec!["<$&|$1|$2>".into(), "$`/$'/$$/$0/$3".into()],
        });
    }
    let informe = diferencial_por_lotes("regex_azar_diferencial_node.json", &casos, 1000);
    println!(
        "azar: {} patrones, {} comparaciones, {} de {} textos con coincidencia, {} rechazados por ambos, {} no soportados",
        informe.casos,
        informe.comparaciones,
        informe.textos_con_coincidencia,
        informe.textos,
        informe.rechazados_por_ambos,
        informe.no_soportados.len()
    );
    assert!(
        informe.diferencias.is_empty(),
        "{} diferencias con Node, p. ej.:\n{}",
        informe.diferencias.len(),
        informe
            .diferencias
            .iter()
            .take(8)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
    // El generador solo emite gramatica soportada: nada debe rechazarse ni quedar sin soporte.
    assert!(
        informe.no_soportados.is_empty(),
        "{:?}",
        informe.no_soportados
    );
    assert_eq!(informe.rechazados_por_ambos, 0);
    // Cobertura minima: que los patrones casen con una fraccion razonable de los textos.
    assert!(
        informe.textos_con_coincidencia * 10 > informe.textos,
        "pocas coincidencias"
    );
}
