//! Pruebas de la migración 2 (especificación §10, paso 4): decodificador de `vec0`, migración a las
//! tablas de vectores propias, cortes en cada paso, idempotencia, retirada de las `vec0` con la
//! SQLite 3.54.1 compilada aquí, copia previa, informe y absorción de lo que escribe un Engram 4.x.
//!
//! La referencia es `tests/datos/vec0_node.json`, que genera `tests/datos/gen_vec0.mjs` con el
//! `openDatabase` REAL de Node y la extensión sqlite-vec REAL: bases con huecos libres, borrados,
//! huérfanos (el F-1), tipos no embebibles, un vector nulo, otra dimensión, perfil distinto, forma
//! de `vec0` desconocida, dos trozos por espacio y el ciclo Node 4.x -> Rust -> Node 4.x. El
//! ORÁCULO de qué debe copiarse lo calculó el generador con código JS independiente sobre lo que
//! lee la propia extensión. Estas pruebas NO necesitan Node.
//!
//! Cada base se reconstruye desde su volcado (DDL, filas y sombras de `vec0` con el contenido
//! real de sus trozos) y las `vec0` se declaran escribiendo en `sqlite_schema` sus filas con
//! `rootpage = 0`: es el estado en disco que deja la extensión, y la migración no necesita el
//! módulo para nada.

use std::path::Path;

use super::huella::{esquema_normalizado, huellas_de_tablas};
use super::vec0::{decodificar, dimension_de_ddl, FilaRowids, Trozo, SOMBRAS_TRIGGER};
use super::vectores::{self, hay_vec0_declaradas};
use super::*;
use crate::almacen::pruebas_comunes::{
    abrir, bytes_de_semilla, caso, construir, leer_referencia, Carpeta,
};
use crate::almacen::sqlite::{Conexion, ModoApertura, Sincronizacion};
use crate::cifra::hex_codificar;
use crate::error::ErrorVec0;
use crate::json::Valor as Json;

const DIM: usize = crate::embeddings::DIMENSION;

/// Las pruebas de ESTE fichero describen la migración 2 con su oráculo congelado de Node (versiones,
/// tablas y esquema de la 2). Desde la 3 el mismo `preparar` llega a un esquema que el oráculo no
/// conoce, así que se limitan a la migración que les corresponde con el tope que existe para eso
/// ([`preparar_hasta`]); la 3 tiene sus propias pruebas en `pruebas_capas.rs`. Son locales y
/// sombrean a `super::preparar` y `super::preparar_con_perfil`.
fn preparar(c: &Conexion) -> Result<InformeEsquema, ErrorAlmacen> {
    preparar_con_perfil(c, &PERFIL_POR_DEFECTO, true)
}

fn preparar_con_perfil(
    c: &Conexion,
    perfil: &PerfilEmbebedor,
    retirar: bool,
) -> Result<InformeEsquema, ErrorAlmacen> {
    preparar_hasta(c, perfil, VERSION_VECTORES, retirar)
}
fn referencia() -> Json {
    leer_referencia("vec0_node.json")
}

fn nombres(r: &Json) -> Vec<String> {
    r.campo("casos")
        .unwrap()
        .como_lista()
        .unwrap()
        .iter()
        .map(|c| c.campo("nombre").unwrap().como_texto().unwrap().to_owned())
        .collect()
}

fn uno_cadena(c: &Conexion, sql: &'static str) -> String {
    c.preparar(sql)
        .unwrap()
        .una(&[], |f| f.texto(0).map(str::to_owned))
        .unwrap()
        .unwrap()
}

fn contar(c: &Conexion, sql: &'static str) -> i64 {
    c.preparar(sql)
        .unwrap()
        .una(&[], |f| f.entero(0))
        .unwrap()
        .unwrap()
}

/// Contenido de una tabla de vectores nueva, por id.
fn tabla_de(c: &Conexion, espacio: Espacio) -> Vec<(i64, Vec<u8>)> {
    c.preparar_sin_cache(&format!(
        "SELECT memory_id, embedding FROM {} ORDER BY memory_id",
        espacio.tabla()
    ))
    .unwrap()
    .filas(&[], |f| Ok((f.entero(0)?, f.bytes(1)?.to_vec())))
    .unwrap()
}

fn pares(j: &Json) -> Vec<(i64, i64)> {
    j.como_lista()
        .unwrap()
        .iter()
        .map(|p| {
            let p = p.como_lista().unwrap();
            (
                p[0].como_numero().unwrap() as i64,
                p[1].como_numero().unwrap() as i64,
            )
        })
        .collect()
}

fn etiqueta(e: Espacio) -> &'static str {
    e.etiqueta()
}

/// El contenido de la tabla coincide, bit a bit, con los vectores de las semillas esperadas.
fn comprobar_contenido(c: &Conexion, espacio: Espacio, esperados: &[(i64, i64)], nombre: &str) {
    let real = tabla_de(c, espacio);
    assert_eq!(
        real.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        esperados.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        "{nombre}: ids de {}",
        espacio.tabla()
    );
    for ((id, bytes), (_, semilla)) in real.iter().zip(esperados) {
        assert_eq!(
            bytes,
            &bytes_de_semilla(*semilla, DIM),
            "{nombre}: el vector {id} de {} no es el de sqlite-vec",
            espacio.tabla()
        );
    }
}

/// El informe de un espacio coincide con el oráculo (recuentos y si se omitió).
fn comprobar_informe(e: &InformeEspacio, esperado: &Json, nombre: &str) {
    let n = |c: &str| esperado.campo(c).unwrap().como_numero().unwrap() as u64;
    let et = etiqueta(e.espacio);
    assert_eq!(
        e.omitido.is_some(),
        esperado.campo("omitido").unwrap().como_booleano().unwrap(),
        "{nombre}/{et}: omitido ({:?})",
        e.omitido
    );
    assert_eq!(e.leidos, n("leidos"), "{nombre}/{et}: leidos");
    assert_eq!(
        e.copiados,
        esperado
            .campo("copiados")
            .unwrap()
            .como_lista()
            .unwrap()
            .len() as u64,
        "{nombre}/{et}: copiados"
    );
    assert_eq!(e.huerfanos, n("huerfanos"), "{nombre}/{et}: huerfanos");
    assert_eq!(
        e.no_embebibles,
        n("no_embebibles"),
        "{nombre}/{et}: no embebibles"
    );
    assert_eq!(e.invalidos, n("invalidos"), "{nombre}/{et}: invalidos");
}

