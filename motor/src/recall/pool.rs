//! Cuántos vecinos pide el recall al almacén (porte del `fetchLimit` de `Retrieval.js:380-428`).
//!
//! El KNN devuelve los `k` más próximos y el reordenado posterior (pesos, refuerzo de topic, dual,
//! RRF, bandas, blanqueo) SOLO puede promover lo que haya entrado en ese pool. Por eso:
//! - con reordenado, el pool del reordenado (`ENGRAM_KNN_POOL`, por defecto el tope);
//! - si no, con filtros de usuario o sin supersedidas, `max(3 · top_k, 50)`: los filtros caen
//!   DESPUÉS del KNN y las supersedidas ocupan sitio en él (F-9, se reproduce durante la paridad);
//! - si no, `top_k` (el KNN ya entrega el orden final);
//! - con la profundidad automática encendida y sin reordenado, al menos su pool;
//! - y siempre como mucho el tope duro de sqlite-vec, 4.096.
//!
//! Este módulo recibe tipos ya validados (enteros); la basura de entorno se resuelve en la
//! frontera ([`resolver_pool_del_reordenado`] y `ConfigProfundidad::vecinos_del_pool`), nunca
//! aquí: con `NaN` Node pedía `k = NaN` y devolvía un recall vacío (D-90).
//!
//! Puerta pública: [`TOPE_DE_VECINOS`], [`POOL_MINIMO`], [`FACTOR_CON_FILTROS`],
//! [`TOP_K_PREDETERMINADO`], [`PeticionDeVecinos`], [`vecinos_a_pedir`] y
//! [`resolver_pool_del_reordenado`].

use crate::config::Config;
use std::num::NonZeroUsize;

/// Máximo DURO de vecinos por consulta de sqlite-vec (`KNN_HARD_CAP`): Node fallaba por encima. El
/// índice propio no lo necesita, pero la paridad sí: lo que queda más allá del vecino 4.096 no
/// puede subir en el reordenado (límite conocido de Node con corpus mayores).
pub const TOPE_DE_VECINOS: usize = 4096;

/// Suelo del pool con filtros de usuario o sin supersedidas: hay pocas decenas de supersedidas y
/// 50 candidatos garantizan activas de sobra a coste despreciable.
pub const POOL_MINIMO: usize = 50;

/// Sobre-fetch con filtros: compensa los candidatos que los filtros descartan tras el KNN.
pub const FACTOR_CON_FILTROS: usize = 3;

/// `top_k` por defecto del recall, sin `MCP_MEMORY_DEFAULT_TOP_K` (`Retrieval.js:160-161`).
pub const TOP_K_PREDETERMINADO: usize = 15;

/// Variable del pool del reordenado. Nombre propio desde 4.x: antes compartía clave con el pool del
/// reranker y quien la bajaba a 30 encogía en silencio este pool.
const CLAVE_POOL_DEL_REORDENADO: &str = "ENGRAM_KNN_POOL";

/// Pool del reordenado efectivo (`ENGRAM_KNN_POOL`), o el tope si falta, está vacía o el catálogo
/// no admite su valor (tipo entero, rango 1 a 4096; D-90 y D-731). Node usaba `parseInt` (`2.5` era
/// 2) y con cero, negativos o `NaN` vaciaba el recall o rompía en sqlite-vec.
pub fn resolver_pool_del_reordenado(config: &Config) -> usize {
    // Por el lector único (D-731): un entero del rango del catálogo (1 a 4096, el tope del índice)
    // o, ausente o no admitido, el tope.
    config
        .numero(CLAVE_POOL_DEL_REORDENADO)
        .map_or(TOPE_DE_VECINOS, |n| (n as usize).min(TOPE_DE_VECINOS))
}

/// Lo que decide el tamaño del pool, ya resuelto por quien orquesta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeticionDeVecinos {
    /// Resultados pedidos (`top_k`).
    pub top_k: NonZeroUsize,
    /// Alguna palanca reordena el resultado (`needsRerank`, `Palancas::reordenan`).
    pub reordena: bool,
    /// Hay algún filtro de usuario: sector, topic, proyecto o fechas
    /// (`FiltrosRecall::hay_filtro_de_usuario`); la cláusula de supersedidas no cuenta.
    pub hay_filtro_de_usuario: bool,
    /// `include_superseded === true`.
    pub incluir_supersedidas: bool,
    /// Pool del reordenado ([`resolver_pool_del_reordenado`]).
    pub pool_del_reordenado: usize,
    /// Pool de la profundidad automática si está ENCENDIDA (`ConfigProfundidad::vecinos_del_pool`);
    /// `None` si está apagada.
    pub pool_de_profundidad: Option<usize>,
}

