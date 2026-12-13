//! Pruebas del envoltorio de SQLite (especificación §10): errores tipados, tipos y NULL,
//! BLOB y textos grandes, `BUSY`, caché de sentencias, transacciones y puntos de guardado,
//! funciones de usuario, copia en caliente, versión y opciones de la compilación adoptada.
//!
//! Cada prueba trabaja en su propia carpeta temporal (`pruebas_comunes::Carpeta`), que se borra al terminar (también si falla).

use super::*;
use crate::almacen::pruebas_comunes::Carpeta;
use crate::error::{ClaseSqlite, ErrorSqlite, TipoRestriccion};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

fn abrir(c: &Carpeta) -> Conexion {
    Conexion::abrir(
        &c.fichero("t.db"),
        ModoApertura::LecturaEscritura,
        Sincronizacion::Completa,
    )
    .unwrap()
}

fn texto_de(c: &Conexion, sql: &'static str) -> String {
    c.preparar(sql)
        .unwrap()
        .una(&[], |f| f.texto(0).map(str::to_owned))
        .unwrap()
        .unwrap()
}

fn entero_de(c: &Conexion, sql: &'static str) -> i64 {
    c.preparar(sql)
        .unwrap()
        .una(&[], |f| f.entero(0))
        .unwrap()
        .unwrap()
}

#[test]
fn la_biblioteca_enlazada_es_la_fijada() {
    comprobar_biblioteca().unwrap();
    let c = Carpeta::nueva();
    let con = abrir(&c);
    assert_eq!(texto_de(&con, "SELECT sqlite_version()"), "3.54.1");
    assert!(texto_de(&con, "SELECT sqlite_source_id()").starts_with(
        "2026-10-16 14:45:20 555e07ef33f69a0957d24d8e555b702464a131d6f1607f4c3c1e4551e8e6ca76"
    ));
    assert_eq!(VERSION_FIJADA, 3_054_001);
    assert_eq!(HILOS_FIJADOS, 2);
}

#[test]
fn las_opciones_de_compilacion_son_las_fijadas() {
    let c = Carpeta::nueva();
    let con = abrir(&c);
    let opciones = con
        .preparar("PRAGMA compile_options")
        .unwrap()
        .filas(&[], |f| f.texto(0).map(str::to_owned))
        .unwrap();
    for esperada in [
        "THREADSAFE=2",
        "ENABLE_FTS5",
        "DQS=0",
        "OMIT_LOAD_EXTENSION",
        "ENABLE_API_ARMOR",
        "TEMP_STORE=3",
        "DEFAULT_FOREIGN_KEYS",
    ] {
        assert!(opciones.iter().any(|o| o == esperada), "falta {esperada}");
    }
    // FTS5 y JSON funcionan de verdad, no solo constan.
    con.ejecutar(
        "CREATE VIRTUAL TABLE f USING fts5(a, tokenize = 'unicode61 remove_diacritics 2')",
    )
    .unwrap();
    con.preparar("INSERT INTO f(a) VALUES (?1)")
        .unwrap()
        .ejecutar(&[&"camión rápido"])
        .unwrap();
    let n = con
        .preparar("SELECT count(*) FROM f WHERE f MATCH ?1")
        .unwrap()
        .una(&[&"camion"], |f| f.entero(0))
        .unwrap();
    assert_eq!(n, Some(1));
    assert_eq!(
        entero_de(&con, "SELECT sum(value) FROM json_each('[1,2,3]')"),
        6
    );
}

#[test]
fn la_configuracion_de_la_conexion_es_la_de_la_especificacion() {
    let c = Carpeta::nueva();
    let con = abrir(&c);
    assert!(con.wal_activo());
    assert_eq!(texto_de(&con, "PRAGMA journal_mode"), "wal");
    assert_eq!(entero_de(&con, "PRAGMA foreign_keys"), 1);
    assert_eq!(entero_de(&con, "PRAGMA synchronous"), 2); // FULL
    assert_eq!(entero_de(&con, "PRAGMA cache_size"), -16000);
    assert_eq!(entero_de(&con, "PRAGMA trusted_schema"), 0);
    drop(con);
    let normal = Conexion::abrir(
        &c.fichero("t.db"),
        ModoApertura::LecturaEscritura,
        Sincronizacion::Normal,
    )
    .unwrap();
    assert_eq!(entero_de(&normal, "PRAGMA synchronous"), 1);
}

