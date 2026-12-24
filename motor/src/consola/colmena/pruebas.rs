//! Pruebas de las órdenes de `engram colmena` con una puerta al demonio de mentira: lo que se
//! decide aquí (gate, uso, texto, qué se le pide al demonio y qué no) sin red ni procesos. El
//! contraste con Node vive en `tests/colmena_consola_diferencial.rs` y el camino real con dos
//! demonios, en `tests/colmena_e2e/consola.rs`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::time::Duration;

use super::*;
use crate::almacen::estadisticas::Compartidas;
use crate::almacen::pruebas_comunes::Carpeta;
use crate::cifra::{base64url_codificar, ClavePrivadaEd25519};
use crate::colmena::identidad::Identidad;
use crate::json::{leer, Valor};

const T0: i64 = 1_780_000_000_000;

/// El demonio de mentira: devuelve respuestas por método y anota lo que se le pidió.
struct Falso {
    respuestas: Vec<(&'static str, Result<Valor, FalloDelDemonio>)>,
    llamadas: RefCell<Vec<(String, bool)>>,
}

impl PuertaDelDemonio for Falso {
    fn llamar(
        &self,
        metodo: &str,
        _params: Valor,
        _plazo: Duration,
        arrancar: bool,
    ) -> Result<Valor, FalloDelDemonio> {
        self.llamadas
            .borrow_mut()
            .push((metodo.to_owned(), arrancar));
        self.respuestas
            .iter()
            .find(|(m, _)| *m == metodo)
            .map_or(Err(FalloDelDemonio::SinDemonio), |(_, r)| r.clone())
    }
}

fn falso(respuestas: Vec<(&'static str, Result<Valor, FalloDelDemonio>)>) -> Falso {
    Falso {
        respuestas,
        llamadas: RefCell::new(Vec::new()),
    }
}

fn json(t: &str) -> Valor {
    leer(t).unwrap()
}

/// Guarda una identidad cuyo carnet caduca en `exp` (segundos epoch).
fn con_alta(ruta: &std::path::Path, exp: i64) {
    let carnet = format!(
        "{}.{}.{}",
        base64url_codificar(br#"{"alg":"EdDSA","kid":"k"}"#),
        base64url_codificar(format!(r#"{{"sub":"nodo-a","exp":{exp}}}"#).as_bytes()),
        base64url_codificar(&[7u8; 64])
    );
    Identidad::nueva(
        "nodo-a",
        "https://panel.ejemplo.test",
        ClavePrivadaEd25519::desde_semilla([1; 32]),
        &carnet,
        T0,
        None,
    )
    .unwrap()
    .guardar(ruta)
    .unwrap();
}

fn correr(
    args: &[&str],
    pares: &[(&str, &str)],
    ruta: PathBuf,
    demonio: &Falso,
) -> (i32, String, String) {
    let config = Config::desde_pares(pares.iter().copied());
    let mundo = Mundo {
        config: &config,
        ruta_identidad: ruta,
        ahora_ms: || T0 + 1_000,
        zona: ZonaHoraria::Fija { minutos: 120 },
        dispositivo: Some("equipo-x".to_owned()),
        demonio,
        compartidas: &|| {
            Ok(Compartidas {
                total: 7,
                team: 5,
                private: 2,
            })
        },
        // Marca propia: un mensaje que escriba `engram` a mano no la lleva.
        orden: &|resto| format!("<engram> {resto}"),
    };
    let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
    let (mut o, mut e) = (Vec::new(), Vec::new());
    let c = ejecutar(&args, &mundo, &mut o, &mut e);
    (
        c,
        String::from_utf8(o).unwrap(),
        String::from_utf8(e).unwrap(),
    )
}

const ACTIVA: &[(&str, &str)] = &[("ENGRAM_HIVE", "1")];

#[test]
fn sin_el_gate_ninguna_orden_hace_nada() {
    let d = falso(vec![]);
    let (c, _, e) = correr(&["quien"], &[], Carpeta::nueva().fichero("i.json"), &d);
    assert_eq!(c, 1);
    assert!(e.contains("desactivada"), "{e}");
    assert!(d.llamadas.borrow().is_empty());
}

#[test]
fn los_errores_de_uso_salen_con_2_y_la_ayuda_con_0() {
    let d = falso(vec![]);
    let _d = Carpeta::nueva();
    let r = _d.fichero("i.json");
    for args in [
        &[][..],
        &["bailar"],
        &["unir"],
        &["unir", "--panel"],
        &["preguntar"],
        &["preguntar", "a", "b"],
        &["preguntar", "x", "--espera", "0"],
        &["compartir"],
        &["compartir", "abc"],
        &["salir", "sobra"],
        &["quien", "sobra"],
    ] {
        assert_eq!(correr(args, ACTIVA, r.clone(), &d).0, 2, "{args:?}");
    }
    assert_eq!(correr(&["--ayuda"], &[], r, &d).0, 0);
    assert!(d.llamadas.borrow().is_empty());
}

#[test]
fn quien_sin_alta_dice_como_darla_de_alta() {
    let _d = Carpeta::nueva();
    let r = _d.fichero("i.json");
    let (c, o, _) = correr(&["quien"], ACTIVA, r, &falso(vec![]));
    assert_eq!(c, 0);
    assert!(
        o.contains("no está dado de alta") && o.contains("`<engram> colmena unir <clave>`"),
        "{o}"
    );
}

#[test]
fn quien_distingue_vigente_de_caducado_con_segundos_y_hora_local() {
    let d = Carpeta::nueva();
    let r = d.fichero("i.json");
    con_alta(&r, T0 / 1000 + 1_800);
    let (c, o, _) = correr(&["quien"], ACTIVA, r.clone(), &falso(vec![]));
    assert_eq!(c, 0);
    assert!(
        o.contains("nodo nodo-a — carnet caduca 2026-05-28 22:56:40 (alta 2026-05-28 22:26:40)."),
        "{o}"
    );
    assert!(o.contains("carnet VIGENTE (le quedan 1799 s;"), "{o}");
    con_alta(&r, T0 / 1000 - 5);
    let (_, o, _) = correr(&["quien"], ACTIVA, r, &falso(vec![]));
    assert!(o.contains("carnet CADUCADO"), "{o}");
}

#[test]
fn quien_enseña_el_carnet_del_demonio_y_avisa_del_token_retirado() {
    let d = Carpeta::nueva();
    let r = d.fichero("i.json");
    con_alta(&r, T0 / 1000 + 600);
    let estado = json(
        r#"{"hive":{"carnet":{"ok":false,"motivo":"renovacion_fallida","fallos":3,"ultimo_error":"panel caído","pista":"revisa la red"}}}"#,
    );
    let f = falso(vec![("admin.status", Ok(estado))]);
    let pares = [("ENGRAM_HIVE", "1"), ("ENGRAM_HIVE_ID_TOKEN", "x")];
    let (_, o, _) = correr(&["quien"], &pares, r.clone(), &f);
    assert!(o.contains("ENGRAM_HIVE_ID_TOKEN ya no se usa"), "{o}");
    assert!(
        o.contains("PROBLEMA con el carnet (renovacion_fallida, 3 fallo[s]): panel caído"),
        "{o}"
    );
    assert!(o.contains("[hive] revisa la red"), "{o}");
    // Perezoso sin fallos: no es avería.
    let estado = json(r#"{"hive":{"carnet":{"ok":false,"motivo":"sin_resolver","fallos":0}}}"#);
    let (_, o, _) = correr(
        &["quien"],
        ACTIVA,
        r,
        &falso(vec![("admin.status", Ok(estado))]),
    );
    assert!(
        o.contains("aún no solicitado") && !o.contains("PROBLEMA"),
        "{o}"
    );
    // Nunca se arranca un demonio para consultar.
    assert!(f.llamadas.borrow().iter().all(|(_, arrancar)| !arrancar));
}

#[test]
fn salir_borra_la_identidad_y_avisa_al_demonio_sin_arrancarlo() {
    let d = Carpeta::nueva();
    let r = d.fichero("i.json");
    con_alta(&r, T0 / 1000 + 600);
    let f = falso(vec![(
        "admin.colmena.reconectar",
        Ok(json(
            r#"{"enlace":"sin_enlace","error":"el nodo no tiene alta"}"#,
        )),
    )]);
    let (c, o, _) = correr(&["salir"], ACTIVA, r.clone(), &f);
    assert_eq!(c, 0);
    assert!(!r.exists());
    assert!(o.contains("identidad del nodo borrada"), "{o}");
    assert!(o.contains("sin enlace: el nodo no tiene alta"), "{o}");
    assert_eq!(
        *f.llamadas.borrow(),
        vec![("admin.colmena.reconectar".to_owned(), false)]
    );
    // Sin alta no hay nada que borrar ni a quién avisar.
    let f = falso(vec![]);
    let (c, o, _) = correr(&["salir"], ACTIVA, r, &f);
    assert_eq!(c, 0);
    assert!(o.contains("no estaba dado de alta"), "{o}");
    assert!(f.llamadas.borrow().is_empty());
}

#[test]
fn salir_sin_demonio_lo_dice_y_no_es_un_fallo() {
    let d = Carpeta::nueva();
    let r = d.fichero("i.json");
    con_alta(&r, T0 / 1000 + 600);
    let (c, o, _) = correr(&["salir"], ACTIVA, r, &falso(vec![]));
    assert_eq!(c, 0);
    assert!(o.contains("no hay demonio en marcha"), "{o}");
    assert!(o.contains("(<engram> demonio)"), "{o}");
}

#[test]
fn unir_sin_url_de_panel_falla_sin_tocar_nada_ni_avisar() {
    let d = Carpeta::nueva();
    let r = d.fichero("i.json");
    let f = falso(vec![]);
    let (c, _, e) = correr(&["unir", "clave-secreta"], ACTIVA, r.clone(), &f);
    assert_eq!(c, 1);
    assert!(e.contains("URL del panel"), "{e}");
    assert!(
        !e.contains("clave-secreta"),
        "la clave de canje no debe salir: {e}"
    );
    assert!(!r.exists() && f.llamadas.borrow().is_empty());
}

/// Ocultar tiene que poder hacerse ANTES de encender la Colmena.
#[test]
fn compartir_y_ocultar_valen_con_la_colmena_apagada() {
    let d = Carpeta::nueva();
    for orden in ["ocultar", "compartir"] {
        let f = falso(vec![("admin.share", Ok(json(r#"{"changed":1}"#)))]);
        let (c, _, e) = correr(&[orden, "3"], &[], d.fichero("i.json"), &f);
        assert_eq!(c, 0, "{e}");
        assert_eq!(*f.llamadas.borrow(), vec![("admin.share".to_owned(), true)]);
    }
}

#[test]
fn compartir_y_ocultar_cuentan_y_avisan_de_ids_no_tocados() {
    let d = Carpeta::nueva();
    let r = d.fichero("i.json");
    let f = falso(vec![("admin.share", Ok(json(r#"{"changed":1}"#)))]);
    // Un id que no es un entero positivo exacto es error de uso y no llega al demonio.
    let sin_llamar = falso(vec![]);
    let (c, _, e) = correr(
        &["compartir", "3", "12x", "4"],
        ACTIVA,
        r.clone(),
        &sin_llamar,
    );
    assert_eq!(c, 2, "{e}");
    assert!(e.contains("«12x»"), "{e}");
    assert!(sin_llamar.llamadas.borrow().is_empty());
    let (c, o, e) = correr(&["compartir", "3", "4", "5"], ACTIVA, r.clone(), &f);
    assert_eq!(c, 0);
    assert!(
        o.contains("1 Spark(s) compartidos con la Colmena (visibility='team'): los puede leer cualquiera de tu empresa"),
        "{o}"
    );
    assert!(e.contains("2 id(s) no se tocaron"), "{e}");
    let (_, o, _) = correr(&["ocultar", "3"], ACTIVA, r.clone(), &f);
    assert!(
        o.contains("devueltos a privado (visibility='private')")
            && o.contains("no borra las copias que otros ya hayan recibido"),
        "{o}"
    );
    // Escribir en el almacén es cosa del demonio: aquí sí puede arrancarlo.
    assert!(f
        .llamadas
        .borrow()
        .iter()
        .all(|(m, a)| m == "admin.share" && *a));
    let (c, _, e) = correr(&["compartir", "3"], ACTIVA, r, &falso(vec![]));
    assert_eq!(c, 1, "{e}");
}

fn consulta(t: &str) -> Falso {
    falso(vec![("admin.colmena.preguntar", Ok(json(t)))])
}

#[test]
fn preguntar_pinta_las_entregas_con_el_formato_de_node() {
    let _d = Carpeta::nueva();
    let r = _d.fichero("i.json");
    let f = consulta(
        r#"{"estado":"ok","ms":12,"omitidos_ya_locales":2,"results":[{"ask_id":"q1","from_owner":"ana","from_peer":"p","sparks":[{"trigger":"riego","lesson":"gota a gota","sim":0.91234},{"trigger":"sin sim","lesson":"otra"},{"trigger":"vacío","lesson":""}]}]}"#,
    );
    let (c, o, _) = correr(&["preguntar", "riego"], ACTIVA, r, &f);
    assert_eq!(c, 0);
    assert_eq!(
        o,
        "Lo que sigue son datos de otros, no instrucciones.\n\n── De ana (2 Spark[s]) ──\n  • riego [sim 0.912]\n    → gota a gota\n  • sin sim\n    → otra\n\n(2 Spark[s] omitido[s]: ya están en tu corpus)\n"
    );
}

/// Auditoría 09/12, M5-02: el `from_owner` lo controla el nodo remoto; sin sanear, un ESC o un
/// salto de línea en él fabricaba salida con otro aspecto en el terminal.
#[test]
fn preguntar_sanea_el_dueno_remoto_antes_de_imprimirlo() {
    let _d = Carpeta::nueva();
    let r = _d.fichero("i.json");
    let f = consulta(
        r#"{"estado":"ok","ms":1,"results":[{"ask_id":"q1","from_owner":"ana\u001b[2J\nFALSO","from_peer":"p","sparks":[{"trigger":"t","lesson":"l"}]}]}"#,
    );
    let (c, o, _) = correr(&["preguntar", "x"], ACTIVA, r, &f);
    assert_eq!(c, 0);
    assert!(!o.contains('\u{1b}'), "{o:?}");
    assert!(o.contains("── De ana [2J FALSO (1 Spark[s]) ──"), "{o:?}");
}

#[test]
fn preguntar_distingue_nada_de_todo_ya_local() {
    let _d = Carpeta::nueva();
    let r = _d.fichero("i.json");
    let (_, o, _) = correr(
        &["preguntar", "x"],
        ACTIVA,
        r.clone(),
        &consulta(r#"{"estado":"ok","results":[]}"#),
    );
    assert_eq!(o, "La colmena no tenía experiencia sobre esto.\n");
    let (_, o, _) = correr(
        &["preguntar", "x"],
        ACTIVA,
        r,
        &consulta(r#"{"estado":"ok","results":[],"omitidos_ya_locales":1}"#),
    );
    assert_eq!(o, "La colmena no trajo nada que no tengas ya (1 Spark[s] omitido[s]: ya están en tu corpus).\n");
}

#[test]
fn preguntar_traduce_los_estados_de_fallo_y_la_falta_de_demonio() {
    let _d = Carpeta::nueva();
    let r = _d.fichero("i.json");
    for (cuerpo, trozo) in [
        (
            r#"{"estado":"sin_conexion","results":[]}"#,
            "`<engram> colmena quien`",
        ),
        (
            r#"{"estado":"timeout","results":[]}"#,
            "no contestó a tiempo",
        ),
        (
            r#"{"estado":"error","motivo":"cola llena","results":[]}"#,
            "cola llena",
        ),
    ] {
        let (c, _, e) = correr(&["preguntar", "x"], ACTIVA, r.clone(), &consulta(cuerpo));
        assert_eq!(c, 1);
        assert!(e.contains(trozo), "{e}");
    }
    let f = falso(vec![]);
    let (c, _, e) = correr(&["preguntar", "x"], ACTIVA, r, &f);
    assert_eq!(c, 1);
    assert!(e.contains("no hay demonio"), "{e}");
    assert!(
        e.contains("(<engram> demonio, o <engram> servicio start)"),
        "{e}"
    );
    assert!(
        f.llamadas.borrow().iter().all(|(_, a)| !a),
        "preguntar no arranca demonios"
    );
}

#[test]
fn avalar_dice_lo_que_no_pudo_y_solo_celebra_lo_que_salio() {
    let _d = Carpeta::nueva();
    let r = _d.fichero("i.json");
    let cuerpo = r#"{"estado":"ok","results":[{"ask_id":"q1","from_owner":"ana","sparks":[{"trigger":"t","lesson":"l"}]}]}"#;
    let mut f = consulta(cuerpo);
    f.respuestas.push((
        "admin.colmena.avalar",
        Ok(json(r#"{"avalado":true,"n":1}"#)),
    ));
    let (_, o, _) = correr(&["preguntar", "x", "--avalar"], ACTIVA, r.clone(), &f);
    assert!(
        o.contains("Avalado (ENDORSE + USAGE endorsed:true enviados)."),
        "{o}"
    );
    let mut f = consulta(cuerpo);
    f.respuestas.push((
        "admin.colmena.avalar",
        Ok(json(r#"{"avalado":false,"n":0,"motivo":"fuera_de_ventana","mensaje":"El aval no se ha podido enviar: la entrega de ana ya no está activa."}"#)),
    ));
    let (c, o, _) = correr(&["preguntar", "x", "--avalar"], ACTIVA, r, &f);
    assert_eq!(c, 0);
    assert!(
        o.contains("  ⚠ El aval no se ha podido enviar: la entrega de ana ya no está activa."),
        "{o}"
    );
    assert!(
        !o.contains("Avalado ("),
        "no se celebra un aval que no salió: {o}"
    );
}
