//! Prueba DIFERENCIAL de `engram verificar` contra `bin/verify.js` de Node (casos de
//! `tests/datos/gen_consola.mjs`): el diagnóstico completo sobre bases con datos y vacía, con un
//! hogar, una raíz y una carpeta de trabajo VACÍOS y temporales (nada del `~/.claude` real).
//!
//! La orden comparte el diagnóstico con la herramienta `health`, cuyo diferencial ya compara cada
//! comprobación con Node (`herramientas::diferencial::salud`); lo que prueba ESTA prueba es la
//! cáscara: la forma de la salida, el veredicto y el código. Se comparan los bloques (rótulo y
//! detalle) que Node y Rust tienen con el MISMO rótulo, con la raíz del caso de Node sustituida por
//! la de Rust; los que difieren son los catalogados (D-112: backend activo, D-113: modelo) y deben
//! ser DOS como mucho (backend y modelo).
//!
//! DIFERENCIA DELIBERADA CON NODE (textos de ganchos al día): las comprobaciones de `SessionEnd`, `SubagentStop`, `PreCompact`, `PostModelSwitch` y el `Stop` de Antigravity dicen lo que hace hoy cada gancho. El oráculo se editó a propósito; NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE (qué carga cada gancho): los textos del genoma, de las preferencias, del gancho de turno y de `SessionStart` dicen lo que se carga hoy en cada sesión y lo que se pide por capas o bajo demanda. El oráculo se editó a propósito en esas frases; NO se regenera.

use std::path::Path;
use std::sync::Arc;

use super::verificar;
use crate::almacen::consola::banco::{con_entorno_de_prueba, Banco};
use crate::almacen::consola::marcadores::Marcadores;
use crate::config::Config;
use crate::herramientas::SinEmbebedor;
use crate::salud::Mundo;

/// Los bloques `(rótulo con icono, detalle)` de la salida de `verify`.
fn bloques(salida: &str) -> Vec<(String, String)> {
    let lineas: Vec<&str> = salida.lines().collect();
    let mut v = Vec::new();
    let mut i = 0;
    while i + 1 < lineas.len() {
        if lineas[i].starts_with("  ") && lineas[i + 1].starts_with("     ") {
            v.push((lineas[i].trim().to_owned(), lineas[i + 1].trim().to_owned()));
            i += 2;
        } else {
            i += 1;
        }
    }
    v
}

/// El mundo del caso: raíz, hogar y carpeta de trabajo vacíos dentro de una carpeta temporal.
fn mundo_de(base: &Path, raiz: &Path, genoma: &str) -> Mundo {
    std::fs::create_dir_all(raiz.join("recursos")).unwrap();
    std::fs::write(raiz.join("recursos/adn.json"), genoma).unwrap();
    let hogar = base.join("hogar");
    let cwd = base.join("trabajo");
    std::fs::create_dir_all(&hogar).unwrap();
    std::fs::create_dir_all(&cwd).unwrap();
    Mundo {
        config: Config::desde_pares::<[(&str, &str); 0], &str, &str>([]),
        raiz: raiz.to_path_buf(),
        hogar: Some(hogar),
        cwd,
        corpus: None,
        ejecutable: raiz
            .join("bin")
            .join(crate::instalador::entorno::nombre_ejecutable(
                crate::tuberia::Plataforma::actual(),
            )),
        version_esperada: None,
        version_de: Arc::new(|_| None),
        revisa_extension_de_editor: false,
        revisa_traslado: false,
        proyectos_extra: Vec::new(),
        traslado: Arc::new(|_| crate::salud::mundo::Traslado::SinSello),
        arranque: Arc::new(|| crate::salud::arranque::Arranque::SinProblema),
        medicion: Arc::new(|| None),
        permisos: Arc::new(Vec::new),
        base_en_disco_de_windows: None,
    }
}

fn correr(args: &[String], base: &Path, genoma: &str, reloj: i64) -> (i32, String, String) {
    let raiz = base.join("raiz");
    con_entorno_de_prueba(reloj, &SinEmbebedor, &SinEmbebedor, |entorno, out, err| {
        let mundo = mundo_de(base, &raiz, genoma);
        verificar::ejecutar(args, entorno, &|_| mundo.clone(), out, err)
    })
}

