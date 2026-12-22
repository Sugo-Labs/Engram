#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Render de preferencias de punta a punta con el demonio real (criterios 20 y 21 de la spec de
//! las capas, 5.1.0): la herramienta `get_preferences`, el espejo de fichero y el carril en línea
//! del arranque entregan EL MISMO texto (capa base más índice), con capas y sin ellas, y ese texto
//! no cambia aunque se «toque» una preferencia (se retoca y se devuelve a su texto).
//!
//! La base se siembra ANTES de arrancar el demonio y por el dueño del conjunto (un plan), porque
//! crear capas es cosa del modelo con su repaso: aquí solo se prueba el render.

mod comun;

use comun::armado::Armado;
use comun::cruda::{json, Cruda};
use comun::herramientas::{con_variables, herramienta, UnCubo};
use comun::rest::{cuerpo, pedir, servir};
use engram_motor::almacen::preferencias::{aplicar, Origen, Plan, Resumen, Revision};
use engram_motor::almacen::{Almacen, ModoAlmacen, Opciones};
use engram_motor::demonio::Documentos;
use engram_motor::json::{escribir, leer, Valor};
use std::path::PathBuf;
use std::sync::Arc;

/// Siembra la base con el plan `texto` (sobre la revisión 0) sin demonio.
fn sembrar(ruta: &std::path::Path, texto: &str) {
    let mut o = Opciones::nuevas(ruta);
    o.modo = ModoAlmacen::Mantenimiento;
    let (mut almacen, _) = Almacen::abrir(o).unwrap();
    let plan = Plan::desde_json(&leer(texto).unwrap()).unwrap();
    almacen
        .escribir(|t| {
            aplicar(
                t,
                &plan,
                Revision::CERO,
                Origen::Panel,
                &Resumen::nuevo("siembra de la prueba").unwrap(),
            )
        })
        .unwrap();
}

/// Demonio con el espejo encendido en un hogar temporal y la base sembrada con `plan`.
fn montar(nombre: &str, plan: &str) -> (Armado, PathBuf) {
    let mut a = Armado::nuevo(nombre);
    sembrar(&a.bd, plan);
    let hogar = a.dir.join("hogar");
    std::fs::create_dir_all(hogar.join(".claude")).unwrap();
    let tmp = a.dir.join("tmp").to_string_lossy().into_owned();
    let h = hogar.to_string_lossy().into_owned();
    a.config = con_variables(
        &a.config,
        &[
            ("TEMP", &tmp),
            ("TMP", &tmp),
            ("ENGRAM_PREFS_MIRROR", "1"),
            ("ENGRAM_PREFS_MIRROR_HOME", &h),
        ],
    );
    a.arrancar_con(|o| o.documentos = Documentos(Arc::new(UnCubo)));
    let espejo = hogar.join(".claude").join("engram-preferences.md");
    (a, espejo)
}

const CON_CAPAS: &str = r#"[
    {"op":"crear_capa","nombre":"rust","cuando":"vas a escribir Rust","ficheros":["*.rs","Cargo.toml"]},
    {"op":"crear","capa":"base","trigger":"Estilo","lesson":"Español de España."},
    {"op":"crear","capa":"base","trigger":"Calidad","lesson":"Sin atajos."},
    {"op":"crear","capa":"rust","trigger":"Al escribir Rust","lesson":"Sin unwrap."}
]"#;

const SIN_CAPAS: &str = r#"[
    {"op":"crear","capa":"base","trigger":"Estilo","lesson":"Español de España."},
    {"op":"crear","capa":"base","trigger":"Calidad","lesson":"Sin atajos."}
]"#;

/// El texto de `get_preferences()`.
fn por_herramienta(c: &mut Cruda, n: f64) -> String {
    let (t, error) = herramienta(c, n, "S1", "get_preferences", "{}");
    assert!(!error, "{t}");
    t
}

/// Lo que el espejo enseña tras el preámbulo: lo último del fichero.
fn cuerpo_del_espejo(espejo: &std::path::Path) -> String {
    let c = std::fs::read_to_string(espejo).unwrap();
    let corte = c.find("**🎯 Preferencias del usuario").unwrap();
    c[corte..].to_owned()
}

