#![expect(
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]
#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Protocolo del demonio de Rust, de extremo a extremo y EN PROCESO: un demonio real sobre una base
//! temporal, hablado con sesiones crudas (lo que un cliente correcto jamás enviaría) y con el cliente
//! de `motor::tuberia` (el de los hooks y `engram mcp`).
//!
//! Los casos salen del apéndice de la especificación del demonio (S, F, M y O) y de sus rarezas
//! (R-1, R-5, R-6...). Cada prueba nombra el caso que cubre. El diferencial contra el demonio de Node
//! está en `engram/tests/demonio_diferencial.rs`.
//!
//! Las pruebas se serializan: varias a la vez, con hilos propios y temporizadores de milisegundos,
//! harían inestables las que miden tiempos.

mod comun;

use comun::armado::{vacio, Armado};
use comun::cruda::{json, peticion, texto, Cruda, Lectura};
use engram_motor::demonio::ConfigDescarga;
use engram_motor::json::{objeto, Valor};
use engram_motor::tuberia::TipoCliente;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

static EXCLUSION: Mutex<()> = Mutex::new(());

fn serie() -> MutexGuard<'static, ()> {
    EXCLUSION.lock().unwrap_or_else(|e| e.into_inner())
}

fn n(x: f64) -> Valor {
    Valor::Numero(x)
}

/// Código y mensaje del `error` de una respuesta.
fn error_de(r: &Valor) -> (String, String) {
    let e = r
        .campo("error")
        .unwrap_or_else(|| panic!("sin error: {}", texto(r)));
    (
        e.campo("code")
            .and_then(Valor::como_texto)
            .unwrap()
            .to_string(),
        e.campo("message")
            .and_then(Valor::como_texto)
            .unwrap()
            .to_string(),
    )
}

