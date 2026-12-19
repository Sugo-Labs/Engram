//! Pruebas de las guardas de las capas: el servidor (decisiones sobre un almacén real, con las
//! ENTRADAS REALES de Claude Code capturadas en la fase 0) y la salida de la denegación. El camino
//! del proceso del hook hasta el demonio lo prueba `tests/guardas_demonio.rs`.
//!
//! Los contadores son globales del proceso y estas pruebas corren en paralelo: las que miran un
//! contador toman [`serie`] y comparan diferencias, no valores absolutos.

use super::contadores::{denegaciones, fallos_internos};
use super::servidor::{al_empezar_sesion, atender, Respuesta};
use super::{herramientas, puede_denegar};
use crate::almacen::capas::{crear_capa, CuandoDeCapa, NombreDeCapa, PatronesDeCapa};
use crate::almacen::marcas;
use crate::almacen::pruebas_comunes::{almacen_vacio, Carpeta};
use crate::almacen::Almacen;
use crate::config::Config;
use crate::error::ErrorAlmacen;
use crate::herramientas::contexto::Base;
use crate::json::{leer, Valor};
use std::sync::{Mutex, MutexGuard};

/// Carpeta de las entradas reales, relativa a este crate.
const REALES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../engram/tests/vectores/entradas_reales"
);

static SERIE: Mutex<()> = Mutex::new(());

/// Exclusión de las pruebas que comparan contadores globales.
fn serie() -> MutexGuard<'static, ()> {
    SERIE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Entrada real capturada, con los campos de primer nivel que se indiquen cambiados.
fn real(fichero: &str, cambios: &[(&str, Valor)]) -> Valor {
    let texto = std::fs::read_to_string(format!("{REALES}/{fichero}.json")).unwrap();
    let mut v = leer(&texto).unwrap();
    let Valor::Objeto(o) = &mut v else {
        panic!("la entrada real no es un objeto");
    };
    for (clave, valor) in cambios {
        o.insertar(*clave, valor.clone());
    }
    v
}

fn json(t: &str) -> Valor {
    leer(t).unwrap()
}

/// Almacén temporal con una capa `rust` (patrón `*.rs`) y, opcionalmente, nada más.
struct Banco {
    base: Mutex<Almacen>,
    _carpeta: Carpeta,
}

impl Banco {
    fn vacio() -> Banco {
        let carpeta = Carpeta::nueva();
        let a = almacen_vacio(&carpeta);
        Banco {
            base: Mutex::new(a),
            _carpeta: carpeta,
        }
    }

    fn con_capa(nombre: &str, patrones: &[&str]) -> Banco {
        let b = Banco::vacio();
        b.crear_capa(nombre, patrones);
        b
    }

    fn crear_capa(&self, nombre: &str, patrones: &[&str]) {
        let n = NombreDeCapa::nuevo(nombre).unwrap();
        let c = CuandoDeCapa::nuevo("cuando toque").unwrap();
        let p = PatronesDeCapa::nuevos(patrones).unwrap();
        self.base
            .con(|a| a.escribir(|t| crear_capa(t, &n, &c, &p)))
            .unwrap();
    }

    fn marcas_de(&self, sesion: &str) -> Vec<String> {
        let sesion = sesion.to_string();
        self.base
            .con(|a| {
                a.leer(|l| {
                    let mut todas = Vec::new();
                    for agente in [
                        marcas::Agente::Principal,
                        marcas::Agente::Peon(marcas::IdDePeon::nuevo("a0000000000000001")?),
                    ] {
                        let c = marcas::ContextoDeMarcas::nuevo(&sesion, agente)?;
                        todas.extend(marcas::listar(l, &c)?.into_iter().map(|(m, _)| m));
                    }
                    Ok(todas)
                })
            })
            .unwrap()
    }

    fn atender(&self, entrada: &Valor) -> Respuesta {
        atender(
            &self.base,
            &Config::desde_pares(Vec::<(String, String)>::new()),
            None,
            entrada,
        )
    }