/// El bloque de preferencias que entrega el arranque de Antigravity, el cliente con carril en línea.
fn por_carril_en_linea(c: &mut Cruda, n: f64) -> String {
    let r = c.llamar(
        n,
        "hook.event",
        json(r#"{"hook":"antigravity-session","payload":{},"session_id":"S9"}"#),
    );
    let salida = r
        .campo("result")
        .and_then(|r| r.campo("output"))
        .and_then(Valor::como_texto)
        .unwrap()
        .to_owned();
    let corte = salida.find("**🎯 Preferencias del usuario").unwrap();
    salida[corte..].to_owned()
}

/// Retoca la preferencia `id` a un texto provisional y la devuelve a `original`, las dos veces por
/// la puerta humana (dos revisiones nuevas). Usa los números `n` y `n + 0.5` de petición.
fn ida_y_vuelta(c: &mut Cruda, n: f64, id: u32, original: &str) {
    for (paso, lesson) in [(n, "texto provisional"), (n + 0.5, original)] {
        let params = format!(
            r#"{{"origen":"panel","plan":[{{"op":"retocar","id":{id},"lesson":"{lesson}","motivo":"prueba"}}]}}"#
        );
        let r = c.llamar(paso, "admin.preferenciasAplicar", json(&params));
        assert!(r.campo("result").is_some(), "{r:?}");
    }
}

fn los_tres_canales_dicen_lo_mismo(nombre: &str, plan: &str, con_indice: bool) {
    let (a, espejo) = montar(nombre, plan);
    let mut c = a.cruda_autenticada();

    let herramienta_1 = por_herramienta(&mut c, 1.0);
    assert!(
        herramienta_1.contains("Español de España."),
        "{herramienta_1}"
    );
    assert_eq!(herramienta_1.contains("Capas bajo demanda"), con_indice);
    if con_indice {
        assert!(herramienta_1.contains("get_preferences(capa: \"rust\")"));
        assert!(herramienta_1.contains("Tiene freno"));
        // La regla de la capa no entra en el arranque: solo su índice.
        assert!(!herramienta_1.contains("Sin unwrap."));
    }

    // «Tocar» una preferencia (retocarla y devolverla a su texto, por la puerta humana: la puerta
    // antigua que la tocaba sin cambiarla ya no existe) reescribe el espejo, deja revisiones nuevas
    // y su `updated_at` cambia, pero no debe alterar NADA de lo que se enseña (criterio 21).
    ida_y_vuelta(&mut c, 2.0, 1, "Español de España.");
    let espejo_1 = std::fs::read_to_string(&espejo).unwrap();
    let herramienta_2 = por_herramienta(&mut c, 3.0);
    ida_y_vuelta(&mut c, 4.0, 2, "Sin atajos.");
    assert_eq!(herramienta_1, herramienta_2);
    assert_eq!(herramienta_1, por_herramienta(&mut c, 5.0));
    assert_eq!(espejo_1, std::fs::read_to_string(&espejo).unwrap());

    // Criterio 20: espejo y carril en línea, con el mismo texto que la herramienta.
    // El espejo añade su propio salto de línea final tras el render.
    assert_eq!(cuerpo_del_espejo(&espejo), format!("{herramienta_1}\n"));
    let en_linea = por_carril_en_linea(&mut c, 6.0);
    assert!(
        en_linea.starts_with(&herramienta_1),
        "carril en línea:\n{en_linea}\nherramienta:\n{herramienta_1}"
    );
}

#[test]
fn espejo_carril_en_linea_y_herramienta_coinciden_con_capas() {
    los_tres_canales_dicen_lo_mismo("pr-con-capas", CON_CAPAS, true);
}

#[test]
fn espejo_carril_en_linea_y_herramienta_coinciden_sin_capas() {
    los_tres_canales_dicen_lo_mismo("pr-sin-capas", SIN_CAPAS, false);
}

#[test]
fn el_panel_ensena_la_capa_de_cada_preferencia_en_orden_canonico() {
    let (a, _) = montar("pr-panel", CON_CAPAS);
    let mut c = a.cruda_autenticada();
    let r = c.llamar(1.0, "admin.snapshot", json("{}"));
    let preferencias = r
        .campo("result")
        .and_then(|r| r.campo("preferencias"))
        .and_then(Valor::como_lista)
        .unwrap();
    let vistas: Vec<(String, String)> = preferencias
        .iter()
        .map(|p| {
            (
                p.campo("capa")
                    .and_then(Valor::como_texto)
                    .unwrap()
                    .to_owned(),
                p.campo("trigger")
                    .and_then(Valor::como_texto)
                    .unwrap()
                    .to_owned(),
            )
        })
        .collect();
    // Base primero y, dentro de cada capa, por id (el orden de alta): no «la última tocada arriba».
    assert_eq!(
        vistas,
        vec![
            ("base".to_owned(), "Estilo".to_owned()),
            ("base".to_owned(), "Calidad".to_owned()),
            ("rust".to_owned(), "Al escribir Rust".to_owned()),
        ]
    );
}

/// Nombres y orden de la frontera: las pruebas del panel y de la extensión leen este mismo fichero
/// como lo que les llega del demonio.
#[test]
fn el_panel_y_la_extension_reciben_la_lista_de_capas_del_mismo_dueno() {
    let plan = r#"[
        {"op":"crear_capa","nombre":"rust","cuando":"vas a escribir Rust","ficheros":["*.rs","Cargo.toml"]},
        {"op":"crear_capa","nombre":"php","cuando":"vas a escribir PHP","ficheros":[]},
        {"op":"crear","capa":"rust","trigger":"Al escribir Rust","lesson":"Sin unwrap."}
    ]"#;
    let (a, _) = montar("pr-capas-lista", plan);
    let esperado = include_str!("datos/capas_para_interfaces.json").trim_end();

    let mut c = a.cruda_autenticada();
    let r = c.llamar(1.0, "admin.snapshot", json("{}"));
    let capas = r.campo("result").and_then(|r| r.campo("capas")).unwrap();
    assert_eq!(escribir(capas).unwrap(), esperado);

    let s = servir(&a);
    let g = cuerpo(&pedir(&s, "GET", "/mcp/get_preferences", "", None));
    assert_eq!(escribir(g.campo("capas").unwrap()).unwrap(), esperado);
}
