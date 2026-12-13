//! Saneador de fugas de serialización del tool-call de `remember` (porte de `src/sanitize.js`).
//!
//! Problema: cuando un cliente o modelo emite el tool-call con el envoltorio mal cerrado, el
//! valor de un campo (típicamente `lesson` o `evidence`) absorbe el texto crudo de los campos
//! siguientes, y los hermanos llegan vacíos:
//!
//! ```text
//! lesson   = "...texto real.</lesson>\n<parameter name=\"evidence\">...</parameter>"
//! evidence = null   (se perdió)
//! ```
//!
//! El daño llega ya hecho al servidor; este módulo lo detecta y lo REPARA sin pérdida, porque el
//! contenido correcto vive dentro de la propia fuga.
//!
//! Garantía de no-falso-positivo (doble blindaje): (1) los marcadores son del vocabulario MCP
//! (`parameter`, `lesson`, `evidence`...) y no colisionan con XML legítimo de una lección; (2)
//! una META-MEMORIA que MENCIONA los marcadores no debe truncarse, así que la firma de fuga no es
//! un marcador suelto sino un bloque `<parameter name="X">` con X = nombre de campo REAL: la
//! huella de que un hermano se serializó dentro de este valor. Las menciones en prosa usan
//! nombres arbitrarios o etiquetas sueltas y no disparan (lección de 30/05/2026: una memoria se
//! autotruncó con la regla ingenua de «cualquier marcador»).
//!
//! Operación: pura sobre el payload (sin base de datos ni embeddings). El llamador decide qué
//! hacer con el resultado.
//!
//! Divergencia aceptada: si el motor de expresiones agotase su presupuesto de pasos (no ocurre
//! con las tres expresiones de aquí sobre texto real), el campo se trataría como «sin fuga».
//!
//! Puerta pública: [`tiene_fuga`], [`sanear_carga_de_memoria`], [`Saneado`].

use crate::compat_js::recortar_js;
use crate::json::{Objeto, Valor};
use crate::regex::Regex;
use std::sync::OnceLock;

/// Nombres de campo REALES del payload de una memoria.
///
/// `sector` se retiró de la superficie en la 3.18.0 de Node pero se conserva aquí a propósito:
/// un cliente antiguo puede seguir emitiendo `<parameter name="sector">` en la cola de una fuga y
/// el saneador debe reconocerlo para CORTAR y terminar bien los campos hermanos. Lo que se
/// recupere para `sector` lo ignora luego quien captura (nace nulo).
const CAMPOS_REALES: &str = "trigger|lesson|evidence|sector|topic|project_scope";

/// Campos recuperables desde los bloques de la cola fugada, en el orden en que se rellenan.
const CAMPOS_RECUPERABLES: [&str; 6] = [
    "trigger",
    "lesson",
    "evidence",
    "sector",
    "topic",
    "project_scope",
];

/// Campos del payload que pueden contener una fuga.
const CAMPOS_CON_FUGA: [&str; 3] = ["trigger", "lesson", "evidence"];

/// Firma de fuga: un bloque `<parameter name="X">` con X = campo real. Es lo único que confirma
/// que hubo serialización de un campo hermano dentro de este valor.
fn firma() -> Option<&'static Regex> {
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    Regex::constante(
        &R,
        &format!("<parameter\\s+name=\"(?:{CAMPOS_REALES})\"\\s*>"),
        "i",
    )
}

/// Marcadores donde CORTAR el contenido real (inicio de la cola fugada), UNA VEZ confirmada la
/// fuga por su firma. Por sí solos no bastan para detectarla.
fn corte() -> Option<&'static Regex> {
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    Regex::constante(
        &R,
        "<\\/lesson>|<\\/evidence>|<\\/parameter>|<parameter\\s+name=",
        "i",
    )
}

/// Bloques `<parameter name="X">VALOR` de la cola. El valor termina en un lookahead: cualquier
/// cierre MCP conocido, el siguiente `<parameter name=` o el fin del texto. CLAVE: los bloques
/// fugados cierran de forma HETEROGÉNEA (unos con `</parameter>`, otros con `</evidence>` o
/// `</lesson>`), por eso el terminador los cubre todos; NO termina en etiquetas ajenas
/// (`</table>`, `</data>`), que son contenido legítimo.
fn bloques() -> Option<&'static Regex> {
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    Regex::constante(
        &R,
        &format!(
            "<parameter\\s+name=\"({CAMPOS_REALES})\">([\\s\\S]*?)(?=<\\/(?:parameter|lesson|evidence|sector|trigger|topic|project_scope)>|<parameter\\s+name=|$)"
        ),
        "gi",
    )
}

/// ¿Presenta el valor la FIRMA de una fuga de serialización? Mencionar marcadores sueltos en
/// prosa (meta-memorias) o XML de dominio NO cuenta. Un valor que no es texto no tiene fuga.
pub fn tiene_fuga(valor: &Valor) -> bool {
    let (Valor::Texto(texto), Some(re)) = (valor, firma()) else {
        return false;
    };
    re.coincide(texto).unwrap_or(false)
}

