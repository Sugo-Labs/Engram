//!
//! DIFERENCIA DELIBERADA CON NODE: las descripciones de `health` y `get_adn` citan el genoma donde está, `recursos/adn.json`. El oráculo se editó a propósito en esas dos frases; NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE: las descripciones de `recall` y `mark_useful` no presumen un gancho que inyecte Sparks. El oráculo se editó a propósito en esas dos frases; NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE (genoma 1.29): el genoma suma el reflejo adn-039 y las referencias adn-024, adn-025, adn-026 y adn-040, y la descripción de `set_preference` remite a la guía del genoma. El oráculo se editó a propósito en esos textos; NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE (genoma 1.30): el genoma suma el reflejo adn-041 y adn-038 se acorta. El oráculo se editó a propósito en esos textos; NO se regenera.
#![expect(
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]
#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! DIFERENCIAL de protocolo: el demonio de Rust (`engram demonio`) frente a lo que respondió el REAL
//! de Node (`node bin/engramd.js`) a las mismas sesiones CRUDAS sobre la tubería, comparando tras
//! normalizar lo que es variable por naturaleza (nonces, pruebas, hora, PID, rutas, versión).
//!
//! Oráculo CONGELADO (Node no está en el repositorio): la transcripción normalizada de cada
//! escenario contra Node, grabada en la última pasada en vivo, en
//! `engram/tests/datos/demonio_diferencial_node.json`, y la respuesta del registro de oídos de Node
//! en `registro_oidos_node.json`. Se mantienen a mano revisando el diff.
//! La normalización es parte del oráculo: si cambia, cambia lo congelado. Las rutas que eran del
//! sistema (separadores) y la presencia del socket en Unix quedan fuera de lo comparado.
//!
//! QUÉ SE COMPARA (0 diferencias salvo las divergencias declaradas): saludo correcto,
//! HMAC incorrecto, auth repetido, líneas mal formadas (antes y después
//! de autenticar), método desconocido y vacío, parámetros inválidos de cada método,
//! peticiones sin esperar, cliente que se va a media respuesta, los métodos sin base de datos
//! (`admin.ping/version/status/tools/reload/env/envSet`, `oido.registrar`, `tool.call get_adn` y
//! `engram_reload`, `hook.event` en sus ramas que no abren la base), segundo demonio sobre el mismo punto de
//! conexión, apagado con clientes conectados, línea gigante, inundación sin autenticar y tiempo de
//! saludo.
//!
//! QUÉ NO SE COMPARA, y por qué: lo que en Node pasa por la base de datos o los modelos (el resto
//! de herramientas y los hooks con base): el demonio de Rust ya despacha las 17 herramientas y esa
//! superficie la cubren las pruebas de interoperabilidad y las del motor; y las
//! líneas JSON escalares verdaderas (`5`, `"x"`, `true`) que en Node TUMBAN el demonio (rareza R-1):
//! se prueban solo contra Rust (`motor/tests/demonio_protocolo.rs`).
//!
//! DIFERENCIA DELIBERADA CON NODE desde la 5.1.0 (fase 3 de las capas, spec 7.5): las lecciones adn-013 y adn-021 de `recursos/adn.json` nombran ahora las capas de preferencias (`get_preferences(capa)`). El oráculo se editó a propósito sustituyendo esas dos lecciones, tanto en el genoma que viaja como argumento como en lo que Node respondió; regenerarlo desde Node perdería el cambio, así que NO se regenera. Además la versión del genoma pasó de 1.27 a 1.28 (adn-013 y adn-021 llevan la nota v1.28 en su evidencia, convención del genoma: cada edición de una lección sube la versión): se editó a propósito esa cifra en el oráculo, y regenerarlo desde Node la perdería.
//!
//! DIFERENCIA DELIBERADA CON NODE (recuento de las medidas de los turnos): `admin.status` termina con el bloque `turn_log`, que Node no tenía porque medía dentro del turno. El oráculo se editó a propósito en las tres fotos; NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE (vida de los pendientes): la descripción y los parámetros de `pending` son otros. El oráculo se editó a propósito en esos textos; NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE (lectura por partes): la descripción de `get_preferences` y su parámetro `parte` son nuevos. El oráculo se editó a propósito en esos textos; NO se regenera.
//!
//! Las pruebas se SERIALIZAN: varios demonios arrancando a la vez comerían el presupuesto de arranque.

mod demonio_proceso;

use demonio_proceso::comun::armado::Armado;
use demonio_proceso::comun::congelado::{self, Arg};
use demonio_proceso::comun::cruda::{json, mensaje_auth, peticion, texto, Cruda, Lectura};
use demonio_proceso::comun::{literal_json, serie};
use demonio_proceso::Proceso;
use engram_motor::catalogo::retiradas;
use engram_motor::json::{Objeto, Valor};
use engram_motor::tuberia::saludo::{nuevo_nonce, prueba_cliente};
use std::time::Duration;

// ───────────────────────────── Normalización ─────────────────────────────