fn espera_hasta(mut cond: impl FnMut() -> bool, tope: Duration) -> bool {
    let limite = Instant::now() + tope;
    while Instant::now() < limite {
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    cond()
}

// ───────────────────────────── Saludo (S1-S9) ─────────────────────────────

#[test]
fn s1_s2_el_servidor_saluda_primero_y_el_auth_correcto_prueba_el_testigo() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-saludo");
    a.arrancar();
    let mut c = a.cruda();
    let (nonce, hola) = c.hola();
    assert_eq!(nonce.len(), 64);
    assert!(nonce.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(hola.campo("id").and_then(Valor::como_numero), Some(0.0));
    assert_eq!(
        hola.campo("method").and_then(Valor::como_texto),
        Some("server_hello")
    );
    let p = hola.campo("params").unwrap();
    assert_eq!(p.campo("proto").and_then(Valor::como_numero), Some(1.0));
    assert_eq!(
        p.campo("version").and_then(Valor::como_texto),
        Some(env!("CARGO_PKG_VERSION"))
    );
    // Segunda conexión: nonce distinto (fresco por conexión).
    let mut c2 = a.cruda();
    assert_ne!(c2.hola().0, nonce);
    // Auth correcto en una tercera: `proof_s` verificado dentro del ayudante.
    let mut c3 = a.cruda();
    let r = c3.saludar_y_verificar(&a.testigo());
    let res = r.campo("result").unwrap();
    assert_eq!(res.campo("ok").and_then(Valor::como_booleano), Some(true));
    assert_eq!(res.campo("proto").and_then(Valor::como_numero), Some(1.0));
    assert_eq!(
        res.campo("version").and_then(Valor::como_texto),
        Some(env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn s3_token_incorrecto_es_unauthorized_y_cierra() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-s3");
    a.arrancar();
    let mut c = a.cruda();
    let r = c.saludar(&"0".repeat(64), "test");
    assert_eq!(
        texto(&r),
        r#"{"id":0,"error":{"code":"unauthorized","message":"proof_c inválido: el cliente no prueba el token"}}"#
    );
    assert!(c.cierra(Duration::from_secs(5)));
}

#[test]
fn s4_un_metodo_antes_del_auth_es_unauthorized_y_cierra() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-s4");
    a.arrancar();
    let mut c = a.cruda();
    c.hola();
    c.enviar(&peticion(5.0, "admin.ping", vacio()));
    assert_eq!(
        texto(&c.mensaje()),
        r#"{"id":5,"error":{"code":"unauthorized","message":"primer mensaje debe ser auth"}}"#
    );
    assert!(c.cierra(Duration::from_secs(5)));
}

#[test]
fn s5_s9_auth_mal_formado_o_con_prueba_de_longitud_erronea() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-s5");
    a.arrancar();
    let mut c = a.cruda();
    c.hola();
    c.enviar_texto(r#"{"id":0,"method":"auth","params":{"nonce_c":"x"}}"#);
    assert_eq!(
        texto(&c.mensaje()),
        r#"{"id":0,"error":{"code":"unauthorized","message":"auth mal formado: faltan nonce_c/proof_c"}}"#
    );
    assert!(c.cierra(Duration::from_secs(5)));
    // S9: una prueba de 10 caracteres.
    let mut d = a.cruda();
    d.hola();
    d.enviar_texto(r#"{"id":0,"method":"auth","params":{"nonce_c":"x","proof_c":"0123456789"}}"#);
    assert_eq!(error_de(&d.mensaje()).0, "unauthorized");
    // Tipos que no son texto también son «mal formado», no un fallo del demonio.
    let mut e = a.cruda();
    e.hola();
    e.enviar_texto(r#"{"id":0,"method":"auth","params":{"nonce_c":5,"proof_c":[]}}"#);
    assert_eq!(
        error_de(&e.mensaje()).1,
        "auth mal formado: faltan nonce_c/proof_c"
    );
}

#[test]
fn s6_sin_auth_a_tiempo_se_contesta_el_timeout_de_handshake_y_se_cierra() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-s6");
    a.arrancar_con(|o| o.limites.tiempo_saludo = Duration::from_millis(300));
    let mut c = a.cruda();
    c.hola();
    let inicio = Instant::now();
    let r = c.mensaje();
    assert!(inicio.elapsed() >= Duration::from_millis(250));
    assert_eq!(
        texto(&r),
        r#"{"id":0,"error":{"code":"unauthorized","message":"timeout de handshake"}}"#
    );
    assert!(c.cierra(Duration::from_secs(5)));
    // Una conexión que SÍ se autentica a tiempo no sufre el temporizador.
    let mut b = a.cruda_autenticada();
    std::thread::sleep(Duration::from_millis(500));
    assert!(b
        .llamar(1.0, "admin.ping", vacio())
        .campo("result")
        .is_some());
}

#[test]
fn s8_un_auth_repetido_es_bad_request_y_la_conexion_sigue() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-s8");
    a.arrancar();
    let mut c = a.cruda_autenticada();
    let r = c.llamar(9.0, "auth", json(r#"{"nonce_c":"x","proof_c":"y"}"#));
    assert_eq!(
        texto(&r),
        r#"{"id":9,"error":{"code":"bad_request","message":"ya autenticado"}}"#
    );
    assert!(c
        .llamar(10.0, "admin.ping", vacio())
        .campo("result")
        .is_some());
}

// ───────────────────────── Framing y límites (F1-F9) ─────────────────────────

#[test]
fn f1_f2_f8_lineas_mal_formadas_responden_bad_request_y_cierran_sin_tumbar_el_demonio() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-framing");
    a.arrancar();
    // (línea, id esperado en la respuesta, mensaje). Las escalares son la rareza R-1: Node moría.
    let casos: &[(&str, &str, &str)] = &[
        ("esto no es json", "null", "línea no es JSON válido"),
        (r#"{"method":"admin.ping"}"#, "null", "falta id o method"),
        (r#"{"id":7}"#, "7", "falta id o method"),
        (r#"{"id":7,"method":5}"#, "7", "falta id o method"),
        ("[]", "null", "falta id o method"),
        ("null", "null", "falta id o method"),
        ("0", "null", "falta id o method"),
        ("false", "null", "falta id o method"),
        (r#""""#, "null", "falta id o method"),
        ("5", "null", "falta id o method"),
        (r#""x""#, "null", "falta id o method"),
        ("true", "null", "falta id o method"),
        ("{}", "null", "falta id o method"),
    ];
    for (linea, id, mensaje) in casos {
        // Antes de autenticar (el caso crítico de R-1: sin credenciales) y después.
        for autenticada in [false, true] {
            let mut c = if autenticada {
                a.cruda_autenticada()
            } else {
                let mut c = a.cruda();
                c.hola();
                c
            };
            c.enviar_texto(linea);
            let esperado =
                format!(r#"{{"id":{id},"error":{{"code":"bad_request","message":"{mensaje}"}}}}"#);
            assert_eq!(
                texto(&c.mensaje()),
                esperado,
                "línea {linea:?} (autenticada: {autenticada})"
            );
            assert!(
                c.cierra(Duration::from_secs(5)),
                "línea {linea:?} debe cerrar"
            );
        }
    }
    // El demonio sigue vivo y sirviendo.
    let mut c = a.cruda_autenticada();
    assert!(c
        .llamar(1.0, "admin.ping", vacio())
        .campo("result")
        .is_some());
}

#[test]
fn f3_las_lineas_en_blanco_se_ignoran_y_la_linea_con_retorno_de_carro_vale() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-blancos");
    a.arrancar();
    let mut c = a.cruda_autenticada();
    c.enviar_bytes(b"\n   \n\t\n");
    c.enviar_bytes(b"{\"id\":1,\"method\":\"admin.ping\",\"params\":{}}\r\n");
    assert!(texto(&c.mensaje()).starts_with(r#"{"id":1,"result":{"pong":true,"ts":"#));
}

#[test]
fn f4_una_conexion_sin_autenticar_que_acumula_mas_de_64_kib_se_corta_sin_mensaje() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-f4");
    a.arrancar();
    let mut c = a.cruda();
    c.hola();
    // 80 KiB sin salto de línea, en trozos: el corte puede llegar a mitad de envío.
    for _ in 0..80 {
        if !c.enviar_bytes(&[b'x'; 1024]) {
            break;
        }
    }
    assert!(
        c.cierra(Duration::from_secs(5)),
        "debe cerrar sin ningún mensaje"
    );
    assert!(espera_hasta(
        || a.log()
            .contains("conexión pre-auth cerrada: superó 65536 bytes sin autenticar (posible DoS)"),
        Duration::from_secs(5)
    ));
}

#[test]
fn f5_una_linea_autenticada_demasiado_grande_responde_bad_request_y_cierra() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-f5");
    // El límite de 32 MiB se baja a 1 KiB para no mover 33 MiB en cada ejecución.
    a.arrancar_con(|o| o.limites.limite_linea = 1024);
    let mut c = a.cruda_autenticada();
    let mut linea = vec![b'x'; 4096];
    linea.push(b'\n');
    c.enviar_bytes(&linea);
    assert_eq!(
        texto(&c.mensaje()),
        r#"{"id":null,"error":{"code":"bad_request","message":"línea supera 32 MiB"}}"#
    );
    assert!(c.cierra(Duration::from_secs(5)));
}

#[test]
fn f6_el_tope_de_conexiones_corta_la_siguiente_sin_saludo() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-f6");
    a.arrancar_con(|o| o.limites.max_conexiones = 3);
    let mut tres: Vec<Cruda> = (0..3).map(|_| a.cruda()).collect();
    for c in &mut tres {
        c.hola();
    }
    let mut cuarta = a.cruda();
    assert_eq!(cuarta.leer(Duration::from_secs(5)), Lectura::Cierre);
    assert!(a
        .log()
        .contains("conexión rechazada: tope de 3 conexiones concurrentes alcanzado"));
    // Al irse una, entra otra.
    drop(tres.remove(0));
    assert!(espera_hasta(
        || {
            let mut c = a.cruda();
            matches!(c.leer(Duration::from_millis(500)), Lectura::Mensaje(_))
        },
        Duration::from_secs(5)
    ));
}

#[test]
fn f7_varias_peticiones_sin_esperar_se_contestan_todas_por_id() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-f7");
    a.arrancar();
    let mut c = a.cruda_autenticada();
    let mut lote = Vec::new();
    for i in 1..=50 {
        lote.extend_from_slice(
            format!("{{\"id\":{i},\"method\":\"admin.ping\",\"params\":{{}}}}\n").as_bytes(),
        );
    }
    c.enviar_bytes(&lote);
    let mut vistos = Vec::new();
    for _ in 0..50 {
        vistos.push(
            c.mensaje()
                .campo("id")
                .and_then(Valor::como_numero)
                .unwrap() as i64,
        );
    }
    vistos.sort();
    assert_eq!(vistos, (1..=50).collect::<Vec<i64>>());
}

#[test]
fn f9_una_linea_partida_en_trozos_se_reconstruye() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-f9");
    a.arrancar();
    let mut c = a.cruda_autenticada();
    for trozo in [
        &b"{\"id\":4,\"met"[..],
        b"hod\":\"admin.",
        b"ping\",\"params\":{}}\n",
    ] {
        c.enviar_bytes(trozo);
        std::thread::sleep(Duration::from_millis(30));
    }
    assert!(texto(&c.mensaje()).starts_with(r#"{"id":4,"result":{"pong":true"#));
}

// ───────────────────────────── Métodos (M1-M15) ─────────────────────────────

#[test]
fn m1_m4_m6_ping_version_y_errores_de_reparto() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-metodos");
    a.arrancar();
    let mut c = a.cruda_autenticada();
    let ping = c.llamar(1.0, "admin.ping", vacio());
    assert!(
        ping.campo("result")
            .unwrap()
            .campo("ts")
            .and_then(Valor::como_numero)
            .unwrap()
            > 1.0e12
    );
    let v = c.llamar(2.0, "admin.version", vacio());
    let rv = v.campo("result").unwrap();
    assert_eq!(
        rv.campo("version").and_then(Valor::como_texto),
        Some(env!("CARGO_PKG_VERSION"))
    );
    assert_eq!(rv.campo("proto").and_then(Valor::como_numero), Some(1.0));
    assert!(rv
        .campo("node")
        .and_then(Valor::como_texto)
        .unwrap()
        .starts_with("rust-"));
    // M4 y R-6: el método vacío es un método desconocido.
    assert_eq!(
        texto(&c.llamar(4.0, "foo.bar", vacio())),
        r#"{"id":4,"error":{"code":"bad_request","message":"método desconocido: foo.bar"}}"#
    );
    assert_eq!(
        error_de(&c.llamar(5.0, "", vacio())),
        (
            "bad_request".to_string(),
            "método desconocido: ".to_string()
        )
    );
    // Sin `params` o con `params` que no es un objeto: no rompe nada, solo faltan campos.
    c.enviar_texto(r#"{"id":6,"method":"hook.event"}"#);
    assert_eq!(error_de(&c.mensaje()).1, "falta params.hook");
    c.enviar_texto(r#"{"id":7,"method":"tool.call","params":5}"#);
    assert_eq!(error_de(&c.mensaje()).1, "falta params.name");
}

#[test]
fn m3_m12_admin_status_con_forma_de_node_y_cuenta_de_sesiones() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-status");
    a.arrancar();
    let mut c = a.cruda_autenticada();
    let r = c.llamar(1.0, "admin.status", vacio());
    let s = r.campo("result").unwrap();
    // Mismas claves y mismo orden que Node, más la nuestra al final.
    let claves: Vec<&str> = s.como_objeto().unwrap().iter().map(|(k, _)| k).collect();
    assert_eq!(
        claves,
        [
            "version",
            "source_version",
            "proto",
            "pid",
            "uptime_ms",
            "db_path",
            "sessions",
            "embedder",
            "hive",
            "http",
            "unload_idle",
            "turn_log"
        ]
    );
    assert_eq!(s.campo("proto").and_then(Valor::como_numero), Some(1.0));
    assert_eq!(
        s.campo("pid").and_then(Valor::como_numero),
        Some(f64::from(std::process::id()))
    );
    assert!(s.campo("uptime_ms").and_then(Valor::como_numero).unwrap() >= 0.0);
    assert!(s
        .campo("db_path")
        .and_then(Valor::como_texto)
        .unwrap()
        .ends_with("memorias.db"));
    assert_eq!(
        s.campo("source_version"),
        s.campo("version"),
        "demonio recién arrancado: sin deriva"
    );
    let emb = s.campo("embedder").unwrap();
    assert_eq!(
        emb.campo("loaded").and_then(Valor::como_booleano),
        Some(false)
    );
    assert_eq!(
        emb.campo("backend").and_then(Valor::como_texto),
        Some("qwen-gguf")
    );
    assert_eq!(emb.campo("quant").and_then(Valor::como_texto), Some("Q8_0"));
    assert_eq!(emb.campo("dim").and_then(Valor::como_numero), Some(1024.0));
    assert_eq!(
        texto(s.campo("hive").unwrap()),
        r#"{"enabled":false,"connected":false}"#
    );
    assert_eq!(texto(s.campo("http").unwrap()), r#"{"enabled":false}"#);
    assert_eq!(
        texto(s.campo("unload_idle").unwrap()),
        r#"{"enabled":false,"grace_min":5,"armed":false}"#
    );
    assert_eq!(
        texto(s.campo("turn_log").unwrap()),
        r#"{"pending":0,"recorded":0,"dropped":0,"failed":0}"#
    );
    // M12: dos session_id distintos son dos sesiones; reincidir no crea otra. Las crean tool.call
    // Y hook.event; los hooks sin session_id usan la reserva y no cuentan (R-8).
    let tc = |id: f64, sesion: &str, c: &mut Cruda| {
        c.llamar(
            id,
            "tool.call",
            json(&format!(
                r#"{{"name":"get_adn","args":{{}},"session_id":"{sesion}"}}"#
            )),
        );
    };
    assert_eq!(sesiones(&mut c), 0.0);
    tc(2.0, "S1", &mut c);
    tc(3.0, "S2", &mut c);
    tc(4.0, "S1", &mut c);
    assert_eq!(sesiones(&mut c), 2.0);
    c.llamar(
        5.0,
        "hook.event",
        json(r#"{"hook":"user-prompt","payload":{},"session_id":"S3"}"#),
    );
    c.llamar(
        6.0,
        "hook.event",
        json(r#"{"hook":"user-prompt","payload":{}}"#),
    );
    assert_eq!(sesiones(&mut c), 3.0);
}

fn sesiones(c: &mut Cruda) -> f64 {
    c.llamar(99.0, "admin.status", vacio())
        .campo("result")
        .and_then(|r| r.campo("sessions"))
        .and_then(Valor::como_numero)
        .unwrap()
}

#[test]
fn m5_m6_m7_tool_call_valida_en_el_orden_de_node() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-toolcall");
    a.arrancar();
    let mut c = a.cruda_autenticada();
    let p = |c: &mut Cruda, params: &str| c.llamar(5.0, "tool.call", json(params));
    // M5: sin session_id. M6: sin name (el nombre se comprueba ANTES que la sesión).
    assert_eq!(
        texto(&p(&mut c, r#"{"name":"stats","args":{}}"#)),
        r#"{"id":5,"error":{"code":"bad_request","message":"falta params.session_id (obligatorio en tool.call)"}}"#
    );
    assert_eq!(
        texto(&p(&mut c, r#"{"session_id":"S1"}"#)),
        r#"{"id":5,"error":{"code":"bad_request","message":"falta params.name"}}"#
    );
    assert_eq!(
        error_de(&p(&mut c, r#"{"name":"","session_id":"","args":{}}"#)).1,
        "falta params.name"
    );
    // M7: herramienta que no existe.
    assert_eq!(
        texto(&p(
            &mut c,
            r#"{"name":"no_existe","args":{},"session_id":"S1"}"#
        )),
        r#"{"id":5,"error":{"code":"unknown_tool","message":"tool no registrada: no_existe"}}"#
    );
    // `engram_reload` se atiende antes de mirar la lista (no se anuncia) y no crea sesión.
    let r = p(
        &mut c,
        r#"{"name":"engram_reload","args":{},"session_id":"S1"}"#,
    );
    assert_eq!(
        texto(r.campo("result").unwrap()),
        r#"{"reloaded":false,"message":"hot-reload desactivado (ENGRAM_HOT_RELOAD)"}"#
    );
    assert_eq!(sesiones(&mut c), 0.0);
    // `health`, la última herramienta portada: responde su informe (el contenido lo cubre el
    // diferencial de `salud`). El montaje no tiene directorio personal: no lee clientes reales.
    let r = p(&mut c, r#"{"name":"health","args":{},"session_id":"S1"}"#);
    let res = r.campo("result").unwrap();
    assert!(res.campo("isError").is_none(), "{r:?}");
    let informe = json(
        res.campo("content").and_then(Valor::como_lista).unwrap()[0]
            .campo("text")
            .and_then(Valor::como_texto)
            .unwrap(),
    );
    assert_eq!(
        informe.campo("checks").and_then(Valor::como_lista).unwrap()[0]
            .campo("id")
            .and_then(Valor::como_texto),
        Some("servidor")
    );
    assert!(informe
        .campo("summary")
        .and_then(Valor::como_texto)
        .is_some());
}

#[test]
fn get_adn_sirve_el_genoma_como_node_y_el_scope_del_canal_se_guarda_por_sesion() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-adn");
    a.arrancar();
    let mut c = a.cruda_autenticada();
    let r = c.llamar(1.0, "tool.call", json(r#"{"name":"get_adn","args":{"kind":"reflex"},"session_id":"S1","client_scope":"  Mi-Web "}"#));
    let res = r.campo("result").unwrap();
    assert!(res.campo("isError").is_none());
    let texto_adn = res.campo("content").and_then(Valor::como_lista).unwrap()[0]
        .campo("text")
        .and_then(Valor::como_texto)
        .unwrap()
        .to_string();
    assert!(
        texto_adn.starts_with("**🧬 ADN DE SUGO ENGRAM v"),
        "{texto_adn}"
    );
    // `kind` desconocido cae a `all`, que es más largo que `reflex`.
    let todo = c.llamar(
        2.0,
        "tool.call",
        json(r#"{"name":"get_adn","args":{"kind":"zzz"},"session_id":"S1"}"#),
    );
    let largo = todo
        .campo("result")
        .unwrap()
        .campo("content")
        .and_then(Valor::como_lista)
        .unwrap()[0]
        .campo("text")
        .and_then(Valor::como_texto)
        .unwrap()
        .len();
    assert!(largo > texto_adn.len());
    // El scope viaja por el canal: `Mi-Web` recortado; la clave ausente no lo toca; `null` afirma «sin proyecto».
    use engram_motor::demonio::sesiones::Ambito;
    let ambito = |a: &Armado, id: &str| a.d().estado().sesiones.resolver(id, |s| s.ambito.clone());
    assert_eq!(ambito(&a, "S1"), Ambito::Proyecto("Mi-Web".to_string()));
    c.llamar(
        3.0,
        "tool.call",
        json(r#"{"name":"get_adn","args":{},"session_id":"S2"}"#),
    );
    assert_eq!(ambito(&a, "S2"), Ambito::SinInformar);
    c.llamar(
        4.0,
        "tool.call",
        json(r#"{"name":"get_adn","args":{},"session_id":"S2","client_scope":null}"#),
    );
    assert_eq!(ambito(&a, "S2"), Ambito::SinProyecto);
    c.llamar(
        5.0,
        "tool.call",
        json(r#"{"name":"get_adn","args":{},"session_id":"S2","client_scope":"  "}"#),
    );
    assert_eq!(ambito(&a, "S2"), Ambito::SinProyecto);
}

#[test]
fn m8_m9_m10_hook_event_valida_y_contesta_las_ramas_que_no_necesitan_la_base() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-hooks");
    a.arrancar_con(|o| {
        o.config = engram_motor::config::Config::desde_pares([
            ("ENGRAM_SUBAGENT_HOOK_DISABLE", "1"),
            ("ENGRAM_WAKE_ON_LIMIT", "0"),
            (
                "TMPDIR",
                o.config
                    .texto("TMPDIR")
                    .unwrap_or("/tmp")
                    .to_string()
                    .as_str(),
            ),
        ]);
    });
    let mut c = a.cruda_autenticada();
    let h = |c: &mut Cruda, params: &str| c.llamar(1.0, "hook.event", json(params));
    assert_eq!(
        texto(&h(&mut c, r#"{"payload":{}}"#)),
        r#"{"id":1,"error":{"code":"bad_request","message":"falta params.hook"}}"#
    );
    assert_eq!(
        texto(&h(
            &mut c,
            r#"{"hook":"hook-inexistente","payload":{},"session_id":"S1"}"#
        )),
        r#"{"id":1,"error":{"code":"unknown_hook","message":"hook no registrado: hook-inexistente"}}"#
    );
    let vacio_ok = r#"{"id":1,"result":{"output":"","exitCode":0}}"#;
    // user-prompt: sin prompt, no textual o de menos de 5 caracteres (en UTF-16: un emoji cuenta 2).
    for payload in [
        r#"{}"#,
        r#"{"prompt":5}"#,
        r#"{"prompt":"  hi  "}"#,
        r#"{"prompt":"😀😀"}"#,
        "null",
        "7",
        r#""texto""#,
    ] {
        let r = h(
            &mut c,
            &format!(r#"{{"hook":"user-prompt","payload":{payload},"session_id":"S1"}}"#),
        );
        assert_eq!(texto(&r), vacio_ok, "payload {payload}");
    }
    // Un prompt válido ya se atiende con la base: el bloque empieza por la línea de hora.
    let r = h(
        &mut c,
        r#"{"hook":"user-prompt","payload":{"prompt":"hola mundo"},"session_id":"S1"}"#,
    );
    assert!(
        texto(&r).starts_with(r#"{"id":1,"result":{"output":"🕐 Fecha y hora actual"#),
        "{}",
        texto(&r)
    );
    // El arranque de sesión responde bien aunque la raíz de la prueba no traiga el genoma: un
    // accesorio que falla se anota y el hook no rompe.
    let r = h(
        &mut c,
        r#"{"hook":"session-start","payload":{"source":"startup"},"session_id":"S1"}"#,
    );
    assert!(texto(&r).ends_with(r#""exitCode":0}}"#), "{}", texto(&r));
    // subagent-start desactivado por entorno.
    assert_eq!(
        texto(&h(
            &mut c,
            r#"{"hook":"subagent-start","payload":{"prompt":"algo largo"}}"#
        )),
        vacio_ok
    );
    // post-model-switch: sin modelo destino o sin sesión no hace nada; con ambos anota el modelo.
    for params in [
        r#"{"hook":"post-model-switch","payload":{"to_model":"  "},"session_id":"S1"}"#,
        r#"{"hook":"post-model-switch","payload":{"to_model":"opus"}}"#,
        r#"{"hook":"post-model-switch","payload":{"to_model":"opus"},"session_id":""}"#,
    ] {
        assert_eq!(texto(&h(&mut c, params)), vacio_ok, "{params}");
    }
    assert_eq!(
        texto(&h(
            &mut c,
            r#"{"hook":"post-model-switch","payload":{"to_model":"opus"},"session_id":"S1"}"#
        )),
        vacio_ok
    );
    // La sesión puede venir en el payload (verdadera) en vez de en el canal.
    assert_eq!(
        texto(&h(
            &mut c,
            r#"{"hook":"post-model-switch","payload":{"to_model":"opus","session_id":"X"}}"#
        )),
        vacio_ok
    );
    // toque-limite con la programación por límite apagada: nada que hacer, nunca falla.
    assert_eq!(
        texto(&h(
            &mut c,
            r#"{"hook":"toque-limite","payload":{"resetsAtMs":1},"session_id":"S1"}"#
        )),
        vacio_ok
    );
}

#[test]
fn toque_limite_ignora_lo_que_node_ignora_y_solo_programa_lo_valido() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-limite");
    a.arrancar();
    let mut c = a.cruda_autenticada();
    let h = |c: &mut Cruda, params: &str| c.llamar(1.0, "hook.event", json(params));
    let vacio_ok = r#"{"id":1,"result":{"output":"","exitCode":0}}"#;
    let ahora = engram_motor::compat_js::ahora_ms() as f64;
    // Sesión ausente, reposición no numérica o a más de 24 h: ignorado sin tocar nada.
    assert_eq!(
        texto(&h(
            &mut c,
            &format!(
                r#"{{"hook":"toque-limite","payload":{{"resetsAtMs":{}}}}}"#,
                ahora + 1000.0
            )
        )),
        vacio_ok
    );
    assert_eq!(
        texto(&h(
            &mut c,
            r#"{"hook":"toque-limite","payload":{"resetsAtMs":"mañana"},"session_id":"S1"}"#
        )),
        vacio_ok
    );
    assert_eq!(
        texto(&h(
            &mut c,
            r#"{"hook":"toque-limite","payload":{},"session_id":"S1"}"#
        )),
        vacio_ok
    );
    assert_eq!(
        texto(&h(
            &mut c,
            &format!(
                r#"{{"hook":"toque-limite","payload":{{"resetsAtMs":{}}},"session_id":"S1"}}"#,
                ahora + 3.0 * 86_400_000.0
            )
        )),
        vacio_ok
    );
    // Una reposición razonable programa una señal; sin modelos (el doble «no disponible» no embebe)
    // el accesorio se anota y el hook sigue contestando vacío, sin fallar.
    let r = h(
        &mut c,
        &format!(
            r#"{{"hook":"toque-limite","payload":{{"resetsAtMs":{}}},"session_id":"S1"}}"#,
            ahora + 3_600_000.0
        ),
    );
    assert_eq!(texto(&r), vacio_ok);
}

#[test]
fn los_metodos_del_panel_ya_no_responden_not_implemented() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-panel");
    a.arrancar();
    let mut c = a.cruda_autenticada();
    // Con base real: la lista vacía y el snapshot vacío son respuestas, no una señal de migración.
    let r = c.llamar(1.0, "admin.serves", vacio());
    assert_eq!(texto(&r), r#"{"id":1,"result":{"serves":[]}}"#);
    let r = c.llamar(2.0, "admin.list", vacio());
    assert_eq!(texto(&r), r#"{"id":2,"result":{"sparks":[]}}"#);
    // Un rechazo de dominio sale como `internal` con el texto de Node, no como `not_implemented`.
    let r = c.llamar(3.0, "admin.share", vacio());
    let (codigo, mensaje) = error_de(&r);
    assert_eq!(codigo, "internal");
    assert!(mensaje.starts_with("visibility debe ser"));
    let r = c.llamar(4.0, "admin.snapshot", vacio());
    assert!(r.campo("result").and_then(|x| x.campo("topics")).is_some());
}

#[test]
// Desde la 5.1.0 son 17: se retiran `edit_preference` y `delete_preference` (criterio 12 de las capas).
fn m11_admin_tools_sirve_las_diecisiete_del_fichero_de_datos() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-tools");
    a.arrancar();
    let cl = a.cliente(TipoCliente::Mcp);
    let r = a.llamar(&cl, "admin.tools", vacio());
    let lista = r.campo("tools").and_then(Valor::como_lista).unwrap();
    assert_eq!(lista.len(), 17);
    let nombres: Vec<&str> = lista
        .iter()
        .filter_map(|t| t.campo("name").and_then(Valor::como_texto))
        .collect();
    for esperado in ["recall", "remember", "get_adn", "handoff", "pending"] {
        assert!(nombres.contains(&esperado), "falta {esperado}");
    }
    assert!(!nombres.contains(&"engram_reload"));
    // Es el fichero de datos, tal cual.
    let fichero = engram_motor::json::leer(
        &std::fs::read_to_string(
            comun::raiz_repo()
                .join("recursos")
                .join("herramientas.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        lista,
        fichero
            .campo("herramientas")
            .and_then(Valor::como_lista)
            .unwrap()
    );
}

#[test]
fn m14_m15_env_y_env_set_con_la_politica_de_node() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-env");
    std::fs::write(
        a.dir.join(".env"),
        "# comentario propio\nENGRAM_FULL_LIMIT=7\n",
    )
    .unwrap();
    a.arrancar();
    let mut c = a.cruda_autenticada();
    let lista = c.llamar(1.0, "admin.env", vacio());
    let res = lista.campo("result").unwrap();
    assert!(res.campo("vars").and_then(Valor::como_lista).unwrap().len() > 100);
    assert_eq!(
        res.campo("grupos")
            .and_then(Valor::como_lista)
            .unwrap()
            .len(),
        13
    );
    assert!(res
        .campo("envPath")
        .and_then(Valor::como_texto)
        .unwrap()
        .ends_with(".env"));
    let set = |c: &mut Cruda, clave: &str, valor: &str| {
        c.llamar(
            2.0,
            "admin.envSet",
            json(&format!(r#"{{"key":"{clave}","value":{valor}}}"#)),
        )
    };
    // Política: nivel motor y secreto = forbidden; desconocida y fuera de rango = bad_request.
    let (cod, msg) = error_de(&set(&mut c, "ENGRAM_ADAPTIVE_RENDER", "true"));
    assert_eq!(
        (cod.as_str(), msg.contains("motor")),
        ("forbidden", true),
        "{msg}"
    );
    assert_eq!(
        error_de(&set(&mut c, "ENGRAM_HIVE_ID_TOKEN", r#""x""#)).0,
        "forbidden"
    );
    assert_eq!(
        error_de(&set(&mut c, "ENGRAM_INVENTADA", r#""x""#)).0,
        "bad_request"
    );
    let (cod, msg) = error_de(&set(&mut c, "ENGRAM_FULL_LIMIT", "999"));
    assert_eq!(
        (cod.as_str(), msg.contains("100")),
        ("bad_request", true),
        "{msg}"
    );
    // Un rechazo no cierra la conexión; una escritura válida conserva los comentarios y se puede retirar.
    let ok = set(&mut c, "ENGRAM_GPU", r#""cuda""#);
    let var = ok.campo("result").unwrap().campo("var").unwrap();
    assert_eq!(
        ok.campo("result")
            .unwrap()
            .campo("success")
            .and_then(Valor::como_booleano),
        Some(true)
    );
    assert_eq!(
        var.campo("fileValue").and_then(Valor::como_texto),
        Some("cuda")
    );
    assert_eq!(
        var.campo("source").and_then(Valor::como_texto),
        Some("env-file")
    );
    let en_disco = std::fs::read_to_string(a.dir.join(".env")).unwrap();
    assert!(
        en_disco.contains("# comentario propio") && en_disco.contains("ENGRAM_GPU=cuda"),
        "{en_disco}"
    );
    let quitada = set(&mut c, "ENGRAM_GPU", "null");
    let var = quitada.campo("result").unwrap().campo("var").unwrap();
    assert_eq!(var.campo("fileValue"), Some(&Valor::Nulo));
    assert_eq!(
        var.campo("source").and_then(Valor::como_texto),
        Some("default")
    );
    assert!(std::fs::read_to_string(a.dir.join(".env"))
        .unwrap()
        .contains("# comentario propio"));
    // Sin `key`: bad_request (Node: `params || {}`).
    assert_eq!(
        error_de(&c.llamar(3.0, "admin.envSet", vacio())).0,
        "bad_request"
    );
}

#[test]
fn admin_reload_es_constante_y_admin_shutdown_responde_antes_de_cerrar() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-shutdown");
    a.arrancar();
    let mut c = a.cruda_autenticada();
    assert_eq!(
        texto(&c.llamar(1.0, "admin.reload", json(r#"{"reason":"x"}"#))),
        r#"{"id":1,"result":{"reloaded":false,"message":"hot-reload desactivado (ENGRAM_HOT_RELOAD)"}}"#
    );
    // La respuesta llega ANTES de que nadie empiece a cerrar.
    assert_eq!(
        texto(&c.llamar(
            2.0,
            "admin.shutdown",
            json(r#"{"reason":"razón de prueba"}"#)
        )),
        r#"{"id":2,"result":{"ok":true}}"#
    );
    let motivo = a.d().esperar_cierre(Duration::from_secs(5));
    assert_eq!(motivo.as_deref(), Some("admin.shutdown:razón de prueba"));
    assert!(
        a.ruta_testigo().exists(),
        "el apagado no empieza hasta que el hilo principal lo ordena"
    );
    a.apagar();
    assert!(!a.ruta_testigo().exists());
    assert!(a.log().contains("cierre limpio (prueba)"));
}

// ──────────────────────────────── Oídos (O1-O10) ────────────────────────────────

#[test]
fn o1_o4_registro_duplicado_y_sin_sesion() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-oidos");
    a.arrancar();
    let mut uno = a.cruda_autenticada();
    let mut dos = a.cruda_autenticada();
    let r = uno.llamar(
        1.0,
        "oido.registrar",
        json(r#"{"session_id":"sesion-1","client_scope":"  proyecto-x "}"#),
    );
    assert_eq!(
        texto(&r),
        r#"{"id":1,"result":{"estado":"registrado","scope":"proyecto-x"}}"#
    );
    // O3: otra conexión con la MISMA sesión: duplicado; el scope es el de ESTA petición; no pisa al primero.
    let r = dos.llamar(
        1.0,
        "oido.registrar",
        json(r#"{"session_id":"sesion-1","client_scope":"otro"}"#),
    );
    assert_eq!(
        texto(&r),
        r#"{"id":1,"result":{"estado":"duplicado","scope":"otro"}}"#
    );
    assert_eq!(a.d().estado().oidos.total(), 1);
    // O2: sin scope. O4: sin session_id.
    let r = dos.llamar(
        2.0,
        "oido.registrar",
        json(r#"{"session_id":"sesion-sin-proyecto"}"#),
    );
    assert_eq!(
        texto(&r),
        r#"{"id":2,"result":{"estado":"registrado","scope":null}}"#
    );
    assert_eq!(
        texto(&dos.llamar(3.0, "oido.registrar", json(r#"{"client_scope":"p"}"#))),
        r#"{"id":3,"error":{"code":"bad_request","message":"falta params.session_id"}}"#
    );
    assert_eq!(
        error_de(&dos.llamar(4.0, "oido.registrar", json(r#"{"session_id":""}"#))).0,
        "bad_request"
    );
}

#[test]
fn o5_o6_o7_baja_al_cerrar_empuje_sin_id_y_busqueda_por_sesion_y_proyecto() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-toque");
    a.arrancar();
    let mut s1 = a.cruda_autenticada();
    let mut s2 = a.cruda_autenticada();
    let mut s3 = a.cruda_autenticada();
    s1.llamar(
        1.0,
        "oido.registrar",
        json(r#"{"session_id":"s1","client_scope":"otro"}"#),
    );
    s2.llamar(
        1.0,
        "oido.registrar",
        json(r#"{"session_id":"s2","client_scope":"Proyecto-Ñ"}"#),
    );
    std::thread::sleep(Duration::from_millis(5));
    s3.llamar(
        1.0,
        "oido.registrar",
        json(r#"{"session_id":"s3","client_scope":"proyecto-n"}"#),
    );
    let d = a.d();
    // O7: la sesión exacta manda sobre el proyecto.
    assert!(d.empujar_toque(Some("s1"), Some("proyecto-n"), "para s1", n(1.0)));
    assert_eq!(
        texto(&s1.mensaje()),
        r#"{"method":"oido.toque","params":{"texto":"para s1","pendingId":1}}"#
    );
    // O6: SIN `id` (no es una respuesta) y el oído se da de baja tras entregar.
    assert_eq!(a.d().estado().oidos.total(), 2);
    // Sin sesión conocida, cae al oído de alta MÁS RECIENTE del proyecto; el casado ignora caja y
    // diacríticos («Proyecto-Ñ» y «proyecto-n» son el mismo proyecto): gana s3.
    assert!(d.empujar_toque(
        Some("no-existe"),
        Some("PROYECTO-N"),
        "para el reciente",
        n(2.0)
    ));
    assert_eq!(
        texto(&s3.mensaje()),
        r#"{"method":"oido.toque","params":{"texto":"para el reciente","pendingId":2}}"#
    );
    // Quedaba s2 en ese proyecto; un proyecto sin oídos devuelve false.
    assert!(!d.empujar_toque(None, Some("sin-oidos"), "nadie", n(3.0)));
    assert!(d.empujar_toque(None, Some("proyecto-ñ"), "último", n(4.0)));
    assert_eq!(
        texto(&s2.mensaje()),
        r#"{"method":"oido.toque","params":{"texto":"último","pendingId":4}}"#
    );
    assert_eq!(a.d().estado().oidos.total(), 0);
    // O5: cerrar la conexión de un oído lo da de baja y deja de contar como pasiva.
    let mut s4 = a.cruda_autenticada();
    s4.llamar(1.0, "oido.registrar", json(r#"{"session_id":"s4"}"#));
    assert_eq!(a.d().estado().oidos.total(), 1);
    let pasivas = a.d().estado().conexiones.pasivas();
    assert!(pasivas >= 1);
    drop(s4);
    assert!(espera_hasta(
        || a.d().estado().oidos.total() == 0,
        Duration::from_secs(5)
    ));
    assert!(espera_hasta(
        || a.d().estado().conexiones.pasivas() < pasivas,
        Duration::from_secs(5)
    ));
}

/// `oido.despedir` (fin de sesión): empuja la despedida SOLO al oído de esa sesión (nunca cae al del
/// proyecto, que es de otra sesión viva) y lo da de baja; una sesión sin oído no hace nada.
#[test]
fn o11_la_despedida_va_solo_al_oido_de_su_sesion_y_lo_da_de_baja() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-despedida");
    a.arrancar();
    let mut oido = a.cruda_autenticada();
    let mut vecino = a.cruda_autenticada();
    let mut fin = a.cruda_autenticada();
    oido.llamar(
        1.0,
        "oido.registrar",
        json(r#"{"session_id":"se-1","client_scope":"p"}"#),
    );
    vecino.llamar(
        1.0,
        "oido.registrar",
        json(r#"{"session_id":"se-2","client_scope":"p"}"#),
    );
    assert_eq!(a.d().estado().oidos.total(), 2);
    // Una sesión sin oído del mismo proyecto: sin efecto (no cae al del proyecto).
    assert_eq!(
        texto(&fin.llamar(1.0, "oido.despedir", json(r#"{"session_id":"se-x"}"#))),
        r#"{"id":1,"result":{"despedido":false}}"#
    );
    assert_eq!(a.d().estado().oidos.total(), 2);
    assert_eq!(
        texto(&fin.llamar(2.0, "oido.despedir", json(r#"{"session_id":"se-1"}"#))),
        r#"{"id":2,"result":{"despedido":true}}"#
    );
    assert_eq!(
        texto(&oido.mensaje()),
        r#"{"method":"oido.despedida","params":{}}"#
    );
    assert_eq!(a.d().estado().oidos.total(), 1);
    assert!(a.d().estado().oidos.de_sesion("se-2").is_some());
    // Repetir la despedida ya no encuentra oído; sin sesión es una petición mal formada.
    assert_eq!(
        texto(&fin.llamar(3.0, "oido.despedir", json(r#"{"session_id":"se-1"}"#))),
        r#"{"id":3,"result":{"despedido":false}}"#
    );
    assert_eq!(
        error_de(&fin.llamar(4.0, "oido.despedir", json(r#"{"session_id":""}"#))).0,
        "bad_request"
    );
    assert_eq!(
        error_de(&fin.llamar(5.0, "oido.despedir", json("{}"))).0,
        "bad_request"
    );
}

#[test]
fn el_cliente_de_rust_recibe_el_empuje_como_aviso_sin_confundirlo_con_una_respuesta() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-aviso");
    a.arrancar();
    let cl = a.cliente(TipoCliente::Hook);
    let avisos = cl.tomar_avisos().unwrap();
    let r = a.llamar(
        &cl,
        "oido.registrar",
        json(r#"{"session_id":"hook-1","client_scope":"x"}"#),
    );
    assert_eq!(
        r.campo("estado").and_then(Valor::como_texto),
        Some("registrado")
    );
    assert!(a
        .d()
        .empujar_toque(Some("hook-1"), None, "despierta", n(3.0)));
    match avisos.recv_timeout(Duration::from_secs(5)).unwrap() {
        engram_motor::tuberia::Aviso::Empuje { metodo, params } => {
            assert_eq!(metodo, "oido.toque");
            assert_eq!(texto(&params), r#"{"texto":"despierta","pendingId":3}"#);
        }
        otro => panic!("se esperaba un empuje y llegó {otro:?}"),
    }
}

// ─────────────────────────── Descarga por inactividad (I7, O9, O10) ───────────────────────────

fn descarga_de_prueba(
    contador: &Arc<AtomicUsize>,
    gracia_ms: u64,
) -> impl FnOnce(&mut engram_motor::demonio::Opciones) {
    let c = Arc::clone(contador);
    move |o| {
        o.descarga = ConfigDescarga {
            activa: true,
            gracia: Duration::from_millis(gracia_ms),
            reintento: Duration::from_millis(80),
            descargar: Arc::new(move || {
                c.fetch_add(1, Ordering::SeqCst);
            }),
        };
    }
}

#[test]
fn i7_la_descarga_se_arma_al_arrancar_se_cancela_con_un_cliente_y_se_rearma_al_irse() {
    let _x = serie();
    let veces = Arc::new(AtomicUsize::new(0));
    let mut a = Armado::nuevo("dp-descarga");
    a.arrancar_con(descarga_de_prueba(&veces, 400));
    // El arranque cuenta como cero clientes: armada desde el principio y visible en el estado.
    assert!(a.d().estado().descarga_armada());
    let mut c = a.cruda_autenticada();
    let u = c.llamar(1.0, "admin.status", vacio());
    let unload = u.campo("result").unwrap().campo("unload_idle").unwrap();
    assert_eq!(
        texto(unload),
        r#"{"enabled":true,"grace_min":0,"armed":false}"#,
        "al entrar el cliente se cancela"
    );
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(
        veces.load(Ordering::SeqCst),
        0,
        "con un cliente conectado no se descarga"
    );
    drop(c);
    assert!(espera_hasta(
        || a.d().estado().descarga_armada(),
        Duration::from_secs(5)
    ));
    assert!(espera_hasta(
        || veces.load(Ordering::SeqCst) == 1,
        Duration::from_secs(5)
    ));
    assert!(!a.d().estado().descarga_armada());
    assert!(a
        .log()
        .contains("sin clientes desde hace 0 min: modelos descargados de memoria"));
    // Tras descargar no se re-arma sola: vuelve a armarse en el siguiente cierre de conexión.
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(veces.load(Ordering::SeqCst), 1);
    drop(a.cruda_autenticada());
    assert!(espera_hasta(
        || veces.load(Ordering::SeqCst) == 2,
        Duration::from_secs(5)
    ));
}

#[test]
fn o9_o10_un_oido_no_cuenta_como_cliente_para_la_descarga() {
    let _x = serie();
    let veces = Arc::new(AtomicUsize::new(0));
    let mut a = Armado::nuevo("dp-descarga-oidos");
    a.arrancar_con(descarga_de_prueba(&veces, 250));
    // O10: una conexión normal y un oído; al pasar el oído a pasivo NO se rearma (hay un cliente).
    let mut normal = a.cruda_autenticada();
    let mut oido = a.cruda_autenticada();
    oido.llamar(1.0, "oido.registrar", json(r#"{"session_id":"o1"}"#));
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(veces.load(Ordering::SeqCst), 0);
    assert!(!a.d().estado().descarga_armada());
    // Al irse la normal, solo queda el oído (pasivo): se arma y se ejecuta, y el oído SIGUE registrado.
    assert!(normal
        .llamar(2.0, "admin.ping", vacio())
        .campo("result")
        .is_some());
    drop(normal);
    assert!(espera_hasta(
        || veces.load(Ordering::SeqCst) == 1,
        Duration::from_secs(5)
    ));
    assert_eq!(a.d().estado().oidos.total(), 1);
    // O9: un oído que es el ÚNICO cliente arma la descarga al registrarse.
    let veces2 = Arc::new(AtomicUsize::new(0));
    let mut b = Armado::nuevo("dp-descarga-oidos2");
    b.arrancar_con(descarga_de_prueba(&veces2, 250));
    assert!(
        espera_hasta(
            || veces2.load(Ordering::SeqCst) == 1,
            Duration::from_secs(5)
        ),
        "sin clientes desde el arranque"
    );
    let mut solo = b.cruda_autenticada();
    assert!(!b.d().estado().descarga_armada());
    solo.llamar(1.0, "oido.registrar", json(r#"{"session_id":"o2"}"#));
    assert!(
        b.d().estado().descarga_armada(),
        "el único cliente pasó a pasivo: se rearma"
    );
    assert!(espera_hasta(
        || veces2.load(Ordering::SeqCst) == 2,
        Duration::from_secs(5)
    ));
}

#[test]
fn la_descarga_se_aplaza_con_despachos_en_vuelo_y_un_fallo_no_tumba_al_demonio() {
    let _x = serie();
    let veces = Arc::new(AtomicUsize::new(0));
    let mut a = Armado::nuevo("dp-descarga-vuelo");
    // Hay un despacho en vuelo desde el arranque: al vencer la gracia se aplaza con reintentos.
    let estado_previo = {
        a.arrancar_con(descarga_de_prueba(&veces, 150));
        Arc::clone(a.d().estado())
    };
    let guarda = estado_previo.despacho();
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(
        veces.load(Ordering::SeqCst),
        0,
        "no se descarga bajo un despacho en vuelo"
    );
    // Se ESPERA a verlo armado, no se lee una sola vez: con el reintento cada 80 ms, entre que el
    // temporizador vence (deja de estar armado) y `ejecutar_descarga` lo vuelve a armar hay un
    // instante en que la lectura da falso. Una lectura única caía ahí de tarde en tarde (falló en
    // una máquina de la CI con el motor intacto); lo que se afirma es que el reintento sigue vivo.
    assert!(
        espera_hasta(|| estado_previo.descarga_armada(), Duration::from_secs(2)),
        "el reintento queda armado"
    );
    drop(guarda);
    assert!(espera_hasta(
        || veces.load(Ordering::SeqCst) == 1,
        Duration::from_secs(5)
    ));
    // Un pánico en la liberación se registra y el demonio sigue sirviendo.
    let mut b = Armado::nuevo("dp-descarga-panico");
    b.arrancar_con(|o| {
        o.descarga = ConfigDescarga {
            activa: true,
            gracia: Duration::from_millis(100),
            reintento: Duration::from_millis(50),
            descargar: Arc::new(|| std::panic::resume_unwind(Box::new("fallo inducido"))),
        };
    });
    assert!(espera_hasta(
        || b.log().contains("la descarga de modelos falló"),
        Duration::from_secs(5)
    ));
    let mut c = b.cruda_autenticada();
    assert!(c
        .llamar(1.0, "admin.ping", vacio())
        .campo("result")
        .is_some());
}

// ──────────────────────────────── Ciclo de vida (I1-I8) ────────────────────────────────

#[test]
fn i4_i5_el_apagado_cierra_a_los_clientes_borra_el_testigo_y_no_deja_hilos() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-apagado");
    a.arrancar();
    let estado = Arc::clone(a.d().estado());
    let mut conectado = a.cruda_autenticada();
    let mut sin_auth = a.cruda();
    sin_auth.hola();
    let extremo = a.extremo();
    assert!(a.ruta_testigo().exists());
    let inicio = Instant::now();
    a.apagar();
    assert!(
        inicio.elapsed() < Duration::from_secs(5),
        "el apagado tiene tope"
    );
    assert!(conectado.cierra(Duration::from_secs(5)));
    assert!(sin_auth.cierra(Duration::from_secs(5)));
    assert!(!a.ruta_testigo().exists());
    assert_eq!(
        estado.conexiones.hilos(),
        0,
        "no queda ningún hilo del demonio"
    );
    assert_eq!(estado.conexiones.total(), 0);
    assert!(
        Cruda::conectar(&extremo).is_err() || cfg!(windows),
        "el extremo ya no acepta"
    );
    // Idempotente: soltar el montaje no vuelve a apagar nada.
    a.apagar();
}

#[test]
fn r5_durante_la_gracia_del_apagado_las_peticiones_reciben_shutting_down() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-r5");
    a.arrancar_con(|o| o.limites.gracia_clientes = Duration::from_millis(700));
    let estado = Arc::clone(a.d().estado());
    let mut c = a.cruda_autenticada();
    let demonio = a.demonio.take().unwrap();
    let hilo = std::thread::spawn(move || demonio.apagar("prueba"));
    assert!(espera_hasta(|| estado.apagando(), Duration::from_secs(5)));
    // Con el apagado en curso, TODO recibe `shutting_down` y la conexión sigue abierta hasta el cierre.
    let r = c.llamar(7.0, "admin.ping", vacio());
    assert_eq!(
        texto(&r),
        r#"{"id":7,"error":{"code":"shutting_down","message":"el daemon se está cerrando"}}"#
    );
    let r = c.llamar(
        8.0,
        "tool.call",
        json(r#"{"name":"stats","session_id":"S"}"#),
    );
    assert_eq!(error_de(&r).0, "shutting_down");
    hilo.join().unwrap();
    assert!(c.cierra(Duration::from_secs(5)));
    // El cliente de Rust lo trata como reintentable (no se ejecutó): es lo que cumple el contrato.
    assert!(engram_motor::error::ErrorTuberia::ShuttingDown(String::new()).reintentable());
}

#[test]
fn r4_el_apagado_espera_a_las_peticiones_en_curso_pero_con_tope() {
    let _x = serie();
    // Con tiempo de sobra espera a que termine la petición en curso.
    let mut a = Armado::nuevo("dp-r4a");
    a.arrancar_con(|o| {
        o.limites.espera_en_vuelo = Duration::from_secs(3);
        o.limites.gracia_clientes = Duration::from_millis(10);
    });
    let estado = Arc::clone(a.d().estado());
    let hilo = {
        let e = Arc::clone(&estado);
        std::thread::spawn(move || {
            let _g = e.peticion();
            std::thread::sleep(Duration::from_millis(500));
        })
    };
    assert!(espera_hasta(
        || estado.peticiones_en_curso() == 1,
        Duration::from_secs(5)
    ));
    let inicio = Instant::now();
    a.apagar();
    assert!(
        inicio.elapsed() >= Duration::from_millis(400),
        "esperó a la petición"
    );
    hilo.join().unwrap();
    // Con una petición que no termina, el tope manda y queda constancia en el registro.
    let mut b = Armado::nuevo("dp-r4b");
    b.arrancar_con(|o| {
        o.limites.espera_en_vuelo = Duration::from_millis(200);
        o.limites.gracia_clientes = Duration::from_millis(10);
    });
    let eb = Arc::clone(b.d().estado());
    let guarda = eb.peticion();
    let inicio = Instant::now();
    b.apagar();
    assert!(
        inicio.elapsed() < Duration::from_secs(3),
        "el tope acota el cierre"
    );
    assert!(std::fs::read_to_string(b.dir.join("daemon.log"))
        .unwrap()
        .contains("se cierra con peticiones aún en curso"));
    drop(guarda);
}

#[test]
fn el_apagado_no_borra_un_testigo_que_ya_no_es_suyo() {
    let _x = serie();
    // Un reinicio solapado: el demonio nuevo ya escribió su testigo cuando el viejo termina su limpieza.
    let mut a = Armado::nuevo("dp-solape");
    a.arrancar();
    std::fs::write(a.ruta_testigo(), "testigo-del-demonio-nuevo").unwrap();
    a.apagar();
    assert_eq!(
        std::fs::read_to_string(a.ruta_testigo()).unwrap(),
        "testigo-del-demonio-nuevo"
    );
}

#[test]
fn i1_un_segundo_demonio_sobre_el_mismo_extremo_sale_sin_tocar_nada() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-i1");
    a.arrancar();
    let testigo = a.testigo();
    let segundo = engram_motor::demonio::Demonio::arrancar(a.opciones());
    match segundo {
        Err(engram_motor::error::ErrorDemonio::YaCorriendo(m)) => {
            assert!(m.starts_with("ya hay un daemon en "), "{m}")
        }
        otro => panic!("se esperaba YaCorriendo y salió {:?}", otro.err()),
    }
    // El primero conserva su testigo y sigue sirviendo con él.
    assert_eq!(a.testigo(), testigo);
    let mut c = a.cruda_autenticada();
    assert!(c
        .llamar(1.0, "admin.ping", vacio())
        .campo("result")
        .is_some());
    assert!(a
        .log()
        .contains("ya hay un daemon corriendo en este endpoint — saliendo (código 0)"));
    // El sondeo del segundo no deja conexiones colgadas en el primero.
    assert!(espera_hasta(
        || a.d().estado().conexiones.total() == 1,
        Duration::from_secs(5)
    ));
}

#[test]
fn i2_un_ocupante_que_no_prueba_el_testigo_es_ajeno_y_no_se_toca() {
    let _x = serie();
    use engram_motor::tuberia::transporte::Escucha;
    let a = Armado::nuevo("dp-i2");
    // Calcula el extremo que usará el demonio y lo ocupa con un impostor ANTES de arrancarlo.
    let extremo = {
        use engram_motor::tuberia::extremo::resolver_instancia;
        use engram_motor::tuberia::usuario::nombre_usuario;
        use engram_motor::tuberia::ContextoRutas;
        resolver_instancia(
            &ContextoRutas::del_proceso(),
            &nombre_usuario().unwrap(),
            &a.bd.to_string_lossy(),
            &a.config,
        )
        .unwrap()
        .extremo
    };
    // El impostor deja un testigo en disco (como si fuera de un demonio anterior) y contesta al saludo
    // con una prueba basura.
    std::fs::write(a.ruta_testigo(), "a".repeat(64)).unwrap();
    let escucha = Arc::new(Escucha::abrir(&extremo).unwrap());
    let para_hilo = Arc::clone(&escucha);
    let impostor = std::thread::spawn(move || {
        while let Ok(Some(conexion)) = para_hilo.aceptar() {
            let hola = r#"{"id":0,"method":"server_hello","params":{"nonce_s":"ab","version":"x","proto":1}}"#;
            let limite = Some(Instant::now() + Duration::from_secs(2));
            let _ = conexion.escribir(format!("{hola}\n").as_bytes(), limite);
            let mut buf = [0u8; 4096];
            let _ = conexion.leer(&mut buf, limite);
            let basura = format!(
                r#"{{"id":0,"result":{{"ok":true,"proof_s":"{}"}}}}"#,
                "0".repeat(64)
            );
            let _ = conexion.escribir(format!("{basura}\n").as_bytes(), limite);
            conexion.cerrar();
        }
    });
    let r = engram_motor::demonio::Demonio::arrancar(a.opciones());
    match r {
        Err(engram_motor::error::ErrorDemonio::EndpointAjeno(m)) => {
            assert!(m.contains("no se toca su socket"), "{m}");
        }
        otro => panic!("se esperaba EndpointAjeno y salió {:?}", otro.err()),
    }
    // El testigo del «ocupante» queda tal cual y el extremo sigue siendo suyo.
    assert_eq!(
        std::fs::read_to_string(a.ruta_testigo()).unwrap(),
        "a".repeat(64)
    );
    escucha.detener();
    impostor.join().unwrap();
    let log = std::fs::read_to_string(a.dir.join("daemon.log")).unwrap();
    assert!(
        log.contains("fallo en el arranque: ENDPOINT_AJENO"),
        "{log}"
    );
}

#[test]
fn r2_r3_la_carpeta_de_la_base_se_crea_y_el_registro_existe_desde_el_primer_instante() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-r3");
    let nueva = a.dir.join("no").join("existe").join("memorias.db");
    let mut o = a.opciones();
    o.ruta_bd = nueva.clone();
    a.demonio = Some(engram_motor::demonio::Demonio::arrancar(o).unwrap());
    let carpeta = nueva.parent().unwrap();
    assert!(carpeta.join("daemon.token").exists());
    let log = std::fs::read_to_string(carpeta.join("daemon.log")).unwrap();
    assert!(
        log.contains("[engramd] SUGO Engram daemon — arrancando (pid "),
        "{log}"
    );
    assert!(log.contains("[engramd] listo · endpoint "), "{log}");
}

#[cfg(unix)]
#[test]
fn i3_i6_un_socket_huerfano_se_recicla_y_el_socket_y_el_testigo_son_privados() {
    use std::os::unix::fs::PermissionsExt;
    let _x = serie();
    let mut a = Armado::nuevo("dp-i3");
    // Un socket huérfano: se enlaza y se suelta SIN borrar el fichero (lo que deja un fallo del proceso).
    let extremo = {
        a.arrancar();
        let e = a.extremo();
        a.apagar();
        e
    };
    drop(std::os::unix::net::UnixListener::bind(&extremo).unwrap());
    assert!(std::path::Path::new(&extremo).exists());
    a.arrancar();
    assert!(a
        .log()
        .contains("socket huérfano detectado (nadie responde) → unlink y reintento"));
    let modo = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(modo(std::path::Path::new(&extremo)), 0o600);
    assert_eq!(modo(&a.ruta_testigo()), 0o600);
    assert_eq!(
        modo(std::path::Path::new(&extremo).parent().unwrap()),
        0o700
    );
    assert!(a
        .cruda_autenticada()
        .llamar(1.0, "admin.ping", vacio())
        .campo("result")
        .is_some());
}

// ──────────────────────────── Cliente de Rust contra el demonio ────────────────────────────

#[test]
fn el_cliente_de_rust_habla_con_el_demonio_de_rust_incluidas_varias_llamadas_concurrentes() {
    let _x = serie();
    let mut a = Armado::nuevo("dp-cliente");
    a.arrancar();
    let cl = Arc::new(a.cliente(TipoCliente::Hook));
    assert_eq!(cl.version().as_deref(), Some(env!("CARGO_PKG_VERSION")));
    assert_eq!(cl.proto(), Some(1));
    let hilos: Vec<_> = (0..4)
        .map(|i| {
            let cl = Arc::clone(&cl);
            std::thread::spawn(move || {
                for j in 0..25 {
                    let r = cl
                        .llamar("admin.ping", objeto([]), Duration::from_secs(5))
                        .unwrap();
                    assert_eq!(
                        r.campo("pong").and_then(Valor::como_booleano),
                        Some(true),
                        "{i}/{j}"
                    );
                }
            })
        })
        .collect();
    for h in hilos {
        h.join().unwrap();
    }
    // Una herramienta que no existe tiene su código propio (todas las anunciadas ya se despachan).
    let e = cl
        .llamar(
            "tool.call",
            json(r#"{"name":"nada","args":{},"session_id":"S"}"#),
            Duration::from_secs(5),
        )
        .unwrap_err();
    assert_eq!(e.codigo(), "unknown_tool");
    // `hook.event` por la vía de los hooks.
    let r = cl
        .llamar(
            "hook.event",
            json(r#"{"hook":"user-prompt","payload":{"prompt":"x"},"session_id":"S"}"#),
            Duration::from_secs(5),
        )
        .unwrap();
    assert_eq!(texto(&r), r#"{"output":"","exitCode":0}"#);
    // Tras apagar el demonio, el cliente ve una conexión caída o sin demonio, no un cuelgue.
    a.apagar();
    let e = cl
        .llamar("admin.ping", objeto([]), Duration::from_secs(3))
        .unwrap_err();
    assert!(
        [
            "conexion_caida",
            "sin_conexion",
            "sin_daemon",
            "shutting_down"
        ]
        .contains(&e.codigo()),
        "{e}"
    );
}
