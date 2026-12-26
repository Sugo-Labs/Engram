#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! El almacén dentro del demonio de Rust (paso 10 del plan del almacén), EN PROCESO y sobre bases
//! temporales propias: apertura con migración al arrancar, mantenimiento y cierre ordenados al
//! apagar, segundo demonio que se niega sin tocar el fichero y arranque fallido sin rastro.
//! La caída del proceso de verdad (kill) vive en `engram/tests/demonio_almacen.rs`.

mod comun;

use comun::armado::Armado;
use engram_motor::almacen::memorias::{alta, NuevaMemoria};
use engram_motor::almacen::{Almacen, ModoAlmacen, Opciones, PERFIL_POR_DEFECTO};
use engram_motor::demonio::Demonio;
use engram_motor::error::ErrorDemonio;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

static EXCLUSION: Mutex<()> = Mutex::new(());

fn serie() -> MutexGuard<'static, ()> {
    EXCLUSION.lock().unwrap_or_else(|e| e.into_inner())
}

/// Vector de la dimensión del perfil: finito y de norma no nula, determinista por semilla.
fn vector(semilla: usize) -> Vec<f32> {
    (0..PERFIL_POR_DEFECTO.dimension)
        .map(|i| ((i * (semilla + 1)) % 13) as f32 + 1.0)
        .collect()
}

/// Deja `n` memorias con el MISMO vector de trigger (similitud 1 entre todas: las aristas
/// semánticas del cierre salen sin depender del umbral del backend) y cierra el almacén.
fn sembrar(ruta: &Path, n: usize) {
    let (mut a, _) = Almacen::abrir(Opciones::nuevas(ruta)).unwrap();
    for i in 0..n {
        a.escribir(|t| {
            alta(
                t,
                &NuevaMemoria {
                    trigger: format!("situación {i}"),
                    lesson: format!("lección {i}"),
                    vector: vector(0),
                    ..NuevaMemoria::default()
                },
            )
        })
        .unwrap();
    }
    a.cerrar().unwrap();
}

/// Memorias totales y chequeo duro del fichero, abierto en mantenimiento (solo para comprobar).
fn memorias_y_veredicto(ruta: &Path) -> (i64, bool) {
    let mut o = Opciones::nuevas(ruta);
    o.modo = ModoAlmacen::Mantenimiento;
    let (mut a, _) = Almacen::abrir(o).unwrap();
    let total = a.salud().unwrap().memorias;
    (total, a.verificar().unwrap().es_correcto())
}

#[test]
fn arrancar_abre_y_migra_el_fichero_y_lo_deja_en_el_registro() {
    let _x = serie();
    let mut a = Armado::nuevo("da-abre");
    a.arrancar();
    let log = a.log();
    assert!(
        log.contains("[engramd] almacén abierto · esquema 5 · 0 memorias"),
        "{log}"
    );
    // El demonio habla con el almacén solo a través de `con`: la salud sale de la puerta.
    let salud = a
        .d()
        .estado()
        .base
        .con(|alm| alm.salud())
        .expect("el almacén responde");
    assert_eq!(salud.version_esquema, 5);
    assert!(!salud.necesita_migracion);
    assert_eq!(salud.modo, ModoAlmacen::Demonio);
}