#[test]
fn el_modo_defensivo_protege_el_esquema_y_solo_se_apaga_a_proposito() {
    let c = Carpeta::nueva();
    let con = abrir(&c);
    con.ejecutar("CREATE TABLE t(a)").unwrap();
    let e = con
        .ejecutar("PRAGMA writable_schema = ON; DELETE FROM sqlite_schema WHERE name = 't'")
        .unwrap_err();
    assert!(e.mensaje.contains("may not be modified"), "{e}");
    con.modo_defensivo(false).unwrap();
    con.esquema_escribible(true).unwrap();
    con.esquema_escribible(false).unwrap();
    con.modo_defensivo(true).unwrap();
}

const TABLA_RESTRICCIONES: &str = "CREATE TABLE padre(id INTEGER PRIMARY KEY, u TEXT UNIQUE, \
    n TEXT NOT NULL DEFAULT 'x', c INTEGER CHECK (c IS NULL OR c > 0)); \
    CREATE TABLE hija(id INTEGER PRIMARY KEY, p INTEGER REFERENCES padre(id) ON DELETE CASCADE)";

#[test]
fn los_errores_de_restriccion_salen_tipados() {
    let c = Carpeta::nueva();
    let con = abrir(&c);
    con.ejecutar(TABLA_RESTRICCIONES).unwrap();
    con.preparar("INSERT INTO padre(id, u) VALUES (1, 'a')")
        .unwrap()
        .ejecutar(&[])
        .unwrap();
    let caso =
        |sql: &'static str, p: &[&dyn Ligable]| con.preparar(sql).unwrap().ejecutar(p).unwrap_err();
    let unica = caso("INSERT INTO padre(id, u) VALUES (2, 'a')", &[]);
    assert_eq!(
        unica.clase(),
        ClaseSqlite::Restriccion(TipoRestriccion::Unica)
    );
    assert_eq!(unica.codigo, ffi::SQLITE_CONSTRAINT_UNIQUE);
    assert_eq!(
        unica.sentencia,
        Some("INSERT INTO padre(id, u) VALUES (2, 'a')")
    );
    assert_eq!(
        caso("INSERT INTO padre(id, u) VALUES (1, 'b')", &[]).clase(),
        ClaseSqlite::Restriccion(TipoRestriccion::ClavePrimaria)
    );
    assert_eq!(
        caso("INSERT INTO hija(p) VALUES (99)", &[]).clase(),
        ClaseSqlite::Restriccion(TipoRestriccion::ClaveAjena)
    );
    assert_eq!(
        caso("INSERT INTO padre(id, c) VALUES (3, 0)", &[]).clase(),
        ClaseSqlite::Restriccion(TipoRestriccion::Comprobacion)
    );
    assert_eq!(
        caso("INSERT INTO padre(id, n) VALUES (4, ?1)", &[&Nulo]).clase(),
        ClaseSqlite::Restriccion(TipoRestriccion::NoNula)
    );
    // La cascada funciona porque las claves ajenas están activas.
    con.preparar("INSERT INTO hija(p) VALUES (1)")
        .unwrap()
        .ejecutar(&[])
        .unwrap();
    con.preparar("DELETE FROM padre WHERE id = 1")
        .unwrap()
        .ejecutar(&[])
        .unwrap();
    assert_eq!(entero_de(&con, "SELECT count(*) FROM hija"), 0);
}

