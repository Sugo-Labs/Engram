//! Prueba DIFERENCIAL de `engram almacen cosecha` contra `bin/pending-harvest.js` de Node (casos
//! de `tests/datos/gen_consola.mjs`): listado, JSON, descartes, correcciones del dueño, firma de
//! cada destino (pendiente, handoff, retirada, cadenas, hash igual, tope de lesson/acción/detalle),
//! lotes que fallan y argumentos inválidos; salida, código y estado de las tablas después.
//!
//! Cambia el nombre de la orden y de cuatro opciones (`--apply` -> `--aplicar`, `--skip` ->
//! `--descartar`, `--as-pending` -> `--como-pendiente`, `--as-handoff` -> `--como-handoff`); la
//! prueba traduce esos nombres en los argumentos y en el texto de Node. La ayuda y el uso erróneo
//! se comparan por código y nº de líneas. El embebedor es el sintético, gemelo del de Node.

use std::path::Path;

use super::{ejecutar_con, Entorno};
use crate::almacen::consola::banco::{igual, Banco};
use crate::almacen::diferencial::estado::{diferencias, Estado};
use crate::almacen::diferencial::jugador::{fijar_reloj, reloj_del_arnes};
use crate::almacen::{Almacen, ModoAlmacen, Opciones};
use crate::colores::Paleta;
use crate::herramientas::diferencial::catalogada;
use crate::herramientas::diferencial::dobles::EmbebedorSintetico;
use crate::herramientas::{FuenteDeDocumento, SinEmbebedor};
use crate::instalador::orden_en_path::orden_del_proceso;

fn traducir(a: &str) -> String {
    match a {
        "--apply" => "--aplicar",
        "--skip" => "--descartar",
        "--as-pending" => "--como-pendiente",
        "--as-handoff" => "--como-handoff",
        "--help" => "--ayuda",
        otro => otro,
    }
    .to_owned()
}

fn correr(args: &[String], reloj: i64) -> (i32, String, String) {
    correr_con(args, reloj, &EmbebedorSintetico)
}

fn correr_con(
    args: &[String],
    reloj: i64,
    documentos: &dyn FuenteDeDocumento,
) -> (i32, String, String) {
    correr_en(args, reloj, documentos, &|| None)
}

