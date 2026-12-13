#![cfg_attr(
    windows,
    expect(
        unsafe_code,
        reason = "FFI de prueba para contar manejadores del proceso; lleva su `// SAFETY:`"
    )
)]

//! Carga y robustez del demonio de Rust: muchos clientes y llamadas concurrentes, conexiones que se
//! abren y se cierran en bucle, clientes que se van o se quedan mudos a media respuesta. Lo que se
//! comprueba en cada caso, además del resultado, es que NO quedan hilos ni descriptores de más: un
//! demonio vive meses y una fuga por conexión lo mataría despacio.
//!
//! Serializadas: miden recursos del proceso entero.

mod comun;

use comun::armado::{vacio, Armado};
use comun::cruda::{json, linea, peticion, Cruda, Lectura};
use engram_motor::tuberia::TipoCliente;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

static EXCLUSION: Mutex<()> = Mutex::new(());

fn serie() -> MutexGuard<'static, ()> {
    EXCLUSION.lock().unwrap_or_else(|e| e.into_inner())
}

/// Descriptores (Unix) o manejadores (Windows) abiertos por el proceso; `None` donde no se sabe medir.
fn descriptores() -> Option<usize> {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> *mut c_void;
            fn GetProcessHandleCount(proceso: *mut c_void, cuantos: *mut u32) -> i32;
        }
        let mut n = 0u32;
        // SAFETY: `GetCurrentProcess` devuelve un seudomanejador sin cierre; `n` es un u32 válido.
        let ok = unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut n) };
        (ok != 0).then_some(n as usize)
    }
    #[cfg(target_os = "linux")]
    {
        std::fs::read_dir("/proc/self/fd").ok().map(|d| d.count())
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        None
    }
}

