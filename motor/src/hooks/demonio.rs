//! Pieza común de los hooks que hablan con el demonio por la tubería (porte de
//! `src/daemon/hook-fachada.js`, sin su camino «directo»).
//!
//! La usan `oido`, `session_end`, `stopfailure` y los relés (`rele`, `antigravity_rele`): conecta como cliente
//! `hook` con la base y el entorno del contexto, arranca el demonio si nadie escucha (salvo
//! [`conectar_sin_arrancar`], que nunca lo arranca; qué demonio
//! lo decide `rutas::demonio`, resuelto dentro de `tuberia`: D-722) y
//! pide `hook.event`. Decisiones del traspaso que concentra:
//!
//! - D-2: no existe modo directo. Si no hay demonio o la llamada falla, el hook calla y sale
//!   con 0; quien llama decide la salida mínima que su contrato exige (`{}`, nada...) y
//!   añade [`aviso_inalcanzable`] cuando procede.
//! - D-3: `ENGRAM_DAEMON=0` significa «no contactar con el demonio» ([`Desenlace::Desactivado`]).
//!   Es una comparación EXACTA (sin recortar ni plegar caja), como `!== '0'` de Node.
//!
//! Además aloja [`con_limite`], el temporizador de seguridad que tenían los guiones de Node
//! (`setTimeout(..., exit)`): un hook cuyo demonio no contesta no puede colgar al cliente
//! hasta que éste lo mate.
//!
//! Puerta pública: [`Peticion`], [`Respuesta`], [`Desenlace`], [`permitido`], [`opciones`],
//! [`conectar`], [`conectar_sin_arrancar`], [`pedir_hook`], [`pedir_hook_sin_arrancar`],
//! [`aviso_inalcanzable`], [`con_limite`].

use super::Contexto;
use crate::error::ErrorTuberia;
use crate::json::{Objeto, Valor};
use crate::tuberia::{Cliente, Opciones, TipoCliente};
use std::sync::mpsc;
use std::time::Duration;

/// Qué se le pide al demonio: los parámetros de `hook.event` (contrato §4.2).
#[derive(Debug, Clone)]
pub struct Peticion<'a> {
    /// Nombre del hook del contrato (`user-prompt`, `toque-limite`...).
    pub hook: &'a str,
    /// Carga útil: el evento que leyó el hook, tal cual.
    pub payload: &'a Valor,
    /// `session_id` del evento; `None` = ausente en el evento, y entonces NO viaja (en JS un
    /// `undefined` desaparece al serializar; un `null` o cualquier otro valor sí viaja).
    pub sesion: Option<&'a Valor>,
    /// Cliente que DECLARA el adaptador: el demonio no puede deducirlo de su propio entorno
    /// sin equivocarse (partía la sesión en dos filas). `None` no viaja.
    pub cliente_id: Option<&'a str>,
    /// Superficie del cliente (`cli`, `app`, `ide`...); `None` o vacía no viaja.
    pub superficie: Option<&'a str>,
    /// Ámbito de proyecto: `None` = no viaja; `Some(None)` viaja como `null` («sin proyecto»,
    /// valor legítimo distinto de «no lo digo»); `Some(Some(x))` viaja como texto.
    pub ambito: Option<Option<&'a str>>,
}

/// Respuesta de `hook.event` ya interpretada como lo hacía `ejecutarHook`.
#[derive(Debug, Clone, PartialEq)]
pub struct Respuesta {
    /// `output` del demonio tal cual (`null`/ausente = `""`). Se deja como [`Valor`] porque
    /// Node decide por veracidad y solo escribe si es texto: ver [`Respuesta::salida_texto`].
    pub salida: Valor,
    /// `exitCode` del demonio si es un entero que cabe en `i32`; si no, 0.
    pub codigo: i32,
}

impl Respuesta {
    /// El texto a escribir en stdout con la semántica de `if (output) stdout.write(output)`.
    ///
    /// `Some("")` = nada que escribir (texto vacío o valor falso: `null`, `false`, `0`...).
    /// `None` = el demonio devolvió algo verdadero que no es texto; Node lanzaba un
    /// `TypeError` al escribirlo y el hook lo trataba como error interno: el llamador debe
    /// hacer lo mismo (mensaje propio, stdout vacío, código 0).
    pub fn salida_texto(&self) -> Option<String> {
        match &self.salida {
            Valor::Texto(t) => Some(t.clone()),
            otro if !crate::compat_js::es_verdadero_js(otro) => Some(String::new()),
            _ => None,
        }
    }
}

