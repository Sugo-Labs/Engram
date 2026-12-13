//! Mensajes del puente: de una línea de la entrada a una [`Peticion`] validada y de un
//! resultado o un error a la línea de respuesta.
//!
//! Es el ÚNICO sitio que conoce los nombres de los campos del protocolo de líneas (ver la
//! cabecera de [`crate::puente`]): quien necesite construir o leer un mensaje pasa por aquí.
//!
//! Puerta pública: [`Peticion`], [`Rechazo`], [`interpretar`], [`respuesta_ok`],
//! [`respuesta_error`], [`respuesta_de`], [`TIEMPO_MAXIMO`].

use crate::compat_js::es_entero_js;
use crate::error::ErrorTuberia;
use crate::json::{self, objeto, Objeto, Valor};
// La regla del `id` (texto o entero seguro) tiene un solo dueño, el servidor MCP: el puente
// habla el mismo JSON-RPC y una copia podría divergir y aceptar ids que el cliente no devuelve idénticos.
use crate::mcp::mensaje::id_valido;
use std::time::Duration;

/// Mayor `tiempo_ms` que se acepta (10 min). Toda espera lleva cota: un valor desmesurado
/// dejaría un hilo colgado esperando a un demonio que no contesta.
pub const TIEMPO_MAXIMO: Duration = Duration::from_millis(600_000);

/// Petición ya validada.
#[derive(Debug, Clone, PartialEq)]
pub struct Peticion {
    /// Identificador tal cual llegó (texto o entero), para devolverlo idéntico.
    pub id: Valor,
    /// Método del demonio (`admin.status`, `tool.call`...). No se interpreta.
    pub metodo: String,
    /// Parámetros del método (objeto; vacío si no venían).
    pub params: Valor,
    /// Si esta petición puede lanzar el demonio cuando nadie escucha.
    pub arrancar: bool,
    /// Tiempo máximo de la llamada; `None` = el del contrato (`Cliente::llamar_por_defecto`).
    pub tiempo: Option<Duration>,
}

/// Línea rechazada: lo que se contesta y con qué `id`.
#[derive(Debug, Clone, PartialEq)]
pub struct Rechazo {
    /// `id` de la petición si se pudo leer; `null` si no (línea ilegible o `id` inválido).
    pub id: Valor,
    /// Texto humano del motivo.
    pub mensaje: String,
}

impl Rechazo {
    /// Línea de respuesta de este rechazo (`bad_request`).
    pub fn respuesta(&self) -> Valor {
        respuesta_error(&self.id, "bad_request", &self.mensaje)
    }
}

/// Interpreta una línea de la entrada (sin el `\n`). `Ok(None)` para una línea vacía o de solo
/// espacios (no es una petición y no hay nada que contestar).
///
/// # Errors
///
/// [`Rechazo`] con el `id` legible, si lo hay, si la línea no es una petición válida.
pub fn interpretar(linea: &[u8]) -> Result<Option<Peticion>, Rechazo> {
    let texto = String::from_utf8_lossy(linea);
    if texto.trim().is_empty() {
        return Ok(None);
    }
    let sin_id = |mensaje: &str| Rechazo {
        id: Valor::Nulo,
        mensaje: mensaje.to_string(),
    };
    let valor = json::leer(&texto).map_err(|_| sin_id("la línea no es JSON válido"))?;
    let Valor::Objeto(campos) = &valor else {
        return Err(sin_id("la petición debe ser un objeto JSON"));
    };
    let id = match campos.obtener("id") {
        Some(i) if id_valido(i) => i.clone(),
        _ => return Err(sin_id("falta `id` o no es texto ni entero seguro")),
    };
    let rechazo = |mensaje: &str| Rechazo {
        id: id.clone(),
        mensaje: mensaje.to_string(),
    };
    let metodo = match campos.obtener("metodo").and_then(Valor::como_texto) {
        Some(m) if !m.is_empty() => m.to_string(),
        _ => return Err(rechazo("falta `metodo` o no es un texto no vacío")),
    };
    let params = match campos.obtener("params") {
        None | Some(Valor::Nulo) => Valor::Objeto(Objeto::new()),
        Some(p @ Valor::Objeto(_)) => p.clone(),
        Some(_) => return Err(rechazo("`params` debe ser un objeto")),
    };
    let arrancar = match campos.obtener("arrancar") {
        None | Some(Valor::Nulo) => false,
        Some(Valor::Booleano(b)) => *b,
        Some(_) => return Err(rechazo("`arrancar` debe ser booleano")),
    };
    let tiempo = match campos.obtener("tiempo_ms") {
        None | Some(Valor::Nulo) => None,
        Some(Valor::Numero(n)) if es_entero_js(*n) && *n >= 1.0 => {
            let t = Duration::from_millis(*n as u64);
            if t > TIEMPO_MAXIMO {
                return Err(rechazo("`tiempo_ms` excede el máximo de 600000"));
            }
            Some(t)
        }
        Some(_) => return Err(rechazo("`tiempo_ms` debe ser un entero positivo")),
    };
    Ok(Some(Peticion {
        id,
        metodo,
        params,
        arrancar,
        tiempo,
    }))
}

