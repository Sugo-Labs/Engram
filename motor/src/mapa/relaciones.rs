//! Relaciones del mapa: las cuatro clases de arista entre Sparks y cuánto pesa cada par al colocar.
//!
//! Único dueño de qué cuenta como relación (cuáles son fuertes, cuántas veces hay que recordar dos
//! Sparks juntos para que cuenten), de su nombre en la frontera JSON y de su peso. La lectura del
//! grafo (`almacen::grafo`) pide aquí el mínimo y la colocación pide aquí los pesos; ninguna de
//! las dos decide por su cuenta.
//!
//! Los valores numéricos son constantes con nombre porque se afinarán con el corpus real.
//!
//! Puerta pública: [`ClaseRelacion`], las constantes de peso y las funciones `peso_*` y
//! [`combinar_pesos`].

/// Las clases de relación que el motor teje entre dos Sparks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ClaseRelacion {
    /// Parecido semántico trigger contra trigger (`memory_semantic_edges`).
    Parecido,
    /// Hermanas declaradas al guardar (`memory_sibling_edges`).
    Hermanas,
    /// Recordados juntos: co-recall repetido (`memory_corecall`).
    Juntas,
    /// Entidad compartida (`memory_edges`); débil: sirve para colocar, no se pinta de entrada.
    Entidad,
}

impl ClaseRelacion {
    /// Todas las clases, en el orden en que se presentan.
    pub const TODAS: [ClaseRelacion; 4] = [
        ClaseRelacion::Parecido,
        ClaseRelacion::Hermanas,
        ClaseRelacion::Juntas,
        ClaseRelacion::Entidad,
    ];

    /// Las tres clases que se pintan de entrada; la de entidad compartida es la única débil.
    pub const fn es_fuerte(self) -> bool {
        !matches!(self, ClaseRelacion::Entidad)
    }

    /// Nombre de la clase en la frontera JSON (único sitio donde vive ese texto).
    pub const fn nombre(self) -> &'static str {
        match self {
            ClaseRelacion::Parecido => "parecido",
            ClaseRelacion::Hermanas => "hermanas",
            ClaseRelacion::Juntas => "juntas",
            ClaseRelacion::Entidad => "entidad",
        }
    }
}

/// Veces mínimas que dos Sparks han de recordarse juntos para contar como relación: una sola
/// coincidencia es ruido (las marcas de una vez se podan, `podar_corecall`).
pub const MINIMO_VECES_JUNTAS: i64 = 2;

/// Peso de un par de hermanas: declaración explícita, casi tan fuerte como un parecido alto.
pub const PESO_HERMANAS: f64 = 0.9;

/// Veces juntos a partir de las cuales el peso llega al tope.
pub const VECES_PARA_PESO_MAXIMO: f64 = 5.0;

/// Techo del peso de la entidad compartida: es una señal débil y 26.000 pares no deben apelmazar
/// el mapa.
pub const PESO_MAXIMO_ENTIDAD: f64 = 0.25;

/// Tope del peso total de un par, sumadas todas sus clases.
pub const PESO_MAXIMO_PAR: f64 = 1.0;

