//! Reparto de una lectura de preferencias en partes que caben bajo el tope de respuesta.
//!
//! DUEÑO ÚNICO de cómo se parte una lectura y de cómo se pide la parte siguiente. Una capa puede
//! pasar del tope (el tope solo se impone al crecer), y el modelo tiene que poder leerla entera:
//! `set_preference` exige haberla repasado, también para reducirla.
//!
//! Invariante: los cuerpos de las partes, uno tras otro, son la lectura entera, sin saltos ni
//! repeticiones. El reparto depende solo del conjunto y del tope, así que dos llamadas sobre la
//! misma revisión parten por el mismo sitio.

use super::{bloques_de_base_e_indice, bloques_de_capa};
use crate::almacen::capas::NombreDeCapa;
use crate::almacen::preferencias::{nombre_visible, Conjunto};

/// Caracteres que cada parte reserva para su apertura y su cierre.
const RESERVA: usize = 400;

/// Qué se lee.
#[derive(Debug, Clone, Copy)]
pub enum Lectura<'a> {
    /// La base más el índice de las demás capas.
    BaseEIndice,
    /// Una capa (`None` = base).
    Capa(Option<&'a NombreDeCapa>),
    /// Una capa en modo repaso, con la cabecera que la precede.
    Repaso {
        /// La capa (`None` = base).
        capa: Option<&'a NombreDeCapa>,
        /// Revisión, lista de capas e instrucciones.
        cabecera: &'a str,
    },
}

impl Lectura<'_> {
    /// Lo que se lee, en trozos que conviene no partir.
    fn bloques(&self, conjunto: &Conjunto) -> Vec<String> {
        match self {
            Lectura::BaseEIndice => bloques_de_base_e_indice(conjunto),
            Lectura::Capa(capa) => bloques_de_capa(conjunto, *capa),
            Lectura::Repaso { capa, cabecera } => {
                let mut bloques = vec![(*cabecera).to_owned()];
                bloques.extend(bloques_de_capa(conjunto, *capa));
                bloques
            }
        }
    }

    /// La llamada exacta que pide la parte `parte` de esta lectura.
    fn llamada(&self, parte: usize) -> String {
        match self {
            Lectura::BaseEIndice => format!("get_preferences(parte: {parte})"),
            Lectura::Capa(capa) => format!(
                "get_preferences(capa: \"{}\", parte: {parte})",
                nombre_visible(*capa)
            ),
            Lectura::Repaso { capa, .. } => format!(
                "get_preferences(capa: \"{}\", repaso: true, parte: {parte})",
                nombre_visible(*capa)
            ),
        }
    }
}

/// Las respuestas que componen `lectura`, cada una de `tope` caracteres como mucho. Si cabe entera
/// es una sola, sin nada añadido.
pub fn render_lectura(conjunto: &Conjunto, lectura: Lectura<'_>, tope: usize) -> Vec<String> {
    let bloques = lectura.bloques(conjunto);
    let medida: usize = bloques.iter().map(|b| largo(b)).sum();
    if medida <= tope {
        return vec![bloques.concat()];
    }
    let cuerpos = repartir(bloques, tope.saturating_sub(RESERVA).max(1));
    let total = cuerpos.len();
    cuerpos
        .into_iter()
        .zip(1..)
        .map(|(cuerpo, n)| {
            let cierre = if n == total {
                format!("[Parte {n} de {total}: es la última.]")
            } else {
                format!(
                    "[Parte {n} de {total}. La lectura NO está completa: pide la siguiente con {}. \
                     Si ahí la revisión es otra, empieza de nuevo por la parte 1.]",
                    lectura.llamada(n + 1)
                )
            };
            format!(
                "**📄 Parte {n} de {total} · revisión {}**\n\n{cuerpo}\n\n{cierre}",
                conjunto.revision
            )
        })
        .collect()
}

/// Agrupa los bloques, en orden, en cuerpos de `cabida` caracteres como mucho.
fn repartir(bloques: Vec<String>, cabida: usize) -> Vec<String> {
    let mut cuerpos = Vec::new();
    let mut actual = String::new();
    let mut medida = 0usize;
    for trozo in bloques.iter().flat_map(|b| trocear(b, cabida)) {
        let n = largo(trozo);
        if medida > 0 && medida.saturating_add(n) > cabida {
            cuerpos.push(std::mem::take(&mut actual));
            medida = 0;
        }
        actual.push_str(trozo);
        medida = medida.saturating_add(n);
    }
    if !actual.is_empty() {
        cuerpos.push(actual);
    }
    cuerpos
}

