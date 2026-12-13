//! Semántica de los valores del catálogo: interpretar interruptores, enmascarar secretos y
//! validar un valor propuesto (porte de `interpretarBool`, `interpretarTriestado`, `enmascarar`
//! y `validarValor` de `src/env-catalog.js`).
//!
//! Todo es puro y sin disco: lo usan los transportes (REST, IPC) antes de escribir el `.env`, y
//! por eso se puede probar sin servidor. La regla vive donde se escribe el fichero porque
//! esconder un control en la interfaz es cosmética que cualquier petición directa se salta.
//!
//! Puerta pública: [`interpretar_triestado`], [`enmascarar`], [`validar_valor`], [`leer_numero`],
//! [`LecturaNumero`],
//! [`ErrorValor`], [`CausaValor`] y, reexportada de `config`, [`interpretar_bool`].

use super::{es_editable, Entrada, FueraDeRango, Tipo};
use crate::compat_js::{
    a_cadena_js, a_minusculas, analizar_entero_js, analizar_flotante_js, cortar_utf16,
    longitud_utf16, recortar_js,
};
use crate::json::{numero_a_texto, Valor};
use std::fmt;

pub use crate::config::interpretar_bool;

/// Por qué se rechazó un valor propuesto: quien traduce el error a un transporte (HTTP, IPC)
/// decide el código por la causa, sin repetir las reglas que la producen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CausaValor {
    /// La entrada es un secreto: el panel no escribe credenciales.
    Secreto,
    /// La entrada es de nivel `motor`: la gobierna el motor, no el usuario.
    NivelMotor,
    /// El contenido propuesto no cumple el tipo o el rango declarados.
    Valor,
}

/// Valor propuesto rechazado; el texto va redactado para el usuario y se enseña tal cual.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorValor {
    /// Causa tipada: de ella depende el código de estado que ven los transportes.
    pub causa: CausaValor,
    /// Mensaje en español de España.
    pub mensaje: String,
}

impl fmt::Display for ErrorValor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.mensaje)
    }
}

impl std::error::Error for ErrorValor {}

/// Rechazo por contenido (tipo o rango): la causa más común, de ahí que sea la abreviatura.
fn rechazo(mensaje: String) -> Result<Option<String>, ErrorValor> {
    rechazo_por(CausaValor::Valor, mensaje)
}

fn rechazo_por(causa: CausaValor, mensaje: String) -> Result<Option<String>, ErrorValor> {
    Err(ErrorValor { causa, mensaje })
}

/// Interpreta el valor CRUDO de un booleano de TRES estados (entradas con `triestado`): a
/// diferencia de [`interpretar_bool`], la ausencia NO se pliega al default, porque significa
/// «todavía sin decidir» y eso cambia la conducta (el aviso de telemetría vuelve a preguntar).
///
/// Fuente ÚNICA de esa semántica: la usan el aviso de arranque y la proyección del panel. Antes
/// el aviso solo aceptaba `1`/`0` y el validador admitía también `true`/`false`: un `.env` con
/// `false` se veía como «no» en la interfaz y como «sin decidir» en el aviso, que seguía
/// preguntando. Devuelve `Some(true)` sí, `Some(false)` no, `None` sin decidir (ausente, vacío o
/// ilegible).
pub fn interpretar_triestado(crudo: Option<&str>) -> Option<bool> {
    let v = a_minusculas(recortar_js(crudo?));
    match v.as_str() {
        "1" | "true" => Some(true),
        "0" | "false" => Some(false),
        _ => None,
    }
}

/// Enmascara un secreto para que se pueda VER que está puesto sin exponerlo: deja los cuatro
/// primeros y los tres últimos caracteres. Con 8 o menos se tapan enteros (mostrar los extremos
/// revelaría casi todo). `None` si no había valor; cadena vacía si estaba vacío.
pub fn enmascarar(valor: Option<&str>) -> Option<String> {
    let s = valor?;
    if s.is_empty() {
        return Some(String::new());
    }
    let n = longitud_utf16(s);
    if n <= 8 {
        return Some("·".repeat(n));
    }
    Some(format!(
        "{}…{}",
        cortar_utf16(s, 0, 4),
        cortar_utf16(s, n - 3, n)
    ))
}

/// Valida un valor propuesto para una entrada y lo NORMALIZA a la cadena que se escribirá en el
/// `.env`. `Ok(None)` significa «retirar el override» (siempre válido para lo editable no
/// sensible).
///
/// Los secretos NUNCA se aceptan (el panel no es sitio para credenciales) ni las de nivel
/// `motor` (las calibra el canary o un lazo que aprende del uso: fijarlas a mano degrada el
/// recall en silencio). `valor` es el JSON propuesto: texto, número, booleano o `null`.
///
/// # Errors
///
/// [`ErrorValor`] si la entrada es un secreto o de nivel `motor`, o si el valor no es del tipo
/// esperado o queda fuera de rango.
pub fn validar_valor(entrada: &Entrada, valor: &Valor) -> Result<Option<String>, ErrorValor> {
    let clave = &entrada.clave;
    if entrada.sensible {
        return rechazo_por(
            CausaValor::Secreto,
            format!(
            "{clave} es un secreto: edítalo a mano en el .env, el panel no escribe credenciales."
        ),
        );
    }
    if !es_editable(entrada) {
        return rechazo_por(CausaValor::NivelMotor, format!(
            "{clave} la gobierna el motor (la calibra el canary o un lazo que aprende del uso): el panel no la escribe."
        ));
    }
    validar_contenido(entrada, valor)
}