#[test]
fn la_clasificacion_usa_los_codigos_de_la_cabecera() {
    let e = |codigo| ErrorSqlite {
        codigo,
        mensaje: String::new(),
        sentencia: None,
    };
    assert_eq!(e(ffi::SQLITE_BUSY).clase(), ClaseSqlite::Ocupado);
    assert_eq!(e(ffi::SQLITE_LOCKED).clase(), ClaseSqlite::Ocupado);
    assert_eq!(e(ffi::SQLITE_FULL).clase(), ClaseSqlite::Lleno);
    assert_eq!(e(ffi::SQLITE_READONLY).clase(), ClaseSqlite::SoloLectura);
    assert_eq!(e(ffi::SQLITE_CORRUPT).clase(), ClaseSqlite::Corrupto);
    assert_eq!(e(ffi::SQLITE_NOTADB).clase(), ClaseSqlite::Corrupto);
    assert_eq!(e(ffi::SQLITE_ERROR).clase(), ClaseSqlite::Otro);
    assert_eq!(
        e(ffi::SQLITE_CONSTRAINT).clase(),
        ClaseSqlite::Restriccion(TipoRestriccion::Otra)
    );
    for (codigo, tipo) in [
        (ffi::SQLITE_CONSTRAINT_UNIQUE, TipoRestriccion::Unica),
        (
            ffi::SQLITE_CONSTRAINT_FOREIGNKEY,
            TipoRestriccion::ClaveAjena,
        ),
        (ffi::SQLITE_CONSTRAINT_CHECK, TipoRestriccion::Comprobacion),
        (ffi::SQLITE_CONSTRAINT_NOTNULL, TipoRestriccion::NoNula),
        (
            ffi::SQLITE_CONSTRAINT_PRIMARYKEY,
            TipoRestriccion::ClavePrimaria,
        ),
    ] {
        assert_eq!(e(codigo).clase(), ClaseSqlite::Restriccion(tipo));
    }
}

#[test]
fn tipos_nulos_y_lecturas_estrictas() {
    let c = Carpeta::nueva();
    let con = abrir(&c);
    con.ejecutar("CREATE TABLE t(id INTEGER PRIMARY KEY, i INTEGER, r REAL, s TEXT, b BLOB)")
        .unwrap();
    con.preparar("INSERT INTO t(id, i, r, s, b) VALUES (1, ?1, ?2, ?3, ?4)")
        .unwrap()
        .ejecutar(&[&7_i64, &2.5_f64, &Some("hola"), &Nulo])
        .unwrap();
    con.preparar("INSERT INTO t(id, i, r, s, b) VALUES (2, ?1, ?2, ?3, ?4)")
        .unwrap()
        .ejecutar(&[&None::<i64>, &None::<f64>, &None::<&str>, &None::<&[u8]>])
        .unwrap();
    assert_eq!(con.ultimo_id(), 2);
    assert_eq!(con.cambios(), 1);

    let filas = con
        .preparar("SELECT i, r, s, b FROM t ORDER BY id")
        .unwrap()
        .filas(&[], |f| {
            assert_eq!(f.columnas(), 4);
            Ok((
                f.opcional(0, |f, i| f.entero(i))?,
                f.opcional(1, |f, i| f.numero(i))?,
                f.opcional(2, |f, i| f.texto(i).map(str::to_owned))?,
                f.es_nulo(3)?,
                f.nombre(2)?.to_owned(),
            ))
        })
        .unwrap();
    assert_eq!(
        filas[0],
        (Some(7), Some(2.5), Some("hola".into()), true, "s".into())
    );
    assert_eq!(filas[1], (None, None, None, true, "s".into()));

    // Lecturas estrictas: otro tipo es un error tipado, no una conversión silenciosa.
    let e = con
        .preparar("SELECT s FROM t WHERE id = 1")
        .unwrap()
        .una(&[], |f| f.entero(0))
        .unwrap_err();
    assert!(
        e.mensaje.contains("INTEGER") && e.mensaje.contains("TEXT"),
        "{e}"
    );
    let e = con
        .preparar("SELECT i FROM t WHERE id = 2")
        .unwrap()
        .una(&[], |f| f.entero(0))
        .unwrap_err();
    assert!(e.mensaje.contains("NULL"), "{e}");
    let e = con
        .preparar("SELECT i FROM t WHERE id = 1")
        .unwrap()
        .una(&[], |f| f.entero(3))
        .unwrap_err();
    assert_eq!(e.codigo, ffi::SQLITE_RANGE);
    // `numero` acepta INTEGER y REAL como el `Number` de JavaScript.
    let n = con
        .preparar("SELECT i FROM t WHERE id = 1")
        .unwrap()
        .una(&[], |f| f.numero(0))
        .unwrap();
    assert_eq!(n, Some(7.0));
    // `valor` conserva el tipo dinámico.
    let v = con
        .preparar("SELECT 1, 2.5, 'x', x'0102', NULL")
        .unwrap()
        .una(&[], |f| {
            (0..5).map(|i| f.valor(i)).collect::<Result<Vec<_>, _>>()
        })
        .unwrap()
        .unwrap();
    assert_eq!(
        v,
        vec![
            Valor::Entero(1),
            Valor::Real(2.5),
            Valor::Texto("x".into()),
            Valor::Bytes(vec![1, 2]),
            Valor::Nulo
        ]
    );
}

