//! Herramientas MCP que anuncia el demonio (`admin.tools`) y su comprobación de existencia.
//!
//! La lista y los esquemas NO se escriben en el código: son DATO común a Node y a Rust en
//! `recursos/herramientas.json` (decisión D-23; antes eran unas 800 líneas
//! de literales dentro de `createApp`). Se incrustan en el ejecutable y se interpretan una sola
//! vez. `engram_reload` no está en el fichero: Node solo la anuncia con `ENGRAM_HOT_RELOAD` y el
//! demonio de Rust no tiene recarga en caliente, así que nunca la anuncia (aunque
//! `tool.call` con ese nombre siga contestando, igual que en Node con la recarga apagada).
//!
//! El mismo esquema decide también qué parámetros acepta cada herramienta ([`validar_claves`]):
//! una sola fuente para anunciar y para exigir, sin lista paralela que se desincronice.
//!
//! Puerta pública: [`lista`], [`existe`], [`validar_claves`].

use crate::error::ErrorRecursos;
use crate::json::Valor;
use crate::recursos::{datos, forma, Fichero};

/// El array de herramientas tal cual está en el fichero (`{name, description, inputSchema,
/// _meta?}` por entrada), listo para servirse como `result.tools`.
///
/// # Errors
///
/// [`ErrorRecursos`] si el fichero incrustado no tiene la forma esperada (una prueba lo descarta en
/// cada compilación, así que en la práctica no ocurre).
pub fn lista() -> Result<&'static [Valor], ErrorRecursos> {
    datos(Fichero::Herramientas)?
        .campo("herramientas")
        .and_then(Valor::como_lista)
        .ok_or_else(|| forma(Fichero::Herramientas, "falta la lista `herramientas`"))
}

/// ¿Está `nombre` entre las herramientas anunciadas? Es la comprobación de `unknown_tool`: se
/// decide ANTES de despachar para dar el código estable (el despacho de Node envolvería una tool
/// desconocida en `isError`, y el contrato exige que el cliente no la confunda con un fallo de
/// la herramienta).
///
/// # Errors
///
/// Los de [`lista`].
pub fn existe(nombre: &str) -> Result<bool, ErrorRecursos> {
    Ok(lista()?
        .iter()
        .any(|t| t.campo("name").and_then(Valor::como_texto) == Some(nombre)))
}

/// Tope de claves desconocidas que se nombran en el mensaje: un cliente que manda cientos no debe
/// producir un error del tamaño de su petición.
const MAX_CLAVES_NOMBRADAS: usize = 8;

/// Largo máximo (en caracteres) de una clave para buscarle parecido: acota el coste de la
/// distancia de edición, que es cuadrática, ante una clave arbitrariamente larga.
const MAX_LARGO_PARA_SUGERIR: usize = 64;

/// Claves que una herramienta YA NO declara pero cuya llamada antigua debe llegar a su manejador.
/// Único dueño del dato: no figuran en `inputSchema.properties` (el anuncio `tools/list` no cambia
/// ni sugiere parámetros muertos) y [`validar_claves`] las deja pasar.
///
/// Causa raíz que evita: `set_preference` pasó a plan/revisión/confirmar (capas, 5.1.0) y su
/// manejador contesta a la forma antigua `{trigger, lesson, topic}` sin escribir nada y con el
/// procedimiento nuevo; si esta puerta la rechazara como «parámetro desconocido», el cliente que
/// aún usa la forma vieja no sabría cómo migrar.
const CLAVES_RETIRADAS: &[(&str, &[&str])] = &[("set_preference", &["trigger", "lesson", "topic"])];

/// Distancia de edición de Levenshtein entre dos textos (inserciones, borrados y sustituciones de
/// caracteres), con dos filas en vez de la matriz entera.
fn distancia(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut previa: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut actual = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            let sustitucion = previa[j] + usize::from(ca != *cb);
            actual.push(sustitucion.min(previa[j + 1] + 1).min(actual[j] + 1));
        }
        previa = actual;
    }
    previa[b.len()]
}