/// Resultado de [`sanear_carga_de_memoria`].
#[derive(Debug, Clone, PartialEq)]
pub struct Saneado {
    /// Copia saneada del payload (o el mismo contenido si no había fuga).
    pub carga: Valor,
    /// Si se reparó algo.
    pub reparada: bool,
    /// Campos rellenados desde la cola, en el orden en que se recuperaron.
    pub recuperados: Vec<String>,
}

/// Es «vacío» lo que JavaScript trata así aquí: ausente, `null` o un texto solo de espacios.
fn esta_vacio(valor: Option<&Valor>) -> bool {
    match valor {
        None | Some(Valor::Nulo) => true,
        Some(Valor::Texto(t)) => recortar_js(t).is_empty(),
        Some(_) => false,
    }
}

/// Parte un campo fugado en su contenido real (antes del primer marcador, sin espacios finales)
/// y la cola serializada (desde el marcador).
fn partir_fuga(texto: &str) -> (String, String) {
    let Some(Ok(Some(m))) = corte().map(|re| re.buscar(texto)) else {
        return (texto.to_string(), String::new());
    };
    let limpio = texto[..m.inicio()].trim_end_matches(crate::compat_js::es_espacio_js);
    (limpio.to_string(), texto[m.inicio()..].to_string())
}

/// Valores de los bloques `<parameter name="X">VALOR` de la cola; gana la primera aparición de
/// cada nombre y un valor vacío no cuenta. El nombre se conserva TAL CUAL lo escribió el cliente
/// (la expresión ignora la caja y el original no normalizaba), así que un
/// `name="Lesson"` no rellena el campo `lesson`, igual que en Node.
fn extraer_parametros(cola: &str) -> Vec<(String, String)> {
    let mut salida: Vec<(String, String)> = Vec::new();
    if cola.is_empty() {
        return salida;
    }
    let Some(Ok(todas)) = bloques().map(|re| re.todas(cola)) else {
        return salida;
    };
    for m in todas {
        let nombre = recortar_js(m.grupo(1).unwrap_or("")).to_string();
        let valor = recortar_js(m.grupo(2).unwrap_or(""));
        if !valor.is_empty() && !salida.iter().any(|(n, _)| *n == nombre) {
            salida.push((nombre, valor.to_string()));
        }
    }
    salida
}

/// Sanea un payload de memoria reparando fugas de serialización (sin pérdida):
///
/// 1. Detecta fuga en `trigger`, `lesson` y `evidence`; si no hay, devuelve la entrada intacta.
/// 2. Limpia cada campo fugado (se queda con el texto real) y acumula la cola.
/// 3. Recupera los campos hermanos VACÍOS desde los bloques de la cola; NUNCA pisa un valor ya
///    presente.
///
/// Un payload que no es un objeto se devuelve tal cual.
pub fn sanear_carga_de_memoria(entrada: &Valor) -> Saneado {
    let intacto = || Saneado {
        carga: entrada.clone(),
        reparada: false,
        recuperados: Vec::new(),
    };
    let Valor::Objeto(origen) = entrada else {
        return intacto();
    };
    let con_fuga: Vec<&str> = CAMPOS_CON_FUGA
        .iter()
        .copied()
        .filter(|f| origen.obtener(f).is_some_and(tiene_fuga))
        .collect();
    if con_fuga.is_empty() {
        return intacto();
    }
    let mut carga: Objeto = origen.clone();
    let mut cola = String::new();
    for campo in con_fuga {
        // `tiene_fuga` garantiza que el campo es texto.
        if let Some(Valor::Texto(texto)) = origen.obtener(campo) {
            let (limpio, fugado) = partir_fuga(texto);
            carga.insertar(campo, Valor::Texto(limpio));
            cola.push('\n');
            cola.push_str(&fugado);
        }
    }
    let parametros = extraer_parametros(&cola);
    let mut recuperados: Vec<String> = Vec::new();
    for campo in CAMPOS_RECUPERABLES {
        if !esta_vacio(carga.obtener(campo)) {
            continue;
        }
        if let Some((_, valor)) = parametros.iter().find(|(n, _)| n == campo) {
            carga.insertar(campo, Valor::Texto(valor.clone()));
            recuperados.push(campo.to_string());
        }
    }
    Saneado {
        carga: Valor::Objeto(carga),
        reparada: true,
        recuperados,
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::leer;

    #[test]
    fn repara_una_fuga_de_evidence() {
        let entrada = leer(
            r#"{"trigger":"t","lesson":"real.</lesson>\n<parameter name=\"evidence\">prueba</parameter>\n<parameter name=\"topic\">arq"}"#,
        )
        .unwrap();
        let r = sanear_carga_de_memoria(&entrada);
        assert!(r.reparada);
        assert_eq!(r.recuperados, vec!["evidence", "topic"]);
        assert_eq!(r.carga.campo("lesson").unwrap().como_texto(), Some("real."));
        assert_eq!(r.carga.campo("topic").unwrap().como_texto(), Some("arq"));
    }

    #[test]
    fn una_meta_memoria_no_se_trunca() {
        let entrada =
            leer(r#"{"lesson":"el bug mezcla </lesson> y <parameter name=\"...\"> en prosa"}"#)
                .unwrap();
        let r = sanear_carga_de_memoria(&entrada);
        assert!(!r.reparada);
        assert_eq!(r.carga, entrada);
    }
}
