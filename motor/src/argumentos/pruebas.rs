//! Pruebas del dueño de los argumentos: la gramática, el contrato de ayuda y error de uso y la
//! generación de la ayuda a partir de la declaración.

use super::{indice, Gramatica, Lectura, Opcion};

static HIJA: Gramatica = Gramatica::nueva("padre hija", "La hija.")
    .con_opciones(&[Opcion::bandera("simular", "No escribe.")])
    .con_posicionales("destino", 1, Some(1), "Dónde.");

static OTRA: Gramatica = Gramatica::nueva("padre otra", "La otra.");

static PADRE: Gramatica = Gramatica::nueva("padre", "El padre.")
    .con_opciones(&[Opcion::DB, Opcion::JSON])
    .con_subordenes(&[&HIJA, &OTRA]);

static G: Gramatica = Gramatica::nueva("orden", "Una orden de prueba.")
    .con_detalle("Detalle libre.")
    .con_opciones(&[
        Opcion::valor("max", "N", "Máximo.").corto('k'),
        Opcion::bandera("apply", "Aplica.")
            .corto('a')
            .alias(&["aplicar"]),
        Opcion::bandera("dry-run", "Simula."),
        Opcion::valor_opcional("ci", "B", "Intervalos."),
        Opcion::lista("ids", "id", "Identificadores."),
        Opcion::operandos("fusionar", &["viejo", "nuevo"], "Dos operandos."),
        Opcion::bandera("detectar", "Modo."),
        Opcion::bandera("verbose", "Solo con --detectar."),
    ])
    .con_posicionales("consulta", 0, None, "Texto.")
    .con_excluyentes(&[&["apply", "dry-run"]])
    .con_requiere(&[("verbose", &["detectar"])])
    .con_pie("Pie libre.");

/// Lo que las pruebas diferenciales contra Node comprueban de la ayuda y del uso erróneo en lugar
/// del texto, que es de este módulo y no replica el de Node (D-670): ayuda pedida = algo por stdout
/// y nada por stderr; uso erróneo = nada por stdout y, por stderr, la línea que remite a la ayuda.
pub(crate) fn comprobar_forma(nombre: &str, codigo: i32, out: &str, err: &str) {
    if codigo == 0 {
        assert!(
            !out.is_empty() && err.is_empty(),
            "{nombre}: la ayuda va por stdout"
        );
    } else {
        assert!(out.is_empty(), "{nombre}: stdout debe quedar vacío: {out}");
        assert!(
            err.contains("--help"),
            "{nombre}: sin la línea de ayuda: {err}"
        );
    }
}

fn a(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}

fn uso(args: &[&str]) -> String {
    match G.analizar(&a(args)) {
        Lectura::Uso { motivo, .. } => motivo,
        otro => format!("no es un error de uso: {otro:?}"),
    }
}

fn leidos(args: &[&str]) -> super::Leidos {
    match G.analizar(&a(args)) {
        Lectura::Leidos(l) => l,
        otro => panic!("se esperaba Leidos: {otro:?}"),
    }
}

#[test]
fn gramatica_de_parse_args() {
    let l = leidos(&["-k", "5", "--max=7", "-a", "uno", "dos"]);
    assert_eq!(l.valor("max"), Some("7"), "la última aparición manda");
    assert!(l.hay("apply"));
    assert_eq!(l.posicionales(), ["uno", "dos"]);
    assert_eq!(leidos(&["-k5"]).valor("max"), Some("5"));
    assert!(
        leidos(&["--aplicar"]).hay("apply"),
        "el alias es la misma opción"
    );
    // `--` cierra las opciones y `-` es un posicional.
    let l = leidos(&["--", "--apply", "-"]);
    assert!(!l.hay("apply"));
    assert_eq!(l.posicionales(), ["--apply", "-"]);
}

#[test]
fn valores_opcionales_y_listas() {
    let l = leidos(&["--ci", "--apply"]);
    assert!(l.hay("ci") && l.valor("ci").is_none());
    assert_eq!(leidos(&["--ci", "200"]).valor("ci"), Some("200"));
    assert_eq!(leidos(&["--ci=9"]).valor("ci"), Some("9"));
    let l = leidos(&["--ids", "1", "2", "--apply"]);
    assert_eq!(l.valores("ids").collect::<Vec<_>>(), ["1", "2"]);
    assert!(l.hay("apply"));
    assert!(uso(&["--ids"]).contains("necesita al menos un valor"));
}

