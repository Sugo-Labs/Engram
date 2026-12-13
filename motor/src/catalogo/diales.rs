//! Protocolo de configuración de los hooks: los 24 diales y su resolución desde el entorno
//! (porte de `src/config/HookConfig.js`).
//!
//! La especificación (tipo, default, rango, valores admitidos, motivo de cada default) es DATO y
//! vive en `recursos/hook-config.json`, común a Node y a Rust y por eso incrustado
//! ([`crate::recursos`]): un default cambiado en una copia y no en la otra haría que el panel
//! mintiera. La lógica (parseo con la semántica de `parseInt`/`parseFloat`, rango, valores
//! admitidos, semántica de los booleanos según su default) vive en código en los dos lados: es
//! la única parte que no es dato.
//!
//! Los mensajes de error son los de Node (texto propio del módulo, no de V8) para que las
//! pruebas diferenciales los comparen byte a byte.
//!
//! Divergencia aceptada: `printSummary` (volcado por consola para depurar) no se porta; llegará,
//! si hace falta, con las órdenes de consola.
//!
//! `protocol_version` del fichero de datos lo consume solo el volcado de depuración de Node
//! (`printSummary`, no portado): Rust no lo lee ni lo valida, y el campo se queda en el fichero
//! porque es de Node.
//!
//! Puerta pública: [`esquema`], [`Parametro`], [`TipoDial`], [`resolver`], [`ErrorDial`].

use crate::compat_js::{a_minusculas, analizar_entero_js, analizar_flotante_js};
use crate::error::ErrorRecursos;
use crate::json::{numero_a_texto, Objeto, Valor};
use crate::recursos::{datos, forma, Fichero};
use std::fmt;
use std::sync::OnceLock;

/// Tipo declarado de un dial.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TipoDial {
    /// Entero (`parseInt`).
    Int,
    /// Decimal (`parseFloat`).
    Float,
    /// Texto.
    Texto,
    /// Interruptor.
    Booleano,
}

/// Especificación de un dial.
#[derive(Debug, Clone, PartialEq)]
pub struct Parametro {
    /// Nombre corto (clave del objeto resuelto).
    pub nombre: String,
    /// Variable de entorno que lo gobierna.
    pub clave_env: String,
    /// Tipo.
    pub tipo: TipoDial,
    /// Valor por defecto (número, texto o booleano según el tipo).
    pub por_defecto: Valor,
    /// Mínimo admitido (numéricos); si hay mínimo hay máximo.
    pub minimo: Option<f64>,
    /// Máximo admitido.
    pub maximo: Option<f64>,
    /// Valores permitidos (solo textos con lista cerrada).
    pub permitidos: Option<Vec<String>>,
    /// Qué hace.
    pub descripcion: String,
    /// Por qué ese default.
    pub motivo: String,
    /// Referencia del corpus que lo justifica, si la hay.
    pub incidencia: Option<String>,
}

/// Fallo al resolver los diales. `Display` es el texto exacto de Node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorDial {
    /// Valor de tipo incorrecto (`TypeError` en Node).
    Tipo {
        /// Variable de entorno.
        clave: String,
        /// Detalle (`Expected int, got x`).
        detalle: String,
    },
    /// Valor fuera de rango (`RangeError` en Node).
    Rango {
        /// Variable de entorno.
        clave: String,
        /// Valor ya parseado, en texto de JavaScript.
        valor: String,
        /// Mínimo, en texto de JavaScript.
        minimo: String,
        /// Máximo, en texto de JavaScript.
        maximo: String,
    },
    /// Valor fuera de la lista cerrada (`TypeError` en Node).
    NoPermitido {
        /// Variable de entorno.
        clave: String,
        /// Valor recibido.
        valor: String,
        /// Lista permitida como la escribe `JSON.stringify`.
        permitidos: String,
    },
}

impl fmt::Display for ErrorDial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorDial::Tipo { clave, detalle } => write!(f, "Parameter {clave}: {detalle}"),
            ErrorDial::Rango {
                clave,
                valor,
                minimo,
                maximo,
            } => write!(
                f,
                "Parameter {clave}: value {valor} out of range [{minimo}, {maximo}]"
            ),
            ErrorDial::NoPermitido {
                clave,
                valor,
                permitidos,
            } => write!(
                f,
                "Parameter {clave}: value \"{valor}\" not in allowed set {permitidos}"
            ),
        }
    }
}

impl std::error::Error for ErrorDial {}

