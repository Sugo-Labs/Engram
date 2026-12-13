//! Prueba DIFERENCIAL de `engram almacen reindexar` contra `bin/reindex.js` de Node (casos de
//! `tests/datos/gen_consola.mjs`): bases con datos, con pendientes y handoff (fuera del espacio de
//! similitud), vacía, de dos lotes y con un fallo del embebedor en el segundo; salida (con su
//! barra de progreso), código y estado de las tablas después, vectores incluidos.
//!
//! `reindex.js` ignora sus argumentos: la ayuda y los argumentos desconocidos son propios de Rust.
//! El embebedor es el sintético, gemelo del de Node.

use std::path::Path;

use super::banco::{correr, estado_de, estado_tras_reindexar, igual, reindexadas_en, Banco};
use super::{ejecutar_con, Entorno};
use crate::almacen::diferencial::estado::{diferencias, Estado};
use crate::herramientas::diferencial::dobles::EmbebedorSintetico;
use crate::herramientas::SinEmbebedor;

/// `engram almacen reindexar <args>` por la puerta del dueño de los argumentos, como en producción.
fn reindexar(
    args: &[String],
    entorno: &Entorno<'_>,
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) -> i32 {
    let mut todos = vec!["reindexar".to_owned()];
    todos.extend_from_slice(args);
    ejecutar_con(&todos, entorno, out, err)
}

fn args_de(ruta: &Path) -> Vec<String> {
    vec!["--db".to_owned(), ruta.to_str().unwrap().to_owned()]
}

#[test]
fn reindexar_da_lo_mismo_que_reindex_js() {
    let banco = Banco::cargar();
    for c in banco.casos("reindexar") {
        let (_carpeta, ruta) = banco.montar_base(c.base.as_deref().unwrap());
        let (codigo, out, err) = correr(
            reindexar,
            &args_de(&ruta),
            c.reloj,
            &EmbebedorSintetico,
            &SinEmbebedor,
        );
        assert_eq!(codigo, c.codigo, "{}: código; stderr: {err}", c.nombre);
        igual(&format!("{}: stdout", c.nombre), &out, &c.stdout);
        if c.codigo != 0 {
            igual(&format!("{}: stderr", c.nombre), &err, &c.stderr);
        }
        let node = Estado::de_json(c.estado.as_ref().unwrap()).unwrap();
        // D-729: Node reescribía `updated_at` y `content_hash` de lo reindexado; Rust no toca la
        // fila. Se acepta solo esa diferencia, emulada sobre las memorias que la orden reembebió.
        let rust = estado_tras_reindexar(&ruta, &node, reindexadas_en(&out), c.reloj);
        let d = diferencias(&node, &rust);
        assert!(d.is_empty(), "{}: estado distinto: {d:?}", c.nombre);
    }
}

/// D-729: reindexar sustituye los vectores y NO toca la fila de ninguna memoria (ni `updated_at`
/// ni `content_hash` ni contadores): la tabla `memories` queda idéntica byte a byte.
#[test]
fn reindexar_no_toca_las_filas_de_las_memorias() {
    let banco = Banco::cargar();
    let (_c, ruta) = banco.montar_base("datos");
    let antes = estado_de(&ruta);
    let (codigo, _, err) = correr(
        reindexar,
        &args_de(&ruta),
        1_790_000_000_000,
        &EmbebedorSintetico,
        &SinEmbebedor,
    );
    assert_eq!(codigo, 0, "{err}");
    let despues = estado_de(&ruta);
    assert_eq!(despues.tablas.get("memories"), antes.tablas.get("memories"));
}

#[test]
fn las_reindexadas_salen_de_la_ultima_linea_de_progreso() {
    assert_eq!(reindexadas_en("sin progreso"), 0);
    assert_eq!(reindexadas_en("x\r  [██] 90.9%  (50/55)\n\nERROR"), 50);
    assert_eq!(reindexadas_en("\r     50/55\r     55/55\n"), 55);
}