/// Resultado de intentar servir un hook por el demonio.
#[derive(Debug, Clone, PartialEq)]
pub enum Desenlace {
    /// `ENGRAM_DAEMON=0`: no se ha contactado con el demonio (D-3). El hook sale mudo.
    Desactivado,
    /// El demonio contestó.
    Servido(Respuesta),
    /// No hay demonio o la llamada falló; lleva el código estable del error (`sin_daemon`,
    /// `timeout`...), el mismo que Node ponía en su aviso.
    Inalcanzable(String),
}

/// `true` salvo que `ENGRAM_DAEMON` valga exactamente `0` (D-3).
pub fn permitido(ctx: &Contexto) -> bool {
    ctx.config.texto("ENGRAM_DAEMON") != Some("0")
}

/// Opciones de conexión de un hook: base del contexto (`MCP_MEMORY_DB` o la de la raíz),
/// cliente `hook`, arranque automático permitido (los cinco hooks de esta pieza lo hacían en
/// Node con `ensureDaemon`) y la raíz de instalación del contexto.
pub fn opciones(ctx: &Contexto) -> Opciones {
    let mut o = Opciones::nuevas(ctx.rutas.base_de(&ctx.config), TipoCliente::Hook);
    o.raiz = Some(ctx.rutas.raiz().to_path_buf());
    o.config = ctx.config.clone();
    o
}

/// Conecta con el demonio, arrancándolo si nadie escucha.
///
/// # Errors
///
/// Los de [`Cliente::conectar`] (`sin_daemon` si no llega a haber demonio dentro del presupuesto).
pub fn conectar(ctx: &Contexto) -> Result<Cliente, ErrorTuberia> {
    Cliente::conectar(opciones(ctx))
}

/// Conecta con el demonio SOLO si ya hay uno escuchando: jamás lo arranca. Para quien avisa de
/// algo que solo importa a un demonio vivo (el fin de sesión despide al oído de esa sesión): sin
/// demonio no hay oído que despedir, y levantar uno para eso sería absurdo.
///
/// # Errors
///
/// Los de [`Cliente::conectar`]; `sin_daemon` en cuanto se ve que nadie escucha (un solo intento).
pub fn conectar_sin_arrancar(ctx: &Contexto) -> Result<Cliente, ErrorTuberia> {
    let mut o = opciones(ctx);
    o.arrancar_demonio = false;
    Cliente::conectar(o)
}

/// Parámetros de `hook.event` en el orden de claves de Node (`hook`, `payload`,
/// `session_id`, `client_id`, `client_surface`, `client_scope`): el orden es observable en el hilo del
/// contrato y las pruebas de paridad comparan la petición byte a byte.
fn parametros(p: &Peticion<'_>) -> Valor {
    let mut o = Objeto::new();
    o.insertar("hook", Valor::Texto(p.hook.to_string()));
    o.insertar("payload", p.payload.clone());
    if let Some(s) = p.sesion {
        o.insertar("session_id", s.clone());
    }
    if let Some(c) = p.cliente_id.filter(|c| !c.is_empty()) {
        o.insertar("client_id", Valor::Texto(c.to_string()));
    }
    if let Some(sf) = p.superficie.filter(|s| !s.is_empty()) {
        o.insertar("client_surface", Valor::Texto(sf.to_string()));
    }
    if let Some(a) = p.ambito {
        o.insertar(
            "client_scope",
            a.map_or(Valor::Nulo, |t| Valor::Texto(t.to_string())),
        );
    }
    Valor::Objeto(o)
}

/// Interpreta el `result` de `hook.event` (`{output, exitCode}`); ver [`Respuesta`].
fn interpretar(resultado: &Valor) -> Respuesta {
    let salida = match resultado.campo("output") {
        None | Some(Valor::Nulo) => Valor::Texto(String::new()),
        Some(v) => v.clone(),
    };
    // `Number.isInteger`: finito y sin parte fraccionaria. Fuera de `i32` (algo que el
    // demonio real nunca envía) se degrada a 0, el valor seguro.
    let codigo = resultado
        .campo("exitCode")
        .and_then(Valor::como_numero)
        .filter(|n| crate::compat_js::es_entero_js(*n) && n.abs() <= f64::from(i32::MAX))
        .map_or(0, |n| n as i32);
    Respuesta { salida, codigo }
}