struct Esquema {
    parametros: Vec<Parametro>,
}

fn esquema_completo() -> Result<&'static Esquema, ErrorRecursos> {
    static E: OnceLock<Result<Esquema, ErrorRecursos>> = OnceLock::new();
    E.get_or_init(|| {
        let d = datos(Fichero::HookConfig)?;
        let lista = d
            .campo("parametros")
            .and_then(Valor::como_lista)
            .ok_or_else(|| forma(Fichero::HookConfig, "falta la lista `parametros`"))?;
        let parametros = lista
            .iter()
            .map(parametro_de)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Esquema { parametros })
    })
    .as_ref()
    .map_err(Clone::clone)
}

fn parametro_de(v: &Valor) -> Result<Parametro, ErrorRecursos> {
    let texto = |c: &str| {
        v.campo(c)
            .and_then(Valor::como_texto)
            .map(str::to_string)
            .ok_or_else(|| forma(Fichero::HookConfig, format!("parámetro sin texto `{c}`")))
    };
    let nombre = texto("name")?;
    let tipo = match texto("type")?.as_str() {
        "int" => TipoDial::Int,
        "float" => TipoDial::Float,
        "string" => TipoDial::Texto,
        "boolean" => TipoDial::Booleano,
        otro => {
            return Err(forma(
                Fichero::HookConfig,
                format!("{nombre}: tipo desconocido «{otro}»"),
            ))
        }
    };
    let numero = |c: &str| v.campo(c).and_then(Valor::como_numero);
    let (minimo, maximo) = (numero("min"), numero("max"));
    if minimo.is_some() != maximo.is_some() {
        return Err(forma(
            Fichero::HookConfig,
            format!("{nombre}: min y max van juntos"),
        ));
    }
    let permitidos = v
        .campo("allowed")
        .and_then(Valor::como_lista)
        .map(|l| {
            l.iter()
                .map(|x| x.como_texto().map(str::to_string))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| {
                    forma(
                        Fichero::HookConfig,
                        format!("{nombre}: `allowed` solo admite textos"),
                    )
                })
        })
        .transpose()?;
    Ok(Parametro {
        clave_env: texto("envKey")?,
        tipo,
        por_defecto: v.campo("default").cloned().unwrap_or(Valor::Nulo),
        minimo,
        maximo,
        permitidos,
        descripcion: texto("description")?,
        motivo: texto("reason")?,
        incidencia: v
            .campo("issue")
            .and_then(Valor::como_texto)
            .map(str::to_string),
        nombre,
    })
}

/// Especificación de todos los diales, en el orden del fichero (`getSchema()`).
///
/// # Errors
///
/// [`ErrorRecursos`] si el fichero de datos incrustado no tiene la forma esperada.
pub fn esquema() -> Result<&'static [Parametro], ErrorRecursos> {
    Ok(&esquema_completo()?.parametros)
}

/// Texto de un valor de JavaScript tal como lo escribe una plantilla (`${v}`).
fn texto_js(v: &Valor) -> String {
    match v {
        Valor::Numero(n) => numero_a_texto(*n),
        Valor::Texto(t) => t.clone(),
        Valor::Booleano(b) => b.to_string(),
        Valor::Nulo => "null".to_string(),
        // Los defaults del fichero solo son números, textos y booleanos.
        _ => String::new(),
    }
}

/// `JSON.stringify` de una lista de textos (`["a","b"]`), para el mensaje de valor no permitido.
fn lista_json(l: &[String]) -> String {
    let partes: Vec<String> = l
        .iter()
        .map(|t| {
            crate::json::escribir(&Valor::Texto(t.clone())).unwrap_or_else(|_| format!("\"{t}\""))
        })
        .collect();
    format!("[{}]", partes.join(","))
}

