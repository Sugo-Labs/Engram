//! Prueba DIFERENCIAL de `engram almacen topics` contra `bin/topics.js` de Node (casos de
//! `tests/datos/gen_consola.mjs`): listado, clusters, fusión, argumentos inválidos; salida, código
//! y estado de las tablas después (la fusión escribe).
//!
//! Lo único que cambia respecto a Node es el nombre de la orden y de la opción (`--merge` ->
//! `--fusionar`) y el texto de la ayuda; la prueba traduce esos nombres en la salida de Node y,
//! en los casos de ayuda y de uso erróneo, compara solo el código y el nº de líneas.

use std::path::Path;

use super::{ejecutar_con, Entorno};
use crate::almacen::consola::banco::{con_raiz_de_prueba, igual, Banco};
use crate::almacen::diferencial::estado::{diferencias, Estado};
use crate::almacen::diferencial::jugador::{fijar_reloj, reloj_del_arnes};
use crate::almacen::{Almacen, ModoAlmacen, Opciones};
use crate::colores::Paleta;
use crate::instalador::orden_en_path::orden_del_proceso;

fn traducir(args: &[String], db: &Path) -> Vec<String> {
    // `--db` va ANTES: `--fusionar` consume los dos operandos que le siguen, sean lo que sean.
    let mut v = vec![
        "topics".to_owned(),
        "--db".to_owned(),
        db.to_str().unwrap().to_owned(),
    ];
    v.extend(args.iter().map(|a| match a.as_str() {
        "--merge" => "--fusionar".to_owned(),
        "--help" => "--ayuda".to_owned(),
        otro => otro.to_owned(),
    }));
    v
}

fn correr(args: &[String], reloj: i64) -> (i32, String, String) {
    fijar_reloj(reloj);
    let por_defecto = || Err::<std::path::PathBuf, String>("ruta por defecto".to_owned());
    let vivo = |_: &Path| false;
    let dir = || None;
    let entorno = Entorno {
        config: &crate::config::Config::desde_pares::<[(&str, &str); 0], &str, &str>([]),
        paleta: Paleta::SIN_COLOR,
        ruta_por_defecto: &por_defecto,
        demonio_vivo: &vivo,
        dir_datos: &dir,
        reloj: reloj_del_arnes,
        zona: crate::compat_js::ZonaHoraria::Fija { minutos: 120 },
        umbrales_organicos: &|| None,
        documentos: &crate::herramientas::SinEmbebedor,
        consultas: &crate::herramientas::SinEmbebedor,
        ttl_handoff_ms: 14.0 * 86_400_000.0,
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let c = ejecutar_con(args, &entorno, &mut out, &mut err);
    (
        c,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

fn estado_de(ruta: &Path) -> Estado {
    let mut o = Opciones::nuevas(ruta);
    o.modo = ModoAlmacen::SoloLectura;
    let (a, _) = Almacen::abrir(o).unwrap();
    Estado::de_almacen(&a).unwrap()
}

/// El texto de Node con los nombres de orden y de opción de Rust.
fn a_nombres_de_rust(t: &str) -> String {
    // La orden de `npm` va por la tabla única; aquí solo el nombre de opción.
    crate::herramientas::diferencial::textos::a_texto_de_rust(t)
        .replace("`--merge` reasigna", "`--fusionar` reasigna")
}

#[test]
fn topics_da_lo_mismo_que_topics_js() {
    let banco = Banco::cargar();
    for c in banco.casos("topics") {
        let (_carpeta, ruta) = banco.montar_base(c.base.as_deref().unwrap());
        let (codigo, out, err) = correr(&traducir(&c.args, &ruta), c.reloj);
        assert_eq!(codigo, c.codigo, "{}: código; stderr: {err}", c.nombre);
        let solo_forma = c.nombre.contains("ayuda")
            || c.nombre.contains("desconocido")
            || c.nombre.contains("posicional");
        if solo_forma {
            crate::argumentos::pruebas::comprobar_forma(&c.nombre, codigo, &out, &err);
        } else {
            igual(
                &format!("{}: stdout", c.nombre),
                &out,
                &a_nombres_de_rust(&c.stdout),
            );
        }
        // Mensaje de error de uso o de ejecución: el de Node va en stderr y el de Rust lo repite.
        if c.codigo >= 2 && !solo_forma {
            assert!(!err.is_empty(), "{}: sin mensaje de error", c.nombre);
        }
        let node = Estado::de_json(c.estado.as_ref().unwrap()).unwrap();
        let d = diferencias(&node, &estado_de(&ruta));
        assert!(d.is_empty(), "{}: estado distinto: {d:?}", c.nombre);
    }
}

/// Las líneas de fusión se pegan en el terminal: con `engram` fuera del PATH dan la ruta completa.
#[test]
fn topics_dicta_la_fusion_tal_como_se_teclea_en_este_equipo() {
    let banco = Banco::cargar();
    let (carpeta, ruta) = banco.montar_base("topics");
    let args = traducir(&[], &ruta);
    let (_, out, err) = con_raiz_de_prueba(
        &crate::config::Config::default(),
        carpeta.ruta(),
        1_780_003_600_000,
        &crate::herramientas::SinEmbebedor,
        &crate::herramientas::SinEmbebedor,
        |entorno, out, err| ejecutar_con(&args, entorno, out, err),
    );
    let fusionar = orden_del_proceso(carpeta.ruta(), "almacen topics --fusionar");
    assert!(out.contains(&format!("      {fusionar} \"")), "{out}{err}");
}

#[test]
fn topics_sin_base_falla_con_3_y_no_la_crea() {
    let (codigo, _, _) = correr(
        &[
            "topics".to_owned(),
            "--db".to_owned(),
            "no/existe.db".to_owned(),
        ],
        0,
    );
    assert_eq!(codigo, 3);
    assert!(!Path::new("no/existe.db").exists());
}