/// Como [`validar_valor`] para quien escribe en NOMBRE DEL MOTOR (una orden de consola como el
/// cambio de embebedor), no de un usuario del panel: admite las de nivel `motor` porque las fija
/// quien las gobierna (cambiar de embebedor es el acto que mueve `ENGRAM_EMBEDDING_BACKEND`), pero
/// sigue negando los secretos. El tipo y el rango se validan igual: el mismo contenido que el
/// panel, una sola regla.
///
/// # Errors
///
/// [`ErrorValor`] si la entrada es un secreto, o si el valor no es del tipo esperado o queda fuera
/// de rango.
pub fn validar_valor_del_motor(
    entrada: &Entrada,
    valor: &Valor,
) -> Result<Option<String>, ErrorValor> {
    if entrada.sensible {
        return rechazo_por(
            CausaValor::Secreto,
            format!(
                "{} es un secreto: edítalo a mano en el .env.",
                entrada.clave
            ),
        );
    }
    validar_contenido(entrada, valor)
}

/// Lo que da [`leer_numero`] con un valor del tipo correcto.
#[derive(Debug, Clone, PartialEq)]
pub enum LecturaNumero {
    /// Dentro del rango: se usa tal cual.
    Valida(f64),
    /// Fuera del rango en una entrada que se recorta ([`FueraDeRango::Recortar`]): `valor` es el
    /// extremo del rango y `motivo` el texto del rechazo, para avisar.
    Recortada {
        /// El valor ya recortado.
        valor: f64,
        /// Por qué no valía el original.
        motivo: String,
    },
}

/// Lee el valor CRUDO de una variable numérica del catálogo (`int` o `float`) con la MISMA regla
/// que valida el panel al escribirla: tipo estricto (un entero es `-?\d+`; un decimal admite la
/// coma) y rango `[min, max]` del catálogo. Fuera de rango manda la entrada
/// ([`FueraDeRango`]): se descarta (error) o se recorta al extremo. Es la regla de
/// [`crate::config::Config::numero`], el lector único del motor: lo que el panel no dejaría
/// escribir tampoco se obedece si llega a mano en el `.env`.
///
/// # Errors
///
/// El texto para el usuario si la clave no está en el catálogo, no es numérica, el valor no es
/// del tipo o queda fuera de rango en una entrada que lo descarta.
pub fn leer_numero(clave: &str, crudo: &str) -> Result<LecturaNumero, String> {
    let entrada = super::buscar_entrada(clave)
        .ok_or_else(|| format!("{clave} no está en el catálogo de variables."))?;
    leer_numero_de(entrada, crudo)
}

/// [`leer_numero`] sobre una entrada ya localizada.
fn leer_numero_de(entrada: &Entrada, crudo: &str) -> Result<LecturaNumero, String> {
    let clave = &entrada.clave;
    if !matches!(entrada.tipo, Tipo::Int | Tipo::Float) {
        return Err(format!("{clave} no es una variable numérica del catálogo."));
    }
    let valor = Valor::Texto(crudo.to_string());
    let leido = |e: &Entrada| match validar_contenido(e, &valor) {
        Ok(Some(normalizado)) => Ok(analizar_flotante_js(&normalizado)),
        Ok(None) => Err(format!("{clave} no tiene valor.")),
        Err(e) => Err(e.mensaje),
    };
    match (leido(entrada), entrada.fuera_de_rango) {
        (Ok(n), _) => Ok(LecturaNumero::Valida(n)),
        (Err(motivo), FueraDeRango::Recortar) => {
            // El tipo se comprueba igual; solo el rango se recorta en vez de descartarse.
            let sin_rango = Entrada {
                minimo: None,
                maximo: None,
                ..entrada.clone()
            };
            let n = leido(&sin_rango)?;
            let bajo = entrada.minimo.unwrap_or(f64::NEG_INFINITY);
            let alto = entrada.maximo.unwrap_or(f64::INFINITY);
            Ok(LecturaNumero::Recortada {
                valor: n.clamp(bajo, alto.max(bajo)),
                motivo,
            })
        }
        (Err(motivo), FueraDeRango::Descartar) => Err(motivo),
    }
}

