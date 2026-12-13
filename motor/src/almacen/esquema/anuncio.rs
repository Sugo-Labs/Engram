//! La línea de registro que anuncia una migración del almacén.
//!
//! Causa raíz de que exista: abrir un corpus de Node lo migra solo (copia previa, esquema 2,
//! vectores a tablas planas) y el registro del demonio no decía nada; quien lo leía no sabía que
//! hubo migración ni dónde quedó la copia. Los hechos ya los tiene [`InformeEsquema`] (el mismo
//! dato que alimenta `migracion.json` y la orden `migrar`): aquí se les da forma de texto, en un
//! único sitio, para que el demonio (registro) y la consola (stderr) digan lo mismo. Este módulo
//! no escribe en ningún registro: devuelve el texto y quien abrió decide dónde dejarlo.
//!
//! El texto no depende del idioma del sistema ni de nada fuera del informe.

use super::{InformeEsquema, InformeVectores};

/// «trigger 12, lesson 9» para un recuento por espacio; `extraer` elige qué cifra de cada uno.
fn por_espacio(v: &InformeVectores, extraer: impl Fn(&super::InformeEspacio) -> u64) -> String {
    v.espacios
        .iter()
        .map(|e| format!("{} {}", e.espacio.etiqueta(), extraer(e)))
        .collect::<Vec<_>>()
        .join(", ")
}

impl InformeEsquema {
    /// ¿Esta apertura MIGRÓ de verdad un fichero que ya tenía contenido? Es la misma condición
    /// que obliga a reabrir la conexión: hubo copia previa (migración 1→2 o 0→2 con objetos) o se
    /// absorbieron `vec0` recreadas por un Engram 4.x. Una base nueva (sin nada que proteger) y una
    /// apertura normal en el esquema vigente no cuentan: anunciarlas sería ruido en cada arranque.
    pub fn migro(&self) -> bool {
        self.copia_previa.is_some() || self.absorcion.is_some()
    }

    /// Línea breve del anuncio de migración: esquema de origen y destino, ruta de la copia previa,
    /// vectores trasladados y huérfanos descartados por espacio. `None` si no migró
    /// ([`InformeEsquema::migro`]).
    ///
    /// Sin prefijo ni salto de línea: cada destino (registro del demonio, stderr) pone el suyo.
    pub fn anuncio(&self) -> Option<String> {
        if !self.migro() {
            return None;
        }
        let mut t = format!(
            "almacén migrado: esquema {} → {}",
            self.version_inicial, self.version_final
        );
        if let Some(c) = &self.copia_previa {
            t.push_str(&format!(" · copia previa en {}", c.ruta.display()));
        }
        // La migración de vectores solo corre una vez (1→2); si hubo absorción además, sus cifras
        // van en su propio tramo para no mezclar lo trasladado con lo absorbido.
        if let Some(v) = self
            .migraciones
            .iter()
            .find_map(|(_, _, m)| m.vectores.as_ref())
        {
            t.push_str(&format!(
                " · vectores trasladados: {} · huérfanos descartados: {}",
                por_espacio(v, |e| e.copiados),
                por_espacio(v, |e| e.huerfanos)
            ));
        }
        if let Some(a) = &self.absorcion {
            t.push_str(&format!(
                " · vectores absorbidos de vec0 recreadas por un Engram 4.x: {} · huérfanos descartados: {}",
                por_espacio(a, |e| e.copiados),
                por_espacio(a, |e| e.huerfanos)
            ));
        }
        Some(t)
    }
}
