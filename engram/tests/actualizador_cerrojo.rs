// Código de prueba: un pánico ES el fallo del test. clippy.toml solo exime a las `#[test]`, no a sus ayudantes.
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]

//! El cerrojo de la instalación entre DOS PROCESOS reales: un hijo (este mismo binario de prueba,
//! lanzado para ejecutar solo [`hijo_que_sostiene_el_cerrojo`]) toma el cerrojo y espera; mientras
//! vive, el padre no entra; cuando muere, sí. Dos formas de morir: salida normal (se le cierra la
//! entrada) y muerte de golpe (`Child::kill`, sin que el hijo pueda soltar nada: lo suelta el
//! sistema). Solo se terminan procesos lanzados aquí, por su manejador.

#[path = "../../motor/tests/comun/mod.rs"]
mod comun;

use engram_motor::actualizador::cerrojo::{self, ErrorCerrojo};
use std::io::Write;
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::{Duration, Instant};

/// Variable con la que el padre le dice al hijo qué carpeta de datos cerrar. Sin ella, la prueba
/// del hijo no hace nada (así pasa cuando corre la batería normal).
const VARIABLE: &str = "ENGRAM_PRUEBA_CERROJO_DATOS";
/// Línea que el hijo imprime cuando ya tiene el cerrojo.
const TOMADO: &str = "cerrojo-tomado";
/// Plazo para que el hijo arranque y tome el cerrojo, o para que salga.
const PLAZO: Duration = Duration::from_secs(60);

/// El papel del hijo: toma el cerrojo, lo anuncia y lo sostiene hasta que se cierra su entrada.
/// Con `#[ignore]` para que la batería normal no lo cuente como aprobada sin haber probado nada:
/// el padre lo lanza expresamente con `--ignored`.
#[test]
#[ignore = "papel de hijo: lo lanza la prueba del cerrojo con --ignored"]
fn hijo_que_sostiene_el_cerrojo() {
    let Some(datos) = std::env::var_os(VARIABLE) else {
        return;
    };
    let _testigo = cerrojo::tomar(Path::new(&datos)).unwrap();
    let mut salida = std::io::stdout();
    writeln!(salida, "{TOMADO}").unwrap();
    salida.flush().unwrap();
    let mut linea = String::new();
    let _ = std::io::stdin().read_line(&mut linea);
}

struct Hijo {
    proceso: Child,
    entrada: Option<ChildStdin>,
}

/// Lanza el hijo sobre `datos` y espera a que anuncie que tiene el cerrojo.
fn lanzar(datos: &Path) -> Hijo {
    let mut proceso = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "hijo_que_sostiene_el_cerrojo",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(VARIABLE, datos)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let entrada = proceso.stdin.take();
    let lineas = comun::proceso::lineas_de(proceso.stdout.take().unwrap());
    let limite = Instant::now() + PLAZO;
    loop {
        let resto = limite.saturating_duration_since(Instant::now());
        match lineas.recv_timeout(resto) {
            // El arnés de pruebas antepone «test <nombre> ... » en la misma línea.
            Ok(l) if l.contains(TOMADO) => break,
            Ok(_) => {}
            Err(e) => {
                let _ = proceso.kill();
                let _ = proceso.wait();
                panic!("el hijo no tomó el cerrojo: {e}");
            }
        }
    }
    Hijo { proceso, entrada }
}

/// Tras morir el dueño, el cerrojo se puede tomar. Con unos reintentos acotados: el sistema lo
/// suelta al cerrar los manejadores del proceso muerto, que puede ir un instante por detrás de
/// `wait`.
fn entra_tras_morir(datos: &Path, como: &str) {
    let limite = Instant::now() + Duration::from_secs(5);
    loop {
        match cerrojo::tomar(datos) {
            Ok(t) => {
                drop(t);
                return;
            }
            Err(ErrorCerrojo::Ocupado { .. }) if Instant::now() < limite => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => panic!("{como}: el cerrojo no se soltó al morir el hijo: {e}"),
        }
    }
}

#[test]
fn dos_procesos_el_segundo_no_entra_mientras_vive_el_primero() {
    if std::env::var_os(VARIABLE).is_some() {
        return; // somos el hijo de otra prueba
    }
    let carpeta = comun::Limpieza(comun::dir_temporal("cerrojo"));
    let datos = carpeta.0.join("data");

    // Salida normal.
    let mut hijo = lanzar(&datos);
    assert!(
        matches!(cerrojo::tomar(&datos), Err(ErrorCerrojo::Ocupado { .. })),
        "con el hijo vivo, el padre no debía entrar"
    );
    drop(hijo.entrada.take());
    comun::proceso::esperar_o_matar(&mut hijo.proceso, PLAZO, "el hijo");
    entra_tras_morir(&datos, "salida normal");

    // Muerte de golpe: nadie suelta nada; lo suelta el sistema.
    let mut hijo = lanzar(&datos);
    assert!(
        matches!(cerrojo::tomar(&datos), Err(ErrorCerrojo::Ocupado { .. })),
        "con el segundo hijo vivo, el padre no debía entrar"
    );
    hijo.proceso.kill().unwrap();
    hijo.proceso.wait().unwrap();
    drop(hijo.entrada.take());
    entra_tras_morir(&datos, "muerte de golpe");
    assert!(cerrojo::ruta_en(&datos).is_file(), "el fichero no se borra");
}