#[test]
fn los_numeros_de_javascript_se_ligan_como_real() {
    let c = Carpeta::nueva();
    let con = abrir(&c);
    // Con `REAL` la división es real; con `INTEGER` sería entera (0). Es la paridad con Node.
    let como_js = con
        .preparar("SELECT ?1 / 1000")
        .unwrap()
        .una(&[&NumeroJs::from(5_i64)], |f| f.valor(0))
        .unwrap();
    assert_eq!(como_js, Some(Valor::Real(0.005)));
    let como_entero = con
        .preparar("SELECT ?1 / 1000")
        .unwrap()
        .una(&[&5_i64], |f| f.valor(0))
        .unwrap();
    assert_eq!(como_entero, Some(Valor::Entero(0)));
}

#[test]
fn utf8_invalido_blobs_y_textos_grandes() {
    let c = Carpeta::nueva();
    let con = abrir(&c);
    con.ejecutar("CREATE TABLE t(id INTEGER PRIMARY KEY, s TEXT, b BLOB)")
        .unwrap();
    // Un texto con un byte que no es UTF-8: error tipado al leerlo, sin pánico.
    con.ejecutar("INSERT INTO t(id, s) VALUES (1, CAST(x'ff' AS TEXT))")
        .unwrap();
    let e = con
        .preparar("SELECT s FROM t WHERE id = 1")
        .unwrap()
        .una(&[], |f| f.texto(0).map(str::to_owned))
        .unwrap_err();
    assert!(e.mensaje.contains("UTF-8"), "{e}");

    // BLOB de 4 KiB con todos los valores de byte, ida y vuelta.
    let blob: Vec<u8> = (0..4096).map(|i| (i % 256) as u8).collect();
    // Texto de 1 MiB con un NUL en medio (se liga con longitud, no con terminador).
    let largo = format!("{}\0{}", "á".repeat(300_000), "z".repeat(400_000));
    con.preparar("INSERT INTO t(id, s, b) VALUES (2, ?1, ?2)")
        .unwrap()
        .ejecutar(&[&largo.as_str(), &blob.as_slice()])
        .unwrap();
    let (s, b) = con
        .preparar("SELECT s, b FROM t WHERE id = 2")
        .unwrap()
        .una(&[], |f| Ok((f.texto(0)?.to_owned(), f.bytes(1)?.to_vec())))
        .unwrap()
        .unwrap();
    assert_eq!(s, largo);
    assert_eq!(b, blob);

    // Vacíos: el texto vacío no es NULL y el BLOB vacío tampoco.
    con.preparar("INSERT INTO t(id, s, b) VALUES (3, ?1, ?2)")
        .unwrap()
        .ejecutar(&[&"", &Vec::<u8>::new()])
        .unwrap();
    let vacios = con
        .preparar("SELECT typeof(s), typeof(b), length(b) FROM t WHERE id = 3")
        .unwrap()
        .una(&[], |f| {
            Ok((f.texto(0)?.to_owned(), f.texto(1)?.to_owned(), f.entero(2)?))
        })
        .unwrap()
        .unwrap();
    assert_eq!(vacios, ("text".into(), "blob".into(), 0));
    let v = con
        .preparar("SELECT b FROM t WHERE id = 3")
        .unwrap()
        .una(&[], |f| f.bytes(0).map(<[u8]>::to_vec))
        .unwrap();
    assert_eq!(v, Some(vec![]));
}