#[test]
fn reindexar_sin_embebedor_falla_con_1_sin_tocar_nada() {
    let banco = Banco::cargar();
    let (_c, ruta) = banco.montar_base("datos");
    let antes = estado_de(&ruta);
    let (codigo, out, err) = correr(
        reindexar,
        &args_de(&ruta),
        1_780_003_600_000,
        &SinEmbebedor,
        &SinEmbebedor,
    );
    assert_eq!(codigo, 1, "{err}");
    assert!(err.contains("ERROR durante el reembedding"), "{err}");
    assert!(!out.contains("OK  "), "{out}");
    assert!(diferencias(&antes, &estado_de(&ruta)).is_empty());
}

#[test]
fn reindexar_ayuda_argumento_desconocido_y_base_ausente() {
    let ejecutar = |args: &[&str]| {
        let a: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
        correr(reindexar, &a, 0, &SinEmbebedor, &SinEmbebedor)
    };
    let (c, out, _) = ejecutar(&["--ayuda"]);
    assert_eq!(c, 0);
    assert!(out.contains("engram almacen reindexar"), "{out}");
    let (c, out, err) = ejecutar(&["--nada"]);
    assert_eq!(c, 2);
    assert!(
        out.is_empty() && err.contains("--nada") && err.contains("--help"),
        "{out}{err}"
    );
    let (c, _, _) = ejecutar(&["--db", "no/existe.db"]);
    assert_eq!(c, 3);
    assert!(!Path::new("no/existe.db").exists());
}

/// Regresión: con un GGUF propio configurado, reindexar sella el perfil de ESE modelo (el que
/// compara la apertura), no el por defecto; en modo estricto la base debe abrir después.
#[test]
fn reindexar_sella_el_perfil_activo_y_no_el_por_defecto() {
    use super::banco::con_config_de_prueba;
    use crate::almacen::{Almacen, ModoAlmacen, Opciones};
    let banco = Banco::cargar();
    let (_c, ruta) = banco.montar_base("datos");
    let config = crate::config::Config::desde_pares([("ENGRAM_QWEN_GGUF", "/m/otro.gguf")]);
    let (codigo, _, err) = con_config_de_prueba(
        &config,
        1_780_003_600_000,
        &EmbebedorSintetico,
        &SinEmbebedor,
        |entorno, out, err| reindexar(&args_de(&ruta), entorno, out, err),
    );
    assert_eq!(codigo, 0, "{err}");
    let mut o = Opciones::nuevas(&ruta).segun_config(&config);
    o.modo = ModoAlmacen::Mantenimiento;
    o.estricto = true;
    let (_almacen, informe) = Almacen::abrir(o).expect("abre en modo estricto");
    assert!(
        informe.perfil_incompatible.is_empty(),
        "{:?}",
        informe.perfil_incompatible
    );
}

/// Las `vec0` de OTRO embebedor que la migración conserva (M4-03) no pueden volver a la base
/// después de reindexar: el reindexado sella el perfil activo y, si las dejara, la siguiente
/// apertura en escritura las vería compatibles y pisaría los vectores nuevos con los viejos.
#[test]
fn tras_reindexar_las_vec0_de_otro_embebedor_no_pisan_los_vectores_nuevos() {
    use crate::almacen::pruebas_comunes::{caso, construir, leer_referencia, Carpeta};
    let carpeta = Carpeta::nueva();
    let referencia = leer_referencia("vec0_node.json");
    let c = construir(&carpeta, caso(&referencia, "basica"));
    // El corpus de Node estaba sellado con otro modelo (la era e5).
    c.preparar_sin_cache(
        "INSERT INTO corpus_meta(key, value) VALUES ('embed_model', 'Xenova/multilingual-e5-large') ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    )
    .unwrap()
    .ejecutar(&[])
    .unwrap();
    drop(c);
    let ruta = carpeta.fichero("t.db");
    let (codigo, _, err) = correr(
        reindexar,
        &args_de(&ruta),
        1_790_000_000_000,
        &EmbebedorSintetico,
        &SinEmbebedor,
    );
    assert_eq!(codigo, 0, "{err}");
    let tras_reindexar = estado_de(&ruta);
    // Una apertura en escritura (la del demonio o cualquier orden de mantenimiento).
    let mut o = crate::almacen::Opciones::nuevas(&ruta);
    o.modo = crate::almacen::ModoAlmacen::Mantenimiento;
    drop(crate::almacen::Almacen::abrir(o).unwrap());
    let d = diferencias(&tras_reindexar, &estado_de(&ruta));
    assert!(d.is_empty(), "la reapertura cambió los vectores: {d:?}");
}