/// Sirve un hook por el demonio: conecta (arrancándolo si hace falta), llama a `hook.event`
/// con el tiempo del contrato (60 s: la primera vez el demonio puede estar cargando el
/// modelo) y cierra SIEMPRE la conexión, haya ido bien o mal.
///
/// Nunca devuelve un error: lo que en Node era una excepción de transporte es
/// [`Desenlace::Inalcanzable`], porque un hook jamás debe romper al cliente.
pub fn pedir_hook(ctx: &Contexto, peticion: &Peticion<'_>) -> Desenlace {
    servir(ctx, peticion, true)
}

/// Como [`pedir_hook`] pero SIN arrancar el demonio si nadie escucha (un solo intento: `sin_daemon`
/// = [`Desenlace::Inalcanzable`]). Para los hooks que corren en cada herramienta (el freno de
/// escritura): levantar un demonio y esperar su arranque desde un `PreToolUse` colgaría la
/// herramienta del usuario, y sin demonio no hay marcas ni registro que consultar, así que lo
/// correcto es dejar pasar.
pub fn pedir_hook_sin_arrancar(ctx: &Contexto, peticion: &Peticion<'_>) -> Desenlace {
    servir(ctx, peticion, false)
}

/// Cuerpo común de [`pedir_hook`] y [`pedir_hook_sin_arrancar`]: lo único que cambia entre ellos es
/// si se arranca el demonio, y duplicar el resto haría que divergieran en cuanto se toca la
/// conexión o la interpretación de la respuesta.
fn servir(ctx: &Contexto, peticion: &Peticion<'_>, arrancar: bool) -> Desenlace {
    if !permitido(ctx) {
        return Desenlace::Desactivado;
    }
    let conexion = if arrancar {
        conectar(ctx)
    } else {
        conectar_sin_arrancar(ctx)
    };
    let cliente = match conexion {
        Ok(c) => c,
        Err(e) => return Desenlace::Inalcanzable(e.codigo().to_string()),
    };
    let respuesta = cliente.llamar_por_defecto("hook.event", parametros(peticion));
    cliente.cerrar();
    match respuesta {
        Ok(r) => Desenlace::Servido(interpretar(&r)),
        Err(e) => Desenlace::Inalcanzable(e.codigo().to_string()),
    }
}

/// Línea de aviso (sin salto final) para stderr cuando no se pudo servir el hook (D-2). Sustituye
/// a la de Node («modo directo»), que ya no tiene sentido: aquí lo que ocurre es que el hook
/// se omite, y por eso el texto lo dice así.
pub fn aviso_inalcanzable(hook: &str, codigo: &str) -> String {
    format!("[engram hook] IPC ({hook}) no disponible: hook omitido — {codigo}")
}