/// `bloque` entero si cabe; si no, cortado tras un salto de línea o, si una sola línea no cabe, por
/// donde llegue la cabida.
fn trocear(bloque: &str, cabida: usize) -> Vec<&str> {
    let mut trozos = Vec::new();
    let mut resto = bloque;
    while let Some((limite, _)) = resto.char_indices().nth(cabida) {
        let corte = resto[..limite].rfind('\n').map_or(limite, |i| i + 1);
        let (trozo, siguiente) = resto.split_at(corte);
        trozos.push(trozo);
        resto = siguiente;
    }
    if !resto.is_empty() {
        trozos.push(resto);
    }
    trozos
}

fn largo(texto: &str) -> usize {
    texto.chars().count()
}

#[cfg(test)]
mod pruebas {
    use super::super::pruebas::conjunto_con;
    use super::super::{render_base_e_indice, render_capa};
    use super::*;

    /// El cuerpo de una parte, sin su apertura ni su cierre.
    fn cuerpo(parte: &str) -> &str {
        let (_, resto) = parte.split_once("**\n\n").unwrap();
        resto.rsplit_once("\n\n[Parte ").unwrap().0
    }

    fn comprobar(conjunto: &Conjunto, lectura: Lectura<'_>, tope: usize, entera: &str) -> usize {
        let partes = render_lectura(conjunto, lectura, tope);
        assert!(partes.iter().all(|p| largo(p) <= tope));
        let unidas: String = partes.iter().map(|p| cuerpo(p)).collect();
        assert_eq!(unidas, entera);
        partes.len()
    }

    #[test]
    fn lo_que_cabe_sale_igual_que_el_render_en_una_sola_parte() {
        let c = conjunto_con(&[(1, "a", "x"), (2, "b", "y")]);
        let entera = render_capa(&c, None);
        let justo = largo(&entera);
        assert_eq!(render_lectura(&c, Lectura::Capa(None), justo), [entera]);
        assert!(render_lectura(&c, Lectura::Capa(None), justo - 1).len() > 1);
    }

    #[test]
    fn las_partes_unidas_son_la_lectura_entera_y_ninguna_regla_se_corta() {
        let regla = "ñandú con tildes\n".repeat(20);
        let filas: Vec<(i64, &str, &str)> = (1..=94).map(|i| (i, "cuándo", &*regla)).collect();
        let c = conjunto_con(&filas);
        let n = comprobar(&c, Lectura::Capa(None), 4_000, &render_capa(&c, None));
        assert!(n > 5, "{n}");
        comprobar(&c, Lectura::BaseEIndice, 4_000, &render_base_e_indice(&c));
        let cabecera = "cabecera\n---\n";
        let repaso = Lectura::Repaso {
            capa: None,
            cabecera,
        };
        let entera = format!("{cabecera}{}", render_capa(&c, None));
        comprobar(&c, repaso, 4_000, &entera);
        // Cada regla está entera en alguna parte.
        let partes = render_lectura(&c, repaso, 4_000);
        for i in 1..=94 {
            let entrada = format!("**#{i} · cuándo**\n{regla}");
            assert_eq!(partes.iter().filter(|p| p.contains(&entrada)).count(), 1);
        }
    }

    #[test]
    fn una_regla_que_no_cabe_en_una_parte_se_reparte_sin_perder_nada() {
        for regla in ["una línea ñ\n".repeat(500), "ñ".repeat(5_000)] {
            let c = conjunto_con(&[(1, "a", "x"), (2, "larga", &regla), (3, "b", "y")]);
            comprobar(&c, Lectura::Capa(None), 1_000, &render_capa(&c, None));
        }
    }

    #[test]
    fn cada_parte_dice_como_pedir_la_siguiente_y_la_ultima_que_lo_es() {
        let regla = "x".repeat(700);
        let c = conjunto_con(&[(1, "a", &regla), (2, "b", &regla)]);
        let nombre = NombreDeCapa::nuevo("rust").unwrap();
        let de_repaso = |capa| Lectura::Repaso {
            capa,
            cabecera: "c\n",
        };
        assert_eq!(
            de_repaso(Some(&nombre)).llamada(3),
            "get_preferences(capa: \"rust\", repaso: true, parte: 3)"
        );
        for (lectura, llamada) in [
            (Lectura::BaseEIndice, "get_preferences(parte: 2)"),
            (
                Lectura::Capa(None),
                "get_preferences(capa: \"base\", parte: 2)",
            ),
            (
                de_repaso(None),
                "get_preferences(capa: \"base\", repaso: true, parte: 2)",
            ),
        ] {
            let partes = render_lectura(&c, lectura, 1_200);
            assert_eq!(partes.len(), 2);
            assert!(partes[0].contains(llamada), "{}", partes[0]);
            assert!(partes[1].ends_with("[Parte 2 de 2: es la última.]"));
            assert!(partes.iter().all(|p| p.contains("· revisión 0**")));
        }
    }
}
