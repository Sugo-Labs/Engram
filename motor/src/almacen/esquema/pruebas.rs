//! Pruebas del esquema (especificación §10): una base nueva de Rust es igual a una de Node 4.22
//! (sin `vec0`), las bases de etiquetas viejas quedan igual que tras el `openDatabase` de la 4.22,
//! idempotencia, y rechazo de ficheros ajenos, de esquema futuro y no SQLite.
//!
//! La referencia es `tests/datos/esquema_node.json`, que genera `tests/datos/gen_esquema.mjs` con
//! el `openDatabase` real de Node: estas pruebas NO necesitan Node. Para cada caso se reconstruye
//! la base vieja desde su volcado (DDL + filas), se pasa por `preparar` + `arreglos::aplicar` y se
//! compara con lo que dejó Node: `user_version`, `sqlite_schema` normalizado, `sqlite_sequence` y
//! recuento y huella de cada tabla de datos.

use super::huella::{
    esquema_normalizado, huella_esquema, huella_tabla, huellas_de_tablas, normalizar_sql,
    secuencias,
};
use super::*;
use crate::almacen::pruebas_comunes::{abrir, construir_desde_volcado, leer_referencia, Carpeta};
use crate::almacen::sqlite::{Conexion, ModoApertura, Sincronizacion};
use crate::cifra::hex_codificar;
use crate::error::ClaseSqlite;
use crate::json::Valor as Json;

fn vectores() -> Json {
    leer_referencia("esquema_node.json")
}

fn casos(v: &Json) -> &[Json] {
    v.campo("casos").unwrap().como_lista().unwrap()
}

/// Reconstruye una base vieja de Node desde su volcado y le pone su `user_version`.
fn construir_vieja(c: &Conexion, fixture: &Json) {
    construir_desde_volcado(c, fixture);
    fijar_version(
        c,
        fixture
            .campo("user_version")
            .unwrap()
            .como_numero()
            .unwrap() as u32,
    )
    .unwrap();
}

/// Compara el estado de `c` con lo que dejó Node (`esperado` de un caso).
fn comparar(c: &Conexion, esperado: &Json, nombre: &str) {
    assert_eq!(
        leer_version(c).unwrap() as f64,
        esperado
            .campo("user_version")
            .unwrap()
            .como_numero()
            .unwrap(),
        "{nombre}: user_version"
    );

    let real: Vec<String> = esquema_normalizado(c)
        .unwrap()
        .iter()
        .map(|e| {
            format!(
                "{}|{}|{}|{}",
                e.tipo,
                e.nombre,
                e.tabla,
                e.sql.as_deref().unwrap_or("<NULL>")
            )
        })
        .collect();
    let node: Vec<String> = esperado
        .campo("esquema")
        .unwrap()
        .como_lista()
        .unwrap()
        .iter()
        .map(|e| {
            let e = e.como_lista().unwrap();
            let sql = e[3].como_texto().unwrap_or("<NULL>");
            format!(
                "{}|{}|{}|{}",
                e[0].como_texto().unwrap(),
                e[1].como_texto().unwrap(),
                e[2].como_texto().unwrap(),
                sql
            )
        })
        .collect();
    for i in 0..real.len().max(node.len()) {
        assert_eq!(real.get(i), node.get(i), "{nombre}: esquema, entrada {i}");
    }
    assert_eq!(
        hex_codificar(&huella_esquema(c).unwrap()),
        esperado
            .campo("huella_esquema")
            .unwrap()
            .como_texto()
            .unwrap(),
        "{nombre}: huella del esquema"
    );

    let seq: Vec<(String, i64)> = esperado
        .campo("secuencias")
        .unwrap()
        .como_lista()
        .unwrap()
        .iter()
        .map(|p| {
            let p = p.como_lista().unwrap();
            (
                p[0].como_texto().unwrap().to_owned(),
                p[1].como_numero().unwrap() as i64,
            )
        })
        .collect();
    assert_eq!(secuencias(c).unwrap(), seq, "{nombre}: sqlite_sequence");

    let tablas = huellas_de_tablas(c).unwrap();
    let node = esperado.campo("tablas").unwrap().como_lista().unwrap();
    assert_eq!(
        tablas.iter().map(|t| t.tabla).collect::<Vec<_>>(),
        node.iter()
            .map(|t| t.campo("tabla").unwrap().como_texto().unwrap())
            .collect::<Vec<_>>(),
        "{nombre}: tablas de datos presentes"
    );
    for (t, n) in tablas.iter().zip(node) {
        assert_eq!(
            t.filas as f64,
            n.campo("filas").unwrap().como_numero().unwrap(),
            "{nombre}: filas de {}",
            t.tabla
        );
        assert_eq!(
            hex_codificar(&t.huella),
            n.campo("huella").unwrap().como_texto().unwrap(),
            "{nombre}: huella de {}",
            t.tabla
        );
    }
}

