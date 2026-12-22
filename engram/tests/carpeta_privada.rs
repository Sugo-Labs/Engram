// Código de prueba: un pánico ES el fallo del test. clippy.toml solo exime a las `#[test]`, no a sus ayudantes.
#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]

//! En la carpeta de Engram solo entra su usuario, con los PROCESOS de verdad: una instalación hecha
//! por una versión anterior, abierta a otras cuentas, se ve en `engram verificar` y se cierra sola
//! al arrancar el demonio o con `engram instalar --apply`. Todo en un cajón temporal aislado.

mod demonio_proceso;

use demonio_proceso::comun::cajon::Cajon;
use demonio_proceso::comun::permisos::{abrir_a_otros, entran_otros};
use demonio_proceso::comun::proceso::texto_de;
#[cfg(unix)]
use demonio_proceso::comun::proceso::{ejecutar_con_plazo, PLAZO_ORDEN};
use demonio_proceso::comun::{entorno, serie};
use demonio_proceso::{entorno_aislado, Proceso};
use std::path::{Path, PathBuf};
use std::process::Stdio;

const EXE: &str = env!("CARGO_BIN_EXE_engram");

/// Instalación del cajón abierta a otras cuentas, con un `.env` también abierto.
fn instalacion_abierta(c: &Cajon) -> PathBuf {
    let exe = c.instalar(EXE);
    let raiz = c.raiz();
    std::fs::write(raiz.join(".env"), "ENGRAM_TZ=UTC\n").unwrap();
    for r in [&raiz, &raiz.join(".env")] {
        abrir_a_otros(r);
        assert!(entran_otros(r));
    }
    exe
}

/// Lo que sale en `engram verificar` sobre los permisos: el rótulo con su icono y el detalle.
fn permisos_en_verificar(c: &Cajon, exe: &Path) -> Option<(String, String)> {
    let base = c.raiz().join("data").join("memories.db");
    let o = c.lanzar_con(
        exe,
        &["verificar"],
        &[("MCP_MEMORY_DB", base.to_str().unwrap())],
        None,
    );
    let salida = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(salida.contains("Servidor MCP + conexión"), "{salida}");
    let mut lineas = salida.lines();
    let rotulo = lineas.find(|l| l.contains("Permisos de la carpeta"))?;
    Some((
        rotulo.trim().to_string(),
        lineas.next().unwrap_or_default().trim().to_string(),
    ))
}

#[test]
fn el_demonio_la_cierra_al_arrancar_y_verificar_la_ensena_como_fallo() {
    let _x = serie();
    let c = Cajon::nuevo("privada-demonio");
    let exe = instalacion_abierta(&c);
    let raiz = c.raiz();
    let datos = raiz.join("data");
    let bd = datos.join("memories.db");
    let mut orden = entorno::aislada(&exe, &c.cajon, &c.tmp());
    orden
        .arg("demonio")
        .env_clear()
        .envs(entorno_aislado(&c.cajon, &bd, &[]))
        // Sin ella el socket de Linux va junto a la base: también se crea y se cierra ahí.
        .env_remove("XDG_RUNTIME_DIR")
        .current_dir(c.ws())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let hijo = orden.spawn().unwrap();
    // El cajón es del `Cajon`; al `Proceso` se le da `data/`, donde el demonio deja su testigo.
    let mut p = Proceso::adoptar(Some(hijo), datos.clone(), bd);
    p.extremo = demonio_proceso::comun::demonio::extremo_de(&c.cajon, &p.bd, None).unwrap();
    p.esperar_listo();
    #[cfg(target_os = "linux")]
    assert!(Path::new(&p.extremo).starts_with(datos.join("run")));
    let registro = p.log();
    assert!(p.apagar().is_some_and(|e| e.success()), "{registro}");
    assert!(
        registro.contains("Otras cuentas de este equipo podían entrar en"),
        "{registro}"
    );
    assert!(!entran_otros(&raiz) && !entran_otros(&raiz.join(".env")));
    #[cfg(windows)]
    assert!(!entran_otros(&exe) && !entran_otros(&datos));
    assert_eq!(permisos_en_verificar(&c, &exe), None, "cerrada no sale");
    abrir_a_otros(&raiz);
    let (rotulo, detalle) = permisos_en_verificar(&c, &exe).expect("debe salir la comprobación");
    assert!(rotulo.contains('\u{274C}'), "es un fallo: {rotulo}");
    assert!(detalle.contains("engram instalar --apply"), "{detalle}");
    assert!(entran_otros(&raiz), "mirar no cierra");
}

#[test]
fn instalar_apply_la_cierra() {
    let _x = serie();
    let c = Cajon::nuevo("privada-instalar");
    let exe = instalacion_abierta(&c);
    let raiz = c.raiz();
    let simulado = c.lanzar(&exe, &["instalar", "--dry-run", "--yes"]);
    assert!(
        texto_de(&simulado).contains("Otras cuentas de este equipo pueden entrar en"),
        "{}",
        texto_de(&simulado)
    );
    assert!(entran_otros(&raiz), "la simulación no cambia nada");
    let o = c.lanzar(&exe, &["instalar", "--apply"]);
    let t = texto_de(&o);
    assert!(
        !entran_otros(&raiz) && !entran_otros(&raiz.join(".env")),
        "{t}"
    );
    assert!(t.contains("ahora solo entras tú"), "{t}");
}

/// Con una carpeta de base abierta y la máscara normal del usuario, todo lo que crean el demonio y
/// las órdenes nace sin permisos para el grupo ni para otros.
#[cfg(unix)]
#[test]
fn lo_que_crean_el_demonio_y_las_ordenes_nace_privado() {
    use std::os::unix::fs::PermissionsExt;
    let _x = serie();
    let mut p = Proceso::arrancar("privada-modos");
    std::fs::set_permissions(&p.dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut c = p.sesion();
    let r = c.llamar(
        1.0,
        "tool.call",
        demonio_proceso::comun::cruda::json(
            r#"{"name":"pending","args":{"action":"add","text":"x"}}"#,
        ),
    );
    drop(c);
    let ficheros = |dir: &Path| -> Vec<(PathBuf, u32)> {
        std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .filter(|f| f.file_type().unwrap().is_file())
            .map(|f| (f.path(), f.metadata().unwrap().permissions().mode() & 0o777))
            .collect()
    };
    let vivos = ficheros(&p.dir);
    for nombre in [
        "memorias.db",
        "memorias.db-wal",
        "daemon.log",
        "daemon.token",
    ] {
        assert!(
            vivos.iter().any(|(r, _)| r.ends_with(nombre)),
            "falta {nombre}: {vivos:?} {r:?}"
        );
    }
    let copia = p.dir.join("copia.db");
    let mut orden = std::process::Command::new(EXE);
    orden
        .args(["almacen", "copia", copia.to_str().unwrap()])
        .env_clear()
        .envs(entorno_aislado(&p.dir, &p.bd, &[]))
        .current_dir(&p.dir);
    let o = ejecutar_con_plazo(&mut orden, None, PLAZO_ORDEN);
    assert!(copia.is_file(), "{}", texto_de(&o));
    for (ruta, modo) in ficheros(&p.dir) {
        assert_eq!(modo & 0o077, 0, "{} es {modo:o}", ruta.display());
    }
    p.apagar();
}
