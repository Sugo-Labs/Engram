//! Las herramientas de preferencias de punta a punta sobre un almacén real, sin demonio: lectura
//! por capas y modo repaso (criterio 7), proponer sin aplicar (8), el «antes y después» del motor
//! (9), la llamada antigua que no escribe (10) y confirmar con espejo. El reparto por el demonio
//! (sesiones MCP distintas, hooks, espejo en disco) lo prueba `tests/demonio_agenda.rs`.

use super::super::diferencial::dobles::EmbebedorSintetico;
use super::super::{
    ejecutar, Contexto, EntornoHerramientas, Herramienta, PresupuestoAuto, RepasoEnMemoria,
    Respuesta, SesionDeRender, SinColmena,
};
use crate::almacen::preferencias::{
    guardar_preferencia, leer_conjunto, medida_de_capa, Conjunto, TOPE_DE_CAPA,
};
use crate::almacen::pruebas_comunes::Carpeta;
use crate::almacen::{Almacen, IdMemoria, Opciones};
use crate::config::Config;
use crate::demonio::sesiones::{Ambito, Origen};
use crate::formato::preferencias::render_base_e_indice;
use crate::json;
use crate::reranker::proveedor::SinReranker;
use std::collections::HashSet;
use std::sync::Mutex;

pub(super) struct SesionVacia;
impl SesionDeRender for SesionVacia {
    fn servidos(&self) -> HashSet<IdMemoria> {
        HashSet::new()
    }
    fn cabecera_mostrada(&self) -> bool {
        false
    }
    fn anotar(&self, _: &[IdMemoria]) {}
}

pub(super) struct SinTope;
impl PresupuestoAuto for SinTope {
    fn limites(&self) -> (u32, u32) {
        (0, 0)
    }
    fn reservar(&self) -> bool {
        false
    }
    fn devolver(&self) {}
}

/// Lo que una llamada devuelve: el texto, si fue error y el espejo que pidió regenerar.
struct Salida {
    texto: String,
    error: bool,
    espejo: Option<Conjunto>,
}

/// Un almacén con la agenda lista para llamar herramientas como una sesión MCP concreta.
struct Banco {
    base: Mutex<Almacen>,
    entorno: EntornoHerramientas,
    _carpeta: Carpeta,
}

impl Banco {
    fn nuevo() -> Banco {
        let carpeta = Carpeta::nueva();
        let almacen = Almacen::abrir(Opciones::nuevas(carpeta.fichero("memories.db")))
            .unwrap()
            .0;
        Banco {
            base: Mutex::new(almacen),
            entorno: EntornoHerramientas::nuevo(
                &Config::desde_pares::<[(&str, &str); 0], &str, &str>([]),
                None,
                None,
            ),
            _carpeta: carpeta,
        }
    }

    /// Siembra preferencias en la base, como las que ya tenía el usuario antes de las capas.
    fn sembrar(&self, textos: &[(&str, &str)]) -> Vec<IdMemoria> {
        self.base
            .lock()
            .unwrap()
            .escribir(|t| {
                textos
                    .iter()
                    .map(|(tr, l)| guardar_preferencia(t, tr, l).map(|r| r.id))
                    .collect()
            })
            .unwrap()
    }

    fn llamar(&self, sesion: &RepasoEnMemoria, h: Herramienta, args: &str) -> Salida {
        let existe = |_: &str| false;
        let mut cx = Contexto {
            base: &self.base,
            documentos: &EmbebedorSintetico,
            consultas: &EmbebedorSintetico,
            reranker: &SinReranker,
            colmena: &SinColmena,
            sesion: &SesionVacia,
            preferencias: sesion,
            entorno: &self.entorno,
            ambito: &Ambito::SinInformar,
            origen: &Origen::default(),
            presupuesto: &SinTope,
            existe: &existe,
            ahora: 1_780_000_000_000,
            efectos: Default::default(),
        };
        let r = ejecutar(h, &mut cx, Some(&json::leer(args).unwrap()));
        let error = r.es_error();
        let texto = match r {
            Respuesta::Texto(t) | Respuesta::Error(t) => t,
            Respuesta::Json(v) => json::escribir(&v).unwrap(),
        };
        Salida {
            texto,
            error,
            espejo: cx.efectos.espejo.take(),
        }
    }