/// Integridad completa tras migrar: SQLite, FTS5 (índice = contenido) y claves ajenas.
fn comprobar_integridad(c: &Conexion, nombre: &str) {
    let ok = c
        .preparar("PRAGMA integrity_check")
        .unwrap()
        .una(&[], |f| f.texto(0).map(str::to_owned))
        .unwrap();
    assert_eq!(ok.as_deref(), Some("ok"), "{nombre}: integrity_check");
    c.ejecutar("INSERT INTO memories_fts(memories_fts) VALUES('integrity-check')")
        .unwrap_or_else(|e| panic!("{nombre}: integrity-check de FTS5: {e}"));
    let violaciones = c
        .preparar("PRAGMA foreign_key_check")
        .unwrap()
        .filas(&[], |_| Ok(()))
        .unwrap();
    assert!(violaciones.is_empty(), "{nombre}: claves ajenas violadas");
}

/// Lleva una base al estado de la migración 1 (lo que se compara con Node, que no conoce las tablas
/// de vectores propias) y aplica los arreglos de datos. La migración 2 tiene sus propias pruebas
/// en `pruebas_vectores.rs`.
fn migrar_todo(c: &Conexion) -> (InformeEsquema, arreglos::InformeArreglos) {
    let esquema = preparar_hasta(c, &PERFIL_POR_DEFECTO, 1, true).unwrap();
    let datos = en_transaccion_inmediata(c, arreglos::aplicar).unwrap();
    (esquema, datos)
}

#[test]
fn las_bases_de_rust_quedan_igual_que_tras_el_open_database_de_node() {
    let v = vectores();
    assert!(casos(&v).len() >= 12, "faltan casos en el vector");
    for caso in casos(&v) {
        let nombre = caso.campo("nombre").unwrap().como_texto().unwrap();
        let dir = Carpeta::nueva();
        let c = abrir(&dir.fichero("t.db"));
        if let Some(fixture) = caso.campo("fixture").filter(|f| !f.es_nulo()) {
            construir_vieja(&c, fixture);
        }
        let esperado = caso.campo("esperado").unwrap();
        migrar_todo(&c);
        // El perfil del embebedor (`embed_*`) que las bases viejas traen sellado es cosa del paso de
        // vectores; el generador lo borra del lado de Node antes de calcular la referencia.
        c.ejecutar(r"DELETE FROM corpus_meta WHERE key LIKE 'embed\_%' ESCAPE '\'")
            .unwrap();
        comparar(&c, esperado, nombre);
        comprobar_integridad(&c, nombre);

        // Idempotencia: una segunda pasada no cambia nada y da lo mismo que Node.
        let (esquema, datos) = migrar_todo(&c);
        assert!(
            esquema.migraciones.is_empty(),
            "{nombre}: la 2ª pasada migró"
        );
        assert!(
            esquema.completado.is_some_and(|i| i.es_vacio()),
            "{nombre}: la 2ª pasada cambió el esquema"
        );
        assert_eq!(
            datos,
            arreglos::InformeArreglos::default(),
            "{nombre}: la 2ª pasada tocó datos"
        );
        comparar(&c, esperado, nombre);
    }
}

#[test]
fn una_base_vieja_sin_volteo_recibe_el_volteo_y_una_ya_volteada_no() {
    let v = vectores();
    for caso in casos(&v) {
        let Some(fixture) = caso.campo("fixture").filter(|f| !f.es_nulo()) else {
            continue;
        };
        let nombre = caso.campo("nombre").unwrap().como_texto().unwrap();
        let antes = fixture
            .campo("user_version")
            .unwrap()
            .como_numero()
            .unwrap() as u32;
        let dir = Carpeta::nueva();
        let c = abrir(&dir.fichero("t.db"));
        construir_vieja(&c, fixture);
        let (esquema, _) = migrar_todo(&c);
        assert_eq!(esquema.version_inicial, antes, "{nombre}");
        assert_eq!(esquema.version_final, 1, "{nombre}");
        // Con versión 0 corre la migración 1 (y hay volteo); con 1 solo la reparación, sin volteo.
        assert_eq!(
            esquema.migraciones.len(),
            usize::from(antes == 0),
            "{nombre}"
        );
        assert_eq!(esquema.completado.is_some(), antes == 1, "{nombre}");
        if antes == 1 {
            assert_eq!(
                esquema.completado.unwrap().filas_tocadas,
                0,
                "{nombre}: repisó el volteo"
            );
        }
    }
}