#[test]
fn verificar_da_lo_mismo_que_verify_js() {
    let banco = Banco::cargar();
    let casos = banco.casos("verificar");
    assert!(casos.len() >= 3);
    for c in casos {
        let (carpeta, ruta) = banco.montar_base(c.base.as_deref().unwrap());
        let base = carpeta.fichero("mundo");
        let raiz = base.join("raiz");
        let args = vec!["--db".to_owned(), ruta.to_str().unwrap().to_owned()];
        let (codigo, out, err) = correr(&args, &base, &banco.genoma(&c.genoma), c.reloj);
        assert_eq!(err, "", "{}: stderr", c.nombre);
        // Las rutas de las dos salidas pasan a marcadores (el oráculo ya las trae marcadas).
        let marcadores = Marcadores::nuevos()
            .con_ruta("@@raiz", &raiz)
            .con_ruta("@@dir", &base)
            .con_ruta("@@tmp", carpeta.ruta());
        let out = marcadores.marcar(&out);
        // D-112: Node daba por activo un backend `e5` que ya no existe. D-585: y nombraba órdenes de
        // `npm` y `src/adn.js` que Rust dice con las de `engram`.
        let node = crate::herramientas::diferencial::textos::a_texto_de_rust(
            &c.stdout.replace("activo=e5", "activo=qwen-gguf"),
        );
        // Cabecera, forma del veredicto y rótulos de Node que Rust también tiene.
        assert!(
            out.starts_with("\n  SUGO Engram — verify (coherencia de instalación)\n\n"),
            "{out}"
        );
        assert!(out.ends_with("\n\n"), "{out}");
        let (de_node, de_rust) = (bloques(&node), bloques(&out));
        let mut coincidentes = 0;
        for (rotulo, detalle) in &de_node {
            if let Some((_, d)) = de_rust.iter().find(|(r, _)| r == rotulo) {
                assert_eq!(d, detalle, "{}: detalle de «{rotulo}»", c.nombre);
                coincidentes += 1;
            }
        }
        assert!(
            coincidentes + 2 >= de_node.len() && de_rust.len() >= 20,
            "{}: demasiadas diferencias ({coincidentes} de {})\n--- rust:\n{out}\n--- node:\n{node}",
            c.nombre,
            de_node.len()
        );
        // El veredicto es de fallo duro en Node (hooks sin cablear) y en Rust igual: mismo código.
        assert_eq!(codigo, c.codigo, "{}: código\n{out}", c.nombre);
    }
}

/// Un cliente que sigue lanzando la 4.x (Node) hace que `verificar` salga con error y lo marque en
/// rojo: lo que ese cliente guarda va a la base vieja, no a esta, y la memoria queda partida sin que
/// nadie lo note. Entorno aislado: hogar y raíz temporales, nada del equipo real.
#[test]
fn un_cliente_en_node_hace_que_verificar_salga_con_error() {
    let banco = Banco::cargar();
    let casos = banco.casos("verificar");
    let c = casos.first().unwrap();
    let (carpeta, ruta) = banco.montar_base(c.base.as_deref().unwrap());
    let base = carpeta.fichero("mundo");
    let raiz = base.join("raiz");
    let args = vec!["--db".to_owned(), ruta.to_str().unwrap().to_owned()];
    let (codigo, out, err) = con_entorno_de_prueba(
        c.reloj,
        &SinEmbebedor,
        &SinEmbebedor,
        |entorno, out, err| {
            let mundo = mundo_de(&base, &raiz, &banco.genoma(&c.genoma));
            let config = crate::instalador::mcp_antigravity::RUTA_BAJO_HOME
                .iter()
                .fold(mundo.hogar.clone().unwrap(), |r, p| r.join(p));
            std::fs::create_dir_all(config.parent().unwrap()).unwrap();
            std::fs::write(
                config,
                r#"{"mcpServers":{"engram":{"command":"node","args":["viejo/src/server.js"]}}}"#,
            )
            .unwrap();
            verificar::ejecutar(&args, entorno, &|_| mundo.clone(), out, err)
        },
    );
    assert_eq!(err, "");
    let marcado = bloques(&out)
        .into_iter()
        .find(|(rotulo, _)| rotulo.contains("Órdenes en forma vieja"))
        .unwrap_or_else(|| panic!("sin la comprobación de migración:\n{out}"));
    assert!(marcado.0.contains('❌'), "{marcado:?}\n{out}");
    assert!(marcado.1.contains("siguen lanzando Node"), "{marcado:?}");
    assert_eq!(codigo, 1, "{out}");
}