    fn get(&self, s: &RepasoEnMemoria, args: &str) -> Salida {
        self.llamar(s, Herramienta::GetPreferences, args)
    }

    fn set(&self, s: &RepasoEnMemoria, args: &str) -> Salida {
        self.llamar(s, Herramienta::SetPreference, args)
    }

    fn conjunto(&self) -> Conjunto {
        self.base.lock().unwrap().leer(leer_conjunto).unwrap()
    }

    /// Repasa todas las capas del conjunto vigente en la sesión `s`, como haría el modelo.
    fn repasar_todo(&self, s: &RepasoEnMemoria) {
        let mut nombres = vec!["base".to_owned()];
        nombres.extend(
            self.conjunto()
                .capas
                .iter()
                .map(|c| c.nombre.como_texto().to_owned()),
        );
        for n in nombres {
            let r = self.get(s, &format!(r#"{{"capa":"{n}","repaso":true}}"#));
            assert!(!r.error, "{}", r.texto);
        }
    }
}

/// El token de una propuesta aceptada.
fn token_de(texto: &str) -> String {
    texto
        .lines()
        .find_map(|l| l.strip_prefix("Token de confirmación: "))
        .unwrap_or_else(|| panic!("sin token en: {texto}"))
        .to_owned()
}

/// Banco con dos preferencias en la base, una capa `rust` y una entrada en ella (revisión 1).
fn con_capas() -> (Banco, Vec<IdMemoria>) {
    let b = Banco::nuevo();
    let ids = b.sembrar(&[
        ("al escribir", "en español"),
        ("al commitear", "mensaje breve"),
    ]);
    let s = RepasoEnMemoria::nueva("S0");
    b.repasar_todo(&s);
    let p = b.set(
        &s,
        r#"{"revision":0,"plan":[
            {"op":"crear_capa","nombre":"rust","cuando":"vas a escribir Rust","ficheros":["*.rs"]},
            {"op":"crear","capa":"rust","trigger":"al escribir Rust","lesson":"sin unwrap"}]}"#,
    );
    assert!(!p.error, "{}", p.texto);
    let c = b.set(&s, &format!(r#"{{"confirmar":"{}"}}"#, token_de(&p.texto)));
    assert!(!c.error, "{}", c.texto);
    (b, ids)
}

// ── get_preferences ───────────────────────────────────────────────────────────────────────────

#[test]
fn sin_parametros_da_la_base_mas_el_indice_igual_que_el_espejo() {
    let (b, _) = con_capas();
    let s = RepasoEnMemoria::nueva("S1");
    let r = b.get(&s, "{}");
    assert!(!r.error);
    assert_eq!(r.texto, render_base_e_indice(&b.conjunto()));
    assert!(r.texto.contains("en español") && !r.texto.contains("sin unwrap"));
    assert!(r.texto.contains("get_preferences(capa: \"rust\")"));
    // Lo mismo si el cliente manda los parámetros a `null`.
    assert_eq!(b.get(&s, r#"{"capa":null,"repaso":null}"#).texto, r.texto);
}

#[test]
fn pedir_una_capa_da_solo_esa_capa_y_la_base_se_pide_por_su_nombre() {
    let (b, _) = con_capas();
    let s = RepasoEnMemoria::nueva("S1");
    let rust = b.get(&s, r#"{"capa":"rust"}"#);
    assert!(rust.texto.contains("sin unwrap") && !rust.texto.contains("en español"));
    let base = b.get(&s, r#"{"capa":"base"}"#);
    assert!(base.texto.contains("en español") && !base.texto.contains("sin unwrap"));
    // Una lectura normal NO cuenta como repaso: proponer sigue sin estar permitido.
    let r = b.set(
        &s,
        r#"{"revision":1,"plan":[{"op":"retirar_capa","nombre":"rust"}]}"#,
    );
    assert!(
        r.error && r.texto.contains("repasar TODAS las capas"),
        "{}",
        r.texto
    );
}

#[test]
fn los_parametros_mal_puestos_se_rechazan_diciendo_por_que() {
    let (b, _) = con_capas();
    let s = RepasoEnMemoria::nueva("S1");
    for (args, trozo) in [
        (
            r#"{"capa":"nope"}"#,
            "no existe la capa «nope»; las capas son: base, rust",
        ),
        (r#"{"capa":"Mala Capa"}"#, "capa"),
        (r#"{"capa":3}"#, "capa debe ser texto"),
        (r#"{"repaso":"si"}"#, "repaso debe ser booleano"),
        (r#"{"repaso":true}"#, "repaso: true exige indicar la capa"),
        (
            r#"{"historial":true,"capa":"rust"}"#,
            "historial: true no se combina",
        ),
        (r#"{"historial":1}"#, "historial debe ser booleano"),
        (
            r#"{"historial":true,"parte":1}"#,
            "historial: true no se combina con parte",
        ),
        (r#"{"parte":0}"#, "parte debe ser un entero a partir de 1"),
        (r#"{"parte":1.5}"#, "parte debe ser un entero a partir de 1"),
        (r#"{"parte":"2"}"#, "parte debe ser un entero a partir de 1"),
        (
            r#"{"capa":"rust","parte":2}"#,
            "no existe la parte 2: esta lectura tiene 1 en la revisión 1",
        ),
    ] {
        let r = b.get(&s, args);
        assert!(r.error, "{args}");
        assert!(r.texto.starts_with("get_preferences: "), "{}", r.texto);
        assert!(r.texto.contains(trozo), "{args}: {}", r.texto);
    }
}

#[test]
fn el_repaso_antepone_revision_capas_e_instrucciones_y_anota_la_lectura() {
    let (b, _) = con_capas();
    let s = RepasoEnMemoria::nueva("S1");
    let r = b.get(&s, r#"{"capa":"rust","repaso":true}"#);
    assert!(!r.error, "{}", r.texto);
    assert!(r.texto.contains("revisión vigente 1"), "{}", r.texto);
    assert!(r.texto.contains("- base · 2 entradas"), "{}", r.texto);
    assert!(r.texto.contains("- rust · 1 entrada"), "{}", r.texto);
    assert!(r.texto.contains("Cómo guardar o cambiar una preferencia"));
    assert!(r.texto.contains("sin unwrap"));
    // Anotó `rust` pero no `base`: la comprobación nombra solo la que falta.
    let e = b
        .set(
            &s,
            r#"{"revision":1,"plan":[{"op":"retirar_capa","nombre":"rust"}]}"#,
        )
        .texto;
    assert!(e.contains("«base»") && !e.contains("«rust»"), "{e}");
}

#[test]
fn el_historial_lista_las_revisiones_y_sin_ellas_lo_dice() {
    let b = Banco::nuevo();
    let s = RepasoEnMemoria::nueva("S1");
    let vacio = b.get(&s, r#"{"historial":true}"#);
    assert!(
        vacio.texto.contains("todavía no hay revisiones"),
        "{}",
        vacio.texto
    );
    let (b, _) = con_capas();
    let r = b.get(&s, r#"{"historial":true}"#).texto;
    assert!(r.contains("- revisión 1 · "), "{r}");
    assert!(r.contains(" · modelo · 1 crear_capa, 1 crear"), "{r}");
    assert!(r.contains("- revisión 0 · "), "{r}");
    assert!(r.contains("estado previo al primer cambio"), "{r}");
}

// ── set_preference ────────────────────────────────────────────────────────────────────────────

#[test]
fn criterio_7_falta_una_sola_capa_por_repasar_y_se_rechaza_nombrandola() {
    let (b, ids) = con_capas();
    let s = RepasoEnMemoria::nueva("S1");
    let plan = format!(
        r#"{{"revision":1,"plan":[{{"op":"retirar","id":{},"motivo":"sobra"}}]}}"#,
        ids[0]
    );
    for capa in ["base", "rust"] {
        let s = RepasoEnMemoria::nueva("S-parcial");
        b.get(&s, &format!(r#"{{"capa":"{capa}","repaso":true}}"#));
        let falta = if capa == "base" { "rust" } else { "base" };
        let r = b.set(&s, &plan);
        assert!(
            r.error && r.texto.contains(&format!("«{falta}»")),
            "{}",
            r.texto
        );
        assert!(!r.texto.contains(&format!("«{capa}»")), "{}", r.texto);
    }
    b.repasar_todo(&s);
    assert!(!b.set(&s, &plan).error);
}

#[test]
fn criterio_8_y_9_proponer_no_cambia_nada_y_enseña_lo_que_cambia() {
    let (b, ids) = con_capas();
    let s = RepasoEnMemoria::nueva("S1");
    b.repasar_todo(&s);
    let antes = b.conjunto();
    let r = b.set(
        &s,
        &format!(
            r#"{{"revision":1,"resumen":"afino el estilo","plan":[
                {{"op":"retocar","id":{},"lesson":"en español de España, sin relleno","motivo":"más claro"}},
                {{"op":"mover","id":{},"capa":"rust"}}]}}"#,
            ids[0], ids[1]
        ),
    );
    assert!(!r.error, "{}", r.texto);
    assert!(r.espejo.is_none(), "proponer no regenera el espejo");
    assert_eq!(b.conjunto(), antes, "proponer no toca el conjunto");
    // Compuesto por el motor: las frases que cambian y cómo leer el resto.
    assert!(r.texto.contains("NO se ha aplicado nada todavía"));
    assert!(r.texto.contains("Cambio propuesto sobre la revisión 1"));
    assert!(r
        .texto
        .contains("- Se añade: en español de España, sin relleno"));
    assert!(r.texto.contains("Motivo: más claro"));
    assert!(r.texto.contains("Cambia de capa: «base» → «rust»"));
    assert!(r.texto.contains("get_preferences(capa: \"base\")"));
    // La orden al modelo y el token.
    assert!(r.texto.contains("TAL CUAL, sin resumirlo"));
    let token = token_de(&r.texto);
    assert!(r.texto.contains(&format!("{{\"confirmar\": \"{token}\"}}")));

    let c = b.set(&s, &format!(r#"{{"confirmar":"{token}"}}"#));
    assert!(!c.error, "{}", c.texto);
    assert!(c.texto.contains("revisión 2"), "{}", c.texto);
    let espejo = c.espejo.expect("confirmar pide regenerar el espejo");
    assert_eq!(espejo, b.conjunto());
    assert_eq!(espejo.revision.valor(), 2);
    assert!(espejo
        .entradas
        .iter()
        .any(|e| e.lesson == "en español de España, sin relleno"));
}

#[test]
fn el_resumen_por_defecto_describe_el_plan() {
    let (b, ids) = con_capas();
    let s = RepasoEnMemoria::nueva("S1");
    b.repasar_todo(&s);
    let r = b.set(
        &s,
        &format!(
            r#"{{"revision":1,"plan":[{{"op":"retirar","id":{},"motivo":"m"}}]}}"#,
            ids[0]
        ),
    );
    b.set(&s, &format!(r#"{{"confirmar":"{}"}}"#, token_de(&r.texto)));
    assert!(b
        .get(&s, r#"{"historial":true}"#)
        .texto
        .contains(" · modelo · 1 retirar"));
}

#[test]
fn criterio_10_la_llamada_antigua_no_escribe_y_devuelve_el_procedimiento() {
    let (b, _) = con_capas();
    let s = RepasoEnMemoria::nueva("S1");
    let antes = b.conjunto();
    for args in [
        r#"{"trigger":"siempre","lesson":"en español"}"#,
        r#"{"trigger":"otra","lesson":"nueva regla"}"#,
        "{}",
    ] {
        let r = b.set(&s, args);
        assert!(r.error && r.espejo.is_none(), "{args}");
        assert!(r.texto.contains("no se ha guardado nada"), "{}", r.texto);
        assert!(
            r.texto.contains("Cómo guardar o cambiar una preferencia"),
            "{}",
            r.texto
        );
        assert!(r.texto.contains("`confirmar`"), "{}", r.texto);
    }
    assert_eq!(b.conjunto(), antes);
}

#[test]
fn una_propuesta_con_otra_revision_se_rechaza_y_pide_volver_a_leer() {
    let (b, ids) = con_capas();
    let (s1, s2) = (RepasoEnMemoria::nueva("S1"), RepasoEnMemoria::nueva("S2"));
    b.repasar_todo(&s1);
    b.repasar_todo(&s2);
    let plan = |id: IdMemoria, rev: u32| {
        format!(
            r#"{{"revision":{rev},"plan":[{{"op":"retocar","id":{id},"lesson":"v{rev}","motivo":"m"}}]}}"#
        )
    };
    let t1 = token_de(&b.set(&s1, &plan(ids[0], 1)).texto);
    let t2 = token_de(&b.set(&s2, &plan(ids[1], 1)).texto);
    assert!(!b.set(&s1, &format!(r#"{{"confirmar":"{t1}"}}"#)).error);
    // La segunda en confirmar: revisión antigua.
    let r = b.set(&s2, &format!(r#"{{"confirmar":"{t2}"}}"#));
    assert!(r.error && r.texto.contains("vuelve a leer"), "{}", r.texto);
    // Y proponer con la revisión vieja también; con la nueva hace falta repasar otra vez.
    let r = b.set(&s2, &plan(ids[1], 1));
    assert!(r.error && r.texto.contains("vuelve a leer"), "{}", r.texto);
    let r = b.set(&s2, &plan(ids[1], 2));
    assert!(
        r.error && r.texto.contains("repasar TODAS las capas"),
        "{}",
        r.texto
    );
}

#[test]
fn los_argumentos_de_set_preference_mal_formados_se_rechazan_sin_escribir() {
    let (b, ids) = con_capas();
    let s = RepasoEnMemoria::nueva("S1");
    b.repasar_todo(&s);
    let antes = b.conjunto();
    let retirar = format!(r#"[{{"op":"retirar","id":{},"motivo":"m"}}]"#, ids[0]);
    for (args, trozo) in [
        (format!(r#"{{"plan":{retirar}}}"#), "falta `revision`"),
        (
            format!(r#"{{"plan":{retirar},"revision":"1"}}"#),
            "`revision` debe ser un entero",
        ),
        (
            format!(r#"{{"plan":{retirar},"revision":-1}}"#),
            "`revision` debe ser un entero",
        ),
        (
            format!(r#"{{"plan":{retirar},"revision":1,"resumen":5}}"#),
            "`resumen` debe ser texto",
        ),
        (
            r#"{"plan":"retirar todo","revision":1}"#.to_owned(),
            "lista de operaciones",
        ),
        (
            r#"{"plan":[],"revision":1}"#.to_owned(),
            "no trae ninguna operación",
        ),
        (
            r#"{"confirmar":7}"#.to_owned(),
            "`confirmar` debe ser el token",
        ),
        (
            format!(r#"{{"plan":{retirar},"confirmar":"x"}}"#),
            "no los dos",
        ),
        (
            r#"{"confirmar":"no-existe"}"#.to_owned(),
            "no hay ninguna propuesta viva",
        ),
        (
            r#"{"revision":1,"plan":[{"op":"retirar","id":999,"motivo":"m"}]}"#.to_owned(),
            "#999 no es ninguna preferencia",
        ),
    ] {
        let r = b.set(&s, &args);
        assert!(r.error, "{args}: {}", r.texto);
        assert!(r.texto.starts_with("set_preference: "), "{}", r.texto);
        assert!(r.texto.contains(trozo), "{args}: {}", r.texto);
    }
    assert_eq!(b.conjunto(), antes);
}

#[test]
fn un_antes_y_despues_que_no_cabe_entero_no_se_acepta_ni_deja_propuesta() {
    let b = Banco::nuevo();
    let larga_a = "a".repeat(20_000);
    let larga_b = "b".repeat(20_000);
    let ids = b.sembrar(&[("grande", larga_a.as_str())]);
    let s = RepasoEnMemoria::nueva("S1");
    b.repasar_todo(&s);
    // Retocar enseña la regla vieja y la nueva: 2 x 20.000 caracteres pasan del tope.
    let r = b.set(
        &s,
        &format!(
            r#"{{"revision":0,"plan":[{{"op":"retocar","id":{},"lesson":"{larga_b}","motivo":"m"}}]}}"#,
            ids[0]
        ),
    );
    assert!(
        r.error && r.texto.contains(&format!("tope {TOPE_DE_CAPA}")),
        "{}",
        r.texto
    );
    assert!(r.texto.contains("Divídelo en varios planes"), "{}", r.texto);
    // Rechazada: no hay propuesta que confirmar.
    let c = b.set(&s, r#"{"confirmar":"cualquiera"}"#);
    assert!(c.texto.contains("no hay ninguna propuesta viva"));
}

/// Banco con una base por encima del tope, como la de quien ya tenía muchas preferencias antes de
/// las capas (el tope solo se impone al crecer): 94 entradas y unos 73.000 caracteres.
fn con_base_pasada() -> (Banco, Vec<IdMemoria>) {
    let b = Banco::nuevo();
    let filas: Vec<(String, String)> = (0..94)
        .map(|i| {
            (
                format!("situación {i}"),
                format!("regla {i} {}", "ñ".repeat(715)),
            )
        })
        .collect();
    let textos: Vec<(&str, &str)> = filas.iter().map(|(t, l)| (&**t, &**l)).collect();
    let ids = b.sembrar(&textos);
    assert!(medida_de_capa(&b.conjunto().entradas, None) > 72_000);
    (b, ids)
}

/// Lee la base siguiendo lo que dice cada respuesta, como haría el modelo, y devuelve las partes.
fn leer_siguiendo(b: &Banco, s: &RepasoEnMemoria, args: &str) -> Vec<String> {
    let mut partes = vec![b.get(s, &format!("{{{args}}}")).texto];
    while partes.last().unwrap().contains("NO está completa") {
        let n = partes.len() + 1;
        assert!(partes.last().unwrap().contains(&format!("parte: {n})")));
        let coma = if args.is_empty() { "" } else { "," };
        let r = b.get(s, &format!(r#"{{{args}{coma}"parte":{n}}}"#));
        assert!(!r.error, "{}", r.texto);
        partes.push(r.texto);
    }
    partes
}

#[test]
fn una_capa_por_encima_del_tope_se_lee_entera_por_partes_y_se_puede_reducir() {
    let (b, ids) = con_base_pasada();
    let s = RepasoEnMemoria::nueva("S1");
    let plan = format!(
        r#"{{"revision":0,"plan":[{{"op":"retirar","id":{},"motivo":"sobra"}}]}}"#,
        ids[0]
    );
    for args in ["", r#""capa":"base""#, r#""capa":"base","repaso":true"#] {
        let e = b.set(&s, &plan);
        assert!(e.error && e.texto.contains("«base»"), "{}", e.texto);
        let partes = leer_siguiendo(&b, &s, args);
        assert!(partes.len() > 1);
        assert!(partes.iter().all(|p| p.chars().count() <= TOPE_DE_CAPA));
        for id in &ids {
            let cabecera = format!("**#{id} · ");
            let veces: usize = partes.iter().map(|p| p.matches(&cabecera).count()).sum();
            assert_eq!(veces, 1, "#{id}");
        }
    }
    let p = b.set(&s, &plan);
    assert!(!p.error, "{}", p.texto);
    let c = b.set(&s, &format!(r#"{{"confirmar":"{}"}}"#, token_de(&p.texto)));
    assert!(!c.error, "{}", c.texto);
    assert_eq!(b.conjunto().entradas.len(), 93);
}

#[test]
fn con_una_parte_sin_leer_se_rechaza_nombrandola() {
    let (b, ids) = con_base_pasada();
    let s = RepasoEnMemoria::nueva("S1");
    let plan = format!(
        r#"{{"revision":0,"plan":[{{"op":"retirar","id":{},"motivo":"sobra"}}]}}"#,
        ids[0]
    );
    b.get(&s, r#"{"capa":"base","repaso":true}"#);
    let e = b.set(&s, &plan);
    assert!(
        e.error && e.texto.contains("«base» (parte 2)"),
        "{}",
        e.texto
    );
    // Leerla sin `repaso` no la da por repasada.
    b.get(&s, r#"{"capa":"base","parte":2}"#);
    assert!(b.set(&s, &plan).error);
    b.get(&s, r#"{"capa":"base","repaso":true,"parte":2}"#);
    assert!(!b.set(&s, &plan).error);
}

#[test]
fn si_otra_sesion_guarda_a_mitad_del_repaso_hay_que_empezar_de_nuevo() {
    let (b, ids) = con_base_pasada();
    let (s, otra) = (RepasoEnMemoria::nueva("S1"), RepasoEnMemoria::nueva("S2"));
    b.get(&s, r#"{"capa":"base","repaso":true}"#);
    leer_siguiendo(&b, &otra, r#""capa":"base","repaso":true"#);
    let p = b.set(
        &otra,
        &format!(
            r#"{{"revision":0,"plan":[{{"op":"retirar","id":{},"motivo":"m"}}]}}"#,
            ids[1]
        ),
    );
    assert!(
        !b.set(
            &otra,
            &format!(r#"{{"confirmar":"{}"}}"#, token_de(&p.texto))
        )
        .error
    );
    b.get(&s, r#"{"capa":"base","repaso":true,"parte":2}"#);
    let plan = format!(
        r#"{{"revision":1,"plan":[{{"op":"retirar","id":{},"motivo":"m"}}]}}"#,
        ids[0]
    );
    let e = b.set(&s, &plan);
    assert!(
        e.error && e.texto.contains("«base» (parte 1)"),
        "{}",
        e.texto
    );
    b.get(&s, r#"{"capa":"base","repaso":true}"#);
    assert!(!b.set(&s, &plan).error);
}

#[test]
fn una_capa_casi_llena_se_puede_repasar_aunque_la_cabecera_no_quepa_con_ella() {
    let b = Banco::nuevo();
    let ids = b.sembrar(&[
        ("grande uno", &"x".repeat(19_800)),
        ("grande dos", &"y".repeat(19_800)),
    ]);
    assert!(medida_de_capa(&b.conjunto().entradas, None) <= TOPE_DE_CAPA);
    let s = RepasoEnMemoria::nueva("S1");
    assert_eq!(leer_siguiendo(&b, &s, r#""capa":"base""#).len(), 1);
    let partes = leer_siguiendo(&b, &s, r#""capa":"base","repaso":true"#);
    assert_eq!(partes.len(), 2);
    let plan = format!(
        r#"{{"revision":0,"plan":[{{"op":"mover","id":{},"capa":"x"}}]}}"#,
        ids[0]
    );
    // Pasa del repaso y llega a la validación del plan.
    let e = b.set(&s, &plan);
    assert!(e.error && !e.texto.contains("repasar"), "{}", e.texto);
}
