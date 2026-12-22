//! Corte de un texto de preferencia en frases y comparación de dos textos por frases.
//!
//! Dueño ÚNICO de qué es «una frase»: de él salen las líneas que se quitan y se añaden en el antes
//! y después. El corte es determinista y, ante la duda, deja la frase más larga: solo separa en un
//! salto de línea o tras un punto, interrogación o exclamación seguidos de espacio y de algo que
//! abre frase (mayúscula, `«`, `¿`, `¡`, comillas o paréntesis). Nunca dentro de comillas
//! invertidas, ni tras una abreviatura o el número de una lista.
//!
//! Puerta pública: [`partir`], [`Frase`], [`Cambio`] y [`comparar`].

/// Abreviaturas que no cierran frase aunque las siga una mayúscula (en minúsculas, sin el punto).
const ABREVIATURAS: [&str; 16] = [
    "ej", "sr", "sra", "srta", "dr", "dra", "etc", "vs", "núm", "art", "cap", "pág", "aprox",
    "fig", "ud", "uds",
];

/// Una frase de un texto.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Frase<'a> {
    /// La frase sin los espacios de sus extremos.
    pub texto: &'a str,
    /// Los espacios y saltos que la separan de la siguiente (vacío en la última).
    pub separador: &'a str,
}

impl Frase<'_> {
    /// Forma con la que se compara: los espacios no cambian una frase.
    fn clave(&self) -> String {
        normalizado(self.texto)
    }
}

/// El texto con cada racha de espacios y saltos reducida a un espacio.
pub(super) fn normalizado(texto: &str) -> String {
    texto.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// ¿Puede empezar una frase con `c`?
fn abre_frase(c: char) -> bool {
    c.is_uppercase() || matches!(c, '«' | '¿' | '¡' | '"' | '(' | '`' | '*')
}

/// ¿El punto que cierra `antes` es de una abreviatura o del número de una lista?
fn punto_que_no_cierra(antes: &str) -> bool {
    let linea = antes.rsplit('\n').next().unwrap_or(antes);
    let palabra = linea
        .rsplit(|c: char| !c.is_alphanumeric())
        .next()
        .unwrap_or_default();
    if palabra.is_empty() {
        return false;
    }
    // «1. Algo» al principio de una línea es el número de la lista, no el final de una frase.
    let numero_de_lista =
        palabra.chars().all(|c| c.is_ascii_digit()) && linea.trim_start() == palabra;
    numero_de_lista
        || palabra.chars().count() == 1 && palabra.chars().all(char::is_alphabetic)
        || ABREVIATURAS.contains(&palabra.to_lowercase().as_str())
}

/// Las frases de `texto`, en orden. No se pierde nada: cada carácter que no es espacio está en
/// exactamente una.
pub(super) fn partir(texto: &str) -> Vec<Frase<'_>> {
    let mut frases = Vec::new();
    let texto = texto.trim();
    let mut inicio = 0;
    let mut en_codigo = false;
    let mut anterior: Option<(usize, char)> = None;
    let mut resto = texto.char_indices().peekable();
    while let Some((i, c)) = resto.next() {
        if c == '`' {
            en_codigo = !en_codigo;
        }
        if en_codigo || !c.is_whitespace() {
            anterior = Some((i, c));
            continue;
        }
        // Toda la racha de espacios se mira junta.
        let mut salto = c == '\n';
        let mut fin = i + c.len_utf8();
        while let Some(&(j, d)) = resto.peek() {
            if !d.is_whitespace() {
                break;
            }
            salto |= d == '\n';
            fin = j + d.len_utf8();
            resto.next();
        }
        let hasta = &texto[inicio..i];
        let cuerpo = hasta.trim_end_matches([')', '»', '"', '`', '*']);
        let termina = match cuerpo.chars().next_back() {
            Some('.') => !punto_que_no_cierra(&cuerpo[..cuerpo.len() - 1]),
            Some('!' | '?' | '…') => true,
            _ => false,
        };
        let abre = texto[fin..].chars().next().is_some_and(abre_frase);
        if anterior.is_some() && (salto || termina && abre) {
            frases.push(Frase {
                texto: hasta,
                separador: &texto[i..fin],
            });
            inicio = fin;
        }
    }
    if inicio < texto.len() {
        frases.push(Frase {
            texto: &texto[inicio..],
            separador: "",
        });
    }
    frases
}