#[test]
fn verificar_ayuda_argumento_desconocido_y_base_ausente() {
    let ejecutar = |args: &[&str]| {
        let a: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
        let carpeta = crate::almacen::pruebas_comunes::Carpeta::nueva();
        let base = carpeta.fichero("mundo");
        correr(&a, &base, "{}", 0)
    };
    let (c, out, _) = ejecutar(&["--ayuda"]);
    assert_eq!(c, 0);
    assert!(out.contains("engram verificar"), "{out}");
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

/// Una base nueva en `carpeta`; con `sparks`, dos topics casi duplicados y un Spark que parece una
/// pendiente guardada como recuerdo.
fn base_para_mantenimiento(
    carpeta: &crate::almacen::pruebas_comunes::Carpeta,
    nombre: &str,
    sparks: bool,
) -> std::path::PathBuf {
    use crate::almacen::memorias::{alta, NuevaMemoria};
    use crate::almacen::pruebas_comunes::vector_de_semilla;
    use crate::almacen::{Almacen, ModoAlmacen, Opciones, Sincronizacion, PERFIL_POR_DEFECTO};
    let ruta = carpeta.fichero(nombre);
    let (mut almacen, _) = Almacen::abrir(Opciones {
        ruta: ruta.clone(),
        perfil: PERFIL_POR_DEFECTO,
        estricto: false,
        sincronizacion: Sincronizacion::Normal,
        modo: ModoAlmacen::Demonio,
        reloj: || 1_780_000_000_000,
    })
    .unwrap();
    let filas = [
        ("Plantillas de la web A", "Regla uno.", "plantillas-sugo-ia"),
        (
            "Plantillas de la web B",
            "Regla dos.",
            "plantillas-sugo-ias",
        ),
        (
            "Revisar la release",
            "PENDIENTE de publicar la versión nueva.",
            "otro-tema",
        ),
    ];
    for (trigger, lesson, topic) in filas.iter().filter(|_| sparks) {
        let m = NuevaMemoria {
            trigger: (*trigger).into(),
            lesson: (*lesson).into(),
            topic: Some((*topic).into()),
            vector: vector_de_semilla(trigger.len() as i64, PERFIL_POR_DEFECTO.dimension),
            ..NuevaMemoria::default()
        };
        almacen.escribir(|t| alta(t, &m)).unwrap();
    }
    ruta
}

/// Los topics casi duplicados y los Sparks mal guardados ya no se empujan al modelo en el arranque:
/// `verificar` los enseña como líneas informativas, sin cambiar el veredicto ni el código de salida.
#[test]
fn verificar_ensena_el_mantenimiento_del_corpus_sin_cambiar_el_veredicto() {
    let carpeta = crate::almacen::pruebas_comunes::Carpeta::nueva();
    let genoma = std::fs::read_to_string(
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../recursos/adn.json"),
    )
    .unwrap();
    let ejecutar = |ruta: &Path| {
        let args = vec!["--db".to_owned(), ruta.to_str().unwrap().to_owned()];
        correr(&args, &carpeta.fichero("mundo"), &genoma, 1_780_000_000_000)
    };
    let (codigo_limpio, limpio, _) =
        ejecutar(&base_para_mantenimiento(&carpeta, "limpia.db", false));
    let (codigo, sucio, err) = ejecutar(&base_para_mantenimiento(&carpeta, "sucia.db", true));
    assert_eq!(err, "");
    assert!(
        !limpio.contains("casi duplicados") && !limpio.contains("mal guardada"),
        "{limpio}"
    );
    let bloques = bloques(&sucio);
    let detalle = |rotulo: &str| {
        bloques
            .iter()
            .find(|(r, _)| r.contains(rotulo))
            .map(|(r, d)| (r.clone(), d.clone()))
            .unwrap_or_else(|| panic!("falta «{rotulo}»:\n{sucio}"))
    };
    let (icono, d) = detalle("Topics casi duplicados");
    assert!(icono.contains('✅'), "{icono}");
    assert_eq!(
        d,
        "1 grupo de temas casi duplicados → `engram almacen topics`"
    );
    let (icono, d) = detalle("Sparks que parecen memoria mal guardada");
    assert!(icono.contains('✅'), "{icono}");
    assert_eq!(
        d,
        "1 Spark que parece memoria mal guardada → `engram almacen cosecha`"
    );
    assert_eq!(codigo, codigo_limpio, "informar no debe cambiar el código");
}
