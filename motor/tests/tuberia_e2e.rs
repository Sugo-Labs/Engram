#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Pruebas de extremo a extremo del cliente de la tuberia.
//!
//! Dos montajes:
//! - el demonio REAL de Rust (`motor::demonio::servir_proceso`, lo mismo que `engram demonio`),
//!   arrancado por el propio cliente Rust como PROCESO aparte, sobre una base TEMPORAL propia (ruta
//!   explicita y ademas `MCP_MEMORY_DB` en su entorno, que el cliente le pasa) y con colmena, REST y
//!   precarga apagados. Jamas se toca la base real del dueno ni su demonio: el extremo se deriva de
//!   la ruta de ESTA base;
//! - un demonio FALSO en el mismo proceso de la prueba ([`Falso`], sobre el esqueleto común
//!   `comun::falso`, con el transporte y el saludo reales del motor) para lo que el real no permite provocar de forma determinista: silencio total
//!   (tiempo agotado), muerte con una peticion en vuelo, empujes sin `id` y respuestas desordenadas.
//!
//! Sin Node desde el 2026-12-10 (D-369: en la 5.0 Node sale del repositorio). Los dos montajes eran
//! DECORADO, no oraculo (nada se comparaba con Node): el demonio real era `node bin/engramd.js` y pasa
//! a ser el de Rust, lanzado por el cliente como este mismo binario de pruebas filtrado a
//! [`proceso_hijo_demonio_de_rust`]; el falso era un guion de Node con el `handshake.js` real y pasa a
//! ser [`Falso`], con la misma conducta.
//!
//! Cada prueba apaga lo que arranca (`Escenario` y `Falso` lo garantizan tambien al fallar) y las
//! pruebas se SERIALIZAN: varios demonios arrancando a la vez comerian el presupuesto de arranque de
//! 3 s del contrato.

mod comun;

use comun::cruda::{Cruda, Lectura};
use comun::entorno::ENDPOINT_SIN_RED;
use comun::proceso::matar_pid;
use comun::{dir_temporal, raiz_repo, Azar, Limpieza};
use engram_motor::demonio::cerrojo_base::{CerrojoDeBase, MOTIVO_BASE_OCUPADA};
use engram_motor::demonio::registro::Registro;
use engram_motor::json::{objeto, Objeto, Valor};
use engram_motor::tuberia::extremo::resolver_instancia;
use engram_motor::tuberia::transporte::Escucha;
use engram_motor::tuberia::usuario::nombre_usuario;
use engram_motor::tuberia::{Aviso, Cliente, ContextoRutas, Opciones, TipoCliente};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Serializa las pruebas (ver cabecera).
static EXCLUSION: Mutex<()> = Mutex::new(());

/// Nombre de la prueba que hace de demonio en el proceso hijo, y filtro con que el cliente lanza este
/// binario.
const HIJO: &str = "proceso_hijo_demonio_de_rust";

/// Variable que convierte [`proceso_hijo_demonio_de_rust`] en un demonio: solo la lleva el hijo.
const VARIABLE_HIJO: &str = "ENGRAM_PRUEBA_TUBERIA_E2E_DEMONIO";

/// No es una prueba: es el demonio de Rust que el cliente lanza como proceso aparte (ver
/// [`Escenario::opciones`]). Sin [`VARIABLE_HIJO`] no hace nada; con ella sirve la base de
/// `MCP_MEMORY_DB` hasta que se le pide el cierre y termina el proceso con su codigo.
#[test]
fn proceso_hijo_demonio_de_rust() {
    if std::env::var_os(VARIABLE_HIJO).is_none() {
        return;
    }
    std::process::exit(engram_motor::demonio::servir_proceso());
}

fn t(s: &str) -> Valor {
    Valor::Texto(s.to_string())
}

fn obj(pares: Vec<(&str, Valor)>) -> Valor {
    Valor::Objeto(Objeto::desde_pares(
        pares.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
    ))
}