/// Ejecuta `trabajo` en un hilo y espera como mucho `limite`: devuelve su resultado, o `None`
/// si se agotó el tiempo, el hilo entró en pánico o el sistema no dejó crearlo.
///
/// Por qué un hilo: una llamada bloqueada en la tubería no admite plazo propio más allá del
/// de cada operación, y el guion de Node tenía un temporizador global (`setTimeout` + `exit`)
/// por debajo del timeout que el instalador cablea. Si vence, el hilo queda abandonado y muere
/// con el proceso (un hook siempre termina con `exit`). El pánico se trata como fallo interno:
/// un hook no rompe al cliente, el llamador cae a su salida segura.
pub fn con_limite<T, F>(limite: Duration, trabajo: F) -> Option<T>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    // Capacidad 1: un solo resultado; el hilo nunca se bloquea entregándolo aunque ya nadie espere.
    let (tx, rx) = mpsc::sync_channel(1);
    // `Builder::spawn` y no `thread::spawn`, que entra en pánico si el sistema no deja crear el
    // hilo (auditoría 09/12, gemelo de M1-13): sin hilo, la salida segura del llamador.
    let lanzado = std::thread::Builder::new().spawn(move || {
        // Si venció el plazo, el receptor ya no existe y el resultado se pierde a propósito.
        let _ = tx.send(trabajo());
    });
    if lanzado.is_err() {
        return None;
    }
    rx.recv_timeout(limite).ok()
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::config::Config;
    use crate::json::leer;
    use crate::rutas::Rutas;

    fn ctx(pares: &[(&str, &str)]) -> Contexto {
        Contexto::nuevo(
            Config::desde_pares(pares.iter().copied()),
            Rutas::desde_raiz("/raiz"),
        )
    }

    fn v(t: &str) -> Valor {
        leer(t).unwrap()
    }

    #[test]
    fn el_interruptor_es_exacto() {
        assert!(permitido(&ctx(&[])));
        assert!(permitido(&ctx(&[("ENGRAM_DAEMON", "")])));
        assert!(permitido(&ctx(&[("ENGRAM_DAEMON", " 0")])));
        assert!(permitido(&ctx(&[("ENGRAM_DAEMON", "false")])));
        assert!(!permitido(&ctx(&[("ENGRAM_DAEMON", "0")])));
        assert_eq!(
            pedir_hook(
                &ctx(&[("ENGRAM_DAEMON", "0")]),
                &Peticion {
                    hook: "x",
                    payload: &Valor::Nulo,
                    sesion: None,
                    cliente_id: None,
                    superficie: None,
                    ambito: None
                }
            ),
            Desenlace::Desactivado
        );
    }

    #[test]
    fn parametros_en_el_orden_y_con_las_reglas_de_node() {
        let payload = v("{\"a\":1}");
        let sesion = Valor::Nulo;
        let todo = Peticion {
            hook: "h",
            payload: &payload,
            sesion: Some(&sesion),
            cliente_id: Some("claude-code"),
            superficie: None,
            ambito: Some(None),
        };
        assert_eq!(
            crate::json::escribir(&parametros(&todo)).unwrap(),
            "{\"hook\":\"h\",\"payload\":{\"a\":1},\"session_id\":null,\"client_id\":\"claude-code\",\"client_scope\":null}"
        );
        let poco = Peticion {
            hook: "h",
            payload: &payload,
            sesion: None,
            cliente_id: Some(""),
            superficie: None,
            ambito: Some(Some("p")),
        };
        assert_eq!(
            crate::json::escribir(&parametros(&poco)).unwrap(),
            "{\"hook\":\"h\",\"payload\":{\"a\":1},\"client_scope\":\"p\"}"
        );
    }

    #[test]
    fn respuesta_como_ejecutar_hook() {
        let r = interpretar(&v("{\"output\":\"hola\",\"exitCode\":2}"));
        assert_eq!(r.salida_texto().as_deref(), Some("hola"));
        assert_eq!(r.codigo, 2);
        for (json, texto) in [
            ("{}", Some("")),
            ("{\"output\":null}", Some("")),
            ("{\"output\":0}", Some("")),
            ("{\"output\":false}", Some("")),
            ("{\"output\":5}", None),
            ("{\"output\":{}}", None),
            ("{\"output\":[]}", None),
            ("{\"output\":true}", None),
        ] {
            assert_eq!(
                interpretar(&v(json)).salida_texto().as_deref(),
                texto,
                "{json}"
            );
        }
        for (json, codigo) in [
            ("{\"exitCode\":3}", 3),
            ("{\"exitCode\":3.0}", 3),
            ("{\"exitCode\":-1}", -1),
            ("{\"exitCode\":1.5}", 0),
            ("{\"exitCode\":\"2\"}", 0),
            ("{\"exitCode\":null}", 0),
            ("{\"exitCode\":true}", 0),
            ("5", 0),
        ] {
            assert_eq!(interpretar(&v(json)).codigo, codigo, "{json}");
        }
    }

    #[test]
    fn el_limite_corta_lo_que_se_cuelga_y_deja_pasar_lo_rapido() {
        assert_eq!(con_limite(Duration::from_secs(5), || 7), Some(7));
        // El trabajo colgado espera a que la prueba lo suelte (con tope de seguridad): si el
        // límite no cortase, `con_limite` no volvería hasta entonces. Antes dormía 3 s y se
        // exigía volver en menos de 2 s, un margen que la carga de la máquina podía comerse.
        let (soltar, parado) = std::sync::mpsc::channel::<()>();
        let r = con_limite(Duration::from_millis(100), move || {
            let _ = parado.recv_timeout(Duration::from_secs(30));
        });
        assert!(r.is_none());
        let _ = soltar.send(());
        // Un pánico en el trabajo no sale del hilo: se trata como fallo interno.
        let p: Option<u8> = con_limite(Duration::from_secs(5), || panic!("a propósito"));
        assert!(p.is_none());
    }
}