/// Recorta a `[0, 1]`; un valor no finito pesa 0 (regla de datos no fiables: una similitud
/// corrupta en la base no puede contaminar las fuerzas de la colocación con un `NaN`).
fn unidad(x: f64) -> f64 {
    if x.is_finite() {
        x.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Peso de un par por parecido: su similitud, recortada a `[0, 1]`.
pub fn peso_parecido(similitud: f64) -> f64 {
    unidad(similitud)
}

/// Peso de un par de hermanas.
pub const fn peso_hermanas() -> f64 {
    PESO_HERMANAS
}

/// Peso de un par recordado juntos `veces` veces: `veces / 5` con tope 1.
pub fn peso_juntas(veces: u32) -> f64 {
    unidad(f64::from(veces) / VECES_PARA_PESO_MAXIMO)
}

/// Peso de un par por entidad compartida, hasta [`PESO_MAXIMO_ENTIDAD`].
///
/// `rareza` es el IDF de la entidad más rara que comparten y `rareza_maxima` el mayor IDF posible
/// (una entidad en un solo Spark), que da quien calculó la rareza. Una entidad única da el techo
/// y una que está en casi todos, casi cero. Si la escala no es finita o no es positiva pesa 0.
pub fn peso_entidad(rareza: f64, rareza_maxima: f64) -> f64 {
    if !(rareza_maxima.is_finite() && rareza_maxima > 0.0) {
        return 0.0;
    }
    PESO_MAXIMO_ENTIDAD * unidad(rareza / rareza_maxima)
}

/// Suma los pesos de las clases de un mismo par con tope [`PESO_MAXIMO_PAR`]. Cada sumando no
/// finito cuenta 0.
pub fn combinar_pesos(pesos: impl IntoIterator<Item = f64>) -> f64 {
    pesos
        .into_iter()
        .map(unidad)
        .sum::<f64>()
        .min(PESO_MAXIMO_PAR)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::grafo::idf_por_frecuencia;

    fn casi(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-12
    }

    #[test]
    fn solo_entidad_es_debil_y_los_nombres_son_los_de_la_frontera() {
        let fuertes: Vec<&str> = ClaseRelacion::TODAS
            .iter()
            .filter(|c| c.es_fuerte())
            .map(|c| c.nombre())
            .collect();
        assert_eq!(fuertes, ["parecido", "hermanas", "juntas"]);
        assert_eq!(ClaseRelacion::Entidad.nombre(), "entidad");
        assert!(!ClaseRelacion::Entidad.es_fuerte());
    }

    #[test]
    fn pesos_de_partida() {
        assert!(casi(peso_parecido(0.83), 0.83));
        assert!(casi(peso_hermanas(), 0.9));
        assert!(casi(peso_juntas(2), 0.4));
        assert!(casi(peso_juntas(5), 1.0));
        assert!(casi(peso_juntas(40), 1.0));
        assert_eq!(MINIMO_VECES_JUNTAS, 2);
    }

    #[test]
    fn la_entidad_compartida_va_de_cero_al_techo_segun_su_rareza() {
        let n = 1000.0_f64;
        // Una entidad en un solo Spark es la más rara: techo.
        let unica = idf_por_frecuencia(n, Some(1));
        assert!(casi(peso_entidad(unica, unica), PESO_MAXIMO_ENTIDAD));
        // Una presente en todos no distingue nada.
        let omnipresente = idf_por_frecuencia(n, Some(1000));
        assert!(casi(peso_entidad(omnipresente, unica), 0.0));
        let media = peso_entidad(idf_por_frecuencia(n, Some(30)), unica);
        assert!(media > 0.0 && media < PESO_MAXIMO_ENTIDAD);
        // Con N = 1 la escala es 0: no hay con qué normalizar.
        let sin_escala = idf_por_frecuencia(1.0, Some(1));
        assert!(peso_entidad(unica, sin_escala).abs() < f64::EPSILON);
        assert!(peso_entidad(unica, -1.0).abs() < f64::EPSILON);
    }

    #[test]
    fn un_par_con_varias_clases_suma_con_tope_uno() {
        assert!(casi(combinar_pesos([0.5, 0.25]), 0.75));
        assert!(casi(combinar_pesos([0.9, 0.9, 0.25]), 1.0));
        assert!(casi(combinar_pesos([]), 0.0));
    }

    #[test]
    fn un_valor_no_finito_pesa_cero() {
        for malo in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(casi(peso_parecido(malo), 0.0));
            assert!(casi(peso_entidad(malo, 6.9), 0.0));
            assert!(casi(combinar_pesos([malo, 0.3]), 0.3));
        }
        assert!(casi(peso_entidad(1.0, f64::NAN), 0.0));
        assert!(casi(peso_parecido(-0.2), 0.0));
        assert!(casi(peso_parecido(1.7), 1.0));
    }
}