/// Cuántos vecinos se piden al almacén (`fetchLimit`).
pub fn vecinos_a_pedir(p: &PeticionDeVecinos) -> usize {
    let top_k = p.top_k.get();
    let mut k = if p.reordena {
        p.pool_del_reordenado
    } else if p.hay_filtro_de_usuario || !p.incluir_supersedidas {
        top_k.saturating_mul(FACTOR_CON_FILTROS).max(POOL_MINIMO)
    } else {
        top_k
    };
    // Con reordenado el pool ya cubre el de la profundidad (la profundidad no es elegible).
    if let Some(pool) = p.pool_de_profundidad.filter(|_| !p.reordena) {
        k = k.max(pool);
    }
    k.min(TOPE_DE_VECINOS)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::catalogo::buscar_entrada;
    use crate::json::Valor;

    fn peticion(top_k: usize) -> PeticionDeVecinos {
        PeticionDeVecinos {
            top_k: NonZeroUsize::new(top_k).unwrap(),
            reordena: false,
            hay_filtro_de_usuario: false,
            incluir_supersedidas: true,
            pool_del_reordenado: TOPE_DE_VECINOS,
            pool_de_profundidad: None,
        }
    }

    #[test]
    fn ramas_del_tamano() {
        assert_eq!(vecinos_a_pedir(&peticion(15)), 15);
        let sin_supersedidas = PeticionDeVecinos {
            incluir_supersedidas: false,
            ..peticion(10)
        };
        assert_eq!(vecinos_a_pedir(&sin_supersedidas), 50);
        let con_filtro = PeticionDeVecinos {
            hay_filtro_de_usuario: true,
            ..peticion(20)
        };
        assert_eq!(vecinos_a_pedir(&con_filtro), 60);
        let reordena = PeticionDeVecinos {
            reordena: true,
            pool_del_reordenado: 300,
            pool_de_profundidad: Some(4000),
            ..peticion(20)
        };
        assert_eq!(vecinos_a_pedir(&reordena), 300);
        let profundidad = PeticionDeVecinos {
            pool_de_profundidad: Some(100),
            ..peticion(10)
        };
        assert_eq!(vecinos_a_pedir(&profundidad), 100);
        assert_eq!(vecinos_a_pedir(&peticion(9000)), TOPE_DE_VECINOS);
    }

    #[test]
    fn pool_del_reordenado_desde_el_entorno() {
        let con =
            |v: &str| resolver_pool_del_reordenado(&Config::desde_pares([("ENGRAM_KNN_POOL", v)]));
        assert_eq!(
            resolver_pool_del_reordenado(&Config::desde_pares([("X", "1")])),
            4096
        );
        assert_eq!(con(""), 4096);
        assert_eq!(con("300"), 300);
        assert_eq!(con("5000"), 4096);
        // Basura que en Node vacía el recall o hace fallar a sqlite-vec (D-90) y, desde D-731,
        // lo que no es un entero del rango del catálogo (Node leía `2.5` como 2 y `77abc` como 77).
        for basura in ["abc", "0", "-3", "0.5", "2.5", "77abc"] {
            assert_eq!(con(basura), 4096, "{basura}");
        }
    }

    #[test]
    fn el_catalogo_de_entorno_dice_lo_mismo() {
        // Las cifras son del código (la paridad con Node) y el catálogo las enseña: si una cambia,
        // la otra también.
        let e = buscar_entrada(CLAVE_POOL_DEL_REORDENADO).unwrap();
        assert_eq!(e.por_defecto, Valor::Numero(TOPE_DE_VECINOS as f64));
        assert_eq!(e.maximo, Some(TOPE_DE_VECINOS as f64));
        assert_eq!(e.minimo, Some(1.0));
        let t = buscar_entrada("MCP_MEMORY_DEFAULT_TOP_K").unwrap();
        assert_eq!(t.por_defecto, Valor::Numero(TOP_K_PREDETERMINADO as f64));
    }
}
