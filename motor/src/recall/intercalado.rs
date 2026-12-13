//! Intercalado de dos configuraciones de recall, «team-draft» (porte de la mitad determinista de
//! `src/interleave.js`; la regla estadística de decisión vive en [`super::juez`]).
//!
//! Evaluación en línea de DOS configuraciones (brazo A frente a brazo B) sin banco firmado: cada
//! recall real intercala los resultados de ambos brazos, el uso real acredita al brazo que sirvió
//! lo usado y una regla beta-binomial decide sola al acumular muestra. Es un torneo silencioso:
//! en cada consulta A y B «draftean» alternándose sus mejores resultados y el agente no sabe de
//! quién es cada Spark. Si acaba usando más los de B que los de A, B suma un punto.
//!
//! TODO es determinista: el orden del draft sale de un LCG sembrado con el hash de la consulta
//! (nada de azar del sistema), así que es reproducible en pruebas y en reanálisis.
//!
//! Puerta pública: [`es_resultado_primario`], [`semilla_de`], [`intercalar_team_draft`],
//! [`atribuir_victoria_de_consulta`], [`Equipo`], [`Entrelazado`].

use super::piso_adaptativo::ConId;
use std::collections::{BTreeMap, HashSet};

/// Brazo de un experimento.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Equipo {
    /// Brazo A (el statu quo).
    A,
    /// Brazo B (el candidato).
    B,
}

/// ¿Es un resultado del RANKING PRIMARIO (el que compite en el intercalado)? Los primarios llevan
/// el canal primario en `reached_by` (`rrf`, sin etiqueta); las expansiones por grafo van
/// etiquetadas, NO compiten (no tienen similitud ni puntuación primarias) y se reanexan tal cual
/// desde el brazo statu quo.
pub fn es_resultado_primario(alcanzado_por: Option<&str>) -> bool {
    !matches!(
        alcanzado_por,
        Some("entity_expansion") | Some("semantic_expansion")
    )
}

/// Semilla entera de 32 bits a partir de un texto (FNV-1a sobre unidades UTF-16, como el
/// `charCodeAt` de Node): así la misma consulta da la misma semilla en las dos implementaciones.
pub fn semilla_de(texto: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for unidad in texto.encode_utf16() {
        h ^= u32::from(unidad);
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

/// LCG mínimo (Numerical Recipes): generador determinista en [0, 1).
struct Lcg(u32);

impl Lcg {
    fn siguiente(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        f64::from(self.0) / 4_294_967_296.0
    }
}

/// Resultado de [`intercalar_team_draft`].
#[derive(Debug, Clone, PartialEq)]
pub struct Entrelazado<T> {
    /// Lista intercalada.
    pub elementos: Vec<T>,
    /// Qué equipo drafteó cada id, para el registro del canario. La clave es el id como TEXTO
    /// (`String(id)`), igual que la propiedad de un objeto de JavaScript.
    pub equipos: BTreeMap<String, Equipo>,
}

/// Intercala dos listas ordenadas por «team-draft».
///
/// En cada ronda draftea el equipo con menos picks (con empate, una moneda del LCG); cada equipo
/// elige su mejor resultado aún no servido. Los duplicados entre listas se sirven una vez y se
/// acreditan al equipo que los drafteó. Se sirven como mucho `k` resultados.
pub fn intercalar_team_draft<T: ConId + Clone>(
    lista_a: &[T],
    lista_b: &[T],
    k: usize,
    semilla: u32,
) -> Entrelazado<T> {
    let mut azar = Lcg(semilla);
    let mut servidos: HashSet<i64> = HashSet::new();
    let mut elementos: Vec<T> = Vec::new();
    let mut equipos: BTreeMap<String, Equipo> = BTreeMap::new();
    let (mut ia, mut ib, mut picks_a, mut picks_b) = (0usize, 0usize, 0usize, 0usize);

    // Primer elemento de `lista` desde `i` que aún no se ha servido.
    let siguiente = |lista: &[T], mut i: usize, servidos: &HashSet<i64>| {
        while i < lista.len() && servidos.contains(&lista[i].id()) {
            i += 1;
        }
        i
    };

    while elementos.len() < k {
        ia = siguiente(lista_a, ia, &servidos);
        ib = siguiente(lista_b, ib, &servidos);
        let puede_a = ia < lista_a.len();
        let puede_b = ib < lista_b.len();
        if !puede_a && !puede_b {
            break;
        }
        let equipo = if !puede_a {
            Equipo::B
        } else if !puede_b || picks_a < picks_b {
            Equipo::A
        } else if picks_b < picks_a {
            Equipo::B
        } else if azar.siguiente() < 0.5 {
            Equipo::A
        } else {
            Equipo::B
        };
        let elegido = match equipo {
            Equipo::A => &lista_a[ia],
            Equipo::B => &lista_b[ib],
        };
        servidos.insert(elegido.id());
        equipos.insert(elegido.id().to_string(), equipo);
        elementos.push(elegido.clone());
        match equipo {
            Equipo::A => picks_a += 1,
            Equipo::B => picks_b += 1,
        }
    }
    Entrelazado { elementos, equipos }
}

/// Atribución de la victoria de UNA consulta a partir del uso real: cada id usado (marca útil
/// positiva, stub re-pedido...) vota por su equipo y gana la mayoría. Empate o cero señal da
/// `None` (la consulta no puntúa). Los ids se pasan como texto (`String(id)`).
pub fn atribuir_victoria_de_consulta(
    equipos: &BTreeMap<String, Equipo>,
    ids_usados: &[String],
) -> Option<Equipo> {
    let (mut a, mut b) = (0usize, 0usize);
    for id in ids_usados {
        match equipos.get(id) {
            Some(Equipo::A) => a += 1,
            Some(Equipo::B) => b += 1,
            None => {}
        }
    }
    match a.cmp(&b) {
        std::cmp::Ordering::Equal => None,
        std::cmp::Ordering::Greater => Some(Equipo::A),
        std::cmp::Ordering::Less => Some(Equipo::B),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[derive(Clone, Debug, PartialEq)]
    struct R(i64);
    impl ConId for R {
        fn id(&self) -> i64 {
            self.0
        }
    }

    #[test]
    fn la_semilla_es_fnv1a() {
        assert_eq!(semilla_de(""), 0x811c_9dc5);
        assert_eq!(semilla_de("a"), 0xe40c_292c);
    }

    #[test]
    fn alterna_y_no_repite() {
        let a = vec![R(1), R(2), R(3)];
        let b = vec![R(2), R(4)];
        let r = intercalar_team_draft(&a, &b, 10, 7);
        let ids: Vec<i64> = r.elementos.iter().map(|x| x.0).collect();
        assert_eq!(ids.len(), 4);
        assert_eq!(ids.iter().collect::<HashSet<_>>().len(), 4);
        assert_eq!(r.equipos.len(), 4);
    }

    #[test]
    fn atribucion_por_mayoria() {
        let mut e = BTreeMap::new();
        e.insert("1".to_string(), Equipo::A);
        e.insert("2".to_string(), Equipo::B);
        e.insert("3".to_string(), Equipo::B);
        assert_eq!(
            atribuir_victoria_de_consulta(&e, &["2".into(), "3".into(), "1".into()]),
            Some(Equipo::B)
        );
        assert_eq!(
            atribuir_victoria_de_consulta(&e, &["1".into(), "2".into()]),
            None
        );
        assert_eq!(atribuir_victoria_de_consulta(&e, &[]), None);
    }
}
