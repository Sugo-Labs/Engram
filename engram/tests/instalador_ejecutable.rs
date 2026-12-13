#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! La acción del ejecutable: copia atómica de sí mismo a `<raíz>/bin/`, incluido el destino EN USO
//! por un proceso vivo de verdad (en Windows no se puede sobrescribir un `.exe` en ejecución, pero
//! sí renombrarlo: el instalador aparta el viejo como basura y la limpieza del final de la pasada,
//! o la de la siguiente si sigue en uso, lo borra). La sustitución en sí, a nivel de pieza, la
//! prueban `actualizador_intercambio.rs` (con víctima viva) y las pruebas del intercambio.
//!
//! El proceso vivo es el propio `engram mcp` con la entrada abierta: sin demonio no muere ni lanza
//! nada (decisión D-13), y vive hasta que se cierra su entrada.

#[path = "../../motor/tests/comun/mod.rs"]
mod comun;
mod instalador;

use instalador::banco::{Banco, Quien, NOMBRES_SIMPLES};
use instalador::estado::{Estado, ExeBin};
use std::io::Write;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

fn exe() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_engram"))
}

/// Lanza `engram mcp` desde `ruta` con la entrada abierta y espera a que conteste a un `ping`.
///
/// La condición es «responde», no «sigue vivo tras N ms»: un `sleep` fijo daba un falso verde si el
/// proceso moría pasado ese tiempo y era intermitente si la máquina tardaba más en arrancarlo. La
/// guardia lo mata al soltarse, también si una aserción falla antes de `cerrar`.
///
/// Entorno aislado en `cajon` (`comun::entorno`): sin él heredaba el de la batería, con su
/// `MCP_MEMORY_DB`/`ENGRAM_*` y su `HOME` reales, y un `mcp` sin demonio aun así lee ambos.
fn proceso_vivo(ruta: &Path, cajon: &Path) -> comun::proceso::HijoGuardado {
    let mut orden = comun::entorno::aislada(ruta, cajon, &cajon.join("tmp"));
    let mut hijo = comun::proceso::HijoGuardado(
        orden
            .arg("mcp")
            .env("ENGRAM_DAEMON", "0")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    hijo.stdin
        .as_mut()
        .unwrap()
        .write_all(
            b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}
",
        )
        .unwrap();
    // El lector va en un hilo para poder acotar la espera; termina solo cuando la guardia mata al hijo.
    let salida = hijo.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut linea = String::new();
        let _ = std::io::BufRead::read_line(&mut std::io::BufReader::new(salida), &mut linea);
        let _ = tx.send(linea);
    });
    let respuesta = rx.recv_timeout(Duration::from_secs(30));
    assert!(
        respuesta.is_ok(),
        "el proceso de prueba no contestó al ping"
    );
    let respuesta = respuesta.unwrap();
    assert!(
        respuesta.contains("\"id\":1"),
        "respuesta inesperada al ping: {respuesta}"
    );
    hijo
}

/// Cierra su entrada (fin natural de `mcp`) y suelta la guardia, que lo mata y lo recoge.
fn cerrar(mut hijo: comun::proceso::HijoGuardado) {
    drop(hijo.stdin.take());
}

fn apartados(dir: &Path) -> Vec<String> {
    comun::proceso::nombres_en(dir)
        .into_iter()
        .filter(|n| n.starts_with("engram-viejo-") || n.starts_with(".engram-nuevo-"))
        .collect()
}

