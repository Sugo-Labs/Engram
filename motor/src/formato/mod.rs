//! Render de las salidas del motor hacia el agente: el bloque de Sparks del recall, sus secciones
//! anexas (puentes del grafo, Colmena), las preferencias (porte de `src/formatters/`), la agenda
//! (pendientes y handoff) y los textos de respuesta de las herramientas que escriben (`captura`,
//! `ciclo`).
//!
//! Por qué un módulo propio y sin reloj ni entorno ocultos: el render es texto determinista que se
//! compara byte a byte con el de Node. El instante actual y los parámetros que Node leía de
//! variables de entorno al cargar el módulo llegan como argumentos
//! ([`spark::ParametrosFormato`]), así que cada prueba controla ambos.
//!
//! Puerta pública: re-exportada aquí abajo.

pub mod agenda;
pub mod captura;
pub mod ciclo;
pub mod cifras;
pub mod colmena;
pub mod preferencias;
pub mod spark;

/// El texto libre cerrado como frase: con punto final si no acaba ya en puntuación de cierre. Es la
/// regla única para intercalarlo en una línea sin duplicar el punto.
pub(crate) fn como_frase(texto: &str) -> String {
    if texto.ends_with(['.', '!', '?', '…']) {
        texto.to_owned()
    } else {
        format!("{texto}.")
    }
}

pub use cifras::formatear_bytes;
pub use colmena::{
    render_colmena, render_puentes, render_resumen_colmena, ParDePuente, PuenteSaliente, Puentes,
    ResumenColmena, SeccionColmena, SparkDeColmena,
};
pub use preferencias::{
    render_antes_y_despues, render_base_e_indice, render_capa, render_indice_de_capas,
    render_lectura, Lectura,
};
pub use spark::{
    construir_cabecera, desempate_por_fecha, detectar_pares_de_refinamiento, fecha_corta,
    huele_a_podrido, icono_de_frescura, linea_de_supersede, pie_de_pendiente, planificar_niveles,
    render_bloque, render_completo, render_indice, Banda, CadenaDeSupersede, Nivel, NodoDeCadena,
    OpcionesRender, ParametrosFormato, RepartoPorNota, Spark,
};
