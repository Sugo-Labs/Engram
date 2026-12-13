//! `texto.normalize('NFD').replace(/[̀-ͯ]/g, '')`: quitar los diacríticos.
//!
//! Por qué existe: la clave de casado del motor (topics, ámbitos de proyecto, entidades del
//! grafo) y la tokenización del boost por topic comparan texto «sin tildes». `std` no trae
//! normalización Unicode y no se admiten dependencias, así que la descomposición canónica
//! vive aquí, una sola vez, con sus datos en `nfd_datos` (generados desde
//! el Unicode del propio Node, que es el oráculo, y comprobados con TODOS los puntos de código
//! en `motor/tests/compat_js_diferencial.rs`).
//!
//! Qué reproduce exactamente: NFD (descomposición canónica + Hangul algorítmico + orden
//! canónico estable de marcas por su clase de combinación) y, después, el borrado del bloque
//! U+0300..U+036F. No compone nunca (NFC no se usa en el motor). El orden canónico se aplica
//! ANTES del borrado, como en JavaScript, porque las marcas borradas separan rachas de marcas
//! que se reordenarían entre sí.
//!
//! Puerta pública: [`sin_marcas_nfd`].

use super::nfd_datos::{DESCOMPOSICION, RANGO_CANONICO};

const SILABA_BASE: u32 = 0xAC00;
const SILABA_FIN: u32 = 0xD7A3;
const L_BASE: u32 = 0x1100;
const V_BASE: u32 = 0x1161;
const T_BASE: u32 = 0x11A7;
const T_CUENTA: u32 = 28;
const N_CUENTA: u32 = 21 * T_CUENTA;

/// Añade a `salida` la descomposición canónica completa de `c`.
///
/// El Hangul no está en la tabla (11.172 sílabas): se descompone con el algoritmo del estándar.
fn descomponer(c: char, salida: &mut Vec<char>) {
    let cp = c as u32;
    if (SILABA_BASE..=SILABA_FIN).contains(&cp) {
        let s = cp - SILABA_BASE;
        let empuja = |salida: &mut Vec<char>, valor: u32| {
            if let Some(ch) = char::from_u32(valor) {
                salida.push(ch);
            }
        };
        empuja(salida, L_BASE + s / N_CUENTA);
        empuja(salida, V_BASE + (s % N_CUENTA) / T_CUENTA);
        let t = T_BASE + s % T_CUENTA;
        if t != T_BASE {
            empuja(salida, t);
        }
        return;
    }
    match DESCOMPOSICION.binary_search_by_key(&cp, |&(origen, _)| origen) {
        Ok(i) => salida.extend(
            DESCOMPOSICION[i]
                .1
                .iter()
                .filter_map(|&d| char::from_u32(d)),
        ),
        Err(_) => salida.push(c),
    }
}

/// Rango de orden canónico de `c`, o 0 si es un «starter» (clase de combinación cero).
fn rango(c: char) -> u8 {
    RANGO_CANONICO
        .binary_search_by_key(&(c as u32), |&(cp, _)| cp)
        .map_or(0, |i| RANGO_CANONICO[i].1)
}

/// `texto.normalize('NFD').replace(/[̀-ͯ]/g, '')` de JavaScript.
///
/// El texto ASCII (el caso casi universal en topics y ámbitos) sale sin recorrer tablas.
pub fn sin_marcas_nfd(texto: &str) -> String {
    if texto.is_ascii() {
        return texto.to_string();
    }
    let mut descompuesto: Vec<char> = Vec::with_capacity(texto.len());
    for c in texto.chars() {
        descomponer(c, &mut descompuesto);
    }
    // Orden canónico: cada racha maximal de marcas (rango > 0) se ordena de forma ESTABLE por su
    // rango; los starters no se mueven.
    let mut inicio = 0;
    while inicio < descompuesto.len() {
        if rango(descompuesto[inicio]) == 0 {
            inicio += 1;
            continue;
        }
        let mut fin = inicio;
        while fin < descompuesto.len() && rango(descompuesto[fin]) > 0 {
            fin += 1;
        }
        descompuesto[inicio..fin].sort_by_key(|&c| rango(c));
        inicio = fin;
    }
    descompuesto
        .into_iter()
        .filter(|c| !('\u{300}'..='\u{36F}').contains(c))
        .collect()
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn quita_tildes_y_dieresis() {
        assert_eq!(
            sin_marcas_nfd("Camión Pingüino ñandú"),
            "Camion Pinguino nandu"
        );
        assert_eq!(sin_marcas_nfd("plain"), "plain");
    }

    #[test]
    fn hangul_se_descompone_en_jamo() {
        assert_eq!(sin_marcas_nfd("한"), "\u{1112}\u{1161}\u{11AB}");
    }

    #[test]
    fn el_orden_canonico_agrupa_marcas_fuera_del_bloque() {
        // Dos marcas hebreas de clases 14 y 10 (U+05B4 y U+05B0 se ordenan por clase).
        let r = sin_marcas_nfd("\u{5D0}\u{5B4}\u{5B0}");
        assert_eq!(r, "\u{5D0}\u{5B0}\u{5B4}");
    }
}