/// Espera a que el registro tenga `texto`. El tope solo evita colgar la batería si falla.
fn esperar_en_el_registro(a: &Armado, texto: &str) {
    let limite = Instant::now() + Duration::from_secs(30);
    while !a.log().contains(texto) {
        assert!(Instant::now() < limite, "falta `{texto}` en:\n{}", a.log());
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn en_marcha_reteje_el_grafo_cuando_llegan_memorias_y_no_repite_sin_cambios() {
    let _x = serie();
    let mut a = Armado::nuevo("da-retejido");
    sembrar(&a.bd, 2);
    a.arrancar_con(|o| o.limites.revision_del_grafo = Duration::from_millis(50));
    esperar_en_el_registro(
        &a,
        "[engram grafo] retejido en marcha: 1 aristas semánticas sobre 2 nodos",
    );
    let nueva = NuevaMemoria {
        trigger: "situación nueva".into(),
        lesson: "lección nueva".into(),
        vector: vector(0),
        ..NuevaMemoria::default()
    };
    let base = &a.d().estado().base;
    base.con(|alm| alm.escribir(|t| alta(t, &nueva))).unwrap();
    esperar_en_el_registro(
        &a,
        "[engram grafo] retejido en marcha: 3 aristas semánticas sobre 3 nodos",
    );
    // Espera negativa: diez revisiones sin cambios no retejen ninguna vez más.
    std::thread::sleep(Duration::from_millis(500));
    let log = a.log();
    assert_eq!(log.matches("retejido en marcha").count(), 2, "{log}");
    assert!(!log.contains("no se pudo retejer"), "{log}");
}

#[test]
fn el_apagado_corre_el_mantenimiento_cierra_el_almacen_y_no_deja_wal() {
    let _x = serie();
    let mut a = Armado::nuevo("da-cierre");
    sembrar(&a.bd, 3);
    a.arrancar();
    a.apagar();
    let log = a.log();
    // El orden de Node: poda (sin nada que podar no escribe), PMI, aristas, y el almacén al final.
    let pos = |s: &str| {
        log.find(s)
            .unwrap_or_else(|| panic!("falta `{s}` en:\n{log}"))
    };
    assert!(
        pos("[engram pmi] refresh al shutdown: 0 creados, 0 actualizados")
            < pos(
                "[engram semantic] aristas semánticas reconstruidas al shutdown: 3 sobre 3 nodos"
            )
    );
    assert!(pos("[engram semantic]") < pos("[engramd] almacén cerrado"));
    assert!(!log.contains("error"), "{log}");
    // Cerrado de verdad: SQLite borra el WAL al cerrar la última conexión y nada se perdió.
    let wal = a.bd.with_extension("db-wal");
    assert!(
        !wal.exists() || std::fs::metadata(&wal).unwrap().len() == 0,
        "queda WAL"
    );
    assert_eq!(memorias_y_veredicto(&a.bd), (3, true));
}

#[test]
fn tras_el_apagado_el_almacen_responde_error_y_no_toca_una_conexion_muerta() {
    let _x = serie();
    let mut a = Armado::nuevo("da-tardia");
    a.arrancar();
    let estado = std::sync::Arc::clone(a.d().estado());
    a.apagar();
    let e = estado.base.con(|alm| alm.salud()).unwrap_err();
    assert!(e.to_string().contains("el almacén está cerrado"), "{e}");
}

#[test]
fn un_segundo_demonio_se_niega_sin_abrir_ni_tocar_el_fichero() {
    let _x = serie();
    let mut a = Armado::nuevo("da-segundo");
    sembrar(&a.bd, 2);
    a.arrancar();
    let antes = std::fs::read(&a.bd).unwrap();
    let Err(e) = Demonio::arrancar(a.opciones()) else {
        panic!("el segundo demonio no debía arrancar");
    };
    assert!(matches!(e, ErrorDemonio::YaCorriendo(_)), "{e}");
    // El enlace del extremo es el cerrojo: el perdedor ni siquiera llega a abrir el almacén.
    assert_eq!(a.log().matches("almacén abierto").count(), 1, "{}", a.log());
    assert_eq!(std::fs::read(&a.bd).unwrap(), antes);
    // El primero sigue sirviendo con su almacén.
    let n = a.d().estado().base.con(|alm| alm.salud()).unwrap().memorias;
    assert_eq!(n, 2);
}

/// Dos instalaciones (dos raíces) sobre el MISMO fichero de base no se soportan, y no hace falta
/// un cerrojo aparte: el extremo y el testigo salen de usuario + ruta de la base, NUNCA de la raíz,
/// así que la segunda instalación cae en el mismo extremo, prueba el testigo compartido junto a la
/// base y se niega como `YaCorriendo` sin abrir el fichero.
#[test]
fn dos_instalaciones_de_raices_distintas_sobre_la_misma_base_no_conviven() {
    let _x = serie();
    let mut a = Armado::nuevo("da-dos-raices");
    sembrar(&a.bd, 2);
    a.arrancar();
    let antes = std::fs::read(&a.bd).unwrap();
    let otra_raiz = comun::Limpieza(comun::dir_temporal("da-otra-raiz"));
    let mut ajena = a.opciones();
    assert_ne!(ajena.raiz, otra_raiz.0);
    ajena.raiz = otra_raiz.0.clone();
    let Err(e) = Demonio::arrancar(ajena) else {
        panic!("la instalación de otra raíz no debía arrancar sobre la misma base");
    };
    assert!(matches!(e, ErrorDemonio::YaCorriendo(_)), "{e}");
    assert_eq!(a.log().matches("almacén abierto").count(), 1, "{}", a.log());
    assert_eq!(std::fs::read(&a.bd).unwrap(), antes);
    // La primera sigue sirviendo y conserva su testigo.
    assert!(a.ruta_testigo().exists());
    let n = a.d().estado().base.con(|alm| alm.salud()).unwrap().memorias;
    assert_eq!(n, 2);
}

/// Enlace de directorio `enlace` hacia `destino`: enlace simbólico en Unix y unión (`mklink /J`,
/// sin privilegios) en Windows. `false` si el sistema no deja crearlo.
fn enlazar_directorio(destino: &Path, enlace: &Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(destino, enlace).is_ok()
    }
    #[cfg(windows)]
    {
        std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(enlace)
            .arg(destino)
            .output()
            .is_ok_and(|o| o.status.success())
    }
}

/// La misma base por OTRA ruta (enlace de directorio) da otro extremo y otro testigo: el enlace ya
/// no la protege y es el cerrojo del sistema sobre el fichero canonizado el que se niega, con
/// error propio y sin tocar el fichero. Al caer el primero, un tercero arranca (el cerrojo no queda
/// rancio).
#[test]
fn la_misma_base_por_otra_ruta_la_protege_el_cerrojo_y_se_libera_al_caer() {
    let _x = serie();
    let mut a = Armado::nuevo("da-cerrojo");
    sembrar(&a.bd, 2);
    a.arrancar();
    let antes = std::fs::read(&a.bd).unwrap();
    let cajon = comun::Limpieza(comun::dir_temporal("da-cerrojo-enlace"));
    let enlace = cajon.0.join("otra-ruta");
    let carpeta = a.bd.parent().unwrap().to_path_buf();
    assert!(
        enlazar_directorio(&carpeta, &enlace),
        "no se pudo crear el enlace de directorio de la prueba"
    );
    let por_enlace = |a: &Armado| {
        let mut o = a.opciones();
        o.ruta_bd = enlace.join(a.bd.file_name().unwrap());
        o
    };
    let Err(e) = Demonio::arrancar(por_enlace(&a)) else {
        panic!("la misma base por otra ruta no debía arrancar");
    };
    assert!(matches!(e, ErrorDemonio::BaseOcupada(_)), "{e}");
    assert!(e.to_string().contains("no se abre dos veces"), "{e}");
    assert_eq!(a.log().matches("almacén abierto").count(), 1, "{}", a.log());
    assert_eq!(std::fs::read(&a.bd).unwrap(), antes);
    let n = a.d().estado().base.con(|alm| alm.salud()).unwrap().memorias;
    assert_eq!(n, 2);
    // Muerto el primero, el cerrojo está libre: un tercero (por la ruta del enlace) arranca.
    a.apagar();
    let tercero = Demonio::arrancar(por_enlace(&a)).unwrap();
    tercero.apagar("fin de la prueba");
}

#[test]
fn un_fichero_que_no_se_puede_abrir_impide_arrancar_y_no_deja_testigo_ni_extremo() {
    let _x = serie();
    let mut a = Armado::nuevo("da-ajeno");
    let basura = b"esto no es una base de datos de SQLite, ni de lejos".to_vec();
    std::fs::write(&a.bd, &basura).unwrap();
    let Err(e) = Demonio::arrancar(a.opciones()) else {
        panic!("no debía arrancar sobre un fichero ajeno");
    };
    assert!(matches!(e, ErrorDemonio::Arranque(_)), "{e}");
    assert!(e.mensaje().contains("no se pudo abrir el almacén"), "{e}");
    assert!(a.log().contains("fallo en el arranque"), "{}", a.log());
    // Nada que limpiar a mano: sin testigo y con el fichero ajeno intacto.
    assert!(!a.ruta_testigo().exists());
    assert_eq!(std::fs::read(&a.bd).unwrap(), basura);
    // Y el extremo quedó libre: retirado el fichero ajeno, el mismo demonio arranca.
    std::fs::remove_file(&a.bd).unwrap();
    a.arrancar();
    assert!(a.log().contains("almacén abierto"), "{}", a.log());
}

/// Con un relevo en curso sobre la instalación (su cerrojo tomado), el demonio no arranca ni abre
/// la base aunque lo lance un gestor de servicios sin pasar por ningún cliente: lo dice en su
/// registro y sale con fallo de arranque, que el gestor reintenta. Al soltarse, arranca.
#[test]
fn con_un_relevo_en_curso_el_demonio_no_arranca_ni_abre_la_base() {
    use engram_motor::actualizador::cerrojo;
    use engram_motor::demonio::Opciones as OpcionesDemonio;
    let _x = serie();
    let a = Armado::nuevo("da-relevo");
    // La raíz de la instalación es la carpeta del montaje (no la del repositorio): ahí vive su
    // `data/` con el cerrojo del relevo.
    let opciones = || {
        let mut o = OpcionesDemonio::nuevas(&a.bd, &a.dir, a.config.clone());
        o.ruta_env = a.dir.join(".env");
        o
    };
    let relevo = cerrojo::tomar_relevo(&a.dir.join("data")).unwrap();
    let Err(e) = Demonio::arrancar(opciones()) else {
        panic!("no debía arrancar con un relevo en curso");
    };
    assert!(matches!(e, ErrorDemonio::Arranque(_)), "{e}");
    assert!(e.mensaje().contains("relevo desde la 4.x en curso"), "{e}");
    assert!(
        a.log().contains("relevo desde la 4.x en curso"),
        "{}",
        a.log()
    );
    assert!(!a.bd.exists(), "la base no se abre ni se crea");
    assert!(!a.ruta_testigo().exists());
    drop(relevo);
    let d = Demonio::arrancar(opciones()).unwrap();
    assert!(a.bd.exists());
    d.apagar("fin de la prueba");
}
