#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! `engram almacen`, el EJECUTABLE real, sobre bases sintéticas en carpetas temporales.
//!
//! Aislamiento de la ruta por defecto (la de la instalación): todo hijo corre con el entorno
//! construido desde cero y `MCP_MEMORY_DB` apuntando a una base temporal que NO existe, de modo que
//! una orden que se saltara `--db` y cayera en la ruta por defecto fallaría con «no existe la base»
//! sobre esa ruta temporal y nunca podría tocar la instalación. Una prueba lo demuestra sin `--db`.
//! Las pruebas con un demonio vivo levantan el esqueleto del demonio de Rust sobre su propia base y
//! carpeta (el demonio en marcha del dueño no se toca) y se SERIALIZAN.

mod demonio_proceso;

use demonio_proceso::comun;
use demonio_proceso::comun::dir_temporal;
use demonio_proceso::comun::proceso::{stderr_de, stdout_de};
use demonio_proceso::comun::serie;
use demonio_proceso::{entorno_aislado, Proceso};
use engram_motor::almacen::esquema::VERSION_MAXIMA;
use engram_motor::almacen::{Almacen, Opciones};
use engram_motor::json::{leer, Valor};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// Carpeta temporal que se borra al soltarse (dueño único: `comun::Limpieza`).
fn cajon_temporal(nombre: &str) -> comun::Limpieza {
    comun::Limpieza(dir_temporal(nombre))
}

/// Base de datos temporal «por defecto» que no existe: a donde caería una orden sin `--db`.
fn base_por_defecto(dir: &Path) -> PathBuf {
    dir.join("por-defecto").join("memories.db")
}

/// `engram almacen <args>` con el entorno aislado de `dir` y `base` como `MCP_MEMORY_DB`. Quien
/// habla con un demonio vivo pasa SU carpeta y SU base: así la orden calcula el mismo extremo de
/// tubería (mismo `TMPDIR` y `XDG_RUNTIME_DIR`) y lo encuentra.
fn almacen_en(dir: &Path, base: &Path, args: &[&str]) -> Output {
    let mut orden = Command::new(env!("CARGO_BIN_EXE_engram"));
    orden
        .arg("almacen")
        .args(args)
        .env_clear()
        .envs(entorno_aislado(dir, base, &[]));
    comun::proceso::ejecutar_con_plazo(&mut orden, None, comun::proceso::PLAZO_ORDEN)
}

fn almacen(dir: &Path, args: &[&str]) -> Output {
    almacen_en(dir, &base_por_defecto(dir), args)
}

fn codigo(o: &Output) -> i32 {
    o.status.code().unwrap()
}

fn texto(p: &Path) -> String {
    p.to_str().unwrap().to_owned()
}

/// Base nueva del esquema vigente creada con la puerta del almacén.
fn base_nueva(ruta: &Path) {
    drop(Almacen::abrir(Opciones::nuevas(ruta)).unwrap());
}

fn json(o: &Output) -> Valor {
    leer(stdout_de(o).trim_end()).unwrap()
}

#[test]
fn sin_db_la_orden_cae_en_la_variable_de_entorno_y_nunca_en_la_instalacion() {
    let dir = cajon_temporal("almacen-sin-db");
    let por_defecto = base_por_defecto(&dir.0);
    for sub in ["estado", "verificar", "migrar", "reparar"] {
        let o = almacen(&dir.0, &[sub]);
        assert_eq!(codigo(&o), 1, "{sub}");
        assert!(
            stderr_de(&o).contains(&*por_defecto.to_string_lossy()),
            "{sub} debía fallar sobre la ruta temporal del entorno: {}",
            stderr_de(&o)
        );
    }
    assert!(
        !por_defecto.exists(),
        "ninguna orden crea la base por defecto"
    );
}

#[test]
fn uso_ayuda_y_orden_desconocida_dan_los_codigos_de_servicio() {
    let dir = cajon_temporal("almacen-uso");
    let sin = almacen(&dir.0, &[]);
    assert_eq!(codigo(&sin), 2);
    // D-671: el uso erróneo va por stderr; la ayuda, por stdout con las subórdenes.
    assert!(stdout_de(&sin).is_empty() && stderr_de(&sin).contains("falta la suborden"));
    let ayuda = almacen(&dir.0, &["--help"]);
    assert_eq!(codigo(&ayuda), 0);
    assert!(stdout_de(&ayuda).contains("Subórdenes:") && stdout_de(&ayuda).contains("estado"));
    assert_eq!(codigo(&almacen(&dir.0, &["nada"])), 2);
    assert_eq!(codigo(&almacen(&dir.0, &["copia"])), 2);
}