#[test]
fn los_operandos_fijos_se_toman_tal_cual() {
    let l = leidos(&["--fusionar", "--", "-x", "--apply"]);
    assert_eq!(l.valores("fusionar").collect::<Vec<_>>(), ["--", "-x"]);
    assert!(l.hay("apply"), "tras los operandos la lectura sigue normal");
    assert!(uso(&["--fusionar", "a"]).contains("necesita <viejo> <nuevo>"));
    assert!(uso(&["--fusionar=a"]).contains("operandos sueltos"));
}

#[test]
fn los_errores_de_uso_nombran_la_opcion_culpable() {
    assert!(uso(&["--inventada"]).contains("«--inventada»"));
    assert!(uso(&["-z"]).contains("«-z»"));
    assert!(uso(&["--max"]).contains("«--max» necesita un valor"));
    assert!(uso(&["--max", "--apply"]).contains("ambiguo"));
    assert!(uso(&["--apply=1"]).contains("no lleva valor"));
    assert!(uso(&["-ab"]).contains("«-a»"));
    assert!(uso(&["--apply", "--dry-run"]).contains("--apply y --dry-run no se combinan"));
    assert!(uso(&["--verbose"]).contains("--verbose solo vale con --detectar"));
}

#[test]
fn la_ayuda_gana_aunque_haya_mas_cosas_detras() {
    for peticion in ["--help", "-h", "--ayuda"] {
        match G.analizar(&a(&["--apply", peticion, "--inventada"])) {
            Lectura::Ayuda(t) => assert!(t.starts_with("engram orden — ")),
            otro => panic!("{peticion}: {otro:?}"),
        }
    }
    // Pero no como valor ni tras `--`.
    assert!(uso(&["--max", "-h"]).contains("ambiguo"));
    assert_eq!(leidos(&["--", "-h"]).posicionales(), ["-h"]);
}

#[test]
fn leer_imprime_ayuda_por_stdout_y_uso_por_stderr() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(G.leer(&a(&["--help"]), &mut out, &mut err).err(), Some(0));
    assert!(!out.is_empty() && err.is_empty());
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(G.leer(&a(&["--zzz"]), &mut out, &mut err).err(), Some(2));
    let e = String::from_utf8(err).unwrap_or_default();
    assert!(out.is_empty());
    assert!(
        e.contains("«--zzz»") && e.contains("prueba `engram orden --help`"),
        "{e}"
    );
}

#[test]
fn subordenes_con_opciones_heredadas() {
    let l = match PADRE.analizar(&a(&["--json", "hija", "--db", "x.db", "d"])) {
        Lectura::Leidos(l) => l,
        otro => panic!("{otro:?}"),
    };
    assert_eq!(l.suborden(), Some("hija"));
    assert!(l.hay("json"));
    assert_eq!(l.valor("db"), Some("x.db"));
    assert_eq!(l.posicionales(), ["d"]);
    // Sin distinguir mayúsculas, como el `a_minusculas` que usaba `servicio`.
    assert!(matches!(PADRE.analizar(&a(&["OTRA"])), Lectura::Leidos(_)));
    // Las opciones propias de una suborden no valen en las demás.
    assert!(matches!(
        PADRE.analizar(&a(&["otra", "--simular"])),
        Lectura::Uso { .. }
    ));
    assert!(matches!(PADRE.analizar(&a(&[])), Lectura::Uso { .. }));
    assert!(matches!(PADRE.analizar(&a(&["nada"])), Lectura::Uso { .. }));
    // Falta el posicional de la suborden.
    assert!(matches!(PADRE.analizar(&a(&["hija"])), Lectura::Uso { .. }));
    // La palabra `help` y la ayuda tras el nombre de la suborden.
    assert!(matches!(PADRE.analizar(&a(&["help"])), Lectura::Ayuda(_)));
    match PADRE.analizar(&a(&["hija", "--help"])) {
        Lectura::Ayuda(t) => {
            assert!(t.starts_with("engram padre hija — "));
            assert!(t.contains("--db <ruta>") && t.contains("--simular"), "{t}");
        }
        otro => panic!("{otro:?}"),
    }
}