/// Sustituye lo variable por naturaleza. `dir` es la carpeta temporal de ESTE demonio.
fn normalizar(v: &Valor, dir: &str) -> Valor {
    match v {
        Valor::Texto(t) => {
            // Un texto que ES una ruta del demonio o del repositorio (la base, el `.env`, el GGUF) se
            // guarda con barras normales: lo congelado se grabó en Windows y se compara en todos.
            let s = rutas_a_marcas(t, dir);
            if s.starts_with("<DIR>") || s.starts_with("<REPO>") {
                Valor::Texto(s.replace('\\', "/"))
            } else {
                Valor::Texto(s)
            }
        }
        Valor::Lista(l) => Valor::Lista(l.iter().map(|x| normalizar(x, dir)).collect()),
        Valor::Objeto(o) => {
            let mut n = Objeto::new();
            for (k, x) in o.iter() {
                let nuevo = match k {
                    "nonce_s" => Valor::Texto("<nonce>".into()),
                    "proof_s" => Valor::Texto("<prueba>".into()),
                    "ts" | "uptime_ms" | "pid" => Valor::Numero(0.0),
                    // La versión del producto: lo congelado no puede caducar con cada subida.
                    "version" | "source_version"
                        if x.como_texto() == Some(env!("CARGO_PKG_VERSION")) =>
                    {
                        Valor::Texto("<VERSION>".into())
                    }
                    // `node` de admin.version: `v24.x` frente a `rust-<versión>`.
                    "node" => Valor::Texto("<runtime>".into()),
                    // Ficha del embebedor: lo que depende del runtime de inferencia.
                    "runtime" | "device_status" => Valor::Texto("<dependiente-del-runtime>".into()),
                    // Tamaño del GGUF: `null` si el modelo no está descargado en esta máquina. Es
                    // estado de la máquina, no del demonio, y lo congelado no puede depender de él.
                    "gguf_bytes" => Valor::Texto("<tamaño-del-modelo>".into()),
                    _ => normalizar(x, dir),
                };
                n.insertar(k, nuevo);
            }
            Valor::Objeto(n)
        }
        otro => otro.clone(),
    }
}

/// Cambia en `texto` la carpeta del demonio por `<DIR>` y la raíz del repositorio (de donde leen el
/// `.env` y su carpeta de datos los dos demonios) por `<REPO>`, en sus tres formas: nativa, con
/// barras normales y escapada para JSON. Sin la raíz, lo congelado llevaría la ruta de la máquina
/// que lo grabó.
fn rutas_a_marcas(texto: &str, dir: &str) -> String {
    let repo = demonio_proceso::comun::raiz_repo()
        .to_string_lossy()
        .into_owned();
    let mut s = texto.to_string();
    for (ruta, marca) in [(dir, "<DIR>"), (repo.as_str(), "<REPO>")] {
        for forma in [
            ruta.replace('\\', "\\\\"),
            ruta.to_string(),
            ruta.replace('\\', "/"),
        ] {
            s = s.replace(&forma, marca);
        }
    }
    s
}

fn norm(p: &Proceso, v: &Valor) -> String {
    texto(&normalizar(v, &p.dir.to_string_lossy()))
}

/// Observa el siguiente evento de una conexión como texto comparable.
fn obs(p: &Proceso, c: &mut Cruda) -> String {
    match c.leer(Duration::from_secs(8)) {
        Lectura::Mensaje(m) => norm(p, &m),
        Lectura::Cierre => "<cierre>".to_string(),
        Lectura::Silencio => "<silencio>".to_string(),
    }
}

/// Compara dos transcripciones y falla con TODAS las diferencias.
fn comparar(escenario: &str, node: &[String], rust: &[String]) {
    // Del lado de Rust se quitan las entradas del catálogo que Node no tenía (decisión 27).
    let rust: Vec<String> = rust
        .iter()
        .map(|l| {
            let Some((pedido, respuesta)) = l.split_once(" -> ") else {
                return l.clone();
            };
            let Ok(mut v) = engram_motor::json::leer(respuesta) else {
                return l.clone();
            };
            if retiradas::sin_claves_nuevas(&mut v) {
                format!("{pedido} -> {}", texto(&v))
            } else {
                l.clone()
            }
        })
        .collect();
    let mut difs = Vec::new();
    for i in 0..node.len().max(rust.len()) {
        let (n, r) = (node.get(i), rust.get(i));
        if n != r {
            difs.push(format!(
                "  [{i}]\n    node: {}\n    rust: {}",
                n.map_or("<nada>", |s| s.as_str()),
                r.map_or("<nada>", |s| s.as_str())
            ));
        }
    }
    assert!(
        difs.is_empty(),
        "{escenario}: {} diferencias de {}:\n{}",
        difs.len(),
        node.len().max(rust.len()),
        difs.join("\n")
    );
    assert!(!node.is_empty(), "{escenario}: transcripción vacía");
}

/// Oráculo congelado de las transcripciones de Node (`engram/tests/datos/`).
const ORACULO: &str = "demonio_diferencial_node.json";

/// Tabla única de textos que Rust dice distinto de Node (la misma que usan las pruebas del motor).
#[expect(
    dead_code,
    reason = "cada sitio que incluye la tabla usa solo una de sus dos funciones"
)]
#[path = "../../motor/src/herramientas/diferencial/textos.rs"]
mod textos;