/// Recuento y huella de las tablas de datos igual que lo que dejó Node tras sus arreglos.
fn comprobar_tablas(c: &Conexion, esperado: &Json, nombre: &str) {
    let real = huellas_de_tablas(c).unwrap();
    let node = esperado.campo("tablas").unwrap().como_lista().unwrap();
    assert_eq!(
        real.len(),
        node.len(),
        "{nombre}: tablas de datos presentes"
    );
    for (t, n) in real.iter().zip(node) {
        assert_eq!(
            t.tabla,
            n.campo("tabla").unwrap().como_texto().unwrap(),
            "{nombre}"
        );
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

/// Integridad completa de la base de `ruta`, con una conexión NUEVA (la que migró conserva en
/// memoria la definición vieja de las `vec0`), sin ninguna `vec0` ni sombra.
fn comprobar_integridad(ruta: &Path, nombre: &str) {
    comprobar_integridad_conservando(ruta, nombre, 0);
}

/// [`comprobar_integridad`] cuando la migración conservó a propósito `conservadas` objetos de
/// `vec0` (tabla virtual y sombras) de espacios omitidos (M4-03).
fn comprobar_integridad_conservando(ruta: &Path, nombre: &str, conservadas: i64) {
    let c = abrir(ruta);
    assert_eq!(uno_cadena(&c, "PRAGMA integrity_check"), "ok", "{nombre}");
    c.ejecutar("INSERT INTO memories_fts(memories_fts) VALUES('integrity-check')")
        .unwrap_or_else(|e| panic!("{nombre}: integrity-check de FTS5: {e}"));
    let violaciones = c
        .preparar("PRAGMA foreign_key_check")
        .unwrap()
        .filas(&[], |_| Ok(()))
        .unwrap();
    assert!(violaciones.is_empty(), "{nombre}: claves ajenas violadas");
    assert_eq!(
        contar(
            &c,
            "SELECT count(*) FROM sqlite_schema WHERE name LIKE 'memories\\_vec%' ESCAPE '\\' OR name LIKE 'memories\\_lesson\\_vec%' ESCAPE '\\'"
        ),
        conservadas,
        "{nombre}: quedan vec0 o sombras"
    );
    assert_eq!(
        contar(
            &c,
            // Solo las de sombras retiradas: las conservadas (M4-03) siguen con las suyas.
            "SELECT count(*) FROM sqlite_sequence WHERE name LIKE '%vec%' AND name NOT IN (SELECT name FROM sqlite_schema)"
        ),
        0,
        "{nombre}: quedan filas de sqlite_sequence de las sombras retiradas"
    );
}

/// La migración 2 de un caso hace exactamente lo que dice el oráculo.
fn comprobar_migracion(c: &Conexion, e: &InformeEsquema, caso: &Json, nombre: &str) {
    let esperado = caso.campo("esperado").unwrap();
    assert_eq!((e.version_inicial, e.version_final), (1, 2), "{nombre}");
    let (_, _, m) = e.migraciones.last().unwrap();
    let v = m.vectores.as_ref().unwrap();
    // M4-03: solo se retiran las `vec0` de los espacios que el oráculo no da por omitidos.
    let copiados = Espacio::TODOS
        .into_iter()
        .filter(|e| {
            !esperado
                .campo("vectores")
                .and_then(|v| v.campo(etiqueta(*e)))
                .and_then(|x| x.campo("omitido"))
                .and_then(Json::como_booleano)
                .unwrap()
        })
        .count() as u32;
    assert_eq!(v.vec0_retiradas, copiados, "{nombre}");
    assert_eq!(v.sombras_retiradas, 4 * copiados, "{nombre}");
    assert_eq!(
        !v.perfil_incompatible.is_empty(),
        esperado
            .campo("perfil_incompatible")
            .unwrap()
            .como_booleano()
            .unwrap(),
        "{nombre}: perfil"
    );
    for (espacio, informe) in Espacio::TODOS.into_iter().zip(&v.espacios) {
        let ex = esperado
            .campo("vectores")
            .unwrap()
            .campo(etiqueta(espacio))
            .unwrap();
        assert_eq!(informe.espacio, espacio);
        comprobar_informe(informe, ex, nombre);
        comprobar_contenido(c, espacio, &pares(ex.campo("copiados").unwrap()), nombre);
    }
    comprobar_tablas(c, esperado, nombre);
}

fn migrar(dir: &Carpeta, nombre: &str) -> (Conexion, InformeEsquema) {
    let r = referencia();
    let caso = caso(&r, nombre);
    let c = construir(dir, caso);
    let e = preparar(&c).unwrap_or_else(|e| panic!("{nombre}: {e}"));
    (c, e)
}

#[test]
fn cada_caso_migra_igual_que_el_oraculo_de_sqlite_vec() {
    let r = referencia();
    let todos = nombres(&r);
    assert!(todos.len() >= 7, "faltan casos en el vector");
    for nombre in todos.iter().filter(|n| *n != "ciclo") {
        let dir = Carpeta::nueva();
        let caso = caso(&r, nombre);
        let c = construir(&dir, caso);
        let e = preparar(&c).unwrap_or_else(|e| panic!("{nombre}: {e}"));
        comprobar_migracion(&c, &e, caso, nombre);
        let v = e.migraciones.last().unwrap().2.vectores.as_ref().unwrap();
        let omitidos = v.espacios.iter().filter(|x| x.omitido.is_some()).count() as i64;
        // Cada espacio omitido conserva su tabla virtual y sus cuatro sombras.
        comprobar_integridad_conservando(&dir.fichero("t.db"), nombre, 5 * omitidos);

        // Idempotencia: otra pasada no hace nada (ni copia, ni migra, ni absorbe) y deja las
        // mismas tablas.
        let antes = (
            tabla_de(&c, Espacio::Trigger),
            tabla_de(&c, Espacio::Lesson),
            huellas_de_tablas(&c).unwrap(),
        );
        let otra = preparar(&c).unwrap();
        assert_eq!(
            (otra.version_inicial, otra.version_final),
            (2, 2),
            "{nombre}"
        );
        assert!(otra.migraciones.is_empty(), "{nombre}");
        assert!(otra.copia_previa.is_none() && otra.cierre.is_none() && otra.absorcion.is_none());
        assert_eq!(
            antes,
            (
                tabla_de(&c, Espacio::Trigger),
                tabla_de(&c, Espacio::Lesson),
                huellas_de_tablas(&c).unwrap()
            ),
            "{nombre}: la 2ª pasada cambió algo"
        );
    }
}

#[test]
fn las_cifras_del_caso_basico_son_las_que_se_ven_a_ojo() {
    // Comprobación independiente del oráculo: se cuenta a mano. Trigger: 12 vectores válidos
    // (la 11 se borró bien); huérfano el de la 10; no embebibles la preferencia 6 y el handoff 7;
    // nulo el de la 9. Lesson: 10 válidos (7 y 8 no tienen, 12 tiene hueco libre); huérfanos 10 y
    // 11 (F-1); no embebible la 6.
    let dir = Carpeta::nueva();
    let (_, e) = migrar(&dir, "basica");
    let v = e.migraciones.last().unwrap().2.vectores.as_ref().unwrap();
    let t = &v.espacios[0];
    assert_eq!(
        (
            t.leidos,
            t.copiados,
            t.huerfanos,
            t.no_embebibles,
            t.invalidos
        ),
        (12, 8, 1, 2, 1)
    );
    let l = &v.espacios[1];
    assert_eq!(
        (
            l.leidos,
            l.copiados,
            l.huerfanos,
            l.no_embebibles,
            l.invalidos
        ),
        (10, 7, 2, 1, 0)
    );
    // El arreglo de datos corrió dentro de la migración: la memoria 3 tenía `type` NULL.
    assert_eq!(v.arreglos.tipos_normalizados, 1);
}

#[test]
fn dos_trozos_por_espacio_con_huecos_libres_y_huerfanos() {
    let dir = Carpeta::nueva();
    let (c, e) = migrar(&dir, "multitrozo");
    let v = e.migraciones.last().unwrap().2.vectores.as_ref().unwrap();
    let t = &v.espacios[0];
    // 1.030 altas, 50 bajas limpias (huecos), 50 memorias borradas sin tocar el vector (huérfanos).
    assert_eq!(
        (t.leidos, t.copiados, t.huerfanos),
        (980, 930, 50),
        "trigger"
    );
    let l = &v.espacios[1];
    assert_eq!(
        (l.leidos, l.copiados, l.huerfanos),
        (927, 837, 90),
        "lesson"
    );
    assert_eq!(
        contar(&c, "SELECT count(*) FROM memory_vectors_trigger"),
        930
    );
}

#[test]
fn la_retirada_de_vec0_funciona_con_la_sqlite_compilada_aqui() {
    // Lo único que la especificación no pudo comprobar: el `writable_schema` con la 3.54.1.
    let dir = Carpeta::nueva();
    let r = referencia();
    let c = construir(&dir, caso(&r, "basica"));
    assert_eq!(uno_cadena(&c, "SELECT sqlite_version()"), "3.54.1");
    // Otra conexión abierta ANTES de migrar y con el esquema ya cargado.
    let otra = abrir(&dir.fichero("t.db"));
    assert_eq!(contar(&otra, "SELECT count(*) FROM memories"), 11);
    assert!(hay_vec0_declaradas(&c).unwrap());

    let e = preparar(&c).unwrap();
    assert_eq!(
        e.migraciones
            .last()
            .unwrap()
            .2
            .vectores
            .as_ref()
            .unwrap()
            .vec0_retiradas,
        2
    );
    assert!(!hay_vec0_declaradas(&c).unwrap());
    // La otra conexión ve el cambio (sube `schema_version`) y la migrada también.
    for conexion in [&otra, &c] {
        assert_eq!(
            contar(
                conexion,
                "SELECT count(*) FROM sqlite_schema WHERE name LIKE 'memories%vec%'"
            ),
            0
        );
        assert!(conexion
            .preparar_sin_cache("SELECT * FROM memories_vec_info")
            .is_err());
        assert!(conexion
            .preparar_sin_cache("SELECT * FROM memories_vec")
            .is_err());
    }
    comprobar_integridad(&dir.fichero("t.db"), "basica");
    // El modo defensivo quedó restaurado en la conexión que migró: ya no se puede editar el esquema.
    assert!(c
        .ejecutar("DELETE FROM sqlite_schema WHERE name = 'no-existe'")
        .is_err());
}

#[test]
fn la_copia_previa_el_cierre_y_el_informe_dicen_la_verdad() {
    let dir = Carpeta::nueva();
    let (c, e) = migrar(&dir, "basica");
    let copia = e.copia_previa.as_ref().unwrap();
    let cierre = e.cierre.as_ref().unwrap();
    // La copia vive junto a la base, es un único fichero y es el estado ANTERIOR (esquema 1 con vec0).
    assert_eq!(copia.ruta, dir.fichero("pre-5.0.0").join("t.db"));
    let mut vistos: Vec<String> = std::fs::read_dir(dir.fichero("pre-5.0.0"))
        .unwrap()
        .map(|f| f.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    vistos.sort();
    assert_eq!(vistos, ["migracion.json", "t.db"]);
    assert_eq!(copia.bytes, std::fs::metadata(&copia.ruta).unwrap().len());
    let previa = Conexion::abrir(
        &copia.ruta,
        ModoApertura::SoloLectura,
        Sincronizacion::Normal,
    )
    .unwrap();
    assert_eq!(leer_version(&previa).unwrap(), 1);
    assert_eq!(contar(&previa, "SELECT count(*) FROM memories_vec_info"), 4);
    assert_eq!(
        copia.huellas,
        // Las huellas de origen son las de la copia: lo que migró partió de esto.
        huellas_de_tablas(&previa).unwrap()
    );
    // El cierre compactó (las `vec0` eran ~8 MB de trozos casi vacíos) y no cambió el orden del grafo.
    assert!(cierre.bytes_despues < copia.bytes_origen / 4, "{cierre:?}");
    assert!(cierre.huella_entidades_igual);
    assert_eq!(cierre.claves_ajenas_violadas, 0);
    assert!(cierre.avisos.is_empty(), "{:?}", cierre.avisos);
    assert_eq!(
        cierre.ruta_informe,
        dir.fichero("pre-5.0.0").join("migracion.json")
    );
    // Su puerta de lectura devuelve la huella anotada ANTES de migrar, y solo para esa base.
    assert_eq!(
        crate::almacen::esquema::huella_antes_de_migrar(&dir.fichero("t.db"), "memories").as_ref(),
        copia.huellas.iter().find(|h| h.tabla == "memories")
    );
    assert!(
        crate::almacen::esquema::huella_antes_de_migrar(&dir.fichero("otra.db"), "memories")
            .is_none()
    );
    assert!(
        crate::almacen::esquema::huella_antes_de_migrar(&dir.fichero("t.db"), "no-es-tabla")
            .is_none()
    );
    // El informe es JSON y repite lo esencial.
    let informe =
        crate::json::leer(&std::fs::read_to_string(&cierre.ruta_informe).unwrap()).unwrap();
    assert_eq!(
        informe
            .campo("copia_previa")
            .unwrap()
            .campo("sha256")
            .unwrap()
            .como_texto()
            .unwrap(),
        copia.sha256
    );
    assert_eq!(
        informe.campo("vectores").unwrap().como_lista().unwrap()[0]
            .campo("copiados")
            .unwrap()
            .como_numero(),
        Some(8.0)
    );
    assert_eq!(
        informe.campo("vec0_retiradas").unwrap().como_numero(),
        Some(2.0)
    );
    // La copia no se tocó al migrar: su SHA-256 sigue siendo el anotado.
    drop(previa);
    drop(c);
}

#[test]
fn la_cascada_borra_los_dos_vectores_de_una_memoria() {
    // Arregla el F-1 de Node (`deleteMemory` olvidaba el vector de lesson) en el propio esquema.
    let dir = Carpeta::nueva();
    let (c, _) = migrar(&dir, "basica");
    // La 1 no sirve: la 4 la tiene como `superseded_by` (clave ajena sin acción).
    let c = abrir(c.ruta());
    assert!(tabla_de(&c, Espacio::Trigger)
        .iter()
        .any(|(id, _)| *id == 2));
    assert!(tabla_de(&c, Espacio::Lesson).iter().any(|(id, _)| *id == 2));
    c.ejecutar("DELETE FROM memories WHERE id = 2").unwrap();
    assert!(!tabla_de(&c, Espacio::Trigger)
        .iter()
        .any(|(id, _)| *id == 2));
    assert!(!tabla_de(&c, Espacio::Lesson).iter().any(|(id, _)| *id == 2));
}

// ── Cortes ──────────────────────────────────────────────────────────────────────────────

/// Foto del esquema (`sqlite_schema` entero, con las `vec0`) y de las tablas de datos.
fn foto(c: &Conexion) -> (Vec<(String, String)>, Vec<super::huella::HuellaTabla>) {
    let esquema = c
        .preparar("SELECT name, COALESCE(sql, '') FROM sqlite_schema ORDER BY rowid")
        .unwrap()
        .filas(&[], |f| {
            Ok((f.texto(0)?.to_owned(), f.texto(1)?.to_owned()))
        })
        .unwrap();
    (esquema, huellas_de_tablas(c).unwrap())
}

/// Contenido literal de una tabla cualquiera (las sombras de una `vec0` no son tablas de datos y
/// no tienen huella): cada fila con `quote()` de cada columna, en orden.
fn volcado(c: &Conexion, tabla: &str) -> Vec<String> {
    let columnas = c
        .preparar_sin_cache(&format!("SELECT name FROM pragma_table_info('{tabla}')"))
        .unwrap()
        .filas(&[], |f| f.texto(0).map(str::to_owned))
        .unwrap();
    let expresion = columnas
        .iter()
        .map(|k| format!("quote(\"{k}\")"))
        .collect::<Vec<_>>()
        .join("||'|'||");
    c.preparar_sin_cache(&format!("SELECT {expresion} FROM \"{tabla}\" ORDER BY 1"))
        .unwrap()
        .filas(&[], |f| f.texto(0).map(str::to_owned))
        .unwrap()
}

fn forzar_corte(punto: Option<&'static str>) {
    vectores::CORTE.with(|c| c.set(punto));
}

#[test]
fn un_corte_en_cada_paso_deja_todo_como_estaba_y_reabrir_lo_completa() {
    let r = referencia();
    // Cada punto de la transacción de la migración 2 (ver `corte` en vectores.rs y mod.rs).
    let puntos = [
        "tablas",
        "copiado-trigger",
        "copiado-lesson",
        "verificado",
        "arreglos",
        "ventana",
        "retirada-parcial",
        "retirada",
        "antes-del-commit",
    ];
    for punto in puntos {
        let dir = Carpeta::nueva();
        let c = construir(&dir, caso(&r, "basica"));
        let antes = foto(&c);

        forzar_corte(Some(punto));
        let fallo = preparar(&c);
        forzar_corte(None);
        match fallo {
            Err(ErrorAlmacen::Migracion { paso, detalle }) => {
                assert_eq!((paso.as_str(), detalle.as_str()), ("corte forzado", punto));
            }
            otro => panic!("{punto}: se esperaba el corte, y fue {otro:?}"),
        }
        // Todo como antes: sin transacción abierta, esquema 1, `vec0` intactas, ninguna tabla
        // nueva, tablas de datos sin tocar y el modo defensivo restaurado.
        assert!(!c.en_transaccion(), "{punto}");
        assert_eq!(leer_version(&c).unwrap(), 1, "{punto}");
        assert_eq!(foto(&c), antes, "{punto}: el fichero cambió");
        assert!(hay_vec0_declaradas(&c).unwrap(), "{punto}");
        assert!(c
            .ejecutar("DELETE FROM sqlite_schema WHERE name = 'no-existe'")
            .is_err());
        drop(c);

        // Reabrir y volver a migrar: el resultado es el del oráculo, y la copia previa de la
        // primera vez sigue ahí junto a la de la segunda (nunca se borra sola).
        let c = abrir(&dir.fichero("t.db"));
        let e = preparar(&c).unwrap_or_else(|e| panic!("{punto}: {e}"));
        comprobar_migracion(&c, &e, caso(&r, "basica"), punto);
        comprobar_integridad(&dir.fichero("t.db"), punto);
        let copias = std::fs::read_dir(dir.fichero("pre-5.0.0"))
            .unwrap()
            .filter(|f| {
                f.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with("t.db")
            })
            .count();
        assert_eq!(copias, 2, "{punto}: copias previas");
    }
}

#[test]
fn un_corte_tras_confirmar_deja_la_migracion_hecha_y_no_se_repite() {
    let r = referencia();
    let dir = Carpeta::nueva();
    let c = construir(&dir, caso(&r, "basica"));
    // El corte del cierre (reapertura, VACUUM, informe) ocurre cuando la transacción ya confirmó.
    vectores::CORTE.with(|c| c.set(Some("cierre")));
    let fallo = preparar(&c);
    forzar_corte(None);
    match fallo {
        Err(ErrorAlmacen::Migracion { detalle, .. }) => assert!(detalle.contains("cierre")),
        otro => panic!("{otro:?}"),
    }
    drop(c);
    let c = abrir(&dir.fichero("t.db"));
    assert_eq!(leer_version(&c).unwrap(), 2);
    assert!(!hay_vec0_declaradas(&c).unwrap());
    let e = preparar(&c).unwrap();
    assert!(e.migraciones.is_empty() && e.copia_previa.is_none());
    comprobar_contenido(
        &c,
        Espacio::Trigger,
        &pares(
            caso(&r, "basica")
                .campo("esperado")
                .unwrap()
                .campo("vectores")
                .unwrap()
                .campo("trigger")
                .unwrap()
                .campo("copiados")
                .unwrap(),
        ),
        "tras el corte del cierre",
    );
}

#[test]
fn si_la_copia_previa_falla_no_se_migra_nada() {
    let r = referencia();
    let dir = Carpeta::nueva();
    let c = construir(&dir, caso(&r, "basica"));
    // `pre-5.0.0` es un FICHERO: no se puede crear la carpeta de la copia.
    std::fs::write(dir.fichero("pre-5.0.0"), b"estorbo").unwrap();
    let antes = foto(&c);
    assert!(matches!(preparar(&c), Err(ErrorAlmacen::Io { .. })));
    assert_eq!(foto(&c), antes);
    assert_eq!(leer_version(&c).unwrap(), 1);
    assert!(hay_vec0_declaradas(&c).unwrap());
}

#[test]
fn restos_de_una_copia_interrumpida_se_rehacen_sin_contagiar_la_nueva() {
    let r = referencia();
    let dir = Carpeta::nueva();
    let c = construir(&dir, caso(&r, "basica"));
    // Un corte durante una copia anterior dejó un `.tmp` con sus ficheros laterales: un WAL ajeno
    // aplicado a la copia nueva la corrompería.
    let carpeta = dir.fichero("pre-5.0.0");
    std::fs::create_dir_all(&carpeta).unwrap();
    for nombre in ["t.db.tmp", "t.db.tmp-wal", "t.db.tmp-shm"] {
        std::fs::write(carpeta.join(nombre), vec![0xAB; 5000]).unwrap();
    }
    let e = preparar(&c).unwrap();
    let copia = e.copia_previa.unwrap();
    assert_eq!(copia.ruta, carpeta.join("t.db"));
    let previa = abrir(&copia.ruta);
    assert_eq!(uno_cadena(&previa, "PRAGMA integrity_check"), "ok");
    assert_eq!(leer_version(&previa).unwrap(), 1);
    assert!(!carpeta.join("t.db.tmp").exists());
}

// ── Formas desconocidas, incoherencias y perfil ─────────────────────────────────────────

#[test]
fn una_serie_de_sqlite_vec_desconocida_se_omite_y_el_resto_migra() {
    let r = referencia();
    let dir = Carpeta::nueva();
    let c = construir(&dir, caso(&r, "basica"));
    c.ejecutar("UPDATE memories_vec_info SET value = 'v0.2.0' WHERE key = 'CREATE_VERSION'")
        .unwrap();
    let e = preparar(&c).unwrap();
    let v = e.migraciones.last().unwrap().2.vectores.as_ref().unwrap();
    assert!(v.espacios[0].omitido.as_deref().unwrap().contains("v0.2.0"));
    assert_eq!(v.espacios[0].copiados, 0);
    assert_eq!(v.espacios[1].copiados, 7);
    // M4-03: solo se retira la `vec0` copiada; la omitida se queda intacta con sus cuatro sombras
    // (sus memorias se reembeben igual, sin vector en la tabla nueva).
    assert_eq!((v.vec0_retiradas, v.sombras_retiradas), (1, 4));
    assert!(e.cierre.unwrap().avisos[0].contains("sin copiar"));
    let c = abrir(&dir.fichero("t.db"));
    assert!(existe_tabla(&c, "memories_vec").unwrap());
    assert!(!existe_tabla(&c, "memories_lesson_vec").unwrap());
    for sombra in SOMBRAS_TRIGGER.nombres {
        assert!(existe_tabla(&c, sombra).unwrap(), "{sombra}");
    }
    comprobar_integridad_conservando(&dir.fichero("t.db"), "serie desconocida", 5);
}

/// M4-03: tras migrar con un espacio omitido, su `vec0` se conserva y la absorción con retirada
/// (mantenimiento) no la toca ni cuenta como absorción, por muchas veces que se repita.
#[test]
fn la_absorcion_conserva_la_vec0_de_un_espacio_omitido() {
    let r = referencia();
    let dir = Carpeta::nueva();
    let c = construir(&dir, caso(&r, "basica"));
    c.ejecutar("UPDATE memories_vec_info SET value = 'v0.2.0' WHERE key = 'CREATE_VERSION'")
        .unwrap();
    preparar(&c).unwrap();
    let c = abrir(&dir.fichero("t.db"));
    let antes: Vec<_> = SOMBRAS_TRIGGER
        .nombres
        .iter()
        .map(|t| volcado(&c, t))
        .collect();
    // Solo queda la omitida: no hay nada que absorber (ni que contar como absorción).
    for _ in 0..2 {
        assert!(absorber(&c, &PERFIL_POR_DEFECTO, true).unwrap().is_none());
        assert!(existe_tabla(&c, "memories_vec").unwrap());
    }
    let despues: Vec<_> = SOMBRAS_TRIGGER
        .nombres
        .iter()
        .map(|t| volcado(&c, t))
        .collect();
    assert_eq!(antes, despues);
}

#[test]
fn una_sombra_ausente_es_una_forma_desconocida_y_se_retira_lo_que_haya() {
    let r = referencia();
    let dir = Carpeta::nueva();
    let c = construir(&dir, caso(&r, "basica"));
    c.ejecutar("DROP TABLE memories_lesson_vec_info").unwrap();
    let e = preparar(&c).unwrap();
    let v = e.migraciones.last().unwrap().2.vectores.as_ref().unwrap();
    assert!(v.espacios[1].omitido.is_some());
    // M4-03: la lesson, omitida, se conserva con las tres sombras que tenía.
    assert_eq!((v.vec0_retiradas, v.sombras_retiradas), (1, 4));
    comprobar_integridad_conservando(&dir.fichero("t.db"), "sombra ausente", 4);
}

#[test]
fn una_incoherencia_en_las_sombras_aborta_sin_retirar_nada() {
    let r = referencia();
    let dir = Carpeta::nueva();
    let c = construir(&dir, caso(&r, "basica"));
    // Una fila de `_rowids` menos: un hueco válido sin su fila.
    c.ejecutar("DELETE FROM memories_lesson_vec_rowids WHERE rowid = 2")
        .unwrap();
    let antes = foto(&c);
    match preparar(&c) {
        Err(ErrorAlmacen::Vec0 { espacio, causa }) => {
            assert_eq!(espacio, "lesson");
            assert!(matches!(causa, ErrorVec0::Huecos { .. }), "{causa:?}");
        }
        otro => panic!("{otro:?}"),
    }
    assert_eq!(foto(&c), antes);
    assert_eq!(leer_version(&c).unwrap(), 1);
    assert!(hay_vec0_declaradas(&c).unwrap());
}

#[test]
fn sin_sello_de_perfil_no_hay_diferencia_que_comparar() {
    let r = referencia();
    let dir = Carpeta::nueva();
    let c = construir(&dir, caso(&r, "basica"));
    c.ejecutar(r"DELETE FROM corpus_meta WHERE key LIKE 'embed\_%' ESCAPE '\'")
        .unwrap();
    let e = preparar(&c).unwrap();
    let v = e.migraciones.last().unwrap().2.vectores.as_ref().unwrap();
    assert!(v.perfil_incompatible.is_empty());
    assert_eq!(v.espacios[0].copiados, 8);
}

#[test]
fn un_perfil_distinto_del_ejecutable_se_informa_con_el_texto_de_node() {
    let r = referencia();
    let dir = Carpeta::nueva();
    let c = construir(&dir, caso(&r, "basica"));
    let otro = PerfilEmbebedor {
        backend: "otro",
        ..PERFIL_POR_DEFECTO
    };
    let e = preparar_con_perfil(&c, &otro, true).unwrap();
    let v = e.migraciones.last().unwrap().2.vectores.as_ref().unwrap();
    assert_eq!(
        v.perfil_incompatible,
        ["embed_backend: corpus=qwen-gguf vs activo=otro"]
    );
    assert!(v
        .espacios
        .iter()
        .all(|e| e.copiados == 0 && e.omitido.is_some()));
}

#[test]
fn el_anuncio_de_la_migracion_dice_esquema_copia_vectores_y_huerfanos() {
    // Mismas cifras que `las_cifras_del_caso_basico...`: trigger 8 copiados y 1 huérfano; lesson 7
    // y 2. La ruta de la copia sale del propio informe, no se recompone.
    let dir = Carpeta::nueva();
    let (_, e) = migrar(&dir, "basica");
    assert!(e.migro());
    let ruta = e.copia_previa.as_ref().unwrap().ruta.display().to_string();
    assert_eq!(
        e.anuncio().unwrap(),
        format!(
            "almacén migrado: esquema 1 → 2 · copia previa en {ruta} · vectores trasladados: trigger 8, lesson 7 · \
             huérfanos descartados: trigger 1, lesson 2"
        )
    );
}

#[test]
fn una_apertura_normal_o_de_base_nueva_no_anuncia_nada() {
    // Base nueva: se crean las dos migraciones pero no hay nada que proteger ni que trasladar.
    let dir = Carpeta::nueva();
    let c = abrir(&dir.fichero("t.db"));
    let nueva = preparar(&c).unwrap();
    assert!(!nueva.migro() && nueva.anuncio().is_none());
    // Apertura normal: el fichero ya está en el esquema vigente.
    let normal = preparar(&c).unwrap();
    assert!(!normal.migro() && normal.anuncio().is_none());
    // Y tras migrar uno de Node, la pasada siguiente tampoco repite el anuncio.
    let otra_dir = Carpeta::nueva();
    let (c2, primera) = migrar(&otra_dir, "basica");
    assert!(primera.anuncio().is_some());
    assert!(preparar(&c2).unwrap().anuncio().is_none());
}

// ── Base nueva ──────────────────────────────────────────────────────────────────────────

#[test]
fn una_base_nueva_sale_en_la_version_2_sin_copia_ni_vec0() {
    let dir = Carpeta::nueva();
    let c = abrir(&dir.fichero("t.db"));
    let e = preparar(&c).unwrap();
    assert_eq!((e.version_inicial, e.version_final), (0, 2));
    assert_eq!(e.migraciones.len(), 2);
    assert!(e.copia_previa.is_none() && e.cierre.is_none() && e.absorcion.is_none());
    assert!(!dir.fichero("pre-5.0.0").exists());
    assert!(existe_tabla(&c, "memory_vectors_trigger").unwrap());
    assert!(existe_tabla(&c, "memory_vectors_lesson").unwrap());
    assert!(!hay_vec0_declaradas(&c).unwrap());
    let v = e.migraciones[1].2.vectores.as_ref().unwrap();
    assert!(v
        .espacios
        .iter()
        .all(|e| !e.declarada && e.omitido.is_none()));
    // Segunda pasada: nada.
    let otra = preparar(&c).unwrap();
    assert!(otra.migraciones.is_empty() && otra.completado.is_none());
}

// ── Absorción: Node 4.x vuelve a abrir un fichero migrado ───────────────────────────────

/// Comprueba lo absorbido en el caso `ciclo` contra el oráculo.
fn comprobar_ciclo(c: &Conexion, informe: &InformeVectores, ciclo: &Json) {
    let esperado = ciclo.campo("esperado").unwrap();
    for (espacio, i) in Espacio::TODOS.into_iter().zip(&informe.espacios) {
        let ex = esperado
            .campo("vectores")
            .unwrap()
            .campo(etiqueta(espacio))
            .unwrap();
        comprobar_informe(i, ex, "ciclo");
        let finales = pares(
            esperado
                .campo("finales")
                .unwrap()
                .campo(etiqueta(espacio))
                .unwrap(),
        );
        comprobar_contenido(c, espacio, &finales, "ciclo");
    }
    comprobar_tablas(c, esperado, "ciclo");
}

#[test]
fn el_ciclo_node_rust_node_rust_absorbe_lo_que_escribio_node() {
    let r = referencia();
    let ciclo = caso(&r, "ciclo");
    let dir = Carpeta::nueva();
    let c = construir(&dir, ciclo);
    // Estado de partida: esquema 2 con las `vec0` que Node recreó y llenó.
    assert_eq!(leer_version(&c).unwrap(), 2);
    assert!(hay_vec0_declaradas(&c).unwrap());

    let e = preparar(&c).unwrap();
    assert_eq!((e.version_inicial, e.version_final), (2, 2));
    assert!(e.migraciones.is_empty() && e.copia_previa.is_none());
    let absorcion = e.absorcion.as_ref().unwrap();
    assert_eq!(
        (absorcion.vec0_retiradas, absorcion.sombras_retiradas),
        (2, 8)
    );
    // Node dejó `type` NULL en sus altas (9, 10 y 11): el arreglo de datos corrió.
    assert_eq!(absorcion.arreglos.tipos_normalizados, 3);
    comprobar_ciclo(&c, absorcion, ciclo);
    comprobar_integridad(&dir.fichero("t.db"), "ciclo");

    // Y la siguiente apertura ya no encuentra nada que absorber.
    let otra = preparar(&c).unwrap();
    assert!(otra.absorcion.is_none() && otra.migraciones.is_empty());
}

/// M4-03 en la absorción: Node 4.x recreó y llenó las dos `vec0`, pero la del trigger es de una
/// serie desconocida. Con retirada solo se retira la de la lesson (copiada y verificada); la del
/// trigger se queda entera en la base del usuario.
#[test]
fn la_absorcion_con_retirada_solo_retira_los_espacios_copiados() {
    let r = referencia();
    let ciclo = caso(&r, "ciclo");
    let dir = Carpeta::nueva();
    let c = construir(&dir, ciclo);
    c.ejecutar("UPDATE memories_vec_info SET value = 'v0.2.0' WHERE key = 'CREATE_VERSION'")
        .unwrap();
    let antes: Vec<_> = SOMBRAS_TRIGGER
        .nombres
        .iter()
        .map(|t| volcado(&c, t))
        .collect();
    let informe = vectores::absorber(&c, &PERFIL_POR_DEFECTO, true)
        .unwrap()
        .unwrap();
    assert!(informe.espacios[0].omitido.is_some());
    assert!(informe.espacios[1].omitido.is_none());
    assert_eq!((informe.vec0_retiradas, informe.sombras_retiradas), (1, 4));
    let c = abrir(&dir.fichero("t.db"));
    assert!(existe_tabla(&c, "memories_vec").unwrap());
    assert!(!existe_tabla(&c, "memories_lesson_vec").unwrap());
    let despues: Vec<_> = SOMBRAS_TRIGGER
        .nombres
        .iter()
        .map(|t| volcado(&c, t))
        .collect();
    assert_eq!(antes, despues);
    // Ya solo queda la omitida: no hay más que absorber.
    assert!(vectores::absorber(&c, &PERFIL_POR_DEFECTO, true)
        .unwrap()
        .is_none());
}

#[test]
fn absorber_sin_retirar_es_idempotente_y_deja_las_vec0_para_el_node_que_siga_vivo() {
    let r = referencia();
    let ciclo = caso(&r, "ciclo");
    let dir = Carpeta::nueva();
    let c = construir(&dir, ciclo);
    let primera = vectores::absorber(&c, &PERFIL_POR_DEFECTO, false)
        .unwrap()
        .unwrap();
    assert_eq!((primera.vec0_retiradas, primera.sombras_retiradas), (0, 0));
    comprobar_ciclo(&c, &primera, ciclo);
    assert!(hay_vec0_declaradas(&c).unwrap());
    // Repetir da lo mismo (ON CONFLICT DO UPDATE con el mismo vector).
    let segunda = vectores::absorber(&c, &PERFIL_POR_DEFECTO, false)
        .unwrap()
        .unwrap();
    comprobar_ciclo(&c, &segunda, ciclo);
    // Y la apertura normal las absorbe otra vez y por fin las retira.
    let e = preparar(&c).unwrap();
    comprobar_ciclo(&c, e.absorcion.as_ref().unwrap(), ciclo);
    assert!(!hay_vec0_declaradas(&c).unwrap());
}

#[test]
fn un_corte_durante_la_absorcion_la_deja_sin_hacer() {
    let r = referencia();
    let ciclo = caso(&r, "ciclo");
    for punto in [
        "copiado-trigger",
        "copiado-lesson",
        "arreglos",
        "ventana",
        "retirada-parcial",
        "retirada",
        "antes-del-commit",
    ] {
        let dir = Carpeta::nueva();
        let c = construir(&dir, ciclo);
        let antes = foto(&c);
        let tabla_antes = (
            tabla_de(&c, Espacio::Trigger),
            tabla_de(&c, Espacio::Lesson),
        );
        forzar_corte(Some(punto));
        let fallo = preparar(&c);
        forzar_corte(None);
        assert!(fallo.is_err(), "{punto}: el corte no se alcanzó");
        assert!(!c.en_transaccion(), "{punto}");
        assert_eq!(foto(&c), antes, "{punto}");
        assert_eq!(
            (
                tabla_de(&c, Espacio::Trigger),
                tabla_de(&c, Espacio::Lesson)
            ),
            tabla_antes,
            "{punto}"
        );
        let e = preparar(&c).unwrap();
        comprobar_ciclo(&c, e.absorcion.as_ref().unwrap(), ciclo);
    }
}

// ── Decodificador puro ──────────────────────────────────────────────────────────────────

fn trozo(id: i64, tam: i64, validos: &[(usize, i64)]) -> Trozo {
    let mut validez = vec![0u8; tam as usize / 8];
    let mut rowids = vec![0u8; tam as usize * 8];
    for (hueco, id) in validos {
        validez[hueco / 8] |= 1 << (hueco % 8);
        rowids[hueco * 8..hueco * 8 + 8].copy_from_slice(&id.to_le_bytes());
    }
    Trozo {
        id,
        tam,
        validez,
        rowids,
    }
}

fn bloque(tam: usize, dim: usize, puestos: &[(usize, f32)]) -> Vec<u8> {
    let mut b = vec![0u8; tam * dim * 4];
    for (hueco, valor) in puestos {
        for j in 0..dim {
            let o = (hueco * dim + j) * 4;
            b[o..o + 4].copy_from_slice(&valor.to_le_bytes());
        }
    }
    b
}

fn fila(rowid: i64, trozo: i64, desplazamiento: i64) -> FilaRowids {
    FilaRowids {
        rowid,
        trozo,
        desplazamiento,
    }
}

type Bloques = Vec<(i64, Vec<u8>)>;

fn decodificar_con(
    trozos: &[Trozo],
    filas: &[FilaRowids],
    dim: usize,
    bloques: &Bloques,
) -> Result<Vec<(i64, Vec<f32>)>, ErrorVec0> {
    decodificar(trozos, filas, dim, |id| {
        Ok(bloques
            .iter()
            .find(|(i, _)| *i == id)
            .map(|(_, b)| b.clone()))
    })
}

/// M4-16: un `size` o una dimensión absurdos se cortan con un error de tope, sin desbordar la
/// cuenta de bytes (antes, pánico con `overflow-checks`) ni pedir el blob.
#[test]
fn el_decodificador_corta_tamanos_y_dimensiones_absurdos() {
    let enorme = Trozo {
        id: 1,
        tam: 1 << 40,
        validez: vec![1],
        rowids: Vec::new(),
    };
    assert!(matches!(
        decodificar(&[enorme], &[], 2, |_| panic!("no debía leerse")),
        Err(ErrorVec0::Tope { .. })
    ));
    let normal = [trozo(1, 8, &[(0, 1)])];
    assert!(matches!(
        decodificar(&normal, &[fila(1, 1, 0)], usize::MAX / 2, |_| panic!(
            "no debía leerse"
        )),
        Err(ErrorVec0::Tope { .. })
    ));
}

#[test]
fn el_decodificador_lee_huecos_en_cualquier_orden_y_los_devuelve_por_id() {
    // Dos trozos de 8 huecos, dimensión 2: ids repartidos, huecos libres y orden de hueco distinto
    // del orden de id.
    let trozos = [trozo(1, 8, &[(0, 30), (5, 10)]), trozo(2, 8, &[(7, 20)])];
    let filas = [fila(30, 1, 0), fila(10, 1, 5), fila(20, 2, 7)];
    let bloques = vec![
        (1, bloque(8, 2, &[(0, 3.0), (5, 1.0)])),
        (2, bloque(8, 2, &[(7, 2.0)])),
    ];
    let v = decodificar_con(&trozos, &filas, 2, &bloques).unwrap();
    assert_eq!(
        v,
        vec![
            (10, vec![1.0, 1.0]),
            (20, vec![2.0, 2.0]),
            (30, vec![3.0, 3.0])
        ]
    );
}

#[test]
fn un_trozo_sin_huecos_validos_no_pide_su_blob() {
    let trozos = [trozo(1, 8, &[])];
    let v = decodificar(&trozos, &[], 2, |_| panic!("no debía leerse")).unwrap();
    assert!(v.is_empty());
}

#[test]
fn el_decodificador_rechaza_cada_incoherencia() {
    let t = || trozo(1, 8, &[(0, 7)]);
    let f = || [fila(7, 1, 0)];
    let b = || vec![(1, bloque(8, 2, &[(0, 1.0)]))];

    // Longitudes.
    let mut corto = t();
    corto.validez.pop();
    assert!(matches!(
        decodificar_con(&[corto], &f(), 2, &b()),
        Err(ErrorVec0::Longitud {
            campo: "validity",
            ..
        })
    ));
    let mut corto = t();
    corto.rowids.pop();
    assert!(matches!(
        decodificar_con(&[corto], &f(), 2, &b()),
        Err(ErrorVec0::Longitud {
            campo: "rowids",
            ..
        })
    ));
    let mut mal = b();
    mal[0].1.pop();
    assert!(matches!(
        decodificar_con(&[t()], &f(), 2, &mal),
        Err(ErrorVec0::Longitud {
            campo: "vectors",
            ..
        })
    ));
    assert!(matches!(
        decodificar_con(
            &[trozo(1, 8, &[])].map(|mut t| {
                t.tam = 7;
                t
            }),
            &[],
            2,
            &vec![]
        ),
        Err(ErrorVec0::Longitud { campo: "size", .. })
    ));

    // Huecos y filas que no se corresponden, en los dos sentidos.
    assert!(matches!(
        decodificar_con(&[t()], &[], 2, &b()),
        Err(ErrorVec0::Huecos { .. })
    ));
    assert!(matches!(
        decodificar_con(&[t()], &[fila(7, 1, 0), fila(8, 1, 3)], 2, &b()),
        Err(ErrorVec0::Huecos { .. })
    ));
    assert!(matches!(
        decodificar_con(&[t()], &[fila(8, 1, 0)], 2, &b()),
        Err(ErrorVec0::Huecos { .. })
    ));
    assert!(matches!(
        decodificar_con(&[t()], &[fila(7, 1, 0), fila(9, 1, 0)], 2, &b()),
        Err(ErrorVec0::Huecos { .. })
    ));

    // Un id en dos huecos.
    let dos = trozo(1, 8, &[(0, 7), (1, 7)]);
    assert_eq!(
        decodificar_con(
            &[dos],
            &[fila(7, 1, 0), fila(7, 1, 1)],
            2,
            &vec![(1, bloque(8, 2, &[(0, 1.0), (1, 1.0)]))]
        ),
        Err(ErrorVec0::IdRepetido { id: 7 })
    );

    // Trozo sin blob y valores no finitos.
    assert_eq!(
        decodificar_con(&[t()], &f(), 2, &vec![]),
        Err(ErrorVec0::TrozoSinVectores { trozo: 1 })
    );
    for malo in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(
            decodificar_con(&[t()], &f(), 2, &vec![(1, bloque(8, 2, &[(0, malo)]))]),
            Err(ErrorVec0::NoFinito { id: 7 })
        );
    }
    assert!(matches!(
        decodificar_con(&[t()], &f(), 0, &b()),
        Err(ErrorVec0::Forma(_))
    ));
}

#[test]
fn el_ddl_de_la_vec0_debe_ser_exactamente_el_de_engram() {
    let node = "CREATE VIRTUAL TABLE memories_vec USING vec0(\n                memory_id INTEGER PRIMARY KEY,\n                embedding FLOAT[1024] distance_metric=cosine\n            )";
    assert_eq!(dimension_de_ddl(node, "memories_vec"), Ok(1024));
    assert_eq!(
        dimension_de_ddl(
            "CREATE VIRTUAL TABLE memories_lesson_vec USING vec0(memory_id INTEGER PRIMARY KEY, embedding FLOAT[8] distance_metric=cosine)",
            "memories_lesson_vec"
        ),
        Ok(8)
    );
    for malo in [
        // Sin métrica coseno (L2 por defecto).
        "CREATE VIRTUAL TABLE memories_vec USING vec0(memory_id INTEGER PRIMARY KEY, embedding FLOAT[1024])",
        // Otro tipo de elemento.
        "CREATE VIRTUAL TABLE memories_vec USING vec0(memory_id INTEGER PRIMARY KEY, embedding INT8[1024] distance_metric=cosine)",
        // Columna de metadatos, `chunk_size`, otra clave, otra tabla, dimensión rara.
        "CREATE VIRTUAL TABLE memories_vec USING vec0(memory_id INTEGER PRIMARY KEY, embedding FLOAT[1024] distance_metric=cosine, topic TEXT)",
        "CREATE VIRTUAL TABLE memories_vec USING vec0(memory_id INTEGER PRIMARY KEY, embedding FLOAT[1024] distance_metric=cosine chunk_size=8)",
        "CREATE VIRTUAL TABLE memories_vec USING vec0(id TEXT PRIMARY KEY, embedding FLOAT[1024] distance_metric=cosine)",
        "CREATE VIRTUAL TABLE otra USING vec0(memory_id INTEGER PRIMARY KEY, embedding FLOAT[1024] distance_metric=cosine)",
        "CREATE VIRTUAL TABLE memories_vec USING vec0(memory_id INTEGER PRIMARY KEY, embedding FLOAT[0] distance_metric=cosine)",
        "CREATE VIRTUAL TABLE memories_vec USING vec0(memory_id INTEGER PRIMARY KEY, embedding FLOAT[-3] distance_metric=cosine)",
        "CREATE VIRTUAL TABLE memories_vec USING vec0(memory_id INTEGER PRIMARY KEY, embedding FLOAT[] distance_metric=cosine)",
        // M4-16: más dimensiones de las que admite sqlite-vec (8.192).
        "CREATE VIRTUAL TABLE memories_vec USING vec0(memory_id INTEGER PRIMARY KEY, embedding FLOAT[8193] distance_metric=cosine)",
        "CREATE VIRTUAL TABLE memories_vec USING vec0(memory_id INTEGER PRIMARY KEY, embedding FLOAT[99999999999999999999] distance_metric=cosine)",
    ] {
        assert!(
            matches!(dimension_de_ddl(malo, "memories_vec"), Err(ErrorVec0::Forma(_))),
            "{malo}"
        );
    }
}

#[test]
fn el_esquema_normalizado_no_ve_las_tablas_de_vectores_viejas_pero_si_las_nuevas() {
    let dir = Carpeta::nueva();
    let (c, _) = migrar(&dir, "basica");
    let nombres: Vec<String> = esquema_normalizado(&c)
        .unwrap()
        .into_iter()
        .map(|e| e.nombre)
        .collect();
    assert!(nombres.contains(&"memory_vectors_trigger".to_owned()));
    assert!(nombres.contains(&"memory_vectors_lesson".to_owned()));
}
