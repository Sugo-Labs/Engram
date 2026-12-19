#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! El freno de escritura por el camino REAL COMPLETO: el ejecutable `engram hook pretooluse` y
//! `engram hook posttooluse` como PROCESOS, la tubería y el demonio de Rust como proceso, sobre
//! una base en disco que ya trae la capa `rust` con varios patrones. Entrada real de Claude Code
//! por la entrada estándar.
//!
//! Es la medida del criterio 19 incluyendo el arranque del proceso del hook (lo que de verdad paga
//! cada `Write`). La cifra se imprime (peor caso y mediana de 100 llamadas) y el umbral de la prueba
//! es holgado: arrancar un proceso en una máquina cargada no es un reloj fiable, y la cifra buena
//! va en el informe de la fase.

mod demonio_proceso;

use demonio_proceso::comun::dir_temporal;
use demonio_proceso::comun::guardas::{base_con_capas, entrada_real};
use demonio_proceso::{entorno_aislado, orden, Proceso};
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const PATRONES: &[&str] = &[
    "*.rs",
    "Cargo.toml",
    "Cargo.lock",
    "**/src/**/*.rs",
    "*.toml",
];

/// Lanza `engram hook <hook>` con `entrada` por la entrada estándar y el mismo entorno aislado del
/// demonio. Devuelve (salida estándar, tiempo total del proceso).
fn hook(proceso: &Proceso, nombre: &str, entrada: &str) -> (String, Duration) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_engram"));
    c.arg("hook")
        .arg(nombre)
        .env_clear()
        .envs(entorno_aislado(&proceso.dir, &proceso.bd, &[]))
        .current_dir(demonio_proceso::comun::raiz_repo())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let inicio = Instant::now();
    let mut hijo = c.spawn().unwrap();
    hijo.stdin
        .take()
        .unwrap()
        .write_all(entrada.as_bytes())
        .unwrap();
    let salida = hijo.wait_with_output().unwrap();
    let d = inicio.elapsed();
    assert_eq!(salida.status.code(), Some(0));
    (String::from_utf8(salida.stdout).unwrap(), d)
}

#[test]
fn el_freno_como_proceso_contra_un_demonio_real() {
    let dir = dir_temporal("gu-proceso");
    let bd = dir.join("memorias.db");
    base_con_capas(&bd, &[("rust", PATRONES)]);
    let hijo = orden(&dir, &bd, &[]).spawn().unwrap();
    let mut proceso = Proceso::adoptar(Some(hijo), dir, bd);
    proceso.esperar_listo();

    let escribir = entrada_real("pretooluse-write-principal", &[]);
    let (salida, _) = hook(&proceso, "pretooluse", &escribir);
    assert!(
        salida.contains("\"permissionDecision\":\"deny\""),
        "{salida}"
    );
    assert!(
        salida.contains("get_preferences(capa: \\\"rust\\\")"),
        "{salida}"
    );
    println!("FRENAZO REAL: {salida}");

    let medir = |esperado: bool| -> (Duration, Duration) {
        let mut v: Vec<Duration> = (0..100)
            .map(|_| {
                let (s, d) = hook(&proceso, "pretooluse", &escribir);
                assert_eq!(
                    s.contains("\"permissionDecision\":\"deny\""),
                    esperado,
                    "{s}"
                );
                d
            })
            .collect();
        v.sort();
        (*v.last().unwrap(), v[v.len() / 2])
    };
    let (peor_d, mediana_d) = medir(true);

    let carga = entrada_real(
        "posttooluse-mcp-engram-principal",
        &[
            ("tool_name", "\"mcp__engram__get_preferences\""),
            ("tool_input", r#"{"capa":"rust"}"#),
        ],
    );
    let _ = hook(&proceso, "posttooluse", &carga);
    let (peor_p, mediana_p) = medir(false);
    // Una herramienta no vigilada (`Read`) no abre ni la tubería: es el coste base del proceso.
    let lectura = entrada_real("pretooluse-write-principal", &[("tool_name", "\"Read\"")]);
    let mut base: Vec<Duration> = (0..100)
        .map(|_| hook(&proceso, "pretooluse", &lectura).1)
        .collect();
    base.sort();
    eprintln!(
        "CRITERIO 19 (proceso del hook + tubería + demonio, 100 llamadas): denegadas peor {peor_d:?} mediana {mediana_d:?}; pasan peor {peor_p:?} mediana {mediana_p:?}; sin freno (Read) peor {:?} mediana {:?}",
        base.last().unwrap(),
        base[base.len() / 2]
    );
    assert!(peor_d < Duration::from_millis(1500), "{peor_d:?}");
    assert!(peor_p < Duration::from_millis(1500), "{peor_p:?}");
}