#[test]
fn fichero_vacio_o_inexistente_es_una_base_nueva() {
    let dir = Carpeta::nueva();
    std::fs::write(dir.fichero("vacio.db"), b"").unwrap();
    for nombre in ["vacio.db", "no-existe.db"] {
        let c = abrir(&dir.fichero(nombre));
        let (e, _) = migrar_todo(&c);
        assert_eq!((e.version_inicial, e.version_final), (0, 1), "{nombre}");
        assert_eq!(e.migraciones.len(), 1);
    }
}

#[test]
fn un_fichero_ajeno_se_rechaza_sin_escribir_nada() {
    let dir = Carpeta::nueva();
    let c = abrir(&dir.fichero("ajena.db"));
    c.ejecutar("CREATE TABLE otra_cosa(x); PRAGMA user_version = 7")
        .unwrap();
    let ruta = c.ruta().display().to_string();
    assert_eq!(preparar(&c), Err(ErrorAlmacen::NoEsEngram { ruta }));
    assert!(!existe_tabla(&c, "memories").unwrap());
    assert!(!existe_tabla(&c, "corpus_meta").unwrap());
    assert_eq!(leer_version(&c).unwrap(), 7);
}

#[test]
fn un_esquema_futuro_se_rechaza_sin_tocarlo() {
    let dir = Carpeta::nueva();
    let c = abrir(&dir.fichero("t.db"));
    migrar_todo(&c);
    c.ejecutar("PRAGMA user_version = 9").unwrap();
    let antes = huella_esquema(&c).unwrap();
    assert_eq!(
        preparar(&c),
        Err(ErrorAlmacen::EsquemaFuturo {
            version: 9,
            maxima: VERSION_MAXIMA
        })
    );
    assert_eq!(huella_esquema(&c).unwrap(), antes);
    assert_eq!(leer_version(&c).unwrap(), 9);
}

#[test]
fn un_fichero_que_no_es_sqlite_ni_se_abre() {
    let dir = Carpeta::nueva();
    let ruta = dir.fichero("basura.db");
    std::fs::write(&ruta, "esto no es una base de datos SQLite. ".repeat(200)).unwrap();
    match Conexion::abrir(
        &ruta,
        ModoApertura::LecturaEscritura,
        Sincronizacion::Completa,
    ) {
        Err(ErrorAlmacen::Sqlite(e)) => assert_eq!(e.clase(), ClaseSqlite::Corrupto, "{e}"),
        otro => panic!(
            "se esperaba un error de fichero corrupto, y fue {:?}",
            otro.map(|_| ())
        ),
    }
}

#[test]
fn el_error_en_una_migracion_deshace_todo() {
    let dir = Carpeta::nueva();
    let c = abrir(&dir.fichero("t.db"));
    let r: Result<(), ErrorAlmacen> = en_transaccion_inmediata(&c, |c| {
        base::aplicar(c, 0)?;
        fijar_version(c, 1)?;
        Err(ErrorAlmacen::Migracion {
            paso: "prueba".into(),
            detalle: "fallo forzado".into(),
        })
    });
    assert!(r.is_err());
    assert!(!c.en_transaccion());
    assert!(!existe_tabla(&c, "memories").unwrap());
    assert_eq!(leer_version(&c).unwrap(), 0);
}

#[test]
fn normalizar_sql_colapsa_espacios_y_los_pega_a_los_signos() {
    assert_eq!(
        normalizar_sql("CREATE TABLE t (\n    a  INTEGER ,\n   b TEXT\n)"),
        "CREATE TABLE t(a INTEGER,b TEXT)"
    );
    assert_eq!(normalizar_sql("  x ( y ) z "), "x(y) z");
}

#[test]
fn la_huella_de_tabla_solo_admite_las_de_datos() {
    let dir = Carpeta::nueva();
    let c = abrir(&dir.fichero("t.db"));
    migrar_todo(&c);
    assert!(matches!(
        huella_tabla(&c, "sqlite_master"),
        Err(ErrorAlmacen::Migracion { .. })
    ));
    assert_eq!(huella_tabla(&c, "memories").unwrap().filas, 0);
}