/// La transcripción que dio Node en `escenario`, con la forma de Rust donde hay divergencia
/// declarada (catálogo sin las claves retiradas y textos de la tabla única). Una línea es
/// `método parámetros -> respuesta`; solo se reescribe la respuesta, y solo si cambia.
fn de_node(escenario: &str) -> Vec<String> {
    congelado::escenario(ORACULO, escenario)
        .como_lista()
        .unwrap_or_else(|| panic!("{ORACULO}: «{escenario}» no es una lista"))
        .iter()
        .map(|l| {
            let l = l.como_texto().unwrap();
            let Some((pedido, respuesta)) = l.split_once(" -> ") else {
                return l.to_string();
            };
            let Ok(mut v) = engram_motor::json::leer(respuesta) else {
                return l.to_string();
            };
            if retiradas::a_forma_de_rust(&mut v, &textos::a_texto_de_catalogo) {
                format!("{pedido} -> {}", texto(&v))
            } else {
                l.to_string()
            }
        })
        .collect()
}

/// El demonio de Rust de una prueba y la ejecución de cada escenario contra él.
struct Diferencial {
    rust: Proceso,
}

impl Diferencial {
    /// Sin la variable del registro del canario: `admin.env` enseña el entorno y Node no la tuvo.
    /// Ningún escenario escribe en ese registro.
    fn nuevo(nombre: &str) -> Self {
        let dir = demonio_proceso::comun::dir_temporal(&format!("{nombre}-rust"));
        let bd = dir.join("memorias.db");
        let hijo = demonio_proceso::orden(&dir, &bd, &[])
            .env_remove("ENGRAM_HOOK_LOG")
            .spawn()
            .unwrap();
        let mut rust = Proceso::adoptar(Some(hijo), dir, bd);
        rust.esperar_listo();
        Self { rust }
    }

    fn correr(&self, escenario: &str, f: impl Fn(&Proceso) -> Vec<String>) {
        let n = de_node(escenario);
        let r = f(&self.rust);
        comparar(escenario, &n, &r);
        eprintln!("{escenario}: {} observaciones idénticas", n.len());
    }
}

// ───────────────────────────── Escenarios ─────────────────────────────

fn saludo(p: &Proceso) -> Vec<String> {
    let mut o = Vec::new();
    let mut c = p.cruda();
    let (nonce_s, hola) = c.hola();
    o.push(norm(p, &hola));
    let nonce_c = nuevo_nonce().unwrap();
    let prueba = prueba_cliente(&p.testigo(), &nonce_s, &nonce_c);
    c.enviar(&mensaje_auth(&nonce_c, "test", &prueba));
    o.push(obs(p, &mut c));
    o.push(norm(p, &c.llamar(1.0, "admin.ping", json("{}"))));
    o
}