#[test]
fn el_numero_de_parametros_debe_cuadrar_y_el_sql_debe_ser_una_sentencia() {
    let c = Carpeta::nueva();
    let con = abrir(&c);
    con.ejecutar("CREATE TABLE t(a)").unwrap();
    let e = con
        .preparar("INSERT INTO t VALUES (?1)")
        .unwrap()
        .ejecutar(&[])
        .unwrap_err();
    assert_eq!(e.codigo, ffi::SQLITE_RANGE);
    let e = con
        .preparar("INSERT INTO t VALUES (?1)")
        .unwrap()
        .ejecutar(&[&1_i64, &2_i64])
        .unwrap_err();
    assert_eq!(e.codigo, ffi::SQLITE_RANGE);
    assert!(con.preparar("SELECT 1; SELECT 2").is_err());
    assert!(con.preparar("SELECT 1;  ").is_ok());
    assert!(con.preparar("-- nada").is_err());
    assert_eq!(
        con.preparar("SELEC 1").err().unwrap().clase(),
        ClaseSqlite::Otro
    );
}

#[test]
fn la_cache_sirve_la_misma_sentencia_dos_veces_a_la_vez() {
    let c = Carpeta::nueva();
    let con = abrir(&c);
    con.ejecutar("CREATE TABLE t(a INTEGER); INSERT INTO t VALUES (1), (2), (3)")
        .unwrap();
    const SQL: &str = "SELECT a FROM t WHERE a >= ?1 ORDER BY a";
    // Consulta anidada: la misma sentencia en uso por fuera y por dentro.
    let mut fuera = con.preparar(SQL).unwrap();
    let total = fuera
        .filas(&[&1_i64], |f| {
            let a = f.entero(0)?;
            let dentro = con
                .preparar(SQL)
                .unwrap()
                .filas(&[&a], |g| g.entero(0))
                .unwrap();
            Ok(dentro.len() as i64)
        })
        .unwrap();
    assert_eq!(total, vec![3, 2, 1]);
    drop(fuera);
    // Se reutiliza tras soltarla y sigue dando lo mismo.
    for _ in 0..10 {
        let v = con
            .preparar(SQL)
            .unwrap()
            .filas(&[&2_i64], |f| f.entero(0))
            .unwrap();
        assert_eq!(v, vec![2, 3]);
    }
}

#[test]
fn cerrar_con_la_cache_llena_libera_el_fichero() {
    let c = Carpeta::nueva();
    let con = abrir(&c);
    con.ejecutar("CREATE TABLE t(a)").unwrap();
    // Seis copias vivas a la vez de la misma sentencia (más que `MAX_INACTIVAS`) y varias
    // distintas: al soltarlas, la caché guarda unas y finaliza el resto.
    let mut vivas = Vec::new();
    for _ in 0..6 {
        vivas.push(con.preparar("SELECT a FROM t").unwrap());
    }
    vivas.push(con.preparar("SELECT count(*) FROM t").unwrap());
    vivas.push(con.preparar("INSERT INTO t VALUES (?1)").unwrap());
    drop(vivas);
    con.preparar("INSERT INTO t VALUES (?1)")
        .unwrap()
        .ejecutar(&[&1_i64])
        .unwrap();
    drop(con);
    // Si algo quedara sin cerrar, Windows no dejaría borrar el fichero.
    std::fs::remove_file(c.fichero("t.db")).unwrap();
}

