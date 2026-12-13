#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Prueba de TABLA del contrato común de argumentos (dueño: `engram_motor::argumentos`): recorre
//! TODAS las órdenes del ejecutable y sus subórdenes, tal como las lista la propia ayuda
//! (`engram --help` y `engram <orden> --help`), y las lanza de verdad en un entorno de juguete.
//!
//! Exige, para cada una:
//! - `--help`, `-h` y `--ayuda`: código 0, la ayuda por stdout, nada por stderr y NI UN fichero
//!   creado o modificado (huella del árbol del cajón antes y después). Son las órdenes que antes
//!   arrancaban un servidor, reescribían ajustes o instalaban con un `--help`.
//! - Una opción inventada: código de uso (2; 4 en `actualizar`, que ya usa el 2 para «intervención
//!   manual»), nada por stdout, la opción culpable y la línea «prueba `engram <orden> --help`» por
//!   stderr, y el árbol intacto.
//!
//! Añadir una orden sin pasar por el dueño de los argumentos la hace fallar aquí: una orden con su
//! propio analizador no atiende `--help` (o lo atiende haciendo algo más) y acepta lo inventado.
//!
//! Aislamiento: cada proceso va con entorno desde vacío, `HOME`, temporal y directorio de trabajo
//! dentro de un cajón propio (`comun::entorno`, su único dueño). Ninguna orden mira el demonio, la
//! instalación ni el `~` reales: con `--help` ni siquiera llegan a buscarlos.

#[path = "../../motor/tests/comun/mod.rs"]
mod comun;

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

/// Opción que ninguna orden declara.
const INVENTADA: &str = "--opcion-inventada-por-la-prueba";

/// Plazo de cada proceso: con `--help` y lo inventado termina al instante. Si una orden se
/// quedara sirviendo (como hacían `mcp`, `puente` y `demonio` con cualquier argumento), la prueba
/// falla en vez de colgarse.
const PLAZO: Duration = Duration::from_secs(60);

/// Órdenes cuyo uso erróneo no sale con 2 y por qué.
const CODIGO_DE_USO_PROPIO: [(&str, i32); 1] = [(
    "actualizar",
    // El 2 de `actualizar` es «hace falta intervenir a mano» y lo consume la extensión de VS Code.
    4,
)];

struct Salida {
    codigo: i32,
    stdout: String,
    stderr: String,
}

/// Lanza `engram <args>` en el cajón, sin entrada, y espera con plazo.
fn lanzar(cajon: &Path, args: &[&str]) -> Salida {
    let tmp = cajon.join("tmp");
    std::fs::create_dir_all(&tmp).unwrap();
    let mut orden = comun::entorno::aislada(env!("CARGO_BIN_EXE_engram"), cajon, &tmp);
    orden
        .args(args)
        .current_dir(cajon)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    comun::entorno::comprobar_confinado(&orden, cajon);
    let mut hijo = orden.spawn().unwrap();
    // Las salidas son diminutas (ayuda y un mensaje): caben en la tubería sin que haya que leerlas
    // mientras el proceso corre.
    comun::proceso::esperar_o_matar(&mut hijo, PLAZO, &format!("`engram {}`", args.join(" ")));
    let s = hijo.wait_with_output().unwrap();
    Salida {
        codigo: s.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&s.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&s.stderr).into_owned(),
    }
}

/// Los nombres de una sección de la ayuda (`Órdenes:` o `Subórdenes:`): la primera palabra de cada
/// línea sangrada con dos espacios hasta la primera línea en blanco. El formato lo fija
/// `engram_motor::argumentos` (su `ayuda.rs`), único dueño.
fn nombres_de(ayuda: &str, titulo: &str) -> Vec<String> {
    ayuda
        .lines()
        .skip_while(|l| *l != titulo)
        .skip(1)
        .take_while(|l| !l.is_empty())
        .filter_map(|l| l.strip_prefix("  "))
        .filter_map(|l| l.split_whitespace().next())
        .map(str::to_owned)
        .collect()
}

/// Cada orden y suborden como la lista de argumentos que las nombra: `[orden]`, `[orden, sub]`.
fn todas_las_ordenes(cajon: &Path) -> Vec<Vec<String>> {
    let indice = lanzar(cajon, &["--help"]);
    assert_eq!(indice.codigo, 0, "{}", indice.stderr);
    let ordenes = nombres_de(&indice.stdout, "Órdenes:");
    assert!(
        ordenes.len() >= 25,
        "el índice de `engram --help` no lista las órdenes: {}",
        indice.stdout
    );
    let mut todas = Vec::new();
    for orden in ordenes {
        let ayuda = lanzar(cajon, &[&orden, "--help"]);
        assert_eq!(ayuda.codigo, 0, "{orden}: {}", ayuda.stderr);
        for sub in nombres_de(&ayuda.stdout, "Subórdenes:") {
            todas.push(vec![orden.clone(), sub]);
        }
        todas.push(vec![orden]);
    }
    todas
}

fn con(base: &[String], extra: &str) -> Vec<String> {
    let mut v = base.to_vec();
    v.push(extra.to_owned());
    v
}