/// Espera a que el demonio no tenga conexiones y solo quede su hilo de aceptación.
fn reposo(a: &Armado) {
    let e = a.d().estado();
    let limite = Instant::now() + Duration::from_secs(15);
    while (e.conexiones.total() > 0 || e.conexiones.hilos() > 1) && Instant::now() < limite {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(e.conexiones.total(), 0, "quedan conexiones registradas");
    assert_eq!(
        e.conexiones.hilos(),
        1,
        "solo debe quedar el hilo de aceptación"
    );
}

/// Los recursos del proceso no crecen más de `margen` respecto a `antes`.
fn sin_fugas(antes: Option<usize>, margen: usize) {
    if let (Some(antes), Some(despues)) = (antes, descriptores()) {
        assert!(
            despues <= antes + margen,
            "fuga de descriptores: {antes} -> {despues}"
        );
    }
}

#[test]
fn ocho_clientes_por_doscientas_llamadas_concurrentes_sin_fugas() {
    let _x = serie();
    let mut a = Armado::nuevo("dc-concurrente");
    a.arrancar();
    let antes = descriptores();
    let inicio = Instant::now();
    let hilos: Vec<_> = (0..8)
        .map(|i| {
            // Cada cliente es un `Cliente` de Rust completo (hilo lector incluido), como en producción.
            let cliente = Arc::new(a.cliente(if i % 2 == 0 { TipoCliente::Hook } else { TipoCliente::Mcp }));
            std::thread::spawn(move || {
                for j in 0..200 {
                    // Mezcla de métodos: ping, estado, herramienta, evento y error tipado.
                    let (metodo, params) = match j % 5 {
                        0 => ("admin.ping", vacio()),
                        1 => ("admin.status", vacio()),
                        2 => ("tool.call", json(&format!(r#"{{"name":"get_adn","args":{{"kind":"reflex"}},"session_id":"carga-{i}"}}"#))),
                        3 => ("hook.event", json(&format!(r#"{{"hook":"user-prompt","payload":{{}},"session_id":"carga-{i}"}}"#))),
                        _ => ("tool.call", json(r#"{"name":"nada","args":{},"session_id":"c"}"#)),
                    };
                    let r = cliente.llamar(metodo, params, Duration::from_secs(20));
                    match (j % 5, r) {
                        (4, Err(e)) => assert_eq!(e.codigo(), "unknown_tool"),
                        (4, Ok(v)) => panic!("debía fallar con unknown_tool y dio {v:?}"),
                        (_, Ok(_)) => {}
                        (_, Err(e)) => panic!("cliente {i} llamada {j} ({metodo}): {e}"),
                    }
                }
                cliente.cerrar();
            })
        })
        .collect();
    for h in hilos {
        h.join().unwrap();
    }
    eprintln!("8 x 200 llamadas en {:?}", inicio.elapsed());
    assert_eq!(a.d().estado().sesiones.total(), 8);
    reposo(&a);
    sin_fugas(antes, 12);
}

#[test]
fn conexiones_que_se_abren_y_se_cierran_en_bucle_sin_fugas() {
    let _x = serie();
    let mut a = Armado::nuevo("dc-bucle");
    a.arrancar();
    let testigo = a.testigo();
    let extremo = a.extremo();
    // Calentamiento: la primera conexión reserva estructuras del sistema que no son fuga.
    drop(a.cruda_autenticada());
    reposo(&a);
    let antes = descriptores();
    for i in 0..400 {
        let mut c = Cruda::conectar(&extremo).unwrap();
        match i % 4 {
            // Saludo completo, una llamada y cierre.
            0 => {
                c.saludar_y_verificar(&testigo);
                assert!(c
                    .llamar(1.0, "admin.ping", vacio())
                    .campo("result")
                    .is_some());
            }
            // Se va justo tras el saludo del servidor, sin contestar.
            1 => {
                c.hola();
            }
            // Se va nada más conectar.
            2 => {}
            // Se va a mitad de una línea.
            _ => {
                c.hola();
                c.enviar_bytes(b"{\"id\":1,\"method\":\"adm");
            }
        }
        drop(c);
    }
    reposo(&a);
    sin_fugas(antes, 12);
    // Y sigue sirviendo.
    assert!(a
        .cruda_autenticada()
        .llamar(1.0, "admin.ping", vacio())
        .campo("result")
        .is_some());
}

#[test]
fn un_cliente_que_se_va_a_media_respuesta_no_deja_nada_colgado() {
    let _x = serie();
    let mut a = Armado::nuevo("dc-media-respuesta");
    a.arrancar_con(|o| o.limites.tiempo_escritura = Duration::from_secs(2));
    reposo(&a);
    let antes = descriptores();
    for _ in 0..5 {
        let c = a.cruda_autenticada();
        // 150 respuestas de ~34 KB (la lista de herramientas): mucho más que el búfer de la tubería.
        let mut lote = Vec::new();
        for i in 0..150 {
            lote.extend_from_slice(&linea(&peticion(
                f64::from(i) + 1.0,
                "admin.tools",
                vacio(),
            )));
        }
        c.enviar_bytes(&lote);
        // Se va sin leer nada.
        drop(c);
    }
    reposo(&a);
    sin_fugas(antes, 12);
    assert!(a
        .cruda_autenticada()
        .llamar(1.0, "admin.ping", vacio())
        .campo("result")
        .is_some());
}

#[test]
fn un_cliente_mudo_no_bloquea_a_los_demas_y_vence_el_tope_de_escritura() {
    let _x = serie();
    let mut a = Armado::nuevo("dc-mudo");
    // El tope es largo a propósito: «no frena a los demás» se comprueba contra ÉL (atender a otro
    // cliente tarda mucho menos que el tope que sufre el mudo), no contra una cota fija de
    // milisegundos que la carga de la máquina podía superar con un tope de 1 s.
    const TOPE_ESCRITURA: Duration = Duration::from_secs(6);
    a.arrancar_con(|o| o.limites.tiempo_escritura = TOPE_ESCRITURA);
    let mudo = a.cruda_autenticada();
    let mut lote = Vec::new();
    for i in 0..150 {
        lote.extend_from_slice(&linea(&peticion(
            f64::from(i) + 1.0,
            "admin.tools",
            vacio(),
        )));
    }
    mudo.enviar_bytes(&lote);
    // Mientras el mudo tiene al servidor bloqueado escribiéndole, otro cliente es atendido sin demora.
    let mut otro = a.cruda_autenticada();
    let inicio = Instant::now();
    for i in 0..20 {
        assert!(otro
            .llamar(i as f64, "admin.ping", vacio())
            .campo("result")
            .is_some());
    }
    assert!(
        inicio.elapsed() < TOPE_ESCRITURA / 2,
        "el mudo no frena a los demás: {:?}",
        inicio.elapsed()
    );
    // Vencido el tope de escritura, el demonio descarta la conexión del mudo.
    let e = a.d().estado();
    let limite = Instant::now() + TOPE_ESCRITURA + Duration::from_secs(20);
    while e.conexiones.total() > 1 && Instant::now() < limite {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        e.conexiones.total(),
        1,
        "la conexión muda debía descartarse"
    );
    drop(mudo);
    drop(otro);
    reposo(&a);
}

#[test]
fn una_inundacion_de_conexiones_sin_autenticar_no_agota_al_demonio() {
    let _x = serie();
    let mut a = Armado::nuevo("dc-inundacion");
    a.arrancar_con(|o| {
        o.limites.max_conexiones = 10;
        o.limites.tiempo_saludo = Duration::from_millis(1500);
    });
    let extremo = a.extremo();
    // 40 conexiones mudas: solo 10 se admiten, el resto se corta sin saludo.
    let mudas: Vec<Cruda> = (0..40)
        .filter_map(|_| Cruda::conectar(&extremo).ok())
        .collect();
    let mut cortadas = 0;
    let mut saludadas = 0;
    // El demonio acepta de forma asíncrona: hasta que no ha decidido sobre las 40 (10 admitidas y 30
    // rechazadas en el registro) no se empieza a soltar clientes, o una que se va libera un hueco y
    // deja entrar a una de las últimas.
    let limite = Instant::now() + Duration::from_secs(10);
    while a.log().matches("conexión rechazada").count() < 30 && Instant::now() < limite {
        std::thread::sleep(Duration::from_millis(20));
    }
    for mut c in mudas {
        match c.leer(Duration::from_secs(3)) {
            Lectura::Cierre => cortadas += 1,
            Lectura::Mensaje(_) => saludadas += 1,
            Lectura::Silencio => {}
        }
    }
    assert!(
        saludadas <= 10,
        "no deben saludarse más del tope: {saludadas}"
    );
    assert!(cortadas >= 30, "las que sobran se cortan: {cortadas}");
    // Las que sí entraron mueren solas al vencer el saludo; el demonio vuelve a admitir.
    reposo(&a);
    assert!(a
        .cruda_autenticada()
        .llamar(1.0, "admin.ping", vacio())
        .campo("result")
        .is_some());
}
