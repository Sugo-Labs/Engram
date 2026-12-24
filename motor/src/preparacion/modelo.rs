//! Paso del modelo de `engram preparar`: deja el GGUF del embebedor en su sitio y lo calienta con
//! un embebido de prueba.
//!
//! Dueños: la descarga, con su ruta y su URI, es de [`crate::modelos::descarga`]; el embebedor, de
//! quien llame (en producción los [`crate::modelos::Proveedores`] de la consola). Aquí solo se
//! ordena la secuencia y se muestra el progreso.
//!
//! El reranker se baja DESPUÉS, con la misma regla que el demonio ([`asegurar_reranker`]) y solo
//! si `ENGRAM_RERANKER` lo permite; un fallo aquí avisa y no tumba la preparación, porque el recall
//! funciona sin él (H9: antes solo lo bajaba el demonio en segundo plano y, sin red, el primer
//! recall iba sin reordenar en silencio).
//!
//! Por qué se asegura el fichero ANTES de embeber: el embebedor perezoso trata un modelo ausente
//! como un fallo de carga (D-107) y nunca lo descarga; sin este paso el primer recall de una
//! máquina nueva fallaría.

use super::{Numeracion, Preparacion};
use crate::instalador::consola::Consola;
use crate::instalador::orden_en_path::orden;
use crate::modelos::descarga::{asegurar, Modelo};
use crate::modelos::{asegurar_reranker, Proveedores};
use crate::recall::anclajes::backend_activo;
use crate::red::descarga::Resultado;
use crate::reranker::ajustes::reranker_activo;
use std::path::Path;
use std::time::Instant;

/// Frase con la que se calienta el embebedor (la de `setup.js`).
const FRASE_DE_CALENTAMIENTO: &str = "warmup de instalación de SUGO Engram";

/// Paso 3: asegura el modelo y embebe la frase de calentamiento.
///
/// # Errors
/// El texto del fallo (descarga, carga del modelo o vector vacío), listo para `setup abortado`.
pub fn calentar(
    p: &Preparacion,
    numeracion: &mut Numeracion,
    consola: &mut Consola,
) -> Result<(), String> {
    consola.linea(&format!(
        "\n{} Warmup del modelo de embeddings ({})",
        numeracion.rotulo("3"),
        backend_activo(p.config)
    ));
    consola
        .linea("  Cargando/descargando el modelo… (la primera vez baja ~610 MB de Hugging Face)");
    let t0 = Instant::now();
    asegurar(
        Modelo::Embebedor,
        p.config,
        Path::new(&p.entorno.raiz),
        &p.red,
        &mut |t| consola.linea(t),
    )
    .map_err(|e| e.to_string())?;
    let vector = p
        .consultas
        .vector_de_consulta(FRASE_DE_CALENTAMIENTO)
        .map_err(|e| e.to_string())?;
    if vector.is_empty() {
        return Err(
            "el modelo no devolvió un vector. Revisa la descarga del modelo y la conexión."
                .to_string(),
        );
    }
    consola.linea(&format!(
        "  ✓ Modelo operativo ({} dims) en {:.1}s.",
        vector.len(),
        t0.elapsed().as_secs_f64()
    ));
    asegurar_reordenador(p, consola);
    Ok(())
}

/// Baja el reranker si el interruptor lo permite. Nunca falla: sin él el recall degrada al orden
/// denso, así que un error se cuenta con el remedio y la preparación sigue.
fn asegurar_reordenador(p: &Preparacion, consola: &mut Consola) {
    if !reranker_activo(p.config) {
        return;
    }
    consola.linea("  Reordenador (reranker): comprobando el modelo…");
    let raiz = Path::new(&p.entorno.raiz);
    let modelos = Proveedores::desde_config(p.config, raiz, None);
    let resultado = asegurar_reranker(
        &modelos.reranker,
        modelos.presupuesto,
        p.config,
        raiz,
        &p.red,
        &mut |t| consola.linea(t),
    );
    match resultado {
        Ok(Some(Resultado::Descargado { .. } | Resultado::YaPresente)) => {
            consola.linea("  ✓ Reordenador listo.");
        }
        Ok(None) => consola.linea(
            "  Reordenador omitido: con el presupuesto de procesador a 0 y sin GPU no reordenaría nunca.",
        ),
        Err(e) => consola.linea(&format!(
            "  ⚠️  No se pudo dejar el reranker ({e}). El recall funciona sin él, en orden denso; con red, repite `{}` para bajarlo.",
            orden(p.entorno, "preparar")
        )),
    }
}
