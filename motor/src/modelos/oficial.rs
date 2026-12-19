//! Dueño de «qué fichero ES el modelo por defecto»: URI, huella SHA-256 y tamaño exacto de cada GGUF
//! oficial. Es el único sitio que sabe esos tres datos juntos.
//!
//! Por qué un dato junto y no una huella suelta en otro módulo: la huella solo vale para el fichero
//! al que pertenece. Si alguien cambia la URI por defecto del catálogo (otro cuantizado, otro repo)
//! y la huella se queda atrás, la verificación fallaría con un fichero bueno, o, peor, dejaría de
//! aplicarse sin que nadie lo note. La URI vive aquí y el catálogo (`recursos/env-catalog.json`,
//! que el panel y la siembra del `.env` también leen) la repite por ser el valor por defecto de la
//! variable; la prueba `la_uri_oficial_es_la_del_catalogo` ata las dos copias: no compila el
//! cambio de una sin la otra.
//!
//! Cómo se obtuvieron: `sha256sum` de los GGUF y contraste con el `oid` LFS que publica el repo de
//! Hugging Face de cada modelo (listado `api/models/<repo>/tree/main`). Para cambiar de modelo:
//! nueva URI en el catálogo Y aquí, y nuevas huella y tamaño contrastados con la fuente.
//!
//! Puerta pública: [`Oficial`], [`oficial_de`].

use super::descarga::Modelo;
use crate::cifra::{ErrorHuella, Huella};

/// Un GGUF oficial: lo que hace falta para reconocerlo byte a byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Oficial {
    /// URI de descarga (`hf:<usuario>/<repo>/<fichero>`), idéntica al valor por defecto del
    /// catálogo para la variable de URI del modelo.
    pub uri: &'static str,
    /// SHA-256 del fichero completo, en hexadecimal minúscula.
    pub huella: &'static str,
    /// Tamaño exacto en bytes. Además de dato, es el tope de la descarga: un servidor que sirva
    /// más no llena el disco.
    pub bytes: u64,
}

impl Oficial {
    /// La huella como tipo.
    ///
    /// # Errors
    /// [`ErrorHuella`] si el texto constante estuviera mal escrito: la prueba
    /// `las_huellas_oficiales_son_validas` lo impide llegar a producción, y quien descarga falla
    /// cerrado en vez de seguir sin verificar.
    pub fn huella(&self) -> Result<Huella, ErrorHuella> {
        Huella::leer(self.huella)
    }
}

/// Qwen3-Embedding-0.6B Q8_0 (repo oficial de Qwen).
const EMBEBEDOR: Oficial = Oficial {
    uri: "hf:Qwen/Qwen3-Embedding-0.6B-GGUF/Qwen3-Embedding-0.6B-Q8_0.gguf",
    huella: "06507c7b42688469c4e7298b0a1e16deff06caf291cf0a5b278c308249c3e439",
    bytes: 639_150_592,
};

/// bge-reranker-v2-m3 Q8_0 (cuantizado de gpustack).
const RERANKER: Oficial = Oficial {
    uri: "hf:gpustack/bge-reranker-v2-m3-GGUF/bge-reranker-v2-m3-Q8_0.gguf",
    huella: "a43c7c9b11a4c1517e5bf95151960e1621d1b72f7a493364b01e386cf1aaa1d3",
    bytes: 635_676_416,
};

/// El GGUF oficial de un modelo. `match` sin comodín: un modelo nuevo no compila sin su huella.
pub fn oficial_de(modelo: Modelo) -> &'static Oficial {
    match modelo {
        Modelo::Embebedor => &EMBEBEDOR,
        Modelo::Reranker => &RERANKER,
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::catalogo::buscar_entrada;
    use crate::rutas::{MODELO_EMBEBEDOR, MODELO_RERANKER};

    const TODOS: [Modelo; 2] = [Modelo::Embebedor, Modelo::Reranker];

    #[test]
    fn las_huellas_oficiales_son_validas() {
        for m in TODOS {
            let o = oficial_de(m);
            assert!(o.huella().is_ok(), "{m:?}: huella mal escrita");
            assert!(o.bytes > 0);
        }
    }

    /// Cerrojo: URI oficial y valor por defecto del catálogo son la misma cosa. Si alguien cambia
    /// una sin la otra, esta prueba falla y obliga a recalcular huella y tamaño.
    #[test]
    fn la_uri_oficial_es_la_del_catalogo() {
        for m in TODOS {
            let clave = m.variable_de_uri();
            let defecto = buscar_entrada(clave)
                .and_then(|e| e.por_defecto.como_texto().map(str::to_string))
                .unwrap_or_default();
            assert_eq!(
                oficial_de(m).uri,
                defecto,
                "{clave}: la URI por defecto cambió sin cambiar la huella oficial"
            );
        }
    }

    /// El nombre del fichero de la URI es el que busca el cargador en la carpeta de modelos.
    #[test]
    fn el_fichero_de_la_uri_es_el_que_carga_el_proveedor() {
        for (m, nombre) in [
            (Modelo::Embebedor, MODELO_EMBEBEDOR),
            (Modelo::Reranker, MODELO_RERANKER),
        ] {
            assert!(oficial_de(m).uri.ends_with(&format!("/{nombre}")), "{m:?}");
        }
    }
}