    fn atender_con(
        &self,
        config: &[(&str, &str)],
        cliente: Option<&str>,
        entrada: &Valor,
    ) -> Respuesta {
        atender(
            &self.base,
            &Config::desde_pares(config.iter().copied()),
            cliente,
            entrada,
        )
    }

    /// Carga la capa `capa` como lo haría el modelo: el `PostToolUse` real de una herramienta MCP
    /// con su `tool_name` y su `tool_input` cambiados.
    fn carga(&self, fichero: &str, capa: Option<&str>) {
        let entrada = match capa {
            Some(c) => json(&format!(r#"{{"capa":"{c}"}}"#)),
            None => json("{}"),
        };
        let r = self.atender(&real(
            fichero,
            &[
                (
                    "tool_name",
                    Valor::Texto(herramientas::GET_PREFERENCES.into()),
                ),
                ("tool_input", entrada),
            ],
        ));
        assert_eq!(r, Respuesta::default());
    }
}

fn niega(r: &Respuesta) -> bool {
    r.texto.contains("\"permissionDecision\":\"deny\"")
}

/// Criterio 13: la escritura de un `.rs` se deniega sin la capa y pasa tras cargarla, con `Write` y
/// con `Edit`, usando las entradas reales de la sesión principal.
#[test]
fn escribir_rs_sin_la_capa_cargada_se_deniega_y_tras_cargarla_pasa() {
    let _s = serie();
    let b = Banco::con_capa("rust", &["*.rs"]);
    for escritura in ["pretooluse-write-principal", "pretooluse-edit-principal"] {
        let r = b.atender(&real(escritura, &[]));
        assert!(niega(&r), "{escritura}: {r:?}");
        assert!(r.aviso.is_none());
        assert!(r.texto.contains("«rust»"), "{}", r.texto);
        assert!(r.texto.contains("prueba.rs"), "{}", r.texto);
        assert!(
            r.texto.contains("get_preferences(capa: \\\"rust\\\")"),
            "{}",
            r.texto
        );
    }
    b.carga("posttooluse-mcp-engram-principal", Some("rust"));
    for escritura in ["pretooluse-write-principal", "pretooluse-edit-principal"] {
        assert_eq!(
            b.atender(&real(escritura, &[])),
            Respuesta::default(),
            "{escritura}"
        );
    }
}

/// Una ruta que no delata ninguna capa pasa sin exigir nada ni tocar marcas.
#[test]
fn una_ruta_ajena_a_los_patrones_pasa() {
    let b = Banco::con_capa("rust", &["*.rs"]);
    let r = real(
        "pretooluse-write-principal",
        &[(
            "tool_input",
            json(r#"{"file_path":"C:\\x\\notas.txt","content":"x"}"#),
        )],
    );
    assert_eq!(b.atender(&r), Respuesta::default());
}

/// Con varias capas delatadas y alguna sin cargar, el motivo las nombra todas las que faltan.
#[test]
fn con_varias_capas_faltantes_las_nombra_todas() {
    let b = Banco::con_capa("rust", &["*.rs"]);
    b.crear_capa("plugins", &["*.rs", "*.php"]);
    b.crear_capa("otra", &["*.md"]);
    b.carga("posttooluse-mcp-engram-principal", Some("plugins"));
    let r = b.atender(&real("pretooluse-write-principal", &[]));
    assert!(
        r.texto.contains("«rust»") && !r.texto.contains("«plugins»"),
        "{}",
        r.texto
    );
    let b2 = Banco::con_capa("rust", &["*.rs"]);
    b2.crear_capa("plugins", &["*.rs"]);
    let r = b2.atender(&real("pretooluse-write-principal", &[]));
    assert!(r.texto.contains("«plugins», «rust»"), "{}", r.texto);
    assert!(r.texto.contains("Cárgalas"), "{}", r.texto);
}

/// Criterio 14: el peón comparte `session_id` con el principal pero no hereda sus capas, y al revés.
#[test]
fn el_peon_no_hereda_las_capas_del_principal_ni_al_reves() {
    let b = Banco::con_capa("rust", &["*.rs"]);
    b.carga("posttooluse-mcp-engram-principal", Some("rust"));
    assert_eq!(
        b.atender(&real("pretooluse-write-principal", &[])),
        Respuesta::default()
    );
    assert!(niega(&b.atender(&real("pretooluse-write-subagente", &[]))));
    b.carga("posttooluse-mcp-engram-subagente", Some("rust"));
    assert_eq!(
        b.atender(&real("pretooluse-write-subagente", &[])),
        Respuesta::default()
    );

    let c = Banco::con_capa("rust", &["*.rs"]);
    c.carga("posttooluse-mcp-engram-subagente", Some("rust"));
    assert!(niega(&c.atender(&real("pretooluse-write-principal", &[]))));
}

/// Criterio 15: tras `SessionStart` con origen `compact` (o `clear`) la escritura vuelve a exigir la
/// capa; otro origen no borra nada. `SubagentStop` borra solo las marcas de ese peón.
#[test]
fn compactar_y_cerrar_un_peon_borran_lo_que_toca() {
    let b = Banco::con_capa("rust", &["*.rs"]);
    b.carga("posttooluse-mcp-engram-principal", Some("rust"));
    b.carga("posttooluse-mcp-engram-subagente", Some("rust"));
    let sesion = "11111111-1111-4111-8111-111111111111";
    assert_eq!(b.marcas_de(sesion).len(), 2);

    assert_eq!(al_empezar_sesion(&b.base, sesion, Some("startup")), None);
    assert_eq!(al_empezar_sesion(&b.base, sesion, Some("resume")), None);
    assert_eq!(al_empezar_sesion(&b.base, sesion, None), None);
    assert_eq!(b.marcas_de(sesion).len(), 2, "otros orígenes no borran");

    // El SubagentStop real borra solo al peón.
    assert_eq!(b.atender(&real("subagent-stop", &[])), Respuesta::default());
    assert_eq!(b.marcas_de(sesion), ["capa:rust"], "queda la del principal");
    assert!(niega(&b.atender(&real("pretooluse-write-subagente", &[]))));
    assert_eq!(
        b.atender(&real("pretooluse-write-principal", &[])),
        Respuesta::default()
    );

    for origen in ["compact", "clear"] {
        b.carga("posttooluse-mcp-engram-principal", Some("rust"));
        assert_eq!(al_empezar_sesion(&b.base, sesion, Some(origen)), None);
        assert!(b.marcas_de(sesion).is_empty(), "{origen}");
        assert!(
            niega(&b.atender(&real("pretooluse-write-principal", &[]))),
            "{origen}"
        );
    }
}

/// Criterio 16: sin capas, o con el interruptor apagado, nada se deniega.
#[test]
fn registro_vacio_o_interruptor_apagado_no_deniegan() {
    let vacio = Banco::vacio();
    assert_eq!(
        vacio.atender(&real("pretooluse-write-principal", &[])),
        Respuesta::default()
    );

    let b = Banco::con_capa("rust", &["*.rs"]);
    let entrada = real("pretooluse-write-principal", &[]);
    assert!(niega(&b.atender(&entrada)));
    for apagado in ["0", "false"] {
        assert_eq!(
            b.atender_con(&[("ENGRAM_FRENO_CAPAS", apagado)], None, &entrada),
            Respuesta::default(),
            "{apagado}"
        );
    }
    // Cualquier otro valor deja el freno encendido (kill-switch ON por defecto).
    assert!(niega(&b.atender_con(
        &[("ENGRAM_FRENO_CAPAS", "1")],
        None,
        &entrada
    )));

    // El interruptor apaga el freno y la guarda de turno, NO el marcado.
    let r = b.atender_con(
        &[("ENGRAM_FRENO_CAPAS", "0")],
        None,
        &real(
            "posttooluse-mcp-engram-principal",
            &[
                (
                    "tool_name",
                    Valor::Texto(herramientas::GET_PREFERENCES.into()),
                ),
                ("tool_input", json(r#"{"capa":"rust"}"#)),
            ],
        ),
    );
    assert_eq!(r, Respuesta::default());
    assert_eq!(
        b.marcas_de("11111111-1111-4111-8111-111111111111"),
        ["capa:rust"]
    );
}

/// Un cliente cuyo perfil no admite denegar en `PreToolUse` no recibe freno.
#[test]
fn un_perfil_sin_denegacion_en_pretooluse_no_frena() {
    let b = Banco::con_capa("rust", &["*.rs"]);
    let entrada = real("pretooluse-write-principal", &[]);
    assert!(puede_denegar("claude-code"));
    for cliente in ["antigravity", "vscode", "cursor", "desconocido"] {
        assert!(!puede_denegar(cliente), "{cliente}");
        assert_eq!(
            b.atender_con(&[], Some(cliente), &entrada),
            Respuesta::default(),
            "{cliente}"
        );
    }
    assert!(niega(&b.atender_con(&[], Some("claude-code"), &entrada)));
}

/// Criterio 17: un fallo interno deja pasar la escritura y sube el contador de fallos; una
/// denegación sube el suyo.
#[test]
fn un_fallo_interno_deja_pasar_y_cuenta_y_una_denegacion_cuenta_aparte() {
    let _s = serie();
    // Denegación.
    let b = Banco::con_capa("rust", &["*.rs"]);
    let (f0, d0) = (fallos_internos(), denegaciones());
    assert!(niega(&b.atender(&real("pretooluse-write-principal", &[]))));
    assert_eq!((fallos_internos() - f0, denegaciones() - d0), (0, 1));

    // Fallo 1: la base no se puede leer.
    struct BaseRota;
    impl Base for BaseRota {
        fn con<T>(
            &self,
            _f: impl FnOnce(&mut Almacen) -> Result<T, ErrorAlmacen>,
        ) -> Result<T, ErrorAlmacen> {
            Err(ErrorAlmacen::Regla {
                mensaje: "base ilegible a propósito".into(),
            })
        }
    }
    let (f0, d0) = (fallos_internos(), denegaciones());
    let r = atender(
        &BaseRota,
        &Config::desde_pares(Vec::<(String, String)>::new()),
        None,
        &real("pretooluse-write-principal", &[]),
    );
    assert!(r.texto.is_empty());
    assert!(r.aviso.unwrap().contains("base ilegible"));
    assert_eq!((fallos_internos() - f0, denegaciones() - d0), (1, 0));

    // Fallo 2: un patrón que agota su presupuesto de pasos.
    let hostil = Banco::con_capa("rara", &["*a*a*a*a*a*a*a*a*a*b"]);
    let f0 = fallos_internos();
    let ruta = format!("dir/{}", "a".repeat(5_000));
    let r = hostil.atender(&real(
        "pretooluse-write-principal",
        &[("tool_input", json(&format!(r#"{{"file_path":"{ruta}"}}"#)))],
    ));
    assert!(r.texto.is_empty(), "{r:?}");
    assert!(r.aviso.is_some());
    assert_eq!(fallos_internos() - f0, 1);
}

/// Criterio 18: confirmar en el mismo turno en que se propuso se deniega; en turnos distintos pasa.
#[test]
fn proponer_y_confirmar_en_el_mismo_turno_se_deniega() {
    let _s = serie();
    let b = Banco::vacio();
    let pre = |entrada: &str, turno: &str, extra: &[(&str, Valor)]| {
        let mut cambios = vec![
            (
                "tool_name",
                Valor::Texto(herramientas::SET_PREFERENCE.into()),
            ),
            ("tool_input", json(entrada)),
            ("prompt_id", Valor::Texto(turno.into())),
        ];
        cambios.extend_from_slice(extra);
        b.atender(&real("pretooluse-mcp-engram-principal", &cambios))
    };
    // Mismo turno: proponer y confirmar.
    assert_eq!(
        pre(r#"{"plan":[],"revision":3}"#, "T1", &[]),
        Respuesta::default()
    );
    let r = pre(r#"{"confirmar":"abc"}"#, "T1", &[]);
    assert!(niega(&r), "{r:?}");
    assert!(r.texto.contains("siguiente"), "{}", r.texto);
    // Turno distinto: pasa.
    assert_eq!(
        pre(r#"{"confirmar":"abc"}"#, "T2", &[]),
        Respuesta::default()
    );
    // Una nueva propuesta en T3 y su confirmación en T3 se deniega otra vez.
    assert_eq!(pre(r#"{"plan":[]}"#, "T3", &[]), Respuesta::default());
    assert!(niega(&pre(r#"{"confirmar":"abc"}"#, "T3", &[])));
    // La llamada antigua no es ni propuesta ni confirmación.
    assert_eq!(
        pre(r#"{"trigger":"a","lesson":"b"}"#, "T3", &[]),
        Respuesta::default()
    );
    // Confirmar sin haber propuesto en este contexto pasa (es una red, no una prueba).
    let peon = |entrada: &str| {
        b.atender(&real(
            "pretooluse-mcp-engram-subagente",
            &[
                (
                    "tool_name",
                    Valor::Texto(herramientas::SET_PREFERENCE.into()),
                ),
                ("tool_input", json(entrada)),
                ("prompt_id", Valor::Texto("T3".into())),
            ],
        ))
    };
    assert_eq!(peon(r#"{"confirmar":"abc"}"#), Respuesta::default());
    // Dentro de un peón el turno es el del principal: proponer y confirmar en él se deniega siempre.
    assert_eq!(peon(r#"{"plan":[]}"#), Respuesta::default());
    assert!(niega(&peon(r#"{"confirmar":"abc"}"#)));
}

/// Marcar la carga: `base`, sin `capa`, un nombre que no es de capa o una capa que no está en el
/// registro no anotan nada y no son un fallo.
#[test]
fn solo_se_marca_una_capa_valida_y_registrada() {
    let _s = serie();
    let b = Banco::con_capa("rust", &["*.rs"]);
    let f0 = fallos_internos();
    let sesion = "11111111-1111-4111-8111-111111111111";
    for capa in [
        Some("base"),
        None,
        Some("No Valida!"),
        Some("fantasma"),
        Some(""),
    ] {
        b.carga("posttooluse-mcp-engram-principal", capa);
    }
    assert!(b.marcas_de(sesion).is_empty());
    // `capa` que no es texto.
    let r = b.atender(&real(
        "posttooluse-mcp-engram-principal",
        &[
            (
                "tool_name",
                Valor::Texto(herramientas::GET_PREFERENCES.into()),
            ),
            ("tool_input", json(r#"{"capa":7}"#)),
        ],
    ));
    assert_eq!(r, Respuesta::default());
    assert_eq!(fallos_internos(), f0, "nada de esto es un fallo interno");
    b.carga("posttooluse-mcp-engram-principal", Some("rust"));
    assert_eq!(b.marcas_de(sesion), ["capa:rust"]);
}

/// Entradas hostiles: pasan sin pánico y, si el motivo es una entrada inservible, cuentan.
#[test]
fn las_entradas_hostiles_pasan_sin_panico_y_cuentan() {
    let _s = serie();
    let b = Banco::con_capa("rust", &["*.rs"]);
    let casos = [
        // Sin `tool_input`.
        real("pretooluse-write-principal", &[("tool_input", Valor::Nulo)]),
        // `tool_input` que no es un objeto.
        real(
            "pretooluse-write-principal",
            &[("tool_input", json("[1,2]"))],
        ),
        // La ruta no es texto.
        real(
            "pretooluse-write-principal",
            &[("tool_input", json(r#"{"file_path":42}"#))],
        ),
        real(
            "pretooluse-write-principal",
            &[("tool_input", json(r#"{"file_path":null}"#))],
        ),
        // Ruta vacía.
        real(
            "pretooluse-write-principal",
            &[("tool_input", json(r#"{"file_path":""}"#))],
        ),
        // Ruta de 100.000 caracteres.
        real(
            "pretooluse-write-principal",
            &[(
                "tool_input",
                json(&format!(r#"{{"file_path":"{}.rs"}}"#, "a".repeat(100_000))),
            )],
        ),
        // Cuaderno sin `notebook_path` (lleva `file_path`, que no es su campo).
        real(
            "pretooluse-write-principal",
            &[("tool_name", Valor::Texto("NotebookEdit".into()))],
        ),
    ];
    for (i, caso) in casos.iter().enumerate() {
        let f0 = fallos_internos();
        let r = b.atender(caso);
        assert!(r.texto.is_empty(), "caso {i}: {r:?}");
        assert!(r.aviso.is_some(), "caso {i}");
        assert_eq!(fallos_internos() - f0, 1, "caso {i}");
    }
    // Una sesión inservible con una ruta que SÍ delata una capa también cuenta.
    for sesion in [
        Valor::Nulo,
        Valor::Numero(3.0),
        Valor::Texto("s".repeat(500)),
    ] {
        let f0 = fallos_internos();
        let r = b.atender(&real(
            "pretooluse-write-principal",
            &[("session_id", sesion)],
        ));
        assert!(r.texto.is_empty());
        assert_eq!(fallos_internos() - f0, 1);
    }
    // Entradas que no son de las guardas: ni una lectura ni un fallo.
    let f0 = fallos_internos();
    for t in [
        "null",
        "[]",
        "7",
        r#""x""#,
        "{}",
        r#"{"hook_event_name":5}"#,
    ] {
        assert_eq!(b.atender(&json(t)), Respuesta::default(), "{t}");
    }
    assert_eq!(fallos_internos(), f0);
}

/// Una herramienta que no es de las vigiladas no se toca: `Read` pasa aunque delate una capa.
#[test]
fn las_herramientas_no_vigiladas_pasan() {
    let b = Banco::con_capa("rust", &["*.rs"]);
    let r = real(
        "pretooluse-write-principal",
        &[("tool_name", Valor::Texto("Read".into()))],
    );
    assert_eq!(b.atender(&r), Respuesta::default());
}

/// El `NotebookEdit` saca su ruta de `notebook_path`.
#[test]
fn el_cuaderno_se_vigila_por_notebook_path() {
    let b = Banco::con_capa("datos", &["*.ipynb"]);
    let r = real(
        "pretooluse-write-principal",
        &[
            ("tool_name", Valor::Texto("NotebookEdit".into())),
            ("tool_input", json(r#"{"notebook_path":"C:\\x\\a.ipynb"}"#)),
        ],
    );
    assert!(niega(&b.atender(&r)));
}

/// La tabla de `marcas_de_hook` solo tiene lo que ponen las guardas, y un `Objeto` mal formado no
/// rompe nada: guarda de DRY de los nombres.
#[test]
fn el_nombre_de_la_marca_de_capa_es_el_del_dueno() {
    let b = Banco::con_capa("rust", &["*.rs"]);
    b.carga("posttooluse-mcp-engram-principal", Some("rust"));
    assert_eq!(
        b.marcas_de("11111111-1111-4111-8111-111111111111"),
        [super::contexto::marca_de_capa(
            &NombreDeCapa::nuevo("rust").unwrap()
        )]
    );
}
