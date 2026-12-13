//! Ayudantes de las pruebas de herramientas por el demonio (`demonio_herramientas.rs` y
//! `demonio_agenda.rs`): un embebedor mínimo, la llamada a `tool.call` y la configuración con
//! variables añadidas. Una sola copia para las dos.

use super::cruda::{json, Cruda};
use engram_motor::config::Config;
use engram_motor::error::ErrorEmbeddings;
use engram_motor::herramientas::FuenteDeDocumento;
use engram_motor::json::Valor;
use engram_motor::recall::FuenteDeConsulta;

/// Vector unitario en un cubo que depende del texto (suma de bytes): basta para guardar.
pub struct UnCubo;

impl FuenteDeDocumento for UnCubo {
    fn vector_de_documento(&self, texto: &str) -> Result<Vec<f32>, ErrorEmbeddings> {
        let mut v = vec![0.0_f32; 1024];
        let cubo = texto.bytes().map(usize::from).sum::<usize>() % v.len();
        v[cubo] = 1.0;
        Ok(v)
    }
}

/// La consulta cae en el mismo cubo que el documento: un recall con el texto exacto (o con sus
/// mismos bytes en otro orden) lo encuentra con similitud 1.
impl FuenteDeConsulta for UnCubo {
    fn vector_de_consulta(&self, texto: &str) -> Result<Vec<f32>, ErrorEmbeddings> {
        self.vector_de_documento(texto)
    }
}

/// Llama a una herramienta y devuelve `(texto, es_error)` del resultado.
pub fn herramienta(
    c: &mut Cruda,
    id: f64,
    sesion: &str,
    nombre: &str,
    args: &str,
) -> (String, bool) {
    let r = c.llamar(
        id,
        "tool.call",
        json(&format!(
            r#"{{"name":"{nombre}","args":{args},"session_id":"{sesion}"}}"#
        )),
    );
    let res = r
        .campo("result")
        .unwrap_or_else(|| panic!("{nombre} sin result: {r:?}"));
    let texto = res.campo("content").and_then(Valor::como_lista).unwrap()[0]
        .campo("text")
        .and_then(Valor::como_texto)
        .unwrap()
        .to_string();
    (texto, res.campo("isError") == Some(&Valor::Booleano(true)))
}

/// La configuración del montaje con variables añadidas.
pub fn con_variables(c: &Config, extra: &[(&str, &str)]) -> Config {
    Config::desde_pares(
        c.variables()
            .chain(extra.iter().copied())
            .map(|(k, v)| (k.to_string(), v.to_string())),
    )
}