#[test]
fn transacciones_y_puntos_de_guardado() {
    let c = Carpeta::nueva();
    let con = abrir(&c);
    con.ejecutar("CREATE TABLE t(a INTEGER)").unwrap();
    let poner = |n: i64| {
        con.preparar("INSERT INTO t VALUES (?1)")
            .unwrap()
            .ejecutar(&[&n])
            .unwrap()
    };
    assert!(!con.en_transaccion());
    con.iniciar(TipoTransaccion::Inmediata).unwrap();
    assert!(con.en_transaccion());
    poner(1);
    let p = con.punto().unwrap();
    poner(2);
    con.volver_al_punto(p).unwrap();
    let p = con.punto().unwrap();
    poner(3);
    con.liberar_punto(p).unwrap();
    con.confirmar().unwrap();
    assert!(!con.en_transaccion());
    let v = con
        .preparar("SELECT a FROM t ORDER BY a")
        .unwrap()
        .filas(&[], |f| f.entero(0))
        .unwrap();
    assert_eq!(v, vec![1, 3]);

    con.iniciar(TipoTransaccion::Diferida).unwrap();
    poner(9);
    con.deshacer().unwrap();
    assert_eq!(entero_de(&con, "SELECT count(*) FROM t"), 2);

    // Un punto fuera de transacción abre una implícita y `volver_al_punto` la cierra.
    let p = con.punto().unwrap();
    poner(8);
    con.volver_al_punto(p).unwrap();
    assert!(!con.en_transaccion());
    assert_eq!(entero_de(&con, "SELECT count(*) FROM t"), 2);
}

#[test]
fn una_base_ocupada_da_ocupado_y_la_espera_funciona() {
    let c = Carpeta::nueva();
    let a = abrir(&c);
    a.ejecutar("CREATE TABLE t(a)").unwrap();
    let b = abrir(&c);
    a.iniciar(TipoTransaccion::Inmediata).unwrap();
    b.fijar_espera_ocupado(50).unwrap();
    let e = b.iniciar(TipoTransaccion::Inmediata).unwrap_err();
    assert_eq!(e.clase(), ClaseSqlite::Ocupado);

    // Con espera larga, el segundo escritor aguanta a que el primero termine (otro hilo).
    b.fijar_espera_ocupado(3000).unwrap();
    let hilo = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(150));
        a.confirmar().unwrap();
        a
    });
    b.iniciar(TipoTransaccion::Inmediata).unwrap();
    b.confirmar().unwrap();
    drop(hilo.join().unwrap());
}

#[test]
fn solo_lectura_no_escribe() {
    let c = Carpeta::nueva();
    let rw = abrir(&c);
    rw.ejecutar("CREATE TABLE t(a)").unwrap();
    let ro = Conexion::abrir(
        &c.fichero("t.db"),
        ModoApertura::SoloLectura,
        Sincronizacion::Completa,
    )
    .unwrap();
    assert!(ro.wal_activo());
    let e = ro
        .preparar("INSERT INTO t VALUES (1)")
        .unwrap()
        .ejecutar(&[])
        .unwrap_err();
    assert_eq!(e.clase(), ClaseSqlite::SoloLectura);
    // Y un fichero inexistente no se crea en solo lectura.
    assert!(Conexion::abrir(
        &c.fichero("no-existe.db"),
        ModoApertura::SoloLectura,
        Sincronizacion::Completa
    )
    .is_err());
    assert!(!c.fichero("no-existe.db").exists());
}

#[test]
fn una_ruta_que_no_es_utf8_se_rechaza() {
    #[cfg(unix)]
    let nombre = {
        use std::os::unix::ffi::OsStrExt;
        std::ffi::OsStr::from_bytes(&[b'a', 0xff]).to_owned()
    };
    #[cfg(windows)]
    let nombre = {
        use std::os::windows::ffi::OsStringExt;
        std::ffi::OsString::from_wide(&[0x61, 0xD800])
    };
    let c = Carpeta::nueva();
    let e = Conexion::abrir(
        &c.fichero(nombre),
        ModoApertura::LecturaEscritura,
        Sincronizacion::Completa,
    )
    .err()
    .unwrap();
    assert!(e.to_string().contains("UTF-8"), "{e}");
}