/// Base temporal propia y, si se arranca, su demonio real. Al soltarse apaga el
/// demonio (con parada dura por PID si no responde) y borra la carpeta.
struct Escenario {
    dir: PathBuf,
    db: PathBuf,
    pid: Option<u32>,
}

impl Escenario {
    fn nuevo(nombre: &str) -> Self {
        let dir = dir_temporal(nombre);
        let db = dir.join("memorias.db");
        Self { dir, db, pid: None }
    }

    fn opciones(&self, arrancar: bool) -> Opciones {
        let mut o = Opciones::nuevas(&self.db, TipoCliente::Cli);
        o.arrancar_demonio = arrancar;
        o.raiz = Some(raiz_repo());
        // El demonio que lanza el cliente es este mismo binario filtrado a la prueba HIJO, que con
        // VARIABLE_HIJO sirve como `engram demonio`: el ejecutable `engram` no existe en las pruebas
        // del motor, así que se fuerza la orden (`demonio_forzado`).
        o.demonio_forzado = Some((
            std::env::current_exe().unwrap().into_os_string(),
            vec![HIJO.into()],
        ));
        o.entorno_demonio = [
            ("ENGRAM_HIVE", "0"),
            ("ENGRAM_HTTP", "0"),
            ("ENGRAM_WARMUP", "0"),
            ("ENGRAM_DEBUG_CONNECTION", "0"),
            // Sin red: el demonio de pruebas no puede bajar modelos (D-570).
            ("HF_ENDPOINT", ENDPOINT_SIN_RED),
            (VARIABLE_HIJO, "1"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        o
    }

    fn token(&self) -> PathBuf {
        self.dir.join("daemon.token")
    }

    /// Conecta arrancando el demonio si hace falta y anota su PID para la parada dura.
    fn conectar(&mut self) -> Cliente {
        let c = Cliente::conectar(self.opciones(true)).expect("conectar arrancando el demonio");
        let estado = c
            .llamar("admin.status", obj(vec![]), Duration::from_secs(10))
            .expect("admin.status");
        self.pid = estado
            .campo("pid")
            .and_then(Valor::como_numero)
            .map(|n| n as u32);
        c
    }

    /// Apaga el demonio de ESTA base: `admin.shutdown` y, si no cierra, parada dura.
    fn apagar(&mut self) {
        if let Ok(c) = Cliente::conectar(self.opciones(false)) {
            let _ = c.llamar("admin.shutdown", obj(vec![]), Duration::from_secs(5));
            c.cerrar();
        }
        let limite = Instant::now() + Duration::from_secs(10);
        while self.token().exists() && Instant::now() < limite {
            std::thread::sleep(Duration::from_millis(100));
        }
        if let Some(pid) = self.pid.take() {
            // Parada dura solo del proceso que arrancamos nosotros (PID anotado de ESTA base).
            matar_pid(pid);
        }
    }
}

impl Drop for Escenario {
    fn drop(&mut self) {
        self.apagar();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Quien lanza un demonio que se niega porque otro tiene la base recibe ese motivo, no un «no
/// respondió» que invita a reintentar.
#[test]
fn con_la_base_en_manos_de_otro_el_cliente_dice_por_que() {
    let _x = EXCLUSION.lock().unwrap_or_else(|e| e.into_inner());
    let e = Escenario::nuevo("e2e-ocupada");
    let registro = Registro::nuevo(e.dir.join("otro.log"), false);
    let otro = CerrojoDeBase::tomar(&e.db, &registro).unwrap();
    assert!(otro.is_some());
    let fallo = Cliente::conectar(e.opciones(true)).err().unwrap();
    assert_eq!(fallo.codigo(), "base_ocupada", "{fallo}");
    assert_eq!(fallo.mensaje(), MOTIVO_BASE_OCUPADA);
    assert!(!e.token().exists());
}

#[test]
fn arranque_automatico_saludo_y_llamadas_reales() {
    let _x = EXCLUSION.lock().unwrap_or_else(|e| e.into_inner());
    let mut e = Escenario::nuevo("e2e-real");
    // Sin demonio y sin permiso de arrancarlo: error tipado, sin esperar.
    let inicio = Instant::now();
    let sin = Cliente::conectar(e.opciones(false));
    assert_eq!(sin.err().unwrap().codigo(), "sin_daemon");
    assert!(inicio.elapsed() < Duration::from_secs(2));

    // Con permiso: lo lanza Rust, saluda y responde.
    let c = e.conectar();
    assert!(c.conectado());
    assert_eq!(c.proto(), Some(1));
    assert!(c.version().is_some_and(|v| !v.is_empty()));

    let tools = c.llamar_por_defecto("admin.tools", obj(vec![])).unwrap();
    let lista = tools.campo("tools").unwrap().como_lista().unwrap();
    // 17 desde la 5.1.0 (se retiraron `edit_preference` y `delete_preference`).
    assert!(lista.len() >= 17, "tools: {}", lista.len());
    let nombres: Vec<&str> = lista
        .iter()
        .filter_map(|x| x.campo("name").and_then(Valor::como_texto))
        .collect();
    assert!(nombres.contains(&"recall") && nombres.contains(&"get_adn"));

    let pong = c.llamar_por_defecto("admin.ping", obj(vec![])).unwrap();
    assert_eq!(
        pong.campo("pong").and_then(Valor::como_booleano),
        Some(true)
    );

    // Una tool real (no embebe): primera tool.call de la vida del cliente (tiempo largo).
    let adn = c
        .llamar_por_defecto(
            "tool.call",
            obj(vec![
                ("name", t("get_adn")),
                ("args", obj(vec![("kind", t("reflex"))])),
                ("session_id", t("rust-e2e")),
                ("client_scope", Valor::Nulo),
            ]),
        )
        .unwrap();
    let texto = adn
        .campo("content")
        .and_then(Valor::como_lista)
        .and_then(|l| l.first())
        .and_then(|x| x.campo("text"))
        .and_then(Valor::como_texto)
        .unwrap_or("");
    assert!(!texto.is_empty(), "get_adn sin contenido: {adn:?}");

    // La base es la temporal: lo confirma el propio demonio.
    let st = c.llamar_por_defecto("admin.status", obj(vec![])).unwrap();
    assert!(st
        .campo("db_path")
        .and_then(Valor::como_texto)
        .is_some_and(|p| p.contains("memorias.db")));

    // Errores remotos tipados.
    let err = c
        .llamar_por_defecto(
            "tool.call",
            obj(vec![
                ("name", t("no_existe")),
                ("args", obj(vec![])),
                ("session_id", t("s")),
            ]),
        )
        .unwrap_err();
    assert_eq!(err.codigo(), "unknown_tool");
    let err = c
        .llamar_por_defecto(
            "tool.call",
            obj(vec![("name", t("stats")), ("args", obj(vec![]))]),
        )
        .unwrap_err();
    assert_eq!(err.codigo(), "bad_request");
    let err = c
        .llamar_por_defecto(
            "hook.event",
            obj(vec![
                ("hook", t("hook-inexistente")),
                ("payload", obj(vec![])),
            ]),
        )
        .unwrap_err();
    assert_eq!(err.codigo(), "unknown_hook");

    // El demonio esta DESLIGADO de quien lo lanzo: sobrevive al cierre del cliente.
    c.cerrar();
    assert!(!c.conectado());
    let otro = Cliente::conectar(e.opciones(false)).expect("el demonio sigue vivo");
    assert!(otro.conectado());
    otro.cerrar();

    // Cierre limpio por el contrato: borra el token.
    let c2 = Cliente::conectar(e.opciones(false)).unwrap();
    let sd = c2
        .llamar("admin.shutdown", obj(vec![]), Duration::from_secs(5))
        .unwrap();
    assert_eq!(sd.campo("ok").and_then(Valor::como_booleano), Some(true));
    c2.cerrar();
    let limite = Instant::now() + Duration::from_secs(10);
    while e.token().exists() && Instant::now() < limite {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(
        !e.token().exists(),
        "el demonio debia borrar su token al cerrar"
    );
    e.pid = None;
}

#[test]
fn token_equivocado_da_unauthorized_y_no_envia_nada() {
    let _x = EXCLUSION.lock().unwrap_or_else(|e| e.into_inner());
    let mut e = Escenario::nuevo("e2e-token");
    let c = e.conectar();
    c.cerrar();
    let original = std::fs::read_to_string(e.token()).unwrap();
    std::fs::write(e.token(), "0".repeat(64)).unwrap();

    // Sin arranque y con arranque: ambos dan unauthorized (arrancar otro demonio no lo arregla).
    let inicio = Instant::now();
    let r = Cliente::conectar(e.opciones(false));
    assert_eq!(r.err().unwrap().codigo(), "unauthorized");
    let r = Cliente::conectar(e.opciones(true));
    assert_eq!(r.err().unwrap().codigo(), "unauthorized");
    assert!(
        inicio.elapsed() < Duration::from_secs(3),
        "no debia gastar el presupuesto de arranque"
    );

    std::fs::write(e.token(), original).unwrap();
    let bien = Cliente::conectar(e.opciones(false)).expect("con el token bueno vuelve a conectar");
    bien.cerrar();
}

#[test]
fn ocho_hilos_cincuenta_llamadas_sin_cuelgues_ni_cruces() {
    let _x = EXCLUSION.lock().unwrap_or_else(|e| e.into_inner());
    let mut e = Escenario::nuevo("e2e-hilos");
    let c = Arc::new(e.conectar());
    let inicio = Instant::now();
    let manos: Vec<_> = (0..8)
        .map(|h| {
            let c = Arc::clone(&c);
            std::thread::spawn(move || {
                for n in 0..50 {
                    let marca = format!("hilo{h}-n{n}");
                    // Tres formas distintas de llamada, todas con eco de la marca en el
                    // mensaje de error del demonio: una respuesta cruzada se delata sola.
                    match n % 3 {
                        0 => {
                            let err = c
                                .llamar(
                                    "tool.call",
                                    obj(vec![
                                        ("name", t(&marca)),
                                        ("args", obj(vec![])),
                                        ("session_id", t("hilos")),
                                    ]),
                                    Duration::from_secs(20),
                                )
                                .unwrap_err();
                            assert_eq!(err.codigo(), "unknown_tool");
                            assert!(err.mensaje().ends_with(&marca), "cruce: {err} vs {marca}");
                        }
                        1 => {
                            let err = c
                                .llamar(
                                    "hook.event",
                                    obj(vec![("hook", t(&marca)), ("payload", obj(vec![]))]),
                                    Duration::from_secs(20),
                                )
                                .unwrap_err();
                            assert_eq!(err.codigo(), "unknown_hook");
                            assert!(err.mensaje().ends_with(&marca), "cruce: {err} vs {marca}");
                        }
                        _ => {
                            let r = c
                                .llamar("admin.ping", obj(vec![]), Duration::from_secs(20))
                                .unwrap();
                            assert_eq!(r.campo("pong").and_then(Valor::como_booleano), Some(true));
                        }
                    }
                }
            })
        })
        .collect();
    for m in manos {
        m.join()
            .expect("un hilo fallo (cuelgue o respuesta cruzada)");
    }
    assert!(
        inicio.elapsed() < Duration::from_secs(60),
        "400 llamadas tardaron {:?}",
        inicio.elapsed()
    );
    c.cerrar();

    // Muchas conexiones a la vez (ejercita tambien las instancias ocupadas de la tuberia).
    let nuevas = e.opciones(false);
    let conexiones: Vec<_> = (0..16)
        .map(|_| {
            let o = nuevas.clone();
            std::thread::spawn(move || {
                let c = Cliente::conectar(o).expect("conexion simultanea");
                let r = c
                    .llamar("admin.ping", obj(vec![]), Duration::from_secs(10))
                    .unwrap();
                c.cerrar();
                r.campo("pong").and_then(Valor::como_booleano)
            })
        })
        .collect();
    for h in conexiones {
        assert_eq!(h.join().unwrap(), Some(true));
    }
}

#[test]
fn demonio_muerto_a_media_sesion_se_relanza_en_la_llamada_siguiente() {
    let _x = EXCLUSION.lock().unwrap_or_else(|e| e.into_inner());
    let mut e = Escenario::nuevo("e2e-caida");
    let c = e.conectar();
    let pid = e.pid.unwrap();
    let avisos = c.tomar_avisos().unwrap();

    // Muerte brusca (sin cierre limpio): el token queda rancio en disco, como tras un crash.
    matar_pid(pid);
    match avisos.recv_timeout(Duration::from_secs(5)) {
        Ok(Aviso::Caida) => {}
        otro => panic!("se esperaba el aviso de caida y llego {otro:?}"),
    }
    assert!(!c.conectado());

    // La llamada siguiente reconecta: sin_conexion -> reintento -> arranque automatico.
    let r = c
        .llamar("admin.ping", obj(vec![]), Duration::from_secs(20))
        .expect("el reintento debia relanzar el demonio");
    assert_eq!(r.campo("pong").and_then(Valor::como_booleano), Some(true));
    assert!(c.conectado());
    // Nuevo proceso, nuevo PID: se anota para la parada dura.
    let st = c
        .llamar("admin.status", obj(vec![]), Duration::from_secs(10))
        .unwrap();
    let nuevo = st
        .campo("pid")
        .and_then(Valor::como_numero)
        .map(|n| n as u32)
        .unwrap();
    assert_ne!(nuevo, pid, "debia ser un demonio nuevo");
    e.pid = Some(nuevo);
    c.cerrar();
}

/// Conducta del demonio falso tras un saludo correcto.
#[derive(Clone, Copy, Debug)]
enum Modo {
    /// No contesta nunca.
    Mudo,
    /// A la primera peticion muere (150 ms despues): deja de escuchar y corta la conexion, como un
    /// proceso que termina con la peticion en vuelo.
    Muere,
    /// Empuja un mensaje sin `id` y corta la conexion 300 ms despues.
    Empuja,
    /// Responde a cada peticion con sus `params` tras un retardo al azar de 0 a 29 ms: las
    /// respuestas llegan DESORDENADAS.
    Eco,
}

/// Demonio falso en el mismo proceso (el esqueleto común [`comun::falso::Falso`], con el transporte y
/// el saludo REALES del motor) sobre una base temporal propia y con la conducta de `modo`. Al
/// soltarse deja de escuchar y borra su carpeta (en ese orden: los campos se sueltan en el orden en
/// que se declaran).
struct Falso {
    _demonio: comun::falso::Falso,
    db: PathBuf,
    _dir: Limpieza,
}

impl Falso {
    fn lanzar(modo: Modo) -> Self {
        let dir = dir_temporal(&format!("falso-{modo:?}"));
        let db = dir.join("falsa.db");
        let config = Opciones::nuevas(&db, TipoCliente::Hook).config;
        let instancia = resolver_instancia(
            &ContextoRutas::del_proceso(),
            &nombre_usuario().unwrap(),
            &db.to_string_lossy(),
            &config,
        )
        .unwrap();
        let demonio = comun::falso::Falso::lanzar(&instancia, move |c, n, escucha| {
            atender(c, modo, escucha, n)
        });
        Self {
            _demonio: demonio,
            db,
            _dir: Limpieza(dir),
        }
    }

    fn opciones(&self) -> Opciones {
        let mut o = Opciones::nuevas(&self.db, TipoCliente::Hook);
        o.arrancar_demonio = false;
        o
    }
}

/// Una conexion del demonio falso ya saludada: la conducta de `modo`. Termina cuando el cliente
/// cierra.
fn atender(mut c: Cruda, modo: Modo, escucha: &Escucha, n: usize) {
    if let Modo::Empuja = modo {
        c.enviar(&obj(vec![
            ("method", t("oido.toque")),
            (
                "params",
                obj(vec![
                    ("texto", t("hola")),
                    ("pendingId", Valor::Numero(7.0)),
                ]),
            ),
        ]));
        std::thread::sleep(Duration::from_millis(300));
        c.conexion.cerrar();
        return;
    }
    let mut azar = Azar::new(n as u64);
    loop {
        let m = match c.leer(Duration::from_secs(60)) {
            Lectura::Mensaje(m) => m,
            Lectura::Silencio => continue,
            Lectura::Cierre => return,
        };
        match modo {
            Modo::Mudo | Modo::Empuja => {}
            Modo::Muere => {
                std::thread::sleep(Duration::from_millis(150));
                escucha.detener();
                escucha.retirar_socket();
                c.conexion.cerrar();
                return;
            }
            Modo::Eco => {
                let respuesta = obj(vec![
                    ("id", m.campo("id").cloned().unwrap_or(Valor::Nulo)),
                    (
                        "result",
                        obj(vec![(
                            "eco",
                            m.campo("params").cloned().unwrap_or_else(|| objeto([])),
                        )]),
                    ),
                ]);
                let retardo = Duration::from_millis(azar.hasta(30) as u64);
                let conexion = Arc::clone(&c.conexion);
                std::thread::spawn(move || {
                    std::thread::sleep(retardo);
                    Cruda::enviar_por(&conexion, &respuesta);
                });
            }
        }
    }
}

#[test]
fn tiempo_agotado_da_timeout_y_la_conexion_sigue_usable() {
    let _x = EXCLUSION.lock().unwrap_or_else(|e| e.into_inner());
    let f = Falso::lanzar(Modo::Mudo);
    let c = Cliente::conectar(f.opciones()).unwrap();
    assert_eq!(c.version().as_deref(), Some("0.0.0-falso"));
    let inicio = Instant::now();
    let err = c
        .llamar("admin.ping", obj(vec![]), Duration::from_millis(400))
        .unwrap_err();
    assert_eq!(err.codigo(), "timeout");
    assert!(inicio.elapsed() >= Duration::from_millis(400));
    assert!(inicio.elapsed() < Duration::from_secs(3));
    // Un timeout NO es reintentable (la llamada pudo ejecutarse) y no tumba la conexion.
    assert!(!err.reintentable());
    assert!(c.conectado());
    c.cerrar();
}

#[test]
fn caida_con_la_peticion_en_vuelo_da_conexion_caida_sin_reintentar() {
    let _x = EXCLUSION.lock().unwrap_or_else(|e| e.into_inner());
    let f = Falso::lanzar(Modo::Muere);
    let c = Cliente::conectar(f.opciones()).unwrap();
    let err = c
        .llamar(
            "tool.call",
            obj(vec![("name", t("remember"))]),
            Duration::from_secs(10),
        )
        .unwrap_err();
    assert_eq!(err.codigo(), "conexion_caida");
    assert!(
        !err.reintentable(),
        "una mutacion en vuelo no puede repetirse a ciegas"
    );
    // La siguiente llamada ya no tiene demonio: sin_conexion -> reintento sin arranque -> error original.
    let err = c
        .llamar("admin.ping", obj(vec![]), Duration::from_secs(2))
        .unwrap_err();
    assert_eq!(err.codigo(), "sin_conexion");
    c.cerrar();
}

#[test]
fn empujes_sin_id_y_aviso_de_caida() {
    let _x = EXCLUSION.lock().unwrap_or_else(|e| e.into_inner());
    let f = Falso::lanzar(Modo::Empuja);
    let c = Cliente::conectar(f.opciones()).unwrap();
    let avisos = c.tomar_avisos().unwrap();
    assert!(c.tomar_avisos().is_none(), "el canal solo se toma una vez");
    match avisos.recv_timeout(Duration::from_secs(5)).unwrap() {
        Aviso::Empuje { metodo, params } => {
            assert_eq!(metodo, "oido.toque");
            assert_eq!(
                params.campo("texto").and_then(Valor::como_texto),
                Some("hola")
            );
            assert_eq!(
                params.campo("pendingId").and_then(Valor::como_numero),
                Some(7.0)
            );
        }
        otro => panic!("se esperaba el empuje y llego {otro:?}"),
    }
    assert_eq!(
        avisos.recv_timeout(Duration::from_secs(5)).unwrap(),
        Aviso::Caida
    );
    c.cerrar();
    // Un cierre voluntario no genera aviso de caida.
    assert!(avisos.try_recv().is_err());
}

#[test]
fn respuestas_desordenadas_se_correlan_por_id_con_muchos_hilos() {
    let _x = EXCLUSION.lock().unwrap_or_else(|e| e.into_inner());
    let f = Falso::lanzar(Modo::Eco);
    let c = Arc::new(Cliente::conectar(f.opciones()).unwrap());
    let manos: Vec<_> = (0..8)
        .map(|h| {
            let c = Arc::clone(&c);
            std::thread::spawn(move || {
                for n in 0..50 {
                    let marca = format!("h{h}-n{n}");
                    let r = c
                        .llamar(
                            "eco",
                            obj(vec![("marca", t(&marca))]),
                            Duration::from_secs(10),
                        )
                        .unwrap();
                    let eco = r
                        .campo("eco")
                        .and_then(|e| e.campo("marca"))
                        .and_then(Valor::como_texto)
                        .unwrap();
                    assert_eq!(eco, marca, "respuesta cruzada");
                }
            })
        })
        .collect();
    for m in manos {
        m.join().expect("un hilo fallo");
    }
    c.cerrar();
}

#[test]
fn cerrar_con_llamadas_en_vuelo_las_rechaza_con_sin_conexion() {
    let _x = EXCLUSION.lock().unwrap_or_else(|e| e.into_inner());
    let f = Falso::lanzar(Modo::Mudo);
    let c = Arc::new(Cliente::conectar(f.opciones()).unwrap());
    let c2 = Arc::clone(&c);
    let espera =
        std::thread::spawn(move || c2.llamar("admin.ping", obj(vec![]), Duration::from_secs(30)));
    std::thread::sleep(Duration::from_millis(300));
    let inicio = Instant::now();
    c.cerrar();
    let err = espera.join().unwrap().unwrap_err();
    assert_eq!(err.codigo(), "sin_conexion");
    assert!(
        inicio.elapsed() < Duration::from_secs(3),
        "cerrar debia despertar al lector y a quien esperaba"
    );
    // Tras cerrar, ya no se reconecta.
    assert_eq!(
        c.llamar("admin.ping", obj(vec![]), Duration::from_secs(1))
            .unwrap_err()
            .codigo(),
        "sin_conexion"
    );
}

#[test]
fn mensajes_grandes_viajan_enteros_en_los_dos_sentidos() {
    let _x = EXCLUSION.lock().unwrap_or_else(|e| e.into_inner());
    let f = Falso::lanzar(Modo::Eco);
    let c = Cliente::conectar(f.opciones()).unwrap();
    // 6 MiB con caracteres multibyte: mucho mas que el bufer de la tuberia y que el de
    // lectura, asi que la escritura queda pendiente y la lectura llega en muchos trozos.
    let grande: String = "ñ€😀abc".repeat(6 * 1024 * 1024 / 12);
    let r = c
        .llamar(
            "eco",
            obj(vec![("grande", t(&grande))]),
            Duration::from_secs(30),
        )
        .unwrap();
    let vuelta = r
        .campo("eco")
        .and_then(|e| e.campo("grande"))
        .and_then(Valor::como_texto)
        .unwrap();
    assert_eq!(vuelta.len(), grande.len());
    assert!(vuelta == grande, "el contenido cambio por el camino");
    c.cerrar();
}