/// De punta a punta: el instalador de verdad sobre una instalación cuyo `bin/engram` está en uso.
#[test]
fn el_instalador_con_el_ejecutable_instalado_en_uso() {
    let banco = Banco::solo_rust("exe-uso", &NOMBRES_SIMPLES, exe());
    let e = Estado::nuevo("exe-en-uso")
        .con_env("CLAUDECODE", "1")
        .con_dir("home/.claude")
        .con_claude("2.1.400")
        .con_exe_bin(ExeBin::Alterado);
    banco.preparar(&e);
    let instalado = banco.exe_instalado();
    // Se declara antes que el proceso para soltarse después: en Windows un fichero abierto no se borra.
    let cajon = comun::Limpieza(comun::dir_temporal("exe-uso-vivo"));
    let vivo = proceso_vivo(&instalado, &cajon.0);

    let r = banco.ejecutar(Quien::Rust, &e);
    assert_eq!(r.codigo, 0, "{}\n{}", r.stdout, r.stderr);
    assert!(
        r.stdout.contains("copiar"),
        "debía planear la copia:\n{}",
        r.stdout
    );
    // El instalado ya es el compilado (el de este mismo ejecutable).
    assert_eq!(
        std::fs::read(&instalado).unwrap(),
        std::fs::read(exe()).unwrap()
    );
    if cfg!(windows) {
        assert_eq!(apartados(&banco.raiz.join("bin")).len(), 1);
    }
    cerrar(vivo);
    // Windows suelta el `.exe` apartado un instante después de morir el proceso: se espera a poder
    // abrirlo para escribir (la condición real) en vez de dormir un tiempo fijo.
    let bin = banco.raiz.join("bin");
    assert!(
        comun::proceso::esperar_hasta(Duration::from_secs(15), || {
            apartados(&bin).iter().all(|n| {
                std::fs::OpenOptions::new()
                    .write(true)
                    .open(bin.join(n))
                    .is_ok()
            })
        }),
        "el ejecutable apartado sigue en uso tras cerrar el proceso"
    );

    // Segunda pasada: nada que copiar y el apartado se limpia.
    let r2 = banco.ejecutar(Quien::Rust, &e);
    assert_eq!(r2.codigo, 0, "{}\n{}", r2.stdout, r2.stderr);
    assert!(
        r2.stdout.contains("ya instalado y de la versión"),
        "la segunda pasada no debía copiar:\n{}",
        r2.stdout
    );
    assert!(apartados(&banco.raiz.join("bin")).is_empty());
}

/// Con el cerrojo de la instalación en manos de otro (aquí, este proceso de prueba), el
/// instalador falla con un error claro y NO toca `bin/` (la acción del ejecutable es la primera y
/// su fallo detiene el plan).
#[test]
fn con_el_cerrojo_tomado_por_otro_no_toca_nada() {
    let banco = Banco::solo_rust("exe-cerrojo", &NOMBRES_SIMPLES, exe());
    let e = Estado::nuevo("exe-cerrojo")
        .con_env("CLAUDECODE", "1")
        .con_dir("home/.claude")
        .con_claude("2.1.400")
        .con_exe_bin(ExeBin::Alterado);
    banco.preparar(&e);
    let bin = banco.raiz.join("bin");
    let instalado = bin.join(comun::proceso::nombre_exe());
    let antes = std::fs::read(&instalado).unwrap();
    let testigo = engram_motor::actualizador::cerrojo::tomar(&banco.raiz.join("data")).unwrap();

    let r = banco.ejecutar(Quien::Rust, &e);
    assert_ne!(r.codigo, 0, "debía fallar:\n{}\n{}", r.stdout, r.stderr);
    let salida = format!("{}{}", r.stdout, r.stderr);
    assert!(
        salida.contains("otra actualización o instalación de Engram está en curso"),
        "el error debía decir por qué:\n{salida}"
    );
    assert_eq!(
        std::fs::read(&instalado).unwrap(),
        antes,
        "bin/engram intacto"
    );
    assert!(
        apartados(&bin).is_empty(),
        "no debía preparar ni apartar nada"
    );
    drop(testigo);

    // Suelto el cerrojo, la misma pasada entra.
    let r = banco.ejecutar(Quien::Rust, &e);
    assert_eq!(r.codigo, 0, "{}\n{}", r.stdout, r.stderr);
    assert_eq!(
        std::fs::read(&instalado).unwrap(),
        std::fs::read(exe()).unwrap()
    );
}

/// El instalador lanzado DESDE `bin/` (ya es el instalado) no copia ni se aparta a sí mismo.
#[test]
fn lanzado_desde_bin_no_se_copia_a_si_mismo() {
    let banco = Banco::solo_rust("exe-bin", &NOMBRES_SIMPLES, exe());
    let mut e = Estado::nuevo("exe-desde-bin")
        .con_env("CLAUDECODE", "1")
        .con_dir("home/.claude")
        .con_claude("2.1.400")
        .con_exe_bin(ExeBin::Igual);
    e.exe_target = false;
    banco.preparar(&e);
    let r = banco.ejecutar(Quien::Rust, &e);
    assert_eq!(r.codigo, 0, "{}\n{}", r.stdout, r.stderr);
    assert!(
        r.stdout.contains("ya instalado y de la versión"),
        "{}",
        r.stdout
    );
    assert!(apartados(&banco.raiz.join("bin")).is_empty());
}