/// Resuelve la configuración de los hooks a partir de un entorno (`resolve(env)`).
///
/// `entorno(clave)` da el valor de la variable si está definida (aunque sea vacío: una variable
/// vacía NO cae al default, como en Node). Devuelve un objeto `nombre -> valor` con el orden del
/// esquema. Cada dial se parsea según su tipo, luego se valida el rango y la lista de valores
/// permitidos; el primer fallo corta.
///
/// # Errors
///
/// [`ErrorDial`] si el valor de un dial no se puede interpretar según su tipo, queda fuera de rango
/// o no está entre los permitidos; el primer fallo corta.
pub fn resolver(entorno: impl Fn(&str) -> Option<String>) -> Result<Objeto, ErrorDial> {
    let mut resuelto = Objeto::new();
    // Un esquema ilegible no debería ocurrir (los datos van incrustados y los valida una
    // prueba); si ocurre se resuelve como «sin diales» antes que romper al hook.
    let Ok(parametros) = esquema() else {
        return Ok(resuelto);
    };
    for p in parametros {
        let de_entorno = entorno(&p.clave_env);
        let a_usar: Valor = match &de_entorno {
            Some(t) => Valor::Texto(t.clone()),
            None => p.por_defecto.clone(),
        };
        let error_tipo = |detalle: String| ErrorDial::Tipo {
            clave: p.clave_env.clone(),
            detalle,
        };
        let parseado = match p.tipo {
            TipoDial::Int => {
                let n = analizar_entero_js(&texto_js(&a_usar));
                if n.is_nan() {
                    return Err(error_tipo(format!(
                        "Expected int, got {}",
                        texto_js(&a_usar)
                    )));
                }
                Valor::Numero(n)
            }
            TipoDial::Float => {
                let n = analizar_flotante_js(&texto_js(&a_usar));
                if n.is_nan() {
                    return Err(error_tipo(format!(
                        "Expected float, got {}",
                        texto_js(&a_usar)
                    )));
                }
                Valor::Numero(n)
            }
            TipoDial::Booleano => match &a_usar {
                Valor::Booleano(b) => Valor::Booleano(*b),
                Valor::Texto(t) => {
                    // Default true: se apaga con '0' o 'false'. Default false: se enciende con
                    // '1' o 'true'. La semántica depende del default para que ambos sean
                    // «fail-safe» hacia su estado por defecto ante basura.
                    let minuscula = a_minusculas(t);
                    Valor::Booleano(if p.por_defecto == Valor::Booleano(true) {
                        t != "0" && minuscula != "false"
                    } else {
                        t == "1" || minuscula == "true"
                    })
                }
                otro => Valor::Booleano(crate::compat_js::es_verdadero_js(otro)),
            },
            TipoDial::Texto => Valor::Texto(texto_js(&a_usar)),
        };
        if let (TipoDial::Int | TipoDial::Float, Some(min)) = (p.tipo, p.minimo) {
            let n = parseado.como_numero().unwrap_or(f64::NAN);
            let max = p.maximo.unwrap_or(f64::INFINITY);
            if n < min || n > max {
                return Err(ErrorDial::Rango {
                    clave: p.clave_env.clone(),
                    valor: numero_a_texto(n),
                    minimo: numero_a_texto(min),
                    maximo: numero_a_texto(max),
                });
            }
        }
        if let (Some(permitidos), Valor::Texto(t)) = (&p.permitidos, &parseado) {
            if !permitidos.iter().any(|x| x == t) {
                return Err(ErrorDial::NoPermitido {
                    clave: p.clave_env.clone(),
                    valor: t.clone(),
                    permitidos: lista_json(permitidos),
                });
            }
        }
        resuelto.insertar(p.nombre.clone(), parseado);
    }
    Ok(resuelto)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn el_esquema_real_tiene_24_diales() {
        let e = esquema().unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(e.len(), 24);
        assert_eq!(e[0].clave_env, "MCP_MEMORY_HOOK_TOP_K");
    }

    #[test]
    fn sin_entorno_salen_los_defaults() {
        let r = resolver(|_| None).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(r.obtener("top_k"), Some(&Valor::Numero(10.0)));
        assert_eq!(r.obtener("use_weights"), Some(&Valor::Booleano(true)));
        assert_eq!(
            r.obtener("order_by"),
            Some(&Valor::Texto("similarity".into()))
        );
    }

    #[test]
    fn rechaza_basura_con_el_mensaje_de_node() {
        let e = resolver(|c| (c == "MCP_MEMORY_HOOK_TOP_K").then(|| "abc".to_string()));
        assert_eq!(
            e.map_err(|e| e.to_string()),
            Err("Parameter MCP_MEMORY_HOOK_TOP_K: Expected int, got abc".to_string())
        );
        let e = resolver(|c| (c == "MCP_MEMORY_HOOK_TOP_K").then(|| "99".to_string()));
        assert_eq!(
            e.map_err(|e| e.to_string()),
            Err("Parameter MCP_MEMORY_HOOK_TOP_K: value 99 out of range [1, 50]".to_string())
        );
    }
}