/// Respuesta de éxito: `{"id", "resultado"}`.
pub fn respuesta_ok(id: &Valor, resultado: Valor) -> Valor {
    objeto([("id", id.clone()), ("resultado", resultado)])
}

/// Respuesta de error: `{"id", "error": {"codigo", "mensaje"}}`.
pub fn respuesta_error(id: &Valor, codigo: &str, mensaje: &str) -> Valor {
    objeto([
        ("id", id.clone()),
        (
            "error",
            objeto([
                ("codigo", Valor::Texto(codigo.to_string())),
                ("mensaje", Valor::Texto(mensaje.to_string())),
            ]),
        ),
    ])
}

/// Respuesta de lo que devolvió la tubería: el resultado, o el error con su código estable.
pub fn respuesta_de(id: &Valor, r: Result<Valor, ErrorTuberia>) -> Valor {
    match r {
        Ok(v) => respuesta_ok(id, v),
        Err(e) => respuesta_error(id, e.codigo(), e.mensaje()),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn peticion(linea: &str) -> Peticion {
        interpretar(linea.as_bytes()).unwrap().unwrap()
    }

    fn rechazo(linea: &str) -> Rechazo {
        interpretar(linea.as_bytes()).unwrap_err()
    }

    #[test]
    fn minima_toma_los_valores_conservadores() {
        let p = peticion(r#"{"id":1,"metodo":"admin.status"}"#);
        assert_eq!(p.id, Valor::Numero(1.0));
        assert_eq!(p.metodo, "admin.status");
        assert_eq!(p.params, Valor::Objeto(Objeto::new()));
        // Por defecto NO arranca: un sondeo olvidado no debe resucitar un demonio parado.
        assert!(!p.arrancar);
        assert_eq!(p.tiempo, None);
    }

    #[test]
    fn completa() {
        let p = peticion(
            r#"{"id":"a","metodo":"tool.call","params":{"name":"stats"},"arrancar":true,"tiempo_ms":250}"#,
        );
        assert_eq!(p.id, Valor::Texto("a".into()));
        assert!(p.arrancar);
        assert_eq!(p.tiempo, Some(Duration::from_millis(250)));
        assert_eq!(
            p.params.campo("name").and_then(Valor::como_texto),
            Some("stats")
        );
    }

    #[test]
    fn lineas_vacias_se_saltan() {
        assert_eq!(interpretar(b""), Ok(None));
        assert_eq!(interpretar(b"  \t "), Ok(None));
    }

    #[test]
    fn rechazos_con_y_sin_id() {
        assert_eq!(rechazo("no es json").id, Valor::Nulo);
        assert_eq!(rechazo("[1]").id, Valor::Nulo);
        assert_eq!(rechazo(r#"{"metodo":"x"}"#).id, Valor::Nulo);
        assert_eq!(rechazo(r#"{"id":1.5,"metodo":"x"}"#).id, Valor::Nulo);
        assert_eq!(rechazo(r#"{"id":true,"metodo":"x"}"#).id, Valor::Nulo);
        let sin_metodo = rechazo(r#"{"id":7}"#);
        assert_eq!(sin_metodo.id, Valor::Numero(7.0));
        for malo in [
            r#"{"id":7,"metodo":""}"#,
            r#"{"id":7,"metodo":3}"#,
            r#"{"id":7,"metodo":"x","params":[]}"#,
            r#"{"id":7,"metodo":"x","arrancar":"si"}"#,
            r#"{"id":7,"metodo":"x","tiempo_ms":0}"#,
            r#"{"id":7,"metodo":"x","tiempo_ms":-5}"#,
            r#"{"id":7,"metodo":"x","tiempo_ms":1.5}"#,
            r#"{"id":7,"metodo":"x","tiempo_ms":600001}"#,
            r#"{"id":7,"metodo":"x","tiempo_ms":"9"}"#,
        ] {
            assert_eq!(rechazo(malo).id, Valor::Numero(7.0), "{malo}");
        }
    }

    #[test]
    fn respuestas_con_el_orden_de_claves_del_protocolo() {
        let id = Valor::Texto("k".into());
        assert_eq!(
            json::escribir(&respuesta_ok(&id, Valor::Booleano(true))).unwrap(),
            r#"{"id":"k","resultado":true}"#
        );
        assert_eq!(
            json::escribir(&respuesta_de(
                &id,
                Err(ErrorTuberia::SinDaemon("nadie".into()))
            ))
            .unwrap(),
            r#"{"id":"k","error":{"codigo":"sin_daemon","mensaje":"nadie"}}"#
        );
    }
}