fn doble(args: &[ValorSql<'_>]) -> Result<Valor, String> {
    match args {
        [ValorSql::Entero(n)] => Ok(Valor::Entero(n * 2)),
        [ValorSql::Real(n)] => Ok(Valor::Real(n * 2.0)),
        [ValorSql::Texto(t)] => Ok(Valor::Texto(format!("{t}{t}"))),
        [ValorSql::Nulo] => Ok(Valor::Nulo),
        _ => Err("argumentos inesperados".into()),
    }
}

fn siempre_error(_: &[ValorSql<'_>]) -> Result<Valor, String> {
    Err("fallo a propósito".into())
}

fn entra_en_panico(_: &[ValorSql<'_>]) -> Result<Valor, String> {
    panic!("pánico a propósito");
}

#[test]
fn funciones_de_usuario() {
    let c = Carpeta::nueva();
    let con = abrir(&c);
    con.registrar_funcion(c"doble", 1, doble).unwrap();
    con.registrar_funcion(c"malo", 1, siempre_error).unwrap();
    con.registrar_funcion(c"pan", 0, entra_en_panico).unwrap();
    let valor = |sql: &'static str| {
        con.preparar(sql)
            .unwrap()
            .una(&[], |f| f.valor(0))
            .unwrap()
            .unwrap()
    };
    assert_eq!(valor("SELECT doble(21)"), Valor::Entero(42));
    assert_eq!(valor("SELECT doble(1.5)"), Valor::Real(3.0));
    assert_eq!(valor("SELECT doble('ab')"), Valor::Texto("abab".into()));
    assert_eq!(valor("SELECT doble(NULL)"), Valor::Nulo);
    // Un error de la función es un error de la sentencia, con su mensaje.
    let e = con
        .preparar("SELECT malo(1)")
        .unwrap()
        .una(&[], |f| f.valor(0))
        .unwrap_err();
    assert!(e.mensaje.contains("fallo a propósito"), "{e}");
    // Un pánico no cruza a C: se convierte en error y el proceso sigue vivo.
    let e = con
        .preparar("SELECT pan()")
        .unwrap()
        .una(&[], |f| f.valor(0))
        .unwrap_err();
    assert!(e.mensaje.contains("pánico"), "{e}");
    // Un BLOB como argumento no está soportado: error, no comportamiento indefinido.
    let e = con
        .preparar("SELECT doble(x'00')")
        .unwrap()
        .una(&[], |f| f.valor(0))
        .unwrap_err();
    assert!(e.mensaje.contains("BLOB"), "{e}");
    // Reemplazar una función registrada libera sus datos antiguos sin problema.
    con.registrar_funcion(c"doble", 1, siempre_error).unwrap();
    assert!(con
        .preparar("SELECT doble(1)")
        .unwrap()
        .una(&[], |f| f.valor(0))
        .is_err());
}

#[test]
fn engram_match_key_viene_registrada() {
    let c = Carpeta::nueva();
    let con = abrir(&c);
    let clave = |sql: &'static str| {
        con.preparar(sql)
            .unwrap()
            .una(&[], |f| f.valor(0))
            .unwrap()
            .unwrap()
    };
    assert_eq!(
        clave("SELECT engram_match_key('  Camión   ÑU ')"),
        Valor::Texto("camion nu".into())
    );
    assert_eq!(clave("SELECT engram_match_key(NULL)"), Valor::Nulo);
    // Con `trusted_schema = OFF` (inocua) también vale dentro de una columna generada.
    con.ejecutar("CREATE TABLE t(s TEXT, k TEXT AS (engram_match_key(s)))")
        .unwrap();
}

#[test]
fn data_version_solo_cambia_con_escrituras_ajenas() {
    let c = Carpeta::nueva();
    let a = abrir(&c);
    a.ejecutar("CREATE TABLE t(a)").unwrap();
    let b = abrir(&c);
    let v0 = a.version_de_datos().unwrap();
    a.preparar("INSERT INTO t VALUES (1)")
        .unwrap()
        .ejecutar(&[])
        .unwrap();
    assert_eq!(
        a.version_de_datos().unwrap(),
        v0,
        "las escrituras propias no la mueven"
    );
    b.preparar("INSERT INTO t VALUES (2)")
        .unwrap()
        .ejecutar(&[])
        .unwrap();
    assert_ne!(a.version_de_datos().unwrap(), v0);
}

#[test]
fn punto_de_control_trunca_el_wal() {
    let c = Carpeta::nueva();
    let con = abrir(&c);
    con.ejecutar("CREATE TABLE t(a)").unwrap();
    for _ in 0..50 {
        con.preparar("INSERT INTO t VALUES (?1)")
            .unwrap()
            .ejecutar(&[&"relleno relleno relleno"])
            .unwrap();
    }
    // Una lectura terminada no debe impedir el punto de control (las sentencias se reinician).
    let n = con
        .preparar("SELECT a FROM t")
        .unwrap()
        .filas(&[], |f| f.texto(0).map(str::to_owned))
        .unwrap()
        .len();
    assert_eq!(n, 50);
    con.punto_de_control(ModoPuntoControl::Truncar).unwrap();
    let wal = c.fichero("t.db-wal");
    assert_eq!(std::fs::metadata(wal).map(|m| m.len()).unwrap_or(0), 0);
}

#[test]
fn copia_en_caliente_con_un_escritor_activo() {
    let c = Carpeta::nueva();
    let con = abrir(&c);
    con.ejecutar("CREATE TABLE t(id INTEGER PRIMARY KEY, n INTEGER, s TEXT)")
        .unwrap();
    con.iniciar(TipoTransaccion::Inmediata).unwrap();
    for i in 0..2000_i64 {
        con.preparar("INSERT INTO t(n, s) VALUES (?1, ?2)")
            .unwrap()
            .ejecutar(&[&i, &"x".repeat(200).as_str()])
            .unwrap();
    }
    con.confirmar().unwrap();

    // Otro hilo escribe sin parar durante la copia, con su propia conexión.
    let parar = Arc::new(AtomicBool::new(false));
    let escritas = Arc::new(AtomicUsize::new(0));
    let ruta = c.fichero("t.db");
    let (p, e, r) = (Arc::clone(&parar), Arc::clone(&escritas), ruta.clone());
    let escritor = std::thread::spawn(move || {
        let w =
            Conexion::abrir(&r, ModoApertura::LecturaEscritura, Sincronizacion::Normal).unwrap();
        while !p.load(Ordering::Relaxed) {
            w.preparar("INSERT INTO t(n, s) VALUES (-1, ?1)")
                .unwrap()
                .ejecutar(&[&"y"])
                .unwrap();
            e.fetch_add(1, Ordering::Relaxed);
        }
    });
    // Se copia solo cuando el escritor ya está escribiendo (con la máquina cargada tarda en
    // arrancar y la prueba no probaría nada).
    let limite = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while escritas.load(Ordering::Relaxed) == 0 {
        assert!(std::time::Instant::now() < limite, "el escritor no arrancó");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let destino = c.fichero("copia.db");
    con.copiar_a(&destino).unwrap();
    parar.store(true, Ordering::Relaxed);
    escritor.join().unwrap();
    assert!(escritas.load(Ordering::Relaxed) > 0);

    let copia = Conexion::abrir(
        &destino,
        ModoApertura::SoloLectura,
        Sincronizacion::Completa,
    )
    .unwrap();
    assert_eq!(texto_de(&copia, "PRAGMA integrity_check"), "ok");
    let (viejas, total): (i64, i64) = copia
        .preparar("SELECT count(*) FILTER (WHERE n >= 0), count(*) FROM t")
        .unwrap()
        .una(&[], |f| Ok((f.entero(0)?, f.entero(1)?)))
        .unwrap()
        .unwrap();
    // Instantánea coherente: las 2.000 filas anteriores están todas, y lo que el escritor
    // añadió es una parte consistente (las `n = -1` forman un prefijo contiguo).
    assert_eq!(viejas, 2000);
    assert!(total >= 2000);
    let max_id = entero_de(&copia, "SELECT max(id) FROM t");
    assert_eq!(max_id, total, "sin huecos: la copia es una instantánea");
}

#[test]
fn copiar_a_una_ruta_imposible_falla_sin_dejar_nada_abierto() {
    let c = Carpeta::nueva();
    let con = abrir(&c);
    con.ejecutar("CREATE TABLE t(a)").unwrap();
    let e = con
        .copiar_a(&c.fichero("no-existe").join("dentro").join("c.db"))
        .unwrap_err();
    assert_eq!(e.codigo & 0xFF, ffi::SQLITE_CANTOPEN);
}