/// Tipo, rango y normalización de un valor, una vez decidido que quien lo propone puede escribir
/// la variable.
fn validar_contenido(entrada: &Entrada, valor: &Valor) -> Result<Option<String>, ErrorValor> {
    let clave = &entrada.clave;
    if valor.es_nulo() {
        return Ok(None);
    }
    let crudo: String = match valor {
        Valor::Booleano(b) => if *b { "1" } else { "0" }.to_string(),
        otro => recortar_js(&a_cadena_js(otro)).to_string(),
    };

    match entrada.tipo {
        Tipo::Bool => {
            let v = a_minusculas(&crudo);
            if !["1", "0", "true", "false"].contains(&v.as_str()) {
                return rechazo(format!(
                    "{clave} es un interruptor: usa 1 o 0 (también valen true y false), no «{crudo}»."
                ));
            }
            Ok(Some(
                if v == "1" || v == "true" { "1" } else { "0" }.to_string(),
            ))
        }
        Tipo::Int => {
            if !es_entero(&crudo) {
                return rechazo(format!("{clave} espera un número entero, no «{crudo}»."));
            }
            rango(entrada, analizar_entero_js(&crudo), crudo)
        }
        Tipo::Float => {
            if !es_decimal(&crudo) {
                return rechazo(format!("{clave} espera un número, no «{crudo}»."));
            }
            // Se admite la coma decimal (es lo natural al teclear en es_ES) pero al fichero va
            // con punto: `parseFloat` solo entiende el punto.
            let normalizado = crudo.replacen(',', ".", 1);
            rango(entrada, analizar_flotante_js(&normalizado), normalizado)
        }
        Tipo::Enum => {
            let admitidos = entrada.valores_enum.as_deref().unwrap_or(&[]);
            if !admitidos.contains(&crudo) {
                return rechazo(format!(
                    "{clave} admite solo: {} (no «{crudo}»).",
                    admitidos.join(", ")
                ));
            }
            Ok(Some(crudo))
        }
        Tipo::Texto | Tipo::Ruta => {
            if crudo.is_empty() {
                return rechazo(format!(
                    "{clave} no puede quedar vacía: para volver al valor por defecto, retira el ajuste."
                ));
            }
            // Un salto de línea partiría el fichero en dos y dejaría basura suelta.
            if crudo.contains(['\r', '\n']) {
                return rechazo(format!("{clave} no admite saltos de línea."));
            }
            Ok(Some(crudo))
        }
        // Un secreto nunca llega aquí (se rechazó arriba por `sensible`); si un dato declarase
        // `secret` sin `sensible` tampoco se escribe: mismo lado seguro que Node.
        Tipo::Secreto => rechazo(format!(
            "{clave} tiene un tipo que el panel no sabe editar (secret)."
        )),
    }
}

/// `/^-?\d+$/`.
fn es_entero(s: &str) -> bool {
    let digitos = s.strip_prefix('-').unwrap_or(s);
    !digitos.is_empty() && digitos.bytes().all(|b| b.is_ascii_digit())
}

/// `/^-?(\d+([.,]\d+)?|[.,]\d+)$/`.
fn es_decimal(s: &str) -> bool {
    let cuerpo = s.strip_prefix('-').unwrap_or(s);
    let solo_digitos = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    match cuerpo.find(['.', ',']) {
        None => solo_digitos(cuerpo),
        Some(0) => solo_digitos(&cuerpo[1..]),
        Some(i) => solo_digitos(&cuerpo[..i]) && solo_digitos(&cuerpo[i + 1..]),
    }
}

/// Comprueba el rango declarado de un numérico y devuelve la cadena a escribir.
fn rango(entrada: &Entrada, n: f64, crudo: String) -> Result<Option<String>, ErrorValor> {
    let clave = &entrada.clave;
    if let Some(min) = entrada.minimo {
        if n < min {
            return rechazo(format!(
                "{clave} no puede bajar de {} (pediste {crudo}).",
                numero_a_texto(min)
            ));
        }
    }
    if let Some(max) = entrada.maximo {
        if n > max {
            return rechazo(format!(
                "{clave} no puede pasar de {} (pediste {crudo}).",
                numero_a_texto(max)
            ));
        }
    }
    Ok(Some(crudo))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn triestado() {
        assert_eq!(interpretar_triestado(None), None);
        assert_eq!(interpretar_triestado(Some(" TRUE ")), Some(true));
        assert_eq!(interpretar_triestado(Some("0")), Some(false));
        assert_eq!(interpretar_triestado(Some("quizá")), None);
    }

    #[test]
    fn enmascara_los_extremos() {
        assert_eq!(enmascarar(None), None);
        assert_eq!(enmascarar(Some("")), Some(String::new()));
        assert_eq!(enmascarar(Some("12345678")), Some("········".to_string()));
        assert_eq!(
            enmascarar(Some("abcdefghijk")),
            Some("abcd…ijk".to_string())
        );
    }

    #[test]
    fn formas_numericas() {
        assert!(es_entero("-12") && !es_entero("") && !es_entero("-") && !es_entero("1.5"));
        assert!(es_decimal("1,5") && es_decimal(".5") && es_decimal("-0.25") && es_decimal("7"));
        assert!(!es_decimal("1.") && !es_decimal("1.2.3") && !es_decimal(",") && !es_decimal(""));
    }
}
