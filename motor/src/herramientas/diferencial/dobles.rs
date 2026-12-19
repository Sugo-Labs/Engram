//! Dobles del arnés diferencial: el embebedor sintético (gemelo de `embebedor_sintetico.mjs`), el
//! reranker sintético (gemelo de `reranker_device_sintetico.mjs`), el tope del supersede automático
//! y el estado del render escalonado de un caso.

use super::super::{FuenteDeDocumento, PresupuestoAuto, RepasoEnMemoria, SesionDeRender};
use crate::almacen::IdMemoria;
use crate::error::{ErrorEmbeddings, ErrorModelo, ErrorReranker};
use crate::recall::FuenteDeConsulta;
use crate::reranker::proveedor::Puntuador;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;

/// Dimensión del vector sintético (la del perfil por defecto).
const DIMENSION: usize = 1024;
/// Marca que hace fallar al embebedor sintético (la misma que en Node).
const MARCA_DE_FALLO: &str = "FALLO_EMBEBEDOR";

/// Marca que hace fallar al reranker sintético (la misma que en Node).
const MARCA_DE_FALLO_RERANKER: &str = "FALLO_RERANKER";

/// FNV-1a de 32 bits sobre los bytes UTF-8 (el de los dos dobles de Node).
fn fnv1a(texto: &str) -> u32 {
    texto.bytes().fold(2_166_136_261_u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(16_777_619)
    })
}

/// Gemelo de `embebedor_sintetico.mjs`: bolsa de palabras con FNV-1a (ver su cabecera). La
/// consulta y el documento dan el mismo vector, como en Node.
pub(crate) struct EmbebedorSintetico;

impl FuenteDeConsulta for EmbebedorSintetico {
    fn vector_de_consulta(&self, texto: &str) -> Result<Vec<f32>, ErrorEmbeddings> {
        self.vector_de_documento(texto)
    }
}

/// Gemelo de `reranker_device_sintetico.mjs` (ver su cabecera para la puntuación).
pub(crate) struct RerankerSintetico;

impl Puntuador for RerankerSintetico {
    fn puntuar(&self, consulta: &str, documentos: &[&str]) -> Result<Vec<f32>, ErrorReranker> {
        if consulta.contains(MARCA_DE_FALLO_RERANKER) {
            return Err(ErrorReranker::Modelo(ErrorModelo::OpcionInvalida {
                detalle: "fallo sintético del reranker".to_string(),
            }));
        }
        let q: HashSet<&str> = consulta.split(' ').filter(|p| !p.is_empty()).collect();
        Ok(documentos
            .iter()
            .map(|d| {
                let palabras: HashSet<&str> =
                    d.split([' ', '\n']).filter(|p| !p.is_empty()).collect();
                let comunes = q.iter().filter(|p| palabras.contains(*p)).count() as f64;
                let azar = f64::from(fnv1a(d) % 997) / 997.0;
                (comunes / (q.len() as f64 + 1.0) * 0.1 + azar * 0.9) as f32
            })
            .collect())
    }
}

/// Sesión de preferencias de las pruebas: ninguna de ellas pasa por el repaso (las de preferencias
/// del arnés no tienen gemelo en Node y se prueban en `herramientas/agenda`).
pub(super) static PREFERENCIAS_DE_PRUEBA: RepasoEnMemoria = RepasoEnMemoria::nueva("prueba");

/// `kernel.session` de un caso: una celda (la prueba es de un hilo).
#[derive(Default)]
pub(super) struct SesionDePrueba {
    servidos: RefCell<HashSet<IdMemoria>>,
    cabecera: Cell<bool>,
}

impl SesionDeRender for SesionDePrueba {
    fn servidos(&self) -> HashSet<IdMemoria> {
        self.servidos.borrow().clone()
    }
    fn cabecera_mostrada(&self) -> bool {
        self.cabecera.get()
    }
    fn anotar(&self, completos: &[IdMemoria]) {
        self.servidos.borrow_mut().extend(completos.iter().copied());
        self.cabecera.set(true);
    }
}

impl FuenteDeDocumento for EmbebedorSintetico {
    fn vector_de_documento(&self, texto: &str) -> Result<Vec<f32>, ErrorEmbeddings> {
        if texto.contains(MARCA_DE_FALLO) {
            return Err(ErrorEmbeddings::Modelo(ErrorModelo::OpcionInvalida {
                detalle: "fallo sintético del embebedor".to_string(),
            }));
        }
        // `SEMILLA:<n>`: el vector de esa semilla sin normalizar (ver `embebedor_sintetico.mjs`).
        if let Some(n) = texto
            .strip_prefix("SEMILLA:")
            .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|n| n.parse::<i64>().ok())
        {
            return Ok(crate::almacen::pruebas_comunes::vector_de_semilla(
                n, DIMENSION,
            ));
        }
        let mut cuentas = vec![0.0_f64; DIMENSION];
        let palabras: Vec<&str> = texto.split(' ').filter(|p| !p.is_empty()).collect();
        if palabras.is_empty() {
            cuentas[0] = 1.0;
        }
        for p in palabras {
            cuentas[fnv1a(p) as usize % DIMENSION] += 1.0;
        }
        let norma = cuentas.iter().map(|c| c * c).sum::<f64>().sqrt();
        Ok(cuentas.iter().map(|c| (c / norma) as f32).collect())
    }
}

/// `kernel.autoSupersede` de un caso: contador en una `Cell` (la prueba es de un hilo).
pub(super) struct PresupuestoDePrueba {
    pub(super) maximo: u32,
    pub(super) verdad_minima: u32,
    pub(super) aplicados: Cell<u32>,
}

impl PresupuestoAuto for PresupuestoDePrueba {
    fn limites(&self) -> (u32, u32) {
        (self.maximo, self.verdad_minima)
    }
    fn reservar(&self) -> bool {
        let n = self.aplicados.get();
        let libre = n < self.maximo;
        if libre {
            self.aplicados.set(n + 1);
        }
        libre
    }
    fn devolver(&self) {
        self.aplicados.set(self.aplicados.get().saturating_sub(1));
    }
}