fn correr_en(
    args: &[String],
    reloj: i64,
    documentos: &dyn FuenteDeDocumento,
    dir: &dyn Fn() -> Option<std::path::PathBuf>,
) -> (i32, String, String) {
    fijar_reloj(reloj);
    let por_defecto = || Err::<std::path::PathBuf, String>("ruta por defecto".to_owned());
    let vivo = |_: &Path| false;
    let entorno = Entorno {
        config: &crate::config::Config::desde_pares::<[(&str, &str); 0], &str, &str>([]),
        paleta: Paleta::SIN_COLOR,
        ruta_por_defecto: &por_defecto,
        demonio_vivo: &vivo,
        dir_datos: dir,
        reloj: reloj_del_arnes,
        zona: crate::compat_js::ZonaHoraria::Fija { minutos: 120 },
        umbrales_organicos: &|| None,
        documentos,
        consultas: &SinEmbebedor,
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
    // Las órdenes de `npm` van por la tabla única; aquí solo los nombres de opción de esta orden.
    crate::herramientas::diferencial::textos::a_texto_de_rust(t)
        .replace("--as-pending", "--como-pendiente")
        .replace("--as-handoff", "--como-handoff")
        .replace("--apply", "--aplicar")
}

#[test]
fn cosecha_da_lo_mismo_que_pending_harvest_js() {
    let banco = Banco::cargar();
    for c in banco.casos("cosecha") {
        let (_carpeta, ruta) = banco.montar_base(c.base.as_deref().unwrap());
        // `--db` va ANTES: las opciones de ids consumen los operandos que les siguen.
        let mut args = vec![
            "cosecha".to_owned(),
            "--db".to_owned(),
            ruta.to_str().unwrap().to_owned(),
        ];
        args.extend(c.args.iter().map(|a| traducir(a)));
        let (codigo, out, err) = correr(&args, c.reloj);
        // Node leía los ids con `parseInt` y descartaba en silencio lo que no era un entero
        // positivo (`3x` era 3, `0` se saltaba); aquí es un error de uso que no toca nada. El
        // vector grabado de Node no se edita: el caso se comprueba contra la divergencia.
        if c.nombre == "cosecha-skip-laxo" {
            assert_eq!(codigo, 2, "{}: stderr: {err}", c.nombre);
            assert!(err.contains("«3x»") && err.contains("«0»"), "{err}");
            assert!(out.is_empty(), "{out}");
            continue;
        }
        assert_eq!(codigo, c.codigo, "{}: código; stderr: {err}", c.nombre);
        let solo_forma = c.nombre.contains("ayuda")
            || c.nombre.contains("desconocido")
            || c.nombre.contains("posicional")
            || c.nombre.ends_with("-negativo");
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
        let node = Estado::de_json(c.estado.as_ref().unwrap()).unwrap();
        // DA-3: Node deja huérfano el vector de lesson de lo que borra (la firma borra); Rust no.
        let d: Vec<_> = diferencias(&node, &estado_de(&ruta))
            .into_iter()
            .filter(|x| catalogada(x, &node, None).is_none())
            .collect();
        assert!(d.is_empty(), "{}: estado distinto: {d:?}", c.nombre);
    }
}

/// Las órdenes del listado se piden al dueño: con `engram` fuera del PATH dan la ruta completa.
#[test]
fn cosecha_dicta_sus_ordenes_tal_como_se_teclean_en_este_equipo() {
    let banco = Banco::cargar();
    let (carpeta, ruta) = banco.montar_base("cosecha");
    let datos = carpeta.fichero("data");
    let args = [
        "cosecha".to_owned(),
        "--db".to_owned(),
        ruta.to_str().unwrap().to_owned(),
    ];
    let (_, out, err) = correr_en(&args, 1_780_003_600_000, &SinEmbebedor, &|| {
        Some(datos.clone())
    });
    let cosechar = orden_del_proceso(carpeta.ruta(), "almacen cosecha");
    for resto in ["--aplicar", "--descartar"] {
        assert!(
            out.contains(&format!("{cosechar} {resto} <id>")),
            "{out}{err}"
        );
    }
}

#[test]
fn cosecha_sin_base_falla_con_3_y_no_la_crea() {
    let (codigo, _, _) = correr(
        &[
            "cosecha".to_owned(),
            "--db".to_owned(),
            "no/existe.db".to_owned(),
        ],
        0,
    );
    assert_eq!(codigo, 3);
    assert!(!Path::new("no/existe.db").exists());
}

/// Sin embebedor disponible (sin el fichero del modelo), firmar un lote con una pendiente falla con
/// el error claro y no cambia nada (el vector se pide ANTES de la transacción); un lote sin
/// pendientes se firma igual.
#[test]
fn cosecha_sin_embebedor_no_firma_pendientes_pero_si_el_resto() {
    let banco = Banco::cargar();
    let (_c, ruta) = banco.montar_base("cosecha");
    let args = |ids: &str| {
        vec![
            "cosecha".to_owned(),
            "--db".to_owned(),
            ruta.to_str().unwrap().to_owned(),
            "--aplicar".to_owned(),
            ids.to_owned(),
        ]
    };
    let antes = estado_de(&ruta);
    let (codigo, _, err) = correr_con(&args("1,3"), 1_780_003_600_000, &SinEmbebedor);
    assert_eq!(codigo, 3, "stderr: {err}");
    assert!(err.contains("cosecha"), "sin mensaje: {err}");
    assert!(diferencias(&antes, &estado_de(&ruta)).is_empty());
    let (codigo, out, err) = correr_con(&args("3,6"), 1_780_003_600_000, &SinEmbebedor);
    assert_eq!(codigo, 0, "stderr: {err}");
    assert!(out.contains("→ handoff 1 · retirados 1"), "{out}");
}

/// Embebedor sintético que, la PRIMERA vez que se le pide un vector, edita la lesson de la memoria
/// `id` desde otra conexión: un escritor ajeno que se cuela entre la detección y la firma.
struct EmbebedorQueEdita {
    ruta: std::path::PathBuf,
    hecho: std::cell::Cell<bool>,
}

impl FuenteDeDocumento for EmbebedorQueEdita {
    fn vector_de_documento(&self, texto: &str) -> Result<Vec<f32>, crate::error::ErrorEmbeddings> {
        if !self.hecho.replace(true) {
            let c = crate::almacen::sqlite::Conexion::abrir(
                &self.ruta,
                crate::almacen::sqlite::ModoApertura::LecturaEscritura,
                crate::almacen::sqlite::Sincronizacion::Normal,
            )
            .unwrap();
            c.ejecutar("UPDATE memories SET lesson = lesson || ' (editada)' WHERE id = 1")
                .unwrap();
        }
        EmbebedorSintetico.vector_de_documento(texto)
    }
}

/// M4-05: si el candidato cambia mientras se embebe (otro proceso lo edita), la firma se aborta
/// entera: no se borra el Spark editado ni se convierte con un vector que ya no es el suyo.
#[test]
fn cosecha_aborta_si_el_plan_cambia_mientras_se_embebe() {
    let banco = Banco::cargar();
    let (_c, ruta) = banco.montar_base("cosecha");
    let documentos = EmbebedorQueEdita {
        ruta: ruta.clone(),
        hecho: std::cell::Cell::new(false),
    };
    let args = vec![
        "cosecha".to_owned(),
        "--db".to_owned(),
        ruta.to_str().unwrap().to_owned(),
        "--aplicar".to_owned(),
        "1,3".to_owned(),
    ];
    let (codigo, _, err) = correr_con(&args, 1_780_003_600_000, &documentos);
    assert!(documentos.hecho.get(), "el doble no llegó a embeber");
    assert_eq!(codigo, 3, "stderr: {err}");
    assert!(err.contains("#1 cambió"), "{err}");
    let c = crate::almacen::sqlite::Conexion::abrir(
        &ruta,
        crate::almacen::sqlite::ModoApertura::SoloLectura,
        crate::almacen::sqlite::Sincronizacion::Normal,
    )
    .unwrap();
    let vivas = c
        .preparar("SELECT COUNT(*) FROM memories WHERE id IN (1, 3)")
        .unwrap()
        .una(&[], |f| f.entero(0))
        .unwrap();
    assert_eq!(vivas, Some(2), "se borró algo de un lote abortado");
}
