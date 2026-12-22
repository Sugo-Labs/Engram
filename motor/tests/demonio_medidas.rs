//! El turno del usuario no espera a su medida, de extremo a extremo: un demonio real sobre una base
//! temporal con un embebedor de prueba lento, atascado o que falla, turnos enviados como los envía el
//! cliente y el registro del canario como única evidencia de lo medido.
//!
//! La mecánica de la cola (orden, topes, abandono) se prueba en `demonio::medidas`; aquí, lo que se
//! ve desde fuera: cuándo contesta el turno, qué líneas quedan, qué cuenta `admin.status`, cuándo se
//! descargan los modelos y cuánto dura el cierre.
//!
//! Se serializan: miden tiempos.

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]

mod comun;

use comun::armado::{vacio, Armado};
use comun::cruda::Cruda;
use comun::herramientas::{con_variables, UnCubo};
use comun::serie;
use engram_motor::compat_js::{ahora_ms, iso_desde_ms};
use engram_motor::demonio::{ConfigDescarga, Consultas, Opciones};
use engram_motor::error::ErrorEmbeddings;
use engram_motor::herramientas::FuenteDeDocumento;
use engram_motor::json::{leer, objeto, Valor};
use engram_motor::recall::FuenteDeConsulta;
use engram_motor::salud::medicion::{del_demonio, SinMedir};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Tope de seguridad de las esperas positivas: solo evita colgar la batería.
const TOPE: Duration = Duration::from_secs(30);

/// Cuánto puede tardar en contestar un turno cuya medida está esperando.
const RESPUESTA_RAPIDA: Duration = Duration::from_millis(200);

