#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Interoperabilidad del demonio de Rust (`engram demonio`, el ejecutable REAL) con todos sus
//! clientes: el cliente de la tubería (`motor::tuberia::Cliente`), los hooks de Rust (`engram hook
//! ...`) y el servidor MCP de Rust (`engram mcp`). El cliente de Node (`src/daemon/cliente.js`) salió
//! con D-369 y su prueba la hace ahora el cliente de la tubería, con las mismas comprobaciones.
//!
//! Cada prueba levanta su propio demonio sobre una base y una carpeta temporales (ver
//! `demonio_proceso`): el demonio en marcha del dueño no se toca. Las pruebas se SERIALIZAN: arrancan
//! procesos que abren su propia tubería.

mod demonio_proceso;

use demonio_proceso::comun;
use demonio_proceso::comun::cruda::{json, texto};
use demonio_proceso::comun::serie;
use demonio_proceso::{entorno_aislado, Proceso};
use engram_motor::config::Config;
use engram_motor::json::{leer, objeto, Valor};
use engram_motor::tuberia::{Cliente, Opciones, TipoCliente};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

#[test]
fn el_proceso_sirve_responde_y_sale_con_cero_tras_admin_shutdown() {
    let _x = serie();
    let mut p = Proceso::arrancar("di-proceso");
    let mut c = p.sesion();
    let estado = c.llamar(1.0, "admin.status", json("{}"));
    let s = estado.campo("result").unwrap();
    assert_eq!(
        s.campo("pid").and_then(Valor::como_numero),
        Some(f64::from(p.pid()))
    );
    assert_eq!(
        s.campo("version").and_then(Valor::como_texto),
        Some(env!("CARGO_PKG_VERSION"))
    );
    assert!(
        texto(&c.llamar(2.0, "admin.shutdown", json(r#"{"reason":"prueba"}"#)))
            .contains(r#""result":{"ok":true}"#)
    );
    let salida = p
        .esperar_salida(Duration::from_secs(15))
        .expect("el demonio debía salir");
    assert_eq!(salida.code(), Some(0));
    assert!(!p.ruta_testigo().exists(), "el testigo se borra al apagar");
    let log = p.log();
    assert!(log.contains("arrancando (pid"), "{log}");
    assert!(log.contains("[engramd] listo · endpoint"), "{log}");
    assert!(
        log.contains("cierre limpio (admin.shutdown:prueba)"),
        "{log}"
    );
    assert!(c.cierra(Duration::from_secs(5)));
}

#[test]
fn un_segundo_proceso_sale_con_cero_y_el_primero_sigue_con_su_testigo() {
    let _x = serie();
    let mut p = Proceso::arrancar("di-segundo");
    let testigo = p.testigo();
    let mut segundo = demonio_proceso::orden(&p.dir, &p.bd, &[]).spawn().unwrap();
    // `esperar_o_matar`: si no sale, un `assert!` suelto dejaba este segundo demonio huérfano
    // reteniendo el cajón y sin poder apagar limpio al primero.
    let estado = comun::proceso::esperar_o_matar(
        &mut segundo,
        Duration::from_secs(15),
        "el segundo demonio",
    );
    assert_eq!(estado.code(), Some(0));
    assert_eq!(p.testigo(), testigo);
    assert!(p
        .sesion()
        .llamar(1.0, "admin.ping", json("{}"))
        .campo("result")
        .is_some());
    assert!(p
        .log()
        .contains("ya hay un daemon corriendo en este endpoint — saliendo (código 0)"));
    p.apagar();
}

#[test]
fn el_ejecutable_no_admite_argumentos() {
    let mut orden = Command::new(env!("CARGO_BIN_EXE_engram"));
    orden.args(["demonio", "start"]).env_clear();
    let salida = comun::proceso::ejecutar_con_plazo(&mut orden, None, comun::proceso::PLAZO_ORDEN);
    assert_eq!(salida.status.code(), Some(2));
    assert!(salida.stdout.is_empty(), "stdout no se usa nunca");
}

/// Ejecuta `engram hook <nombre>` con la entrada dada contra el demonio de `p`. Devuelve
/// (código, stdout, stderr).
fn hook(p: &Proceso, nombre: &str, entrada: &str) -> (Option<i32>, String, String) {
    let bd = p.bd.clone();
    let mut orden = Command::new(env!("CARGO_BIN_EXE_engram"));
    orden
        .args(["hook", nombre])
        .env_clear()
        .envs(entorno_aislado(&p.dir, &bd, &[]));
    let s = comun::proceso::ejecutar_con_plazo(
        &mut orden,
        Some(entrada.as_bytes()),
        comun::proceso::PLAZO_ORDEN,
    );
    (
        s.status.code(),
        String::from_utf8_lossy(&s.stdout).into_owned(),
        String::from_utf8_lossy(&s.stderr).into_owned(),
    )
}

#[test]
fn los_hooks_de_rust_hablan_con_el_demonio_de_rust() {
    let _x = serie();
    let mut p = Proceso::arrancar("di-hooks");
    // Ramas que el esqueleto contesta de verdad: el hook recibe `{output:"", exitCode:0}`, no avisa
    // de nada y sale con 0.
    let (cod, out, err) = hook(&p, "user-prompt", r#"{"prompt":"hi","session_id":"h1"}"#);
    assert_eq!(cod, Some(0));
    assert_eq!(out.trim(), "");
    assert!(
        !err.contains("no disponible"),
        "no debe avisar de que el demonio falta: {err}"
    );
    // Una rama que usa la base: el demonio compone el bloque del turno (línea de hora primero) y el
    // hook lo imprime tal cual.
    let (cod, out, err) = hook(
        &p,
        "user-prompt",
        r#"{"prompt":"un prompt de verdad","session_id":"h1"}"#,
    );
    assert_eq!(cod, Some(0), "stderr: {err}");
    assert!(out.starts_with("🕐 Fecha y hora actual"), "{out}");
    // El hook habló de verdad con el demonio: la sesión consta.
    let estado = p.sesion().llamar(1.0, "admin.status", json("{}"));
    assert!(
        estado
            .campo("result")
            .unwrap()
            .campo("sessions")
            .and_then(Valor::como_numero)
            .unwrap()
            >= 1.0
    );
    p.apagar();
}

/// Sesión JSON-RPC con `engram mcp`: envía líneas y lee respuestas por un canal.
struct Mcp {
    hijo: std::process::Child,
    stdin: std::process::ChildStdin,
    lineas: Receiver<String>,
}

impl Mcp {
    fn nuevo(p: &Proceso) -> Self {
        let mut hijo = Command::new(env!("CARGO_BIN_EXE_engram"))
            .arg("mcp")
            .env_clear()
            .envs(entorno_aislado(&p.dir, &p.bd, &[]))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdin = hijo.stdin.take().unwrap();
        let salida = hijo.stdout.take().unwrap();
        let (tx, lineas) = channel();
        std::thread::spawn(move || {
            for l in BufReader::new(salida).lines().map_while(Result::ok) {
                if tx.send(l).is_err() {
                    break;
                }
            }
        });
        Self {
            hijo,
            stdin,
            lineas,
        }
    }

    fn pedir(&mut self, peticion: &str) -> Valor {
        writeln!(self.stdin, "{peticion}").unwrap();
        let l = self
            .lineas
            .recv_timeout(Duration::from_secs(20))
            .expect("respuesta del servidor MCP");
        leer(&l).unwrap()
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.hijo.kill();
        let _ = self.hijo.wait();
    }
}

#[test]
fn engram_mcp_lista_las_herramientas_del_demonio_de_rust_y_sirve_get_adn() {
    let _x = serie();
    let mut p = Proceso::arrancar("di-mcp");
    let mut mcp = Mcp::nuevo(&p);
    let init = mcp.pedir(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"prueba","version":"1"}}}"#);
    assert!(init.campo("result").is_some(), "{}", texto(&init));
    writeln!(
        mcp.stdin,
        r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#
    )
    .unwrap();
    // `tools/list` es `admin.tools` del demonio: las 17 herramientas (desde la 5.1.0).
    let lista = mcp.pedir(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#);
    let tools = lista
        .campo("result")
        .unwrap()
        .campo("tools")
        .and_then(Valor::como_lista)
        .unwrap();
    assert_eq!(tools.len(), 17, "{}", texto(&lista));
    // `get_adn` es una herramienta que el esqueleto sirve de verdad.
    let adn = mcp.pedir(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_adn","arguments":{"kind":"reflex"}}}"#);
    let t = adn
        .campo("result")
        .unwrap()
        .campo("content")
        .and_then(Valor::como_lista)
        .unwrap()[0]
        .campo("text")
        .and_then(Valor::como_texto)
        .unwrap();
    assert!(t.starts_with("**🧬 ADN DE SUGO ENGRAM v"), "{t}");
    // Una herramienta que necesita la base (`health`, la última portada): su informe llega entero
    // por la tubería MCP→demonio, sin `isError`. Antes era el ejemplo de `not_implemented`, que
    // por `tools/call` ya no es alcanzable (las 17 anunciadas se despachan).
    let salud = mcp.pedir(r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"health","arguments":{}}}"#);
    let r = salud.campo("result").unwrap();
    assert!(r.campo("isError").is_none(), "{}", texto(&salud));
    let informe = leer(
        r.campo("content").and_then(Valor::como_lista).unwrap()[0]
            .campo("text")
            .and_then(Valor::como_texto)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        informe.campo("checks").and_then(Valor::como_lista).unwrap()[0]
            .campo("id")
            .and_then(Valor::como_texto),
        Some("servidor")
    );
    drop(mcp);
    p.apagar();
}

/// Un cliente de la tubería conecta con el proceso demonio por el extremo que deriva de la misma ruta
/// de base (y de su `TMPDIR` y `XDG_RUNTIME_DIR`), saluda y recibe lo que pide: versión, estado,
/// herramientas, una herramienta que no abre la base, la foto del panel y un error tipado. Lo hacía
/// el cliente de Node, que además comprobaba que la ACL de la tubería no cerraba la puerta a otro
/// proceso del usuario; eso sigue cubierto aquí, porque el cliente vive en el proceso de la prueba y
/// el demonio en otro.
#[test]
fn el_cliente_de_la_tuberia_conecta_con_el_demonio_de_rust() {
    let _x = serie();
    let mut p = Proceso::arrancar("di-cliente");
    let mut o = Opciones::nuevas(&p.bd, TipoCliente::Cli);
    o.arrancar_demonio = false;
    // El extremo sale del entorno con que se lanzó el demonio (`entorno_aislado`), no del de esta
    // prueba: en Unix el socket vive en su `XDG_RUNTIME_DIR`.
    o.config = Config::desde_pares([
        (
            "XDG_RUNTIME_DIR",
            p.dir.join("xdg").to_string_lossy().into_owned(),
        ),
        ("TMPDIR", p.dir.join("tmp").to_string_lossy().into_owned()),
    ]);
    let c = Cliente::conectar(o).expect("conectar con el demonio");
    let llamar = |metodo: &str, params: Valor| {
        c.llamar(metodo, params, Duration::from_secs(20))
            .unwrap_or_else(|e| panic!("{metodo}: {e}"))
    };
    assert_eq!(
        llamar("admin.ping", objeto([]))
            .campo("pong")
            .and_then(Valor::como_booleano),
        Some(true)
    );
    assert_eq!(
        llamar("admin.version", objeto([]))
            .campo("version")
            .and_then(Valor::como_texto),
        Some(env!("CARGO_PKG_VERSION"))
    );
    assert_eq!(
        llamar("admin.status", objeto([]))
            .campo("pid")
            .and_then(Valor::como_numero),
        Some(f64::from(p.pid()))
    );
    assert_eq!(
        llamar("admin.tools", objeto([]))
            .campo("tools")
            .and_then(Valor::como_lista)
            .map(<[Valor]>::len),
        Some(17)
    );
    let adn = llamar(
        "tool.call",
        json(r#"{"name":"get_adn","args":{"kind":"reference"},"session_id":"cliente"}"#),
    );
    let texto_adn = adn
        .campo("content")
        .and_then(Valor::como_lista)
        .and_then(|l| l.first())
        .and_then(|x| x.campo("text"))
        .and_then(Valor::como_texto)
        .unwrap_or_default();
    assert!(
        texto_adn.starts_with("**🧬 ADN DE SUGO ENGRAM"),
        "{texto_adn}"
    );
    // El snapshot del panel lo sirve el demonio de Rust con su base.
    let foto = llamar("admin.snapshot", objeto([]));
    assert!(
        foto.campo("topics").and_then(Valor::como_lista).is_some(),
        "{}",
        texto(&foto)
    );
    assert!(
        foto.campo("share")
            .and_then(|s| s.campo("total"))
            .and_then(Valor::como_numero)
            .is_some(),
        "{}",
        texto(&foto)
    );
    let err = c
        .llamar(
            "tool.call",
            json(r#"{"name":"nada","args":{},"session_id":"cliente"}"#),
            Duration::from_secs(20),
        )
        .unwrap_err();
    assert_eq!(err.codigo(), "unknown_tool");
    c.cerrar();
    p.apagar();
}

/// `SIGTERM` y `SIGINT` piden un apagado ordenado: código 0, testigo y socket borrados, y la razón
/// en el registro. (En Windows no existe `SIGTERM`: el apagado limpio llega por `admin.shutdown`.)
#[cfg(unix)]
#[test]
fn las_senales_de_cierre_apagan_ordenadamente() {
    let _x = serie();
    for (senal, nombre) in [("TERM", "SIGTERM"), ("INT", "SIGINT")] {
        let mut p = Proceso::arrancar(&format!("di-senal-{senal}"));
        let mut c = p.sesion();
        assert!(c
            .llamar(1.0, "admin.ping", json("{}"))
            .campo("result")
            .is_some());
        let estado = Command::new("kill")
            .args([format!("-{senal}"), p.pid().to_string()])
            .status()
            .unwrap();
        assert!(estado.success());
        let salida = p
            .esperar_salida(Duration::from_secs(15))
            .expect("el demonio debía salir");
        assert_eq!(salida.code(), Some(0), "{nombre}");
        assert!(!p.ruta_testigo().exists(), "{nombre}: testigo borrado");
        assert!(
            !std::path::Path::new(&p.extremo).exists(),
            "{nombre}: socket borrado"
        );
        assert!(
            p.log().contains(&format!("cierre limpio ({nombre})")),
            "{}",
            p.log()
        );
        assert!(c.cierra(Duration::from_secs(5)));
    }
}

/// El bloque de la medición de los turnos en la salida de `engram verificar` sobre la base de `p`:
/// `(rótulo con icono, detalle)`, o `None` si no sale.
fn medicion_en_verificar(p: &Proceso) -> Option<(String, String)> {
    let mut orden = Command::new(env!("CARGO_BIN_EXE_engram"));
    orden
        .arg("verificar")
        .env_clear()
        .envs(entorno_aislado(&p.dir, &p.bd, &[]))
        .current_dir(&p.dir);
    let s = comun::proceso::ejecutar_con_plazo(&mut orden, None, comun::proceso::PLAZO_ORDEN);
    let salida = String::from_utf8_lossy(&s.stdout).into_owned();
    assert!(salida.contains("Servidor MCP + conexión"), "{salida}");
    let mut lineas = salida.lines();
    let rotulo = lineas.find(|l| l.contains("Medición de los turnos"))?;
    Some((
        rotulo.trim().to_string(),
        lineas.next().unwrap_or_default().trim().to_string(),
    ))
}

/// La orden real contra un demonio al día, contra ninguno, contra uno anterior que no manda el dato y
/// contra uno que descartó turnos (estos dos, falsos: contestan `admin.status` con lo que se les da).
#[test]
fn verificar_dice_como_va_la_medicion_de_los_turnos() {
    let _x = serie();
    let mut p = Proceso::arrancar("di-medicion");
    assert_eq!(
        medicion_en_verificar(&p),
        Some((
            "✅ Medición de los turnos".to_string(),
            "al día".to_string()
        ))
    );
    p.apagar();
    assert_eq!(medicion_en_verificar(&p), None, "sin demonio no hay línea");
    let instancia = engram_motor::tuberia::extremo::Instancia {
        extremo: p.extremo.clone(),
        ruta_token: p.ruta_testigo(),
        anterior: None,
    };
    let con_estado = |estado: &'static str| {
        comun::falso::Falso::lanzar(&instancia, move |mut c, _, _| {
            while let comun::cruda::Lectura::Mensaje(m) = c.leer(Duration::from_secs(20)) {
                c.enviar(&objeto([
                    ("id", m.campo("id").cloned().unwrap_or(Valor::Nulo)),
                    ("result", json(estado)),
                ]));
            }
        })
    };
    let anterior = con_estado(r#"{"version":"5.1.0","proto":1,"sessions":0}"#);
    assert_eq!(medicion_en_verificar(&p), None, "un demonio anterior");
    drop(anterior);
    let _con_descartes = con_estado(r#"{"version":"5.2.0","turn_log":{"dropped":7}}"#);
    assert_eq!(
        medicion_en_verificar(&p),
        Some((
            "⚠️ Medición de los turnos".to_string(),
            "7 sin medir desde que arrancó el demonio, porque la cola estaba llena".to_string()
        ))
    );
}