#[test]
fn las_cinco_subordenes_sobre_una_base_nueva() {
    let dir = cajon_temporal("almacen-cinco");
    let ruta = dir.0.join("t.db");
    base_nueva(&ruta);
    let db = texto(&ruta);

    let o = almacen(&dir.0, &["estado", "--db", &db, "--json"]);
    assert_eq!(codigo(&o), 0, "{}", stderr_de(&o));
    assert_eq!(
        json(&o).campo("version_esquema").unwrap().como_numero(),
        Some(f64::from(VERSION_MAXIMA))
    );

    let o = almacen(&dir.0, &["verificar", "--db", &db]);
    assert_eq!(codigo(&o), 0, "{}{}", stdout_de(&o), stderr_de(&o));
    assert!(stdout_de(&o).contains("Resultado: correcto"));

    let destino = dir.0.join("copias").join("c.db");
    let o = almacen(&dir.0, &["copia", &texto(&destino), "--db", &db]);
    assert_eq!(codigo(&o), 0, "{}", stderr_de(&o));
    assert!(destino.is_file());
    assert_eq!(
        codigo(&almacen(&dir.0, &["copia", &texto(&destino), "--db", &db])),
        1
    );

    let o = almacen(&dir.0, &["migrar", "--db", &db]);
    assert_eq!(codigo(&o), 0, "{}", stderr_de(&o));
    assert!(
        stdout_de(&o).contains("no hay nada que hacer"),
        "{}",
        stdout_de(&o)
    );

    let o = almacen(&dir.0, &["reparar", "--simular", "--db", &db, "--json"]);
    assert_eq!(codigo(&o), 0, "{}", stderr_de(&o));
    assert_eq!(
        json(&o).campo("total_retirado").unwrap().como_numero(),
        Some(0.0)
    );
    let o = almacen(&dir.0, &["reparar", "--db", &db]);
    assert_eq!(codigo(&o), 0, "{}", stderr_de(&o));
}

#[test]
fn un_fichero_ajeno_se_niega_con_codigo_1_y_queda_intacto() {
    let dir = cajon_temporal("almacen-ajeno");
    let ruta = dir.0.join("ajena.db");
    std::fs::write(&ruta, b"no es una base de datos").unwrap();
    let antes = std::fs::read(&ruta).unwrap();
    for sub in ["estado", "verificar", "migrar", "reparar"] {
        assert_eq!(
            codigo(&almacen(&dir.0, &[sub, "--db", &texto(&ruta)])),
            1,
            "{sub}"
        );
    }
    assert_eq!(std::fs::read(&ruta).unwrap(), antes);
}

#[test]
fn con_el_demonio_vivo_migrar_se_niega_y_lo_de_lectura_sigue_funcionando() {
    let _x = serie();
    let mut demonio = Proceso::arrancar("almacen-vivo");
    base_nueva(&demonio.bd);
    let db = texto(&demonio.bd);
    let (carpeta, base) = (demonio.dir.clone(), demonio.bd.clone());
    let orden = |args: &[&str]| almacen_en(&carpeta, &base, args);

    let o = orden(&["estado", "--json", "--db", &db]);
    assert_eq!(codigo(&o), 0, "{}", stderr_de(&o));
    assert_eq!(
        json(&o).campo("demonio_vivo").unwrap().como_booleano(),
        Some(true)
    );
    let o = orden(&["migrar", "--db", &db]);
    assert_eq!(codigo(&o), 1);
    assert!(stderr_de(&o).contains("demonio"), "{}", stderr_de(&o));
    assert_eq!(codigo(&orden(&["verificar", "--db", &db])), 0);
    assert_eq!(codigo(&orden(&["reparar", "--db", &db])), 0);
    assert_eq!(
        codigo(&orden(&[
            "copia",
            &texto(&carpeta.join("c.db")),
            "--db",
            &db
        ])),
        0
    );

    // Parado el demonio, la misma migración ya procede (y no tiene nada que hacer).
    demonio.apagar();
    let o = orden(&["estado", "--json", "--db", &db]);
    assert_eq!(
        json(&o).campo("demonio_vivo").unwrap().como_booleano(),
        Some(false)
    );
    let o = orden(&["migrar", "--db", &db]);
    assert_eq!(codigo(&o), 0, "{}", stderr_de(&o));
}
