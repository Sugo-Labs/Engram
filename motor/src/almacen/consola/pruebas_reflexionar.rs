//! Prueba DIFERENCIAL de `engram almacen reflexionar` contra `bin/cleanup.js` y
//! `bin/contradictions.js` de Node (casos de `tests/datos/gen_consola.mjs`): clusters y pares sobre
//! bases vacía, con datos y sin empates de vector, cada opción, números leídos con la laxitud de
//! `parseInt`/`parseFloat`, fechas `--desde` y argumentos inválidos. Solo lee: se comprueba
//! además que la base no cambia.
//!
//! Cambia el nombre de la orden y de tres opciones (`--since` -> `--desde`, `--threshold` ->
//! `--umbral`, `--contradictions` -> `--contradicciones`); la prueba traduce esos nombres en los
//! argumentos y en el texto de Node. La ayuda y el uso erróneo se comparan por código y nº de
//! líneas.

use std::path::Path;

use super::{ejecutar_con, Entorno};
use crate::almacen::consola::banco::{igual, Banco};
use crate::almacen::diferencial::estado::{diferencias, Estado};
use crate::almacen::diferencial::jugador::{fijar_reloj, reloj_del_arnes};
use crate::almacen::pruebas_comunes::Carpeta;
use crate::almacen::{Almacen, ModoAlmacen, Opciones};
use crate::colores::Paleta;
use crate::compat_js::ZonaHoraria;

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
        zona: ZonaHoraria::Fija { minutos: 120 },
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

/// Un argumento de Node con el nombre que tiene en Rust.
fn traducir(a: &str) -> String {
    match a {
        "--since" => "--desde",
        "--threshold" => "--umbral",
        "--contradictions" => "--contradicciones",
        "--help" => "--ayuda",
        otro => otro,
    }
    .to_owned()
}

/// El texto de Node con los nombres de la orden y de las opciones de Rust.
fn a_nombres_de_rust(t: &str) -> String {
    t.replace("cleanup ·", "reflexionar ·")
        .replace("Filtro --since", "Filtro --desde")
}

#[test]
fn reflexionar_da_lo_mismo_que_cleanup_y_contradictions() {
    let banco = Banco::cargar();
    // La orden solo lee (y la prueba lo comprueba tras cada caso): cada base se monta UNA vez.
    let mut bases: std::collections::HashMap<String, (Carpeta, std::path::PathBuf)> =
        std::collections::HashMap::new();
    for c in banco.casos("reflexionar") {
        let nombre = c.base.clone().unwrap();
        let (_, ruta) = bases
            .entry(nombre.clone())
            .or_insert_with(|| banco.montar_base(&nombre));
        let ruta = ruta.clone();
        let antes = estado_de(&ruta);
        // `--db` va ANTES: una opción con valor consume el argumento que le sigue, sea el que sea.
        let mut args = vec![
            "reflexionar".to_owned(),
            "--db".to_owned(),
            ruta.to_str().unwrap().to_owned(),
        ];
        args.extend(c.args.iter().map(|a| traducir(a)));
        // `contradictions.js` es el alias de `cleanup.js --contradictions`.
        if c.nombre.ends_with("-alias") {
            args.push("--contradicciones".to_owned());
        }
        let (codigo, out, err) = correr(&args, c.reloj);
        // D-670: un valor ausente es error de uso (2) en todas las órdenes; Node lo tomaba como
        // `undefined` y seguía sin filtro de fecha.
        if c.nombre == "refl-desde-sin-valor" {
            crate::argumentos::pruebas::comprobar_forma(&c.nombre, codigo, &out, &err);
            assert_eq!(codigo, 2, "{}: uso erróneo", c.nombre);
            continue;
        }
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
        if c.codigo >= 2 && !solo_forma {
            assert!(!err.is_empty(), "{}: sin mensaje de error", c.nombre);
        }
        let d = diferencias(&antes, &estado_de(&ruta));
        assert!(d.is_empty(), "{}: la orden escribió: {d:?}", c.nombre);
    }
}

#[test]
fn reflexionar_sin_base_falla_con_3_y_no_la_crea() {
    let (codigo, _, _) = correr(
        &[
            "reflexionar".to_owned(),
            "--db".to_owned(),
            "no/existe.db".to_owned(),
        ],
        0,
    );
    assert_eq!(codigo, 3);
    assert!(!Path::new("no/existe.db").exists());
}