fn hmac_incorrecto(p: &Proceso) -> Vec<String> {
    let mut c = p.cruda();
    let mut o = vec![norm(p, &c.saludar(&"0".repeat(64), "test"))];
    o.push(obs(p, &mut c));
    // Antes de auth: método que no es auth; auth sin pruebas; auth con prueba de longitud errónea.
    let mut d = p.cruda();
    d.hola();
    d.enviar(&peticion(5.0, "admin.ping", json("{}")));
    o.push(obs(p, &mut d));
    o.push(obs(p, &mut d));
    let mut e = p.cruda();
    e.hola();
    e.enviar_texto(r#"{"id":0,"method":"auth","params":{"nonce_c":"x"}}"#);
    o.push(obs(p, &mut e));
    o.push(obs(p, &mut e));
    let mut f = p.cruda();
    f.hola();
    f.enviar_texto(r#"{"id":0,"method":"auth","params":{"nonce_c":"x","proof_c":"0123456789"}}"#);
    o.push(obs(p, &mut f));
    o.push(obs(p, &mut f));
    o
}

fn repeticion_de_saludo(p: &Proceso) -> Vec<String> {
    let mut c = p.sesion();
    let mut o = vec![norm(
        p,
        &c.llamar(9.0, "auth", json(r#"{"nonce_c":"x","proof_c":"y"}"#)),
    )];
    o.push(norm(p, &c.llamar(10.0, "admin.ping", json("{}"))));
    o
}

fn lineas_mal_formadas(p: &Proceso) -> Vec<String> {
    let mut o = Vec::new();
    // Sin las escalares verdaderas (`5`, `"x"`, `true`): matan al demonio de Node (R-1).
    let lineas = [
        "esto no es json",
        r#"{"method":"admin.ping"}"#,
        r#"{"id":7}"#,
        r#"{"id":7,"method":5}"#,
        r#"{"id":null,"method":["x"]}"#,
        "[]",
        "null",
        "0",
        "false",
        r#""""#,
        "{}",
    ];
    for l in lineas {
        for autenticada in [false, true] {
            let mut c = if autenticada {
                p.sesion()
            } else {
                let mut c = p.cruda();
                c.hola();
                c
            };
            c.enviar_texto(l);
            o.push(format!("{l} (auth {autenticada}) -> {}", obs(p, &mut c)));
            o.push(obs(p, &mut c));
        }
    }
    // Líneas en blanco y con retorno de carro se toleran.
    let mut c = p.sesion();
    c.enviar_bytes(b"\n  \n\t\n{\"id\":3,\"method\":\"admin.version\",\"params\":{}}\r\n");
    o.push(obs(p, &mut c));
    o
}

fn metodos_y_parametros(p: &Proceso) -> Vec<String> {
    let mut c = p.sesion();
    let mut o = Vec::new();
    let casos: &[(&str, &str)] = &[
        ("foo.bar", "{}"),
        ("", "{}"),
        ("admin.ping", "{}"),
        ("admin.version", "{}"),
        ("admin.status", "{}"),
        ("admin.tools", "{}"),
        ("admin.reload", r#"{"reason":"x"}"#),
        ("admin.reload", "{}"),
        // tool.call: validaciones, reload, get_adn con cada `kind` y el scope del canal.
        ("tool.call", "{}"),
        ("tool.call", r#"{"name":"stats","args":{}}"#),
        ("tool.call", r#"{"session_id":"S1"}"#),
        ("tool.call", r#"{"name":"","session_id":"S1"}"#),
        ("tool.call", r#"{"name":5,"session_id":"S1"}"#),
        ("tool.call", r#"{"name":"stats","session_id":""}"#),
        (
            "tool.call",
            r#"{"name":"no_existe","args":{},"session_id":"S1"}"#,
        ),
        (
            "tool.call",
            r#"{"name":"engram_reload","args":{},"session_id":"S1"}"#,
        ),
        ("tool.call", r#"{"name":"engram_reload","args":{}}"#),
        (
            "tool.call",
            r#"{"name":"get_adn","args":{"kind":"reflex"},"session_id":"S1"}"#,
        ),
        (
            "tool.call",
            r#"{"name":"get_adn","args":{"kind":"reference"},"session_id":"S1","client_scope":"Proyecto"}"#,
        ),
        (
            "tool.call",
            r#"{"name":"get_adn","args":{"kind":"all"},"session_id":"S2","client_scope":null}"#,
        ),
        (
            "tool.call",
            r#"{"name":"get_adn","args":{"kind":"zzz"},"session_id":"S3"}"#,
        ),
        (
            "tool.call",
            r#"{"name":"get_adn","args":null,"session_id":"S3"}"#,
        ),
        ("tool.call", r#"{"name":"get_adn","session_id":"S3"}"#),
        ("admin.status", "{}"),
        // hook.event: validaciones y las ramas que no abren la base.
        ("hook.event", "{}"),
        ("hook.event", r#"{"hook":5}"#),
        (
            "hook.event",
            r#"{"hook":"hook-inexistente","payload":{},"session_id":"S1"}"#,
        ),
        (
            "hook.event",
            r#"{"hook":"user-prompt","payload":{"prompt":"hi"},"session_id":"S4"}"#,
        ),
        (
            "hook.event",
            r#"{"hook":"user-prompt","payload":{"prompt":"   ab   "},"session_id":"S4"}"#,
        ),
        (
            "hook.event",
            r#"{"hook":"user-prompt","payload":{"prompt":"😀😀"},"session_id":"S4"}"#,
        ),
        (
            "hook.event",
            r#"{"hook":"user-prompt","payload":{"prompt":5},"session_id":"S4"}"#,
        ),
        ("hook.event", r#"{"hook":"user-prompt","payload":null}"#),
        (
            "hook.event",
            r#"{"hook":"user-prompt","payload":"texto largo suelto","session_id":"S4"}"#,
        ),
        (
            "hook.event",
            r#"{"hook":"post-model-switch","payload":{"to_model":"  "},"session_id":"S5"}"#,
        ),
        (
            "hook.event",
            r#"{"hook":"post-model-switch","payload":{"to_model":"opus"}}"#,
        ),
        (
            "hook.event",
            r#"{"hook":"post-model-switch","payload":{},"session_id":"S5"}"#,
        ),
        (
            "hook.event",
            r#"{"hook":"toque-limite","payload":{"resetsAtMs":1},"session_id":""}"#,
        ),
        (
            "hook.event",
            r#"{"hook":"toque-limite","payload":{"resetsAtMs":"mañana"},"session_id":"S6"}"#,
        ),
        (
            "hook.event",
            r#"{"hook":"toque-limite","payload":{},"session_id":"S6"}"#,
        ),
        (
            "hook.event",
            r#"{"hook":"toque-limite","payload":{"resetsAtMs":99999999999999},"session_id":"S6"}"#,
        ),
        // Configuración: listado completo y rechazos de política (nunca una escritura válida: el
        // `.env` que ven los dos demonios es el de la raíz del repositorio y no se toca).
        ("admin.env", "{}"),
        ("admin.envSet", "{}"),
        (
            "admin.envSet",
            r#"{"key":"ENGRAM_ADAPTIVE_RENDER","value":true}"#,
        ),
        (
            "admin.envSet",
            r#"{"key":"ENGRAM_HIVE_ID_TOKEN","value":"x"}"#,
        ),
        ("admin.envSet", r#"{"key":"ENGRAM_INVENTADA","value":"x"}"#),
        ("admin.envSet", r#"{"key":"ENGRAM_FULL_LIMIT","value":999}"#),
        (
            "admin.envSet",
            r#"{"key":"ENGRAM_FULL_LIMIT","value":"abc"}"#,
        ),
        (
            "admin.envSet",
            r#"{"key":"ENGRAM_GPU","value":"no-es-un-valor"}"#,
        ),
        // Oídos.
        ("oido.registrar", "{}"),
        ("oido.registrar", r#"{"session_id":""}"#),
        ("oido.registrar", r#"{"session_id":5}"#),
        (
            "oido.registrar",
            r#"{"session_id":"o-1","client_scope":"  Proyecto X "}"#,
        ),
        ("oido.registrar", r#"{"session_id":"o-1"}"#),
        (
            "oido.registrar",
            r#"{"session_id":"o-2","client_scope":""}"#,
        ),
        ("oido.registrar", r#"{"session_id":"o-3","client_scope":7}"#),
        ("admin.status", "{}"),
    ];
    for (i, (m, params)) in casos.iter().enumerate() {
        let r = c.llamar(i as f64 + 1.0, m, json(params));
        o.push(format!("{m} {params} -> {}", norm(p, &r)));
    }
    // Sin `params` y con `params` que no es un objeto.
    for l in [
        r#"{"id":901,"method":"hook.event"}"#,
        r#"{"id":902,"method":"tool.call","params":5}"#,
        r#"{"id":903,"method":"oido.registrar","params":"x"}"#,
        r#"{"id":904,"method":"admin.ping"}"#,
    ] {
        c.enviar_texto(l);
        o.push(format!("{l} -> {}", obs(p, &mut c)));
    }
    o
}

fn peticiones_sin_esperar(p: &Proceso) -> Vec<String> {
    let mut c = p.sesion();
    let mut lote = Vec::new();
    let metodos = [
        "admin.ping",
        "admin.version",
        "foo.bar",
        "admin.reload",
        "tool.call",
    ];
    for i in 1..=40 {
        let m = metodos[i % metodos.len()];
        lote.extend_from_slice(
            format!("{{\"id\":{i},\"method\":\"{m}\",\"params\":{{}}}}\n").as_bytes(),
        );
    }
    c.enviar_bytes(&lote);
    let mut respuestas: Vec<(i64, String)> = Vec::new();
    for _ in 0..40 {
        match c.leer(Duration::from_secs(8)) {
            Lectura::Mensaje(m) => {
                let id = m.campo("id").and_then(Valor::como_numero).unwrap() as i64;
                respuestas.push((id, norm(p, &m)));
            }
            otro => panic!("{otro:?}"),
        }
    }
    // Se correlan por `id`, no por orden de llegada.
    respuestas.sort();
    respuestas.into_iter().map(|(_, t)| t).collect()
}

fn cliente_que_se_va_a_media_respuesta(p: &Proceso) -> Vec<String> {
    let c = p.sesion();
    let mut lote = Vec::new();
    for i in 1..=60 {
        lote.extend_from_slice(
            format!("{{\"id\":{i},\"method\":\"admin.tools\",\"params\":{{}}}}\n").as_bytes(),
        );
    }
    c.enviar_bytes(&lote);
    drop(c);
    // El demonio sigue vivo y sirviendo (y de nuevo con un cliente que sí lee).
    let mut d = p.sesion();
    vec![
        norm(p, &d.llamar(1.0, "admin.ping", json("{}"))),
        norm(p, &d.llamar(2.0, "admin.version", json("{}"))),
    ]
}

fn oidos_por_conexion(p: &Proceso) -> Vec<String> {
    // Dos conexiones: la segunda registra la misma sesión (duplicado) y otra distinta.
    let mut a = p.sesion();
    let mut b = p.sesion();
    let mut o = vec![
        norm(
            p,
            &a.llamar(
                1.0,
                "oido.registrar",
                json(r#"{"session_id":"dif-1","client_scope":"Mi-Proyecto"}"#),
            ),
        ),
        norm(
            p,
            &b.llamar(
                1.0,
                "oido.registrar",
                json(r#"{"session_id":"dif-1","client_scope":"otro"}"#),
            ),
        ),
        norm(
            p,
            &b.llamar(2.0, "oido.registrar", json(r#"{"session_id":"dif-2"}"#)),
        ),
    ];
    // Al cerrar la conexión del primero, su oído se da de baja y la sesión puede volver a registrarse.
    drop(a);
    std::thread::sleep(Duration::from_millis(300));
    o.push(norm(
        p,
        &b.llamar(
            3.0,
            "oido.registrar",
            json(r#"{"session_id":"dif-1","client_scope":"Mi-Proyecto"}"#),
        ),
    ));
    o
}

#[test]
fn diferencial_de_protocolo_sobre_los_metodos_sin_base_de_datos() {
    let _x = serie();
    let par = Diferencial::nuevo("dd-protocolo");
    par.correr("saludo correcto", saludo);
    par.correr("HMAC incorrecto y auth mal formado", hmac_incorrecto);
    par.correr("saludo repetido", repeticion_de_saludo);
    par.correr("líneas mal formadas", lineas_mal_formadas);
    par.correr("peticiones sin esperar", peticiones_sin_esperar);
    par.correr(
        "cliente que se va a media respuesta",
        cliente_que_se_va_a_media_respuesta,
    );
    par.correr("oídos por conexión", oidos_por_conexion);
    // El grande al final: crea sesiones y oídos (el contador de `admin.status` los refleja).
    par.correr("métodos y parámetros", metodos_y_parametros);
}

// ──────────────────────── Ciclo de vida, límites y apagado ────────────────────────

/// Líneas del registro que contienen `fragmento`, sin marca de tiempo ni rutas ni PID.
fn lineas_de_log(p: &Proceso, fragmento: &str) -> Vec<String> {
    let dir = p.dir.to_string_lossy().into_owned();
    p.log()
        .lines()
        .filter(|l| l.contains(fragmento))
        .map(|l| {
            let sin_marca = l.split_once(' ').map_or(l, |(_, resto)| resto);
            let mut s = rutas_a_marcas(sin_marca, &dir);
            // `[engramd] ... (pid 1234)`
            if let Some(i) = s.find("(pid ") {
                if let Some(f) = s[i..].find(')') {
                    s.replace_range(i..i + f + 1, "(pid N)");
                }
            }
            s
        })
        .collect()
}

#[test]
fn diferencial_de_una_inundacion_sin_autenticar_y_de_una_linea_gigante() {
    let _x = serie();
    let par = Diferencial::nuevo("dd-limites");
    par.correr("más de 64 KiB sin autenticar", |p| {
        let mut c = p.cruda();
        let mut o = vec![obs(p, &mut c)];
        for _ in 0..80 {
            if !c.enviar_bytes(&[b'x'; 1024]) {
                break;
            }
        }
        o.push(obs(p, &mut c));
        // El registro dice por qué se cortó.
        demonio_proceso::comun::proceso::esperar_hasta(Duration::from_secs(5), || {
            !lineas_de_log(p, "pre-auth").is_empty()
        });
        o.extend(lineas_de_log(p, "pre-auth"));
        o
    });
    par.correr("línea de 33 MiB tras autenticar", |p| {
        let mut c = p.sesion();
        let trozo = vec![b'a'; 1024 * 1024];
        let mut enviado = 0;
        for _ in 0..33 {
            if !c.enviar_bytes(&trozo) {
                break;
            }
            enviado += 1;
        }
        c.enviar_bytes(b"\n");
        vec![
            obs(p, &mut c),
            obs(p, &mut c),
            format!("megas enviados >= 32: {}", enviado >= 32),
        ]
    });
    // Tras los dos abusos los dos demonios siguen sirviendo.
    par.correr("siguen vivos", |p| {
        vec![norm(p, &p.sesion().llamar(1.0, "admin.ping", json("{}")))]
    });
}

#[test]
fn diferencial_del_tiempo_de_saludo() {
    let _x = serie();
    let par = Diferencial::nuevo("dd-saludo-timeout");
    par.correr("sin auth en 5 s", |p| {
        let mut c = p.cruda();
        let mut o = vec![obs(p, &mut c)];
        let inicio = std::time::Instant::now();
        o.push(obs(p, &mut c));
        let t = inicio.elapsed();
        o.push(format!(
            "en tiempo (4,5 s a 7 s): {}",
            t > Duration::from_millis(4500) && t < Duration::from_secs(7)
        ));
        o.push(obs(p, &mut c));
        o
    });
}

#[test]
fn diferencial_de_un_segundo_demonio_sobre_el_mismo_punto_de_conexion() {
    let _x = serie();
    let par = Diferencial::nuevo("dd-segundo");
    par.correr("segundo demonio", |p| {
        let testigo = p.testigo();
        let mut segundo = demonio_proceso::orden(&p.dir, &p.bd, &[]).spawn().unwrap();
        let estado = demonio_proceso::comun::proceso::esperar_o_matar(
            &mut segundo,
            Duration::from_secs(30),
            "el segundo demonio no salió",
        );
        let mut o = vec![format!("código de salida: {:?}", estado.code())];
        o.push(format!("testigo intacto: {}", p.testigo() == testigo));
        o.push(norm(p, &p.sesion().llamar(1.0, "admin.ping", json("{}"))));
        o.extend(lineas_de_log(p, "ya hay un daemon"));
        o
    });
}

#[test]
fn diferencial_de_un_ocupante_que_no_prueba_el_testigo() {
    let _x = serie();
    // Se ocupa el extremo con un impostor y se deja un testigo en disco: el demonio no debe tocar el
    // testigo ajeno ni abrir otro extremo, y sale con error. Es lo que hacía Node en la última
    // pasada en vivo (código 1, testigo intacto y la misma línea de registro), fijado aquí a mano.
    let dir = demonio_proceso::comun::dir_temporal("dd-ajeno-rust");
    let bd = dir.join("memorias.db");
    let extremo = demonio_proceso::extremo_de(&dir, &bd);
    std::fs::write(dir.join("daemon.token"), "a".repeat(64)).unwrap();
    let _impostor = Impostor::abrir(&extremo, dir.clone());
    let mut hijo = demonio_proceso::orden(&dir, &bd, &[]).spawn().unwrap();
    let estado = demonio_proceso::comun::proceso::esperar_o_matar(
        &mut hijo,
        Duration::from_secs(30),
        "el demonio no salió ante un extremo ajeno",
    );
    assert_eq!(estado.code(), Some(1), "sale con 1 (fallo de arranque)");
    assert_eq!(
        std::fs::read_to_string(dir.join("daemon.token")).unwrap(),
        "a".repeat(64),
        "no toca el testigo ajeno"
    );
    let log = std::fs::read_to_string(dir.join("daemon.log")).unwrap_or_default();
    assert!(
        log.contains("fallo en el arranque")
            && log.contains(
                "ocupado por un proceso no reconocido (no probó el token): no se toca su socket"
            ),
        "{log}"
    );
}

/// Dueño del extremo ocupado por un impostor (escucha + hilo + carpeta del caso). Se limpia al
/// soltarse, también si una aserción falla: antes la escucha quedaba abierta, el hilo sin unir y la
/// carpeta sin borrar, y el extremo ocupado podía pisar a la siguiente vuelta del bucle o prueba.
struct Impostor {
    escucha: std::sync::Arc<engram_motor::tuberia::transporte::Escucha>,
    hilo: Option<std::thread::JoinHandle<()>>,
    dir: std::path::PathBuf,
}

impl Impostor {
    /// Ocupa `extremo`: saluda con un `server_hello` y responde una prueba basura a quien conecte.
    fn abrir(extremo: &str, dir: std::path::PathBuf) -> Self {
        let escucha = std::sync::Arc::new(
            engram_motor::tuberia::transporte::Escucha::abrir(extremo).unwrap(),
        );
        let para_hilo = std::sync::Arc::clone(&escucha);
        let hilo = std::thread::spawn(move || {
            while let Ok(Some(c)) = para_hilo.aceptar() {
                let limite = Some(std::time::Instant::now() + Duration::from_secs(2));
                let hola = r#"{"id":0,"method":"server_hello","params":{"nonce_s":"ab","version":"x","proto":1}}"#;
                let _ = c.escribir(format!("{hola}\n").as_bytes(), limite);
                let mut b = [0u8; 4096];
                let _ = c.leer(&mut b, limite);
                let basura = format!(
                    r#"{{"id":0,"result":{{"ok":true,"proof_s":"{}"}}}}"#,
                    "0".repeat(64)
                );
                let _ = c.escribir(format!("{basura}\n").as_bytes(), limite);
                c.cerrar();
            }
        });
        Self {
            escucha,
            hilo: Some(hilo),
            dir,
        }
    }
}

impl Drop for Impostor {
    fn drop(&mut self) {
        self.escucha.detener();
        if let Some(h) = self.hilo.take() {
            let _ = h.join();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn diferencial_del_apagado_con_clientes_conectados() {
    let _x = serie();
    let mut p = Proceso::arrancar("dd-apagado-rust");
    let mut o = Vec::new();
    let mut pide = p.sesion();
    let mut otra = p.sesion();
    let mut oido = p.sesion();
    let mut sin_auth = p.cruda();
    sin_auth.hola();
    o.push(norm(
        &p,
        &oido.llamar(1.0, "oido.registrar", json(r#"{"session_id":"ap-1"}"#)),
    ));
    o.push(norm(&p, &otra.llamar(1.0, "admin.ping", json("{}"))));
    o.push(norm(
        &p,
        &pide.llamar(2.0, "admin.shutdown", json(r#"{"reason":"prueba"}"#)),
    ));
    for c in [&mut pide, &mut otra, &mut oido, &mut sin_auth] {
        o.push(obs(&p, c));
    }
    let salida = p
        .esperar_salida(Duration::from_secs(30))
        .expect("debía salir");
    o.push(format!("código de salida: {:?}", salida.code()));
    o.push(format!("testigo borrado: {}", !p.ruta_testigo().exists()));
    o.extend(lineas_de_log(&p, "cierre limpio"));
    comparar("apagado con clientes", &de_node("apagado con clientes"), &o);
    // El socket solo existe en Unix y lo congelado se grabó en Windows: se exige aparte (Node también
    // lo borraba).
    if cfg!(unix) {
        assert!(
            !std::path::Path::new(&p.extremo).exists(),
            "el socket debía borrarse al apagar"
        );
    }
}

// ──────────────────────── Registro de oídos y empuje del toque ────────────────────────

/// Consultas a un registro con cuatro oídos: (sesión, proyecto). La primera fila de cada tabla es
/// `registrar`: (sesión, proyecto).
const OIDOS: [(&str, Option<&str>); 4] = [
    ("s1", Some("otro")),
    ("s2", Some("Proyecto-Ñ")),
    ("s3", Some("proyecto-n")),
    ("s4", None),
];

/// (sesión que se pide, proyecto, texto, pendingId en JSON) de cada empuje.
const EMPUJES: [(Option<&str>, Option<&str>, &str, &str); 8] = [
    (Some("s1"), Some("proyecto-n"), "para s1", "1"),
    (
        Some("no-existe"),
        Some("PROYECTO-N"),
        "reciente del proyecto",
        "2",
    ),
    (None, Some("sin-oidos"), "nadie", "3"),
    (
        None,
        Some("proyecto-ñ"),
        "ñandú «con» \"comillas\"\ny salto 😀",
        "4",
    ),
    (None, None, "sin proyecto", "5"),
    (None, None, "ya no queda", "6"),
    (Some("s3"), None, "s3 ya se fue", "7"),
    (None, Some("otro"), "grande", "123456789012"),
];

/// Oráculo congelado del registro de oídos de Node (`engram/tests/datos/`).
const ORACULO_OIDOS: &str = "registro_oidos_node.json";

#[test]
fn diferencial_del_registro_de_oidos_y_del_empuje_del_toque() {
    let _x = serie();
    // Node: el registro REAL (`src/daemon/registro-oidos.js`) con una función de envío falsa que
    // guarda la línea exacta que se escribiría por la tubería. Su respuesta está congelada; el guion
    // y sus argumentos son la clave de la llamada.
    let registros: Vec<String> = OIDOS
        .iter()
        .map(|(s, p)| {
            format!(
                "[{},{}]",
                literal_json(s),
                p.map_or("null".to_string(), literal_json)
            )
        })
        .collect();
    let empujes: Vec<String> = EMPUJES
        .iter()
        .map(|(s, p, t, id)| {
            format!(
                "[{},{},{},{id}]",
                s.map_or("null".to_string(), literal_json),
                p.map_or("null".to_string(), literal_json),
                literal_json(t)
            )
        })
        .collect();
    let guion = r#"
        const { pathToFileURL } = require('url'); const path = require('path');
        (async () => {
          const { RegistroOidos } = await import(pathToFileURL(path.join(process.argv[1], 'src/daemon/registro-oidos.js')).href);
          const lineas = [];
          const r = new RegistroOidos({ enviar: (conn, obj) => { lineas.push([conn.sid, JSON.stringify(obj)]); return true; } });
          const registros = JSON.parse(process.argv[2]);
          const empujes = JSON.parse(process.argv[3]);
          const t0 = Date.now();
          registros.forEach(([sid, scope], i) => { r.registrar({ sessionId: sid, scope, conn: { sid } }); });
          const salida = [];
          for (const [sid, scope, texto, pid] of empujes) {
            const o = r.buscar({ sessionId: sid ?? undefined, scope });
            if (!o) { salida.push([null, null]); continue; }
            lineas.length = 0;
            r.entregar(o, { texto, pendingId: pid });
            salida.push([o.sessionId, lineas[0][1]]);
          }
          process.stdout.write(JSON.stringify({ salida, total: r.total() }));
        })().catch((e) => { process.stderr.write(String(e && e.stack || e)); process.exit(1); });
    "#;
    let registros = format!("[{}]", registros.join(","));
    let empujes = format!("[{}]", empujes.join(","));
    let node = engram_motor::json::leer(&congelado::salida(
        ORACULO_OIDOS,
        guion,
        &[Arg::Raiz, Arg::Texto(&registros), Arg::Texto(&empujes)],
    ))
    .unwrap();
    // Rust: el registro real dentro de un demonio, con una conexión cruda por oído. Cada empuje se
    // observa leyendo de todas las conexiones: la que recibe la línea es el destinatario.
    let mut a = Armado::nuevo("dd-oidos");
    a.arrancar();
    let mut conexiones: Vec<(&str, Cruda)> = Vec::new();
    for (sid, scope) in OIDOS {
        let mut c = a.cruda_autenticada();
        let params = match scope {
            Some(x) => format!(
                r#"{{"session_id":"{sid}","client_scope":{}}}"#,
                literal_json(x)
            ),
            None => format!(r#"{{"session_id":"{sid}"}}"#),
        };
        assert_eq!(
            c.llamar(1.0, "oido.registrar", json(&params))
                .campo("result")
                .unwrap()
                .campo("estado")
                .and_then(Valor::como_texto),
            Some("registrado")
        );
        conexiones.push((sid, c));
        // Orden de alta distinguible incluso con reloj de milisegundos.
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut rust: Vec<(Option<String>, Option<String>)> = Vec::new();
    for (sid, scope, mensaje, pid) in EMPUJES {
        let id = engram_motor::json::leer(pid).unwrap();
        let entregado = a.d().empujar_toque(sid, scope, mensaje, id);
        if !entregado {
            rust.push((None, None));
            continue;
        }
        let mut hallado = None;
        for (s, c) in conexiones.iter_mut() {
            if let Lectura::Mensaje(m) = c.leer(Duration::from_millis(300)) {
                hallado = Some((s.to_string(), texto(&m)));
                break;
            }
        }
        let (s, l) = hallado.expect("el empuje debía llegar a algún oído");
        rust.push((Some(s), Some(l)));
    }
    let salida = node.campo("salida").and_then(Valor::como_lista).unwrap();
    assert_eq!(salida.len(), rust.len());
    for (i, (n, r)) in salida.iter().zip(&rust).enumerate() {
        let ns = n.como_lista().unwrap()[0].como_texto().map(str::to_string);
        let nl = n.como_lista().unwrap()[1].como_texto().map(str::to_string);
        assert_eq!((ns, nl), r.clone(), "empuje {i}: {:?}", EMPUJES[i]);
    }
    assert_eq!(
        node.campo("total").and_then(Valor::como_numero),
        Some(a.d().estado().oidos.total() as f64)
    );
}