/// La clave declarada más parecida a `k`, si lo bastante cercana para ser un descuido de
/// escritura («detalle» por «detail»: dos ediciones) y no otra cosa. En empate gana la primera
/// declarada.
fn parecida<'a>(k: &str, validas: &[&'a str]) -> Option<&'a str> {
    if k.chars().count() > MAX_LARGO_PARA_SUGERIR {
        return None;
    }
    let tope = 2.max(k.chars().count() / 3);
    validas
        .iter()
        .map(|v| (distancia(&k.to_lowercase(), &v.to_lowercase()), *v))
        .filter(|(d, _)| *d <= tope)
        .min_by_key(|(d, _)| *d)
        .map(|(_, v)| v)
}

/// Rechaza las claves de `args` que el esquema publicado de `nombre` no declara.
///
/// Causa raíz que evita: ninguna herramienta validaba claves desconocidas, así que quien llamaba a
/// `pending` con `detalle` (la clave de `handoff`) perdía el texto sin aviso. Invariante: lo que
/// una herramienta no declara en su `inputSchema.properties` no se ignora en silencio, se rechaza
/// ANTES de ejecutar nada y con el nombre del parámetro parecido y la lista de los válidos. Vale
/// para todas las del catálogo (también `get_adn`, que no pasa por el marco común); ninguna
/// admite claves libres a propósito (el esquema no usa `additionalProperties`); la única excepción
/// son las [`CLAVES_RETIRADAS`], que llegan al manejador para que explique la migración. Un `args` que no
/// es un objeto no tiene claves que mirar: su tipo lo tratan las propias herramientas.
///
/// Divergencia deliberada con Node, que ignoraba toda clave ajena; las pruebas diferenciales
/// ejecutan la herramienta directa (sin esta puerta) y siguen comparando con sus grabaciones.
///
/// # Errors
///
/// El mensaje, con el prefijo de la herramienta, listo para viajar como error de la herramienta;
/// también si el fichero de herramientas es ilegible (nada se ejecuta sin poder comprobarlo).
pub fn validar_claves(nombre: &str, args: Option<&Valor>) -> Result<(), String> {
    let Some(Valor::Objeto(dadas)) = args else {
        return Ok(());
    };
    let esquema = lista()
        .map_err(|e| format!("{nombre}: {e}"))?
        .iter()
        .find(|t| t.campo("name").and_then(Valor::como_texto) == Some(nombre))
        .and_then(|t| t.campo("inputSchema"));
    let validas: Vec<&str> = esquema
        .and_then(|e| e.campo("properties"))
        .and_then(Valor::como_objeto)
        .map(|p| p.iter().map(|(k, _)| k).collect())
        .unwrap_or_default();
    let retiradas: &[&str] = CLAVES_RETIRADAS
        .iter()
        .find(|(n, _)| *n == nombre)
        .map_or(&[], |(_, claves)| claves);
    let ajenas: Vec<&str> = dadas
        .iter()
        .map(|(k, _)| k)
        .filter(|k| !validas.contains(k) && !retiradas.contains(k))
        .collect();
    if ajenas.is_empty() {
        return Ok(());
    }
    let mut frases: Vec<String> = ajenas
        .iter()
        .take(MAX_CLAVES_NOMBRADAS)
        .map(|k| match parecida(k, &validas) {
            Some(p) => format!("parámetro desconocido \"{k}\"; ¿querías \"{p}\"?"),
            None => format!("parámetro desconocido \"{k}\"."),
        })
        .collect();
    if ajenas.len() > MAX_CLAVES_NOMBRADAS {
        frases.push(format!("(y {} más)", ajenas.len() - MAX_CLAVES_NOMBRADAS));
    }
    let admitidos = if validas.is_empty() {
        "No admite ningún parámetro.".to_string()
    } else {
        format!("Válidos: {}.", validas.join(", "))
    };
    Err(format!("{nombre}: {} {admitidos}", frases.join(" ")))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    // Desde la 5.1.0 son 17: `edit_preference` y `delete_preference` se retiraron (retocar y retirar
    // son operaciones del plan de `set_preference`, spec de las capas, criterio 12).
    fn son_las_diecisiete_incondicionales_con_su_esquema() {
        let l = lista().unwrap();
        assert_eq!(l.len(), 17);
        assert!(!existe("edit_preference").unwrap() && !existe("delete_preference").unwrap());
        for t in l {
            let nombre = t.campo("name").and_then(Valor::como_texto).unwrap();
            assert!(!nombre.is_empty());
            assert!(t.campo("description").and_then(Valor::como_texto).is_some());
            assert!(t.campo("inputSchema").is_some(), "{nombre} sin inputSchema");
        }
        assert!(existe("recall").unwrap());
        assert!(existe("get_adn").unwrap());
        assert!(existe("handoff").unwrap());
        // Condicional a la recarga en caliente de Node: no se anuncia.
        assert!(!existe("engram_reload").unwrap());
        assert!(!existe("no_existe").unwrap());
    }

    #[test]
    fn solo_las_tres_calientes_se_cargan_de_entrada() {
        let calientes: Vec<&str> = lista()
            .unwrap()
            .iter()
            .filter(|t| {
                t.campo("_meta")
                    .and_then(|m| m.campo("anthropic/alwaysLoad"))
                    .and_then(Valor::como_booleano)
                    == Some(true)
            })
            .filter_map(|t| t.campo("name").and_then(Valor::como_texto))
            .collect();
        assert_eq!(calientes, vec!["recall", "remember", "mark_useful"]);
    }

    #[test]
    fn claves_ajenas_se_rechazan_con_sugerencia_y_lista() {
        let args = crate::json::leer(r#"{"op":"add","detalle":"x","zzz":1}"#).unwrap();
        let m = validar_claves("pending", Some(&args)).unwrap_err();
        assert!(m.starts_with("pending: parámetro desconocido \"detalle\"; ¿querías \"detail\"?"));
        assert!(m.contains("parámetro desconocido \"zzz\"."));
        assert!(m.contains("Válidos: op, action, detail,"));
        let sin = crate::json::leer(r#"{"op":"add","detail":"x"}"#).unwrap();
        assert_eq!(validar_claves("pending", Some(&sin)), Ok(()));
        // Sin argumentos o con un no-objeto no hay claves que mirar.
        assert_eq!(validar_claves("pending", None), Ok(()));
        assert_eq!(validar_claves("pending", Some(&Valor::Nulo)), Ok(()));
    }

    #[test]
    fn la_llamada_antigua_de_set_preference_llega_al_manejador() {
        let antigua = crate::json::leer(r#"{"trigger":"t","lesson":"l","topic":"x"}"#).unwrap();
        assert_eq!(validar_claves("set_preference", Some(&antigua)), Ok(()));
        // Solo se perdona lo retirado: una clave inventada sigue rechazándose, y lo retirado no
        // se perdona en otra herramienta.
        let inventada = crate::json::leer(r#"{"trigger":"t","zzz":1}"#).unwrap();
        let m = validar_claves("set_preference", Some(&inventada)).unwrap_err();
        assert!(m.contains("parámetro desconocido \"zzz\"."), "{m}");
        assert!(!m.contains("\"trigger\""), "{m}");
        let otra = crate::json::leer(r#"{"trigger":"t"}"#).unwrap();
        assert!(validar_claves("pending", Some(&otra)).is_err());
        // El anuncio no las declara: `tools/list` no cambia.
        let anunciadas = lista()
            .unwrap()
            .iter()
            .find(|t| t.campo("name").and_then(Valor::como_texto) == Some("set_preference"))
            .and_then(|t| t.campo("inputSchema"))
            .and_then(|e| e.campo("properties"))
            .and_then(Valor::como_objeto)
            .unwrap();
        assert!(anunciadas
            .iter()
            .all(|(k, _)| !["trigger", "lesson", "topic"].contains(&k)));
    }

    #[test]
    fn herramienta_sin_parametros_no_admite_ninguno() {
        let args = crate::json::leer(r#"{"x":1}"#).unwrap();
        let m = validar_claves("health", Some(&args)).unwrap_err();
        assert!(m.ends_with("No admite ningún parámetro."), "{m}");
    }

    #[test]
    fn distancia_y_parecido() {
        assert_eq!(distancia("detalle", "detail"), 2);
        assert_eq!(distancia("", "abc"), 3);
        assert_eq!(parecida("Detail", &["detail"]), Some("detail"));
        assert_eq!(parecida("completamente_otra", &["op", "id"]), None);
        assert_eq!(parecida(&"x".repeat(100), &["x"]), None);
    }
}