#[test]
fn el_uso_nombra_la_suborden_culpable() {
    match PADRE.analizar(&a(&["hija", "--zzz"])) {
        Lectura::Uso { gramatica, motivo } => {
            assert_eq!(gramatica.nombre, "padre hija");
            assert!(motivo.contains("«--zzz»"));
        }
        otro => panic!("{otro:?}"),
    }
}

#[test]
fn la_ayuda_sale_de_la_declaracion() {
    let t = G.ayuda();
    for esperado in [
        "engram orden — Una orden de prueba.",
        "Detalle libre.",
        "engram orden [opciones] [consulta...]",
        "-k, --max <N>",
        "-a, --apply, --aplicar",
        "    --dry-run",
        "--ci [B]",
        "--ids <id>...",
        "--fusionar <viejo> <nuevo>",
        "-h, --help, --ayuda",
        "Pie libre.",
    ] {
        assert!(t.contains(esperado), "falta «{esperado}» en:\n{t}");
    }
    assert!(PADRE.ayuda().contains("Subórdenes:\n  hija"));
    assert!(HIJA
        .ayuda()
        .contains("engram padre hija [opciones] <destino>"));
}

#[test]
fn el_indice_lista_cada_orden() {
    let t = indice("engram", &[&G, &PADRE], "  -V, --version  La versión.\n");
    assert!(t.starts_with("uso: engram <orden> [opciones]\n\nÓrdenes:\n  orden"));
    assert!(t.contains("  padre  El padre.") && t.contains("--version"));
}

/// Una opción mal declarada rompería la lectura sin avisar: se comprueba que ninguna gramática de
/// prueba repite nombres entre sus opciones ni usa los de la ayuda.
#[test]
fn los_nombres_no_se_repiten() {
    for g in [&G, &PADRE, &HIJA] {
        let mut vistos: Vec<&str> = Vec::new();
        for o in g.opciones {
            for n in std::iter::once(o.largo)
                .chain(o.alias.iter().copied())
                .chain(o.ocultos.iter().copied())
            {
                assert!(!vistos.contains(&n), "{} repite --{n}", g.nombre);
                assert!(
                    !matches!(n, "help" | "ayuda"),
                    "{} redeclara --{n}",
                    g.nombre
                );
                vistos.push(n);
            }
        }
    }
}

/// Las tres ideas con nombre oficial compartido y sus nombres antiguos como ocultos, tal como las
/// declaran las órdenes reales.
static OFICIALES: Gramatica = Gramatica::nueva("oficial", "Nombres oficiales.")
    .con_opciones(&[
        Opcion::APPLY.ocultos(&["aplicar"]),
        Opcion::DRY_RUN.ocultos(&["seco", "simular"]),
        Opcion::YES.ocultos(&["si"]),
    ])
    .con_excluyentes(&[&["apply", "dry-run"]]);

/// Un alias oculto es la misma opción que la oficial (también para las exclusiones) y la ayuda
/// solo anuncia el nombre oficial con su forma corta.
#[test]
fn los_nombres_ocultos_valen_pero_no_salen_en_la_ayuda() {
    for (antiguo, oficial) in [
        ("--aplicar", "apply"),
        ("--seco", "dry-run"),
        ("--simular", "dry-run"),
        ("--si", "yes"),
    ] {
        match OFICIALES.analizar(&a(&[antiguo])) {
            Lectura::Leidos(l) => assert!(l.hay(oficial), "{antiguo} no es --{oficial}"),
            otro => panic!("{antiguo}: {otro:?}"),
        }
    }
    let t = OFICIALES.ayuda();
    for esperado in ["-a, --apply", "-n, --dry-run", "-y, --yes"] {
        assert!(t.contains(esperado), "falta «{esperado}» en:\n{t}");
    }
    for oculto in ["aplicar", "seco", "simular", "--si"] {
        assert!(!t.contains(oculto), "la ayuda anuncia «{oculto}»:\n{t}");
    }
    for contradiccion in [
        ["--apply", "--seco"],
        ["--aplicar", "--dry-run"],
        ["-a", "--simular"],
    ] {
        assert!(
            matches!(OFICIALES.analizar(&a(&contradiccion)), Lectura::Uso { .. }),
            "{contradiccion:?} debe ser un error de uso"
        );
    }
}