fn como_str(v: &[String]) -> Vec<&str> {
    v.iter().map(String::as_str).collect()
}

#[test]
fn toda_orden_atiende_la_ayuda_sin_hacer_nada_y_rechaza_lo_inventado() {
    let cajon = comun::Limpieza(comun::dir_temporal("ayuda-uniforme"));
    std::fs::create_dir_all(&cajon.0).unwrap();
    let ordenes = todas_las_ordenes(&cajon.0);
    // Las órdenes con subórdenes del ejecutable: la prueba las ve porque la ayuda las lista.
    for esperada in ["almacen", "colmena", "servicio"] {
        assert!(
            ordenes.iter().any(|o| o.len() == 2 && o[0] == esperada),
            "{esperada} no lista subórdenes"
        );
    }
    for orden in &ordenes {
        let nombre = orden.join(" ");
        let antes = comun::proceso::huella_arbol(&cajon.0);
        for peticion in ["--help", "-h", "--ayuda"] {
            let s = lanzar(&cajon.0, &como_str(&con(orden, peticion)));
            assert_eq!(s.codigo, 0, "engram {nombre} {peticion}: {}", s.stderr);
            assert!(
                s.stdout.contains(&format!("engram {nombre}")),
                "engram {nombre} {peticion}: la ayuda no sale por stdout: {}",
                s.stdout
            );
            assert!(
                s.stderr.is_empty(),
                "engram {nombre} {peticion}: stderr: {}",
                s.stderr
            );
            assert_eq!(
                comun::proceso::huella_arbol(&cajon.0),
                antes,
                "engram {nombre} {peticion} tocó el cajón"
            );
        }
        let esperado = CODIGO_DE_USO_PROPIO
            .iter()
            .find(|(o, _)| *o == orden[0])
            .map_or(2, |(_, c)| *c);
        let s = lanzar(&cajon.0, &como_str(&con(orden, INVENTADA)));
        assert_eq!(
            s.codigo, esperado,
            "engram {nombre} {INVENTADA}: {}",
            s.stderr
        );
        assert!(s.stdout.is_empty(), "engram {nombre}: stdout: {}", s.stdout);
        assert!(
            s.stderr.contains(INVENTADA) && s.stderr.contains(&format!("engram {nombre} --help")),
            "engram {nombre}: el error no señala la opción ni la ayuda: {}",
            s.stderr
        );
        assert_eq!(
            comun::proceso::huella_arbol(&cajon.0),
            antes,
            "engram {nombre} {INVENTADA} tocó el cajón"
        );
    }
}

/// La ayuda pedida con otras opciones delante no debe hacer nada tampoco: lo que antes llegaba a
/// escribir (`instalar --apply --help`, `desinstalar --apply -h`) se queda en la ayuda.
#[test]
fn la_ayuda_gana_a_las_opciones_que_escriben() {
    let cajon = comun::Limpieza(comun::dir_temporal("ayuda-uniforme-escribe"));
    // El hogar y el temporal del aislamiento existen antes de medir: no son obra de la orden.
    std::fs::create_dir_all(cajon.0.join("tmp")).unwrap();
    std::fs::create_dir_all(comun::entorno::hogar_de(&cajon.0)).unwrap();
    let antes = comun::proceso::huella_arbol(&cajon.0);
    let casos: [&[&str]; 6] = [
        &["instalar", "--apply", "--help"],
        &["instalar", "--en", "carpeta-nueva", "--apply", "-h"],
        &["desinstalar", "--apply", "--borrar-datos", "-h"],
        &["relevo", "--apply", "--help"],
        &["preparar", "--checkpoint", "-h"],
        &["servicio", "install", "--help"],
    ];
    for args in casos {
        let s = lanzar(&cajon.0, args);
        assert_eq!(s.codigo, 0, "{args:?}: {}", s.stderr);
        assert!(s.stderr.is_empty() && !s.stdout.is_empty(), "{args:?}");
        assert_eq!(
            comun::proceso::huella_arbol(&cajon.0),
            antes,
            "{args:?} tocó el cajón"
        );
    }
}

/// Las cinco órdenes que sirven y esperan (`mcp`, `puente`, `demonio`) o leen la entrada
/// (`statusline`, `hook`) no se arrancan con argumentos de más: antes los ignoraban todos.
#[test]
fn las_ordenes_que_antes_ignoraban_todo_rechazan_los_argumentos() {
    let cajon = comun::Limpieza(comun::dir_temporal("ayuda-uniforme-ignoraban"));
    std::fs::create_dir_all(&cajon.0).unwrap();
    for args in [
        &["mcp", "sobra"][..],
        &["puente", "sobra"],
        &["demonio", "sobra"],
        &["statusline", "sobra"],
        &["hook", "stop", "sobra"],
        &["hook"],
    ] {
        let s = lanzar(&cajon.0, args);
        assert_eq!(s.codigo, 2, "{args:?}: {}", s.stderr);
        assert!(s.stdout.is_empty(), "{args:?}: {}", s.stdout);
        assert!(s.stderr.contains("--help"), "{args:?}: {}", s.stderr);
    }
}
