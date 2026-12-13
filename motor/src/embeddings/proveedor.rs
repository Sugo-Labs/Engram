//! El embebedor de un proceso largo (el demonio): carga perezosa, única y liberable. Porte de
//! `warmupQwen`, `disposeQwen`, `embedDocQwen` y `embedQueryQwen` de `src/qwen-embed.js`; gemelo
//! de `reranker::proveedor::ProveedorReranker`, con el patrón de carga en un solo dueño
//! ([`CargaUnica`]) para que los dos no puedan volver a divergir.
//!
//! Como en Node, el modelo se carga en la PRIMERA petición que lo necesita (o en el
//! precalentamiento del arranque) y la carga va ANTES de validar el texto: con el modelo ausente,
//! un texto vacío responde el error de la carga.
//!
//! La descarga del modelo ausente NO está aquí (la hace `crate::modelos`, como con el
//! reranker): un fichero que falta es un fallo de carga, que no queda memorizado.
//!
//! Puerta pública: [`ProveedorEmbebedor`].

use super::{Embebedor, Opciones};
use crate::error::ErrorEmbeddings;
use crate::inferencia::carga_unica::{AvisoDeCarga, CargaUnica, ESPERA_DE_CARGA};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Embebedor de carga perezosa y liberable.
pub struct ProveedorEmbebedor {
    ruta: PathBuf,
    opciones: Opciones,
    /// Instrucción de las consultas (`ENGRAM_QWEN_TASK`).
    tarea: String,
    carga: CargaUnica<Embebedor, ErrorEmbeddings>,
    /// Quien deja constancia de cada carga (el registro del demonio). Sin él, nadie.
    aviso: Option<AvisoDeCarga>,
}

impl ProveedorEmbebedor {
    /// Proveedor del GGUF de `ruta`; no carga nada hasta la primera petición.
    pub fn nuevo(ruta: PathBuf, opciones: Opciones, tarea: String) -> ProveedorEmbebedor {
        ProveedorEmbebedor {
            ruta,
            opciones,
            tarea,
            carga: CargaUnica::nueva(ESPERA_DE_CARGA),
            aviso: None,
        }
    }

    /// El mismo proveedor, dejando constancia de cada carga en `aviso` (la línea que Node
    /// escribía por `stderr` al cargar el GGUF).
    #[must_use]
    pub fn con_aviso(mut self, aviso: AvisoDeCarga) -> ProveedorEmbebedor {
        self.aviso = Some(aviso);
        self
    }

    /// Ruta del GGUF.
    pub fn ruta(&self) -> &Path {
        &self.ruta
    }

    /// El embebedor cargado, cargándolo ahora si hace falta (`warmupQwen`).
    ///
    /// # Errors
    /// El de la carga ([`Embebedor::cargar`]), o el de la carga ajena que se esperaba.
    pub fn obtener(&self) -> Result<Arc<Embebedor>, ErrorEmbeddings> {
        self.carga.obtener_con_aviso(
            || Embebedor::cargar(&self.ruta, self.opciones),
            self.aviso.as_ref(),
            |modelo, tardo| {
                format!(
                    "[engram] Qwen3-0.6B: GGUF vía engram-motor ({}) · {} ms · {}",
                    self.ruta.display(),
                    tardo.as_millis(),
                    modelo.nivel()
                )
            },
        )
    }

    /// ¿Hay un modelo en memoria ahora mismo? (`qwenLoaded`: tras el precalentamiento o tras la
    /// carga perezosa de la primera petición, sin distinguir.)
    pub fn esta_cargado(&self) -> bool {
        self.carga.lista()
    }

    /// Suelta el modelo (`disposeQwen`). Idempotente y sin esperas (ver
    /// [`CargaUnica::liberar`]).
    pub fn liberar(&self) {
        self.carga.liberar();
    }

    /// Vector de `texto` como DOCUMENTO (`embedDocQwen`).
    ///
    /// # Errors
    /// El de la carga y luego el del embebedor (texto vacío, que no cabe...).
    pub fn embeber_documento(&self, texto: &str) -> Result<Vec<f32>, ErrorEmbeddings> {
        self.obtener()?.embeber(texto)
    }

    /// Vector de `texto` como CONSULTA, con la instrucción del proveedor (`embedQueryQwen`).
    ///
    /// # Errors
    /// El de la carga y luego el del embebedor.
    pub fn embeber_consulta(&self, texto: &str) -> Result<Vec<f32>, ErrorEmbeddings> {
        self.obtener()?.embeber_consulta(texto, Some(&self.tarea))
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::error::{ErrorInferencia, ErrorModelo};
    use std::sync::Mutex;

    #[test]
    fn modelo_ausente_es_un_fallo_de_carga_antes_de_validar_el_texto_y_se_reintenta() {
        let ruta = PathBuf::from("no-existe-este-modelo.gguf");
        let lineas = Arc::new(Mutex::new(Vec::new()));
        let l = Arc::clone(&lineas);
        let p = ProveedorEmbebedor::nuevo(ruta.clone(), Opciones::default(), String::new())
            .con_aviso(Arc::new(move |m: &str| {
                l.lock().unwrap().push(m.to_string())
            }));
        for _ in 0..2 {
            // El texto vacío no llega a validarse: primero se carga, como en Node.
            match p.embeber_documento("") {
                Err(ErrorEmbeddings::Modelo(ErrorModelo::Inferencia(
                    ErrorInferencia::ModeloAusente { ruta: r },
                ))) => assert_eq!(r, ruta),
                otro => panic!("se esperaba el fallo de lectura: {otro:?}"),
            }
            assert!(!p.esta_cargado());
        }
        assert!(p.embeber_consulta("q").is_err());
        assert!(
            lineas.lock().unwrap().is_empty(),
            "un fallo no es una carga"
        );
        p.liberar();
    }
}