fn espera_hasta(mut cond: impl FnMut() -> bool) -> bool {
    let limite = Instant::now() + TOPE;
    while !cond() {
        if Instant::now() >= limite {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    true
}

/// Compuerta que retiene al embebedor hasta que la prueba la abre.
#[derive(Default)]
struct Compuerta {
    abierta: Mutex<bool>,
    aviso: Condvar,
}

impl Compuerta {
    fn abrir(&self) {
        *self.abierta.lock().unwrap() = true;
        self.aviso.notify_all();
    }

    fn cruzar(&self) {
        let mut abierta = self.abierta.lock().unwrap();
        while !*abierta {
            abierta = self.aviso.wait(abierta).unwrap();
        }
    }
}

/// Embebedor de consultas que cuenta sus llamadas y hace algo (`antes`) con cada texto.
struct Embebedor<F> {
    llamadas: Arc<AtomicUsize>,
    antes: F,
}

impl<F: Fn(&str) -> Result<(), ErrorEmbeddings> + Send + Sync> FuenteDeConsulta for Embebedor<F> {
    fn vector_de_consulta(&self, texto: &str) -> Result<Vec<f32>, ErrorEmbeddings> {
        self.llamadas.fetch_add(1, Ordering::SeqCst);
        (self.antes)(texto)?;
        UnCubo.vector_de_documento(texto)
    }
}

/// Un demonio con el registro del canario en su carpeta y el embebedor dado.
struct Montaje {
    a: Armado,
    canario: PathBuf,
    llamadas: Arc<AtomicUsize>,
}

impl Montaje {
    fn nuevo(
        nombre: &str,
        antes: impl Fn(&str) -> Result<(), ErrorEmbeddings> + Send + Sync + 'static,
    ) -> Self {
        Self::con(nombre, true, |_| {}, antes)
    }

    fn con(
        nombre: &str,
        con_registro: bool,
        ajustar: impl FnOnce(&mut Opciones),
        antes: impl Fn(&str) -> Result<(), ErrorEmbeddings> + Send + Sync + 'static,
    ) -> Self {
        let mut a = Armado::nuevo(nombre);
        let canario = a.dir.join("canario.jsonl");
        let ruta = canario.to_string_lossy().into_owned();
        a.config = con_variables(
            &a.config,
            &[
                ("ENGRAM_HOOK_LOG", if con_registro { &ruta } else { "0" }),
                ("ENGRAM_DISABLE_STARTUP_NOTICES", "1"),
                ("ENGRAM_DISABLE_UPDATE_CHECK", "1"),
                ("ENGRAM_PREFS_MIRROR", "0"),
            ],
        );
        let llamadas = Arc::new(AtomicUsize::new(0));
        let embebedor = Embebedor {
            llamadas: Arc::clone(&llamadas),
            antes,
        };
        a.arrancar_con(|o| {
            o.consultas = Consultas(Arc::new(embebedor));
            ajustar(o);
        });
        // El lazo de la profundidad automática lanza el ejecutable en marcha, que aquí es esta misma
        // batería: se marca como recién hecho para que no toque.
        a.d()
            .estado()
            .base
            .con(|almacen| {
                almacen.escribir(|t| {
                    engram_motor::almacen::meta::fijar(
                        t,
                        "auto_depth_tuned_at",
                        &ahora_ms().to_string(),
                    )
                })
            })
            .unwrap();
        Self {
            a,
            canario,
            llamadas,
        }
    }

    /// Las líneas del registro del canario, en su orden.
    fn lineas(&self) -> Vec<Valor> {
        std::fs::read_to_string(&self.canario)
            .unwrap_or_default()
            .lines()
            .map(|l| leer(l).unwrap())
            .collect()
    }

    /// Las longitudes de consulta (`query_len`) del registro: identifican el turno de cada línea
    /// cuando la prueba da a cada uno un texto de longitud propia.
    fn longitudes(&self) -> Vec<usize> {
        self.lineas()
            .iter()
            .map(|l| l.campo("query_len").and_then(Valor::como_numero).unwrap() as usize)
            .collect()
    }

    /// `(pendientes, registradas, descartadas, fallidas)` tal como las publica `admin.status`.
    fn contadores(&self) -> [u64; 4] {
        let mut c = self.a.cruda_autenticada();
        let r = c.llamar(1.0, "admin.status", vacio());
        let bloque = r
            .campo("result")
            .and_then(|r| r.campo("turn_log"))
            .unwrap()
            .clone();
        ["pending", "recorded", "dropped", "failed"]
            .map(|k| bloque.campo(k).and_then(Valor::como_numero).unwrap() as u64)
    }
}

/// Envía un turno por `c` y devuelve su texto y lo que tardó en llegar la respuesta.
fn turno(c: &mut Cruda, sesion: &str, prompt: &str) -> (String, Duration) {
    let params = objeto([
        ("hook", Valor::Texto("user-prompt".to_string())),
        ("session_id", Valor::Texto(sesion.to_string())),
        ("client_id", Valor::Texto("claude-code".to_string())),
        (
            "payload",
            objeto([
                ("session_id", Valor::Texto(sesion.to_string())),
                ("prompt", Valor::Texto(prompt.to_string())),
            ]),
        ),
    ]);
    let inicio = Instant::now();
    let r = c.llamar(7.0, "hook.event", params);
    let tardo = inicio.elapsed();
    let salida = r
        .campo("result")
        .and_then(|r| r.campo("output"))
        .and_then(Valor::como_texto)
        .unwrap_or_else(|| panic!("turno sin respuesta: {r:?}"))
        .to_string();
    assert!(salida.contains("Fecha y hora actual"), "{salida}");
    (salida, tardo)
}

/// Un prompt de `n` caracteres.
fn de_largo(n: usize) -> String {
    "p".repeat(n)
}

#[test]
fn el_turno_contesta_sin_esperar_y_la_linea_llega_despues_con_su_instante() {
    let _x = serie();
    let lento = Duration::from_secs(2);
    let m = Montaje::nuevo("dmed-lento", move |_| {
        std::thread::sleep(lento);
        Ok(())
    });
    let mut c = m.a.cruda_autenticada();
    let (_, primero) = turno(&mut c, "S1", &de_largo(20));
    let antes = ahora_ms();
    let (_, segundo) = turno(&mut c, "S1", &de_largo(21));
    let despues = ahora_ms();
    assert!(
        primero < RESPUESTA_RAPIDA && segundo < RESPUESTA_RAPIDA,
        "{primero:?} {segundo:?}"
    );
    assert!(m.lineas().is_empty(), "la medida aún no ha acabado");
    assert!(espera_hasta(|| m.lineas().len() == 2), "{}", m.a.log());
    // Las dos en orden de llegada y la segunda, que esperó a la primera, con el instante de SU turno
    // y no con el de cuando se midió (dos segundos más tarde).
    assert_eq!(m.longitudes(), [20, 21]);
    let ts = m.lineas()[1]
        .campo("ts")
        .and_then(Valor::como_texto)
        .unwrap()
        .to_string();
    assert!(
        iso_desde_ms(antes) <= ts && ts <= iso_desde_ms(despues),
        "{ts}"
    );
}

#[test]
fn con_la_cola_llena_el_turno_contesta_igual_y_se_cuenta_lo_descartado() {
    let _x = serie();
    let compuerta = Arc::new(Compuerta::default());
    let retenida = Arc::clone(&compuerta);
    let m = Montaje::nuevo("dmed-llena", move |_| {
        retenida.cruzar();
        Ok(())
    });
    let mut c = m.a.cruda_autenticada();
    turno(&mut c, "S1", &de_largo(100));
    assert!(espera_hasta(|| m.llamadas.load(Ordering::SeqCst) == 1));
    // Una en marcha: el resto se queda en la cola hasta llenarla.
    let mut encolados = 0;
    while m.contadores()[2] == 0 {
        encolados += 1;
        assert!(encolados < 1000, "la cola no tiene tope");
        turno(&mut c, "S1", &de_largo(100 + encolados));
    }
    let [pendientes, _, descartadas, _] = m.contadores();
    assert_eq!((pendientes, descartadas), (encolados as u64, 1));
    for _ in 0..4 {
        let (_, tardo) = turno(&mut c, "S1", "un turno más con la cola llena");
        assert!(tardo < RESPUESTA_RAPIDA, "{tardo:?}");
    }
    assert_eq!(m.contadores()[2], 5);
    // El dato que enseña `engram verificar`, preguntado como lo pregunta la orden.
    let preguntar = || del_demonio(&m.a.dir, &m.a.bd, &m.a.config);
    assert_eq!(
        preguntar(),
        Some(SinMedir {
            descartadas: 5,
            fallidas: 0
        })
    );
    compuerta.abrir();
    assert!(espera_hasta(|| m.contadores()[0] == 0));
    assert_eq!(m.contadores(), [0, encolados as u64, 5, 0]);
    let esperadas: Vec<usize> = (100..100 + encolados).collect();
    assert_eq!(m.longitudes(), esperadas, "en orden de llegada");
}

#[test]
fn un_error_o_un_panico_de_una_medida_no_impiden_la_siguiente() {
    let _x = serie();
    let m = Montaje::nuevo("dmed-fallos", |texto| match texto {
        "provoca un pánico" => std::panic::resume_unwind(Box::new("inducido")),
        "provoca un error" => Err(ErrorEmbeddings::VectorNoFinito),
        _ => Ok(()),
    });
    let mut c = m.a.cruda_autenticada();
    for p in ["provoca un pánico", "provoca un error", "este va bien"] {
        turno(&mut c, "S1", p);
    }
    assert!(espera_hasta(|| m.contadores() == [0, 1, 0, 2]));
    assert_eq!(
        del_demonio(&m.a.dir, &m.a.bd, &m.a.config),
        Some(SinMedir {
            descartadas: 0,
            fallidas: 2
        })
    );
    assert_eq!(m.longitudes(), ["este va bien".len()]);
    let log = m.a.log();
    assert!(
        log.contains("[engram hook] log fallo: pánico: inducido")
            && log.contains("log fallo: el embebedor devolvió un vector"),
        "{log}"
    );
}

#[test]
fn si_la_linea_no_se_puede_escribir_la_medida_cuenta_como_fallida() {
    let _x = serie();
    let m = Montaje::nuevo("dmed-sin-carpeta", |_| Ok(()));
    // Una carpeta en el sitio del registro: no se puede abrir para añadir.
    std::fs::create_dir(&m.canario).unwrap();
    let mut c = m.a.cruda_autenticada();
    turno(&mut c, "S1", "no hay dónde escribirlo");
    assert!(espera_hasta(|| m.contadores() == [0, 0, 0, 1]));
    assert!(
        m.a.log().contains("no se pudo escribir la línea"),
        "{}",
        m.a.log()
    );
}

#[test]
fn el_apagado_termina_las_medidas_pendientes() {
    let _x = serie();
    let mut m = Montaje::nuevo("dmed-apagado", |_| {
        std::thread::sleep(Duration::from_millis(100));
        Ok(())
    });
    let mut c = m.a.cruda_autenticada();
    for i in 0..5 {
        turno(&mut c, "S1", &de_largo(30 + i));
    }
    assert!(m.lineas().len() < 5, "quedan pendientes al apagar");
    m.a.apagar();
    assert_eq!(m.longitudes(), [30, 31, 32, 33, 34]);
    let log = m.a.log();
    assert!(!log.contains("quedan sin medir"), "{log}");
}

#[test]
fn un_embebedor_atascado_no_cuelga_el_apagado() {
    let _x = serie();
    let compuerta = Arc::new(Compuerta::default());
    let retenida = Arc::clone(&compuerta);
    let mut m = Montaje::con(
        "dmed-atascado",
        true,
        |o| o.limites.espera_en_vuelo = Duration::from_millis(600),
        move |_| {
            retenida.cruzar();
            Ok(())
        },
    );
    let mut c = m.a.cruda_autenticada();
    for i in 0..3 {
        turno(&mut c, "S1", &de_largo(40 + i));
    }
    drop(c);
    assert!(espera_hasta(|| m.llamadas.load(Ordering::SeqCst) == 1));
    let inicio = Instant::now();
    m.a.apagar();
    let tardo = inicio.elapsed();
    assert!(
        tardo >= Duration::from_millis(500) && tardo < Duration::from_secs(4),
        "espera hasta su tope y no más: {tardo:?}"
    );
    let log = m.a.log();
    assert!(log.contains("3 turnos quedan sin medir"), "{log}");
    // El almacén ya está cerrado: lo que se desatasca tarde no escribe.
    compuerta.abrir();
    std::thread::sleep(Duration::from_millis(100));
    assert!(m.lineas().is_empty());
}

#[test]
fn con_varios_clientes_a_la_vez_cada_turno_se_registra_o_se_descarta_una_vez() {
    const CLIENTES: usize = 6;
    const TURNOS: usize = 25;
    let _x = serie();
    let m = Montaje::nuevo("dmed-varios", |_| {
        std::thread::sleep(Duration::from_millis(3));
        Ok(())
    });
    std::thread::scope(|s| {
        for cliente in 0..CLIENTES {
            let mut c = m.a.cruda_autenticada();
            s.spawn(move || {
                for i in 0..TURNOS {
                    let largo = 100 + cliente * TURNOS + i;
                    turno(&mut c, &format!("S{cliente}"), &de_largo(largo));
                }
            });
        }
    });
    assert!(espera_hasta(|| m.contadores()[0] == 0));
    let [_, registradas, descartadas, fallidas] = m.contadores();
    assert_eq!(fallidas, 0, "{}", m.a.log());
    assert_eq!(registradas + descartadas, (CLIENTES * TURNOS) as u64);
    let mut largos = m.longitudes();
    assert_eq!(largos.len() as u64, registradas);
    largos.sort_unstable();
    largos.dedup();
    assert_eq!(largos.len() as u64, registradas, "ninguna repetida");
}

#[test]
fn los_mensajes_que_escribe_el_cliente_no_se_miden_y_el_turno_no_cambia() {
    let _x = serie();
    let m = Montaje::nuevo("dmed-cliente", |_| Ok(()));
    let mut c = m.a.cruda_autenticada();
    let cita = "¿qué quiere decir <task-notification> en este aviso?";
    let (del_cliente, _) = turno(
        &mut c,
        "S1",
        "<task-notification>\n<task-id>a1</task-id>\n</task-notification>",
    );
    turno(
        &mut c,
        "S1",
        "Another Claude session sent a message:\n<agent-message from=\"b2\">informe</agent-message>",
    );
    turno(&mut c, "S1", cita);
    assert!(espera_hasta(|| m.contadores()[1] == 1));
    assert_eq!(m.contadores(), [0, 1, 0, 0]);
    assert_eq!(m.longitudes(), [cita.encode_utf16().count()]);
    // Es el primer turno de la sesión: trae su bloque de arranque aunque no lo escriba el usuario.
    assert!(
        del_cliente.contains("REFLEJOS DE SUGO ENGRAM"),
        "{del_cliente}"
    );
}

#[test]
fn con_el_registro_apagado_no_se_encola_ni_se_embebe() {
    let _x = serie();
    let m = Montaje::con("dmed-sin-registro", false, |_| {}, |_| Ok(()));
    let mut c = m.a.cruda_autenticada();
    turno(&mut c, "S1", "un turno sin registro");
    assert_eq!(m.contadores(), [0, 0, 0, 0]);
    assert_eq!(m.llamadas.load(Ordering::SeqCst), 0);
}

#[test]
fn los_modelos_no_se_descargan_con_medidas_pendientes_y_si_con_la_cola_vacia() {
    let _x = serie();
    let compuerta = Arc::new(Compuerta::default());
    let retenida = Arc::clone(&compuerta);
    let descargas = Arc::new(AtomicUsize::new(0));
    let contador = Arc::clone(&descargas);
    let m = Montaje::con(
        "dmed-descarga",
        true,
        |o| {
            o.descarga = ConfigDescarga {
                activa: true,
                gracia: Duration::from_millis(50),
                reintento: Duration::from_millis(30),
                descargar: Arc::new(move || {
                    contador.fetch_add(1, Ordering::SeqCst);
                }),
            };
        },
        move |_| {
            retenida.cruzar();
            Ok(())
        },
    );
    let mut c = m.a.cruda_autenticada();
    let previas = descargas.load(Ordering::SeqCst);
    turno(&mut c, "S1", "una medida en marcha");
    turno(&mut c, "S1", "y otra en la cola");
    drop(c);
    // Sin clientes y con la gracia vencida varias veces, la medida en marcha lo aplaza.
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(descargas.load(Ordering::SeqCst), previas);
    assert!(m.lineas().is_empty());
    compuerta.abrir();
    assert!(
        espera_hasta(|| descargas.load(Ordering::SeqCst) == previas + 1),
        "con la cola vacía se descargan"
    );
    assert_eq!(m.lineas().len(), 2, "y solo después de la última medida");
}

#[test]
fn verificar_pregunta_al_demonio_sin_arrancarlo() {
    let _x = serie();
    let mut m = Montaje::nuevo("dmed-verificar", |_| Ok(()));
    let preguntar = |m: &Montaje| del_demonio(&m.a.dir, &m.a.bd, &m.a.config);
    assert_eq!(
        preguntar(&m),
        Some(SinMedir {
            descartadas: 0,
            fallidas: 0
        })
    );
    let extremo = m.a.extremo();
    m.a.apagar();
    assert_eq!(preguntar(&m), None, "sin demonio no hay dato");
    assert!(Cruda::conectar(&extremo).is_err(), "ni se arranca uno");
}
