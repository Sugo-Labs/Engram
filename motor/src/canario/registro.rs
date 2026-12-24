//! Lectura del registro del canario (el JSONL que escriben los hooks y las herramientas; el
//! FORMATO es de `crate::hooks::canario`, cuyos nombres de campo se importan aquí y no se
//! repiten). Es un registro de solo añadir y de mejor esfuerzo: una línea a medias o corrupta se
//! cuenta y se salta, jamás aborta el análisis (todo lo leído de disco es entrada no fiable).
//!
//! Puerta pública: [`Registro`], [`leer_texto`], [`leer_archivo`], [`ms_de_ts`] y los accesores
//! de campo ([`numero`], [`texto`], [`verdadero`]).

use std::path::Path;

use crate::compat_js::{es_verdadero_js, ms_desde_iso, recortar_js};
use crate::hooks::canario::{CAMPO_FUENTE, CAMPO_TS};
use crate::json::{leer, Valor};
use crate::lectura_acotada::leer_texto_laxo;
use crate::rotacion::generacion_anterior;

/// Tope de lectura de cada generación del registro: muy por encima de donde rota quien escribe, corta
/// un fichero patológico antes de agotar la memoria.
const TOPE_REGISTRO: u64 = 256 * 1024 * 1024;

/// Eventos válidos del registro más las líneas descartadas.
#[derive(Debug, Clone, Default)]
pub struct Registro {
    /// Eventos parseados, en el orden del fichero.
    pub eventos: Vec<Valor>,
    /// Líneas no vacías que no eran JSON.
    pub omitidas: usize,
}

/// Parsea el texto JSONL: separa por `\r?\n`, salta las líneas en blanco y cuenta las que no son
/// JSON (`readLog` y `parseCanary` de Node eran la misma función escrita dos veces).
pub fn leer_texto(texto: &str) -> Registro {
    let mut registro = Registro::default();
    for linea in texto.split('\n') {
        let linea = linea.strip_suffix('\r').unwrap_or(linea);
        if recortar_js(linea).is_empty() {
            continue;
        }
        match leer(linea) {
            Ok(evento) => registro.eventos.push(evento),
            Err(_) => registro.omitidas += 1,
        }
    }
    registro
}

/// Lee el registro entero, en orden: la generación anterior, si la hay, y el fichero vigente (UTF-8;
/// los bytes inválidos se sustituyen como hace Node).
///
/// # Errors
/// El fallo de E/S al leer cualquiera de los dos, o `FileTooLarge` si uno supera el tope.
pub fn leer_archivo(ruta: &Path) -> std::io::Result<Registro> {
    // Los dos se leen antes de analizar ninguno: si otro proceso rota entre las dos lecturas, lo que
    // había en el vigente no se ve.
    let anterior = match leer_texto_laxo(generacion_anterior(ruta), TOPE_REGISTRO) {
        Ok(texto) => texto,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let vigente = leer_texto_laxo(ruta, TOPE_REGISTRO)?;
    let mut registro = leer_texto(&anterior);
    let vigente = leer_texto(&vigente);
    registro.eventos.extend(vigente.eventos);
    registro.omitidas = registro.omitidas.saturating_add(vigente.omitidas);
    Ok(registro)
}

/// Instante de un evento (`Date.parse(ev.ts)`) en ms, o `NaN` si falta o no es ISO-8601.
/// Divergencia asumida de `ms_desde_iso`: una fecha con hora y sin zona da `NaN`; el registro
/// siempre escribe `…Z`.
pub fn ms_de_ts(evento: &Valor) -> f64 {
    evento
        .campo(CAMPO_TS)
        .and_then(Valor::como_texto)
        .and_then(ms_desde_iso)
        .map_or(f64::NAN, |ms| ms as f64)
}

/// ¿Es el evento una línea de un turno del hook? Las sondas (`manual_recall`, `mark_useful`,
/// futuras) llevan `source`; filtrar por exclusión de una sonda concreta se rompería con cada
/// sonda nueva.
pub fn es_turno_del_hook(evento: &Valor) -> bool {
    evento.campo(CAMPO_FUENTE).is_none()
}

/// Campo numérico (`typeof x === 'number'`).
pub fn numero(v: &Valor, clave: &str) -> Option<f64> {
    v.campo(clave).and_then(Valor::como_numero)
}

/// Campo de texto.
pub fn texto<'a>(v: &'a Valor, clave: &str) -> Option<&'a str> {
    v.campo(clave).and_then(Valor::como_texto)
}

/// Campo con la veracidad de JavaScript (`if (ev.campo)`).
pub fn verdadero(v: &Valor, clave: &str) -> bool {
    v.campo(clave).is_some_and(es_verdadero_js)
}

/// Lista de eventos que cumplen `filtro`, por referencia (el registro puede tener miles de líneas).
pub fn filtrar(eventos: &[Valor], filtro: impl Fn(&Valor) -> bool) -> Vec<&Valor> {
    eventos.iter().filter(|e| filtro(e)).collect()
}