/// Un cambio entre dos textos.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Cambio<'a> {
    /// Frase del texto viejo que no está en su sitio en el nuevo.
    Quitada(&'a str),
    /// Frase del texto nuevo que no estaba en ese sitio en el viejo.
    Anadida(&'a str),
}

/// Las frases quitadas y añadidas para ir de `antes` a `despues`, en el orden del texto, y si
/// además cambian espacios o saltos entre frases que siguen juntas. Lo común es la subsecuencia más
/// larga; una frase movida sale como quitada y añadida.
pub(super) fn comparar<'a>(antes: &'a str, despues: &'a str) -> (Vec<Cambio<'a>>, bool) {
    let (a, d) = (partir(antes), partir(despues));
    let claves_a: Vec<String> = a.iter().map(Frase::clave).collect();
    let claves_d: Vec<String> = d.iter().map(Frase::clave).collect();
    // largo[i][j]: subsecuencia común más larga de a[i..] y d[j..].
    let mut largo = vec![vec![0_usize; d.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..d.len()).rev() {
            largo[i][j] = if claves_a[i] == claves_d[j] {
                largo[i + 1][j + 1] + 1
            } else {
                largo[i + 1][j].max(largo[i][j + 1])
            };
        }
    }
    let mut cambios = Vec::new();
    let mut espacios = false;
    let mut comun: Option<(usize, usize)> = None;
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < d.len() {
        if i < a.len() && j < d.len() && claves_a[i] == claves_d[j] {
            espacios |= a[i].texto != d[j].texto
                || comun.is_some_and(|(pi, pj)| {
                    pi + 1 == i && pj + 1 == j && a[pi].separador != d[pj].separador
                });
            comun = Some((i, j));
            i += 1;
            j += 1;
        } else if i < a.len() && (j == d.len() || largo[i + 1][j] >= largo[i][j + 1]) {
            cambios.push(Cambio::Quitada(a[i].texto));
            i += 1;
        } else {
            cambios.push(Cambio::Anadida(d[j].texto));
            j += 1;
        }
    }
    (cambios, espacios)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn textos(t: &str) -> Vec<&str> {
        partir(t).iter().map(|f| f.texto).collect()
    }

    #[test]
    fn corta_frases_sin_partir_abreviaturas_numeros_rutas_ni_codigo() {
        assert_eq!(
            textos("Uno. Dos? Tres!\nCuatro sin punto\n\n- Cinco"),
            ["Uno.", "Dos?", "Tres!", "Cuatro sin punto", "- Cinco"]
        );
        for entera in [
            "Vale p. ej. Rust y etc. Python",
            "Lo pide el Sr. García hoy",
            "La versión 1.29 vive en recursos/adn.json sin más",
            "Usa `a. B; c.\nD` tal cual",
            "1. Primero lo primero",
            "Termina. y sigue en minúscula",
        ] {
            assert_eq!(textos(entera), [entera]);
        }
        assert_eq!(
            textos("Usa `x.`. Luego sigue."),
            ["Usa `x.`.", "Luego sigue."]
        );
        assert_eq!(textos("(Ver nota.) Después."), ["(Ver nota.)", "Después."]);
    }

    #[test]
    fn comparar_da_solo_lo_que_cambia_en_el_orden_del_texto() {
        let (c, espacios) = comparar("Uno. Dos. Tres.", "Uno. Otra. Tres. Cuatro.");
        assert_eq!(
            c,
            [
                Cambio::Quitada("Dos."),
                Cambio::Anadida("Otra."),
                Cambio::Anadida("Cuatro.")
            ]
        );
        assert!(!espacios);
        let (c, espacios) = comparar("Uno. Dos. Tres.", "Uno.\nDos. Tres.");
        assert!(c.is_empty() && espacios);
    }

    /// Generador determinista (congruencial) para variar las ediciones sin dependencias.
    struct Azar(u64);
    impl Azar {
        fn menor_que(&mut self, n: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (self.0 >> 33) as usize % n
        }
    }

    /// Lo enseñado basta para rehacer el «después»: sus frases son las del «antes», menos las
    /// quitadas, más las añadidas; y lo que sigue mantiene el orden.
    #[test]
    fn el_despues_se_reconstruye_del_antes_y_de_lo_ensenado() {
        const PIEZAS: [&str; 8] = [
            "Uno.",
            "Dos con `a. B`.",
            "Tres p. ej. Así.",
            "¿Cuatro?",
            "Cinco 1.5 y src/x.rs.",
            "Permitido: seis.",
            "- siete",
            "Ocho!",
        ];
        const SEPARADORES: [&str; 3] = [" ", "\n", "\n\n"];
        let mut azar = Azar(7);
        for _ in 0..2_000 {
            let texto = |azar: &mut Azar| {
                let mut t = String::new();
                for _ in 0..1 + azar.menor_que(7) {
                    t.push_str(PIEZAS[azar.menor_que(PIEZAS.len())]);
                    t.push_str(SEPARADORES[azar.menor_que(SEPARADORES.len())]);
                }
                t
            };
            let (antes, despues) = (texto(&mut azar), texto(&mut azar));
            let (cambios, _) = comparar(&antes, &despues);
            let claves = |t: &str| partir(t).iter().map(Frase::clave).collect::<Vec<_>>();
            let mut comun_a = claves(&antes);
            let mut comun_d = claves(&despues);
            // Las quitadas salen del «antes» y las añadidas del «después», en orden.
            let (mut ia, mut id) = (0, 0);
            for c in &cambios {
                let (lista, desde, frase) = match c {
                    Cambio::Quitada(f) => (&mut comun_a, &mut ia, f),
                    Cambio::Anadida(f) => (&mut comun_d, &mut id, f),
                };
                let p = *desde
                    + lista[*desde..]
                        .iter()
                        .position(|x| *x == normalizado(frase))
                        .unwrap_or_else(|| panic!("{frase:?} no está: {antes:?} -> {despues:?}"));
                lista.remove(p);
                *desde = p;
            }
            // Con frases repetidas puede haberse quitado otra copia igual: se comparan los restos.
            comun_a.sort();
            comun_d.sort();
            assert_eq!(comun_a, comun_d, "{antes:?} -> {despues:?}");
        }
    }
}
