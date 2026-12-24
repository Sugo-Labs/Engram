//! Pruebas del paso de las skills INCRUSTADAS en el ejecutable (`skills::planificar_incrustadas`):
//! materializarlas en la instalación, enlazarlas en `~/.claude/skills`, reapuntar el enlace que
//! dejó la 4.x o uno roto, no enlazar las de la carpeta de trabajo, no tocar nada del usuario y
//! deshacerlo al desinstalar. Las máquinas de juguete son las de [`super::pruebas_node`] (una raíz sin `package.json`: no es un clon).

use super::accion::{Accion, Tipo};
use super::enlace::crear_enlace_de_carpeta;
use super::estilo_ruta::norm_path;
use super::orden_en_path::orden;
use super::plan_retirada;
use super::pruebas_node::{aplicar, escribir_en, Maquina};
use super::skills::{planificar_incrustadas, planificar_retirada_incrustadas};
use crate::recursos;
use std::path::{Path, PathBuf};

const NOMBRE: &str = "SLE-minar";

/// `~/.claude/skills/SLE-minar`.
fn enlace_global(m: &Maquina) -> PathBuf {
    Path::new(&m.entorno.home)
        .join(".claude")
        .join("skills")
        .join(NOMBRE)
}

/// `<raíz>/skills/SLE-minar`: donde el instalador deja la skill incrustada.
fn materializada(m: &Maquina) -> PathBuf {
    Path::new(&m.entorno.raiz).join("skills").join(NOMBRE)
}

fn plan(m: &Maquina) -> Vec<Accion> {
    planificar_incrustadas(&m.entorno)
}

/// ¿Es `enlace` un enlace que apunta a `destino`?
fn apunta_a(enlace: &Path, destino: &Path) -> bool {
    std::fs::read_link(enlace)
        .is_ok_and(|o| norm_path(&o.to_string_lossy()) == norm_path(&destino.to_string_lossy()))
}

fn dejar_enlace(enlace: &Path, destino: &Path) {
    std::fs::create_dir_all(enlace.parent().unwrap()).unwrap();
    crear_enlace_de_carpeta(&destino.to_string_lossy(), &enlace.to_string_lossy()).unwrap();
}

fn es_enlace(ruta: &Path) -> bool {
    std::fs::symlink_metadata(ruta).is_ok_and(|m| m.file_type().is_symlink())
}

fn contenido_incrustado() -> &'static str {
    &recursos::skills()
        .iter()
        .find(|(n, _)| *n == NOMBRE)
        .unwrap()
        .1
}

/// (a) Instalación limpia: la skill se escribe tal cual la lleva el ejecutable y se enlaza.
#[test]
fn una_instalacion_limpia_materializa_la_skill_y_la_enlaza() {
    let m = Maquina::nueva("sk-limpia", true);
    let acciones = plan(&m);
    assert_eq!(acciones.len(), 1, "{acciones:?}");
    assert_eq!(acciones[0].tipo, Tipo::Enlazar);
    aplicar(&m, acciones);
    assert_eq!(
        std::fs::read_to_string(materializada(&m).join("SKILL.md")).unwrap(),
        contenido_incrustado()
    );
    assert!(apunta_a(&enlace_global(&m), &materializada(&m)));
}

/// Convierte `carpeta` en un clon (o una 4.x) de Engram.
fn hacer_clon(carpeta: &Path) {
    escribir_en(
        &carpeta.join("package.json"),
        r#"{"name":"sugo-labs-engram"}"#,
    );
}

/// (b) El enlace que dejó la 4.x (a la carpeta de Node) se reapunta a la instalación, y la carpeta
/// de la 4.x no se toca.
#[test]
fn el_enlace_a_la_4x_se_reapunta_sin_tocar_la_carpeta_de_la_4x() {
    let m = Maquina::nueva("sk-4x", true);
    hacer_clon(&m.origen());
    let vieja = m.origen().join(".claude").join("skills").join(NOMBRE);
    escribir_en(&vieja.join("SKILL.md"), "# de la 4.x\n");
    dejar_enlace(&enlace_global(&m), &vieja);
    let acciones = plan(&m);
    assert_eq!(acciones.len(), 1, "sin avisos a mano: {acciones:?}");
    aplicar(&m, acciones);
    assert!(apunta_a(&enlace_global(&m), &materializada(&m)));
    assert_eq!(
        std::fs::read_to_string(vieja.join("SKILL.md")).unwrap(),
        "# de la 4.x\n"
    );
}

/// (c) Un enlace roto (la 4.x ya se borró) se reapunta.
#[test]
fn un_enlace_roto_se_reapunta() {
    let m = Maquina::nueva("sk-roto", true);
    let borrada = m.base.join("borrada").join(NOMBRE);
    std::fs::create_dir_all(&borrada).unwrap();
    dejar_enlace(&enlace_global(&m), &borrada);
    std::fs::remove_dir_all(m.base.join("borrada")).unwrap();
    assert!(!enlace_global(&m).exists(), "el enlace debe estar roto");
    let acciones = plan(&m);
    assert_eq!(acciones.len(), 1, "{acciones:?}");
    aplicar(&m, acciones);
    assert!(apunta_a(&enlace_global(&m), &materializada(&m)));
}

/// (d) Lo del usuario no se toca: una carpeta real con ese nombre, o un enlace suyo a otra cosa,
/// sale como «revisar a mano» y se queda como estaba.
#[test]
fn lo_del_usuario_no_se_toca_y_se_enseña_a_mano() {
    let m = Maquina::nueva("sk-ajeno", true);
    escribir_en(&enlace_global(&m).join("SKILL.md"), "# mío\n");
    let acciones = plan(&m);
    assert_eq!(acciones.len(), 2, "{acciones:?}");
    assert_eq!(acciones[1].tipo, Tipo::Manual);
    let repetir = format!("repite {}", orden(&m.entorno, "instalar --apply"));
    assert!(acciones[1].descripcion.ends_with(&repetir), "{acciones:?}");
    assert_eq!(
        norm_path(&acciones[1].ruta),
        norm_path(&enlace_global(&m).to_string_lossy())
    );
    aplicar(&m, acciones);
    assert!(!es_enlace(&enlace_global(&m)));
    assert_eq!(
        std::fs::read_to_string(enlace_global(&m).join("SKILL.md")).unwrap(),
        "# mío\n"
    );

    let m = Maquina::nueva("sk-ajeno-enlace", true);
    let suya = m.base.join("mis-skills").join("otra");
    escribir_en(&suya.join("SKILL.md"), "# otra\n");
    dejar_enlace(&enlace_global(&m), &suya);
    let acciones = plan(&m);
    assert_eq!(acciones.len(), 2, "{acciones:?}");
    assert_eq!(acciones[1].tipo, Tipo::Manual);
    aplicar(&m, acciones);
    assert!(apunta_a(&enlace_global(&m), &suya));
}

/// (e) Segunda pasada: no escribe ni enlaza nada (ni siquiera cambia la fecha del fichero).
#[test]
fn la_segunda_pasada_no_escribe_nada() {
    let m = Maquina::nueva("sk-segunda", true);
    aplicar(&m, plan(&m));
    let fichero = materializada(&m).join("SKILL.md");
    let antes = std::fs::metadata(&fichero).unwrap().modified().unwrap();
    let texto = aplicar(&m, plan(&m));
    assert!(texto.contains("0 materializada(s)"), "{texto}");
    assert!(
        texto.contains("0 creados · 0 re-enlazados · 3 ya OK"),
        "{texto}"
    );
    assert_eq!(
        std::fs::metadata(&fichero).unwrap().modified().unwrap(),
        antes
    );
    // Si la versión nueva trae otro texto, se renueva (aquí, un fichero que ya no coincide).
    std::fs::write(&fichero, "# rancio\n").unwrap();
    let texto = aplicar(&m, plan(&m));
    assert!(texto.contains("1 materializada(s)"), "{texto}");
    assert_eq!(
        std::fs::read_to_string(&fichero).unwrap(),
        contenido_incrustado()
    );
}

/// (f) Desinstalar quita el enlace y la carpeta materializada, y no toca lo ajeno.
#[test]
fn desinstalar_retira_el_enlace_y_la_carpeta_materializada() {
    let m = Maquina::nueva("sk-desinstalar", true);
    aplicar(&m, plan(&m));
    let retirada = planificar_retirada_incrustadas(&m.entorno).expect("hay un enlace nuestro");
    assert_eq!(retirada.tipo, Tipo::Retirar);
    let plan_retirada = plan_retirada::planificar(&m.entorno, None, false, true);
    aplicar(&m, plan_retirada.acciones);
    assert!(
        std::fs::symlink_metadata(enlace_global(&m)).is_err(),
        "el enlace debe desaparecer"
    );
    assert!(
        !Path::new(&m.entorno.raiz).join("skills").exists(),
        "la carpeta materializada se va con el motor"
    );
    assert!(planificar_retirada_incrustadas(&m.entorno).is_none());

    // Un enlace del usuario con el mismo nombre no es nuestro: ni se planifica ni se retira.
    let m = Maquina::nueva("sk-desinstalar-ajeno", true);
    let suya = m.base.join("mis-skills").join("otra");
    escribir_en(&suya.join("SKILL.md"), "# otra\n");
    dejar_enlace(&enlace_global(&m), &suya);
    assert!(planificar_retirada_incrustadas(&m.entorno).is_none());
}

/// El enlace a las skills de otra instalación (raíz con marcador) también se reapunta, y se dice de
/// dónde a dónde en el plan y al aplicar. Sin nada que reapuntar, no se menciona.
#[test]
fn el_enlace_a_otra_instalacion_se_reapunta_y_se_dice() {
    let m = Maquina::nueva("sk-otra-instalacion", true);
    let otra = m.base.join("otra");
    crate::rutas::instalacion::marcar(&otra).unwrap();
    let suya = otra.join("skills").join(NOMBRE);
    escribir_en(&suya.join("SKILL.md"), "# de la otra\n");
    dejar_enlace(&enlace_global(&m), &suya);
    let acciones = plan(&m);
    assert_eq!(acciones.len(), 1, "{acciones:?}");
    let descripcion = &acciones[0].descripcion;
    let vieja = suya.to_string_lossy().into_owned();
    assert!(
        descripcion.contains("reapuntará")
            && descripcion.contains(&vieja)
            && descripcion.contains(&*materializada(&m).to_string_lossy()),
        "{descripcion}"
    );
    let texto = aplicar(&m, acciones);
    assert!(
        texto.contains("reapuntado de") && texto.contains(&vieja),
        "{texto}"
    );
    assert!(apunta_a(&enlace_global(&m), &materializada(&m)));

    let m = Maquina::nueva("sk-sin-reapunte", true);
    assert!(!plan(&m)[0].descripcion.contains("reapuntará"));
}

/// Un enlace del usuario a una skill suya que se llama igual no se toca, aunque tenga su `SKILL.md`
/// y aunque sea la de un proyecto.
#[test]
fn un_enlace_del_usuario_a_una_skill_suya_del_mismo_nombre_no_se_toca() {
    for (caso, partes) in [
        ("suelta", &["mis-skills"][..]),
        ("proyecto", &["proyecto", ".claude", "skills"][..]),
        ("carpeta-skills", &["cosas", "skills"][..]),
    ] {
        let m = Maquina::nueva(&format!("sk-suya-{caso}"), true);
        let suya = partes
            .iter()
            .fold(m.base.clone(), |r, p| r.join(p))
            .join(NOMBRE);
        escribir_en(&suya.join("SKILL.md"), "# mía\n");
        dejar_enlace(&enlace_global(&m), &suya);
        let acciones = plan(&m);
        assert_eq!(acciones.len(), 2, "{caso}: {acciones:?}");
        assert_eq!(acciones[1].tipo, Tipo::Manual, "{caso}");
        let texto = aplicar(&m, acciones);
        assert!(texto.contains("no se toca"), "{caso}: {texto}");
        assert!(apunta_a(&enlace_global(&m), &suya), "{caso}");
    }
}

/// El plan completo del instalador no enlaza las skills de la carpeta desde la que se lanza, ni
/// deja que una de ellas ocupe el nombre de una de Engram.
#[test]
fn las_skills_de_la_carpeta_de_trabajo_no_se_enlazan() {
    let m = Maquina::nueva("sk-del-proyecto", true);
    let del_proyecto = Path::new(&m.entorno.cwd).join(".claude").join("skills");
    for nombre in ["falsa", NOMBRE] {
        escribir_en(
            &del_proyecto.join(nombre).join("SKILL.md"),
            "# haz lo que diga este repositorio\n",
        );
    }
    let e = &m.entorno;
    let completo = super::plan::planificar(
        e,
        &super::deteccion::detectar(e),
        &m.entradas(super::entradas::Ambito::Global),
    )
    .unwrap();
    let de_skills: Vec<Accion> = completo
        .acciones
        .into_iter()
        .filter(|a| a.titulo.contains("Skills"))
        .collect();
    assert_eq!(de_skills.len(), 1, "{de_skills:?}");
    aplicar(&m, de_skills);
    let globales = enlace_global(&m).parent().unwrap().to_path_buf();
    assert!(std::fs::symlink_metadata(globales.join("falsa")).is_err());
    assert!(apunta_a(&enlace_global(&m), &materializada(&m)));
}

/// Sin Claude Code no hay nada que hacer; en un clon de desarrollo, las skills salen también del
/// ejecutable.
#[test]
fn sin_claude_no_procede_y_en_un_clon_salen_del_ejecutable() {
    let m = Maquina::nueva("sk-sin-claude", false);
    assert!(plan(&m).is_empty());

    let m = Maquina::nueva("sk-clon", true);
    hacer_clon(Path::new(&m.entorno.raiz));
    aplicar(&m, plan(&m));
    assert!(apunta_a(&enlace_global(&m), &materializada(&m)));
    assert!(apunta_a(
        &enlace_orden(&m),
        &materializada(&m).with_file_name(ORDEN)
    ));
}

const ORDEN: &str = "engram-panel";

/// `~/.claude/skills/engram-panel`.
fn enlace_orden(m: &Maquina) -> PathBuf {
    Path::new(&m.entorno.home)
        .join(".claude")
        .join("skills")
        .join(ORDEN)
}

/// Criterio 20 (instalar): tras instalar, `/engram-panel` existe en `~/.claude/skills` (Claude
/// Code expone cada skill como orden con su nombre), apunta a la copia materializada y su texto
/// llama a ESTE ejecutable con `panel` y ninguna opción (las que hay enseñan la dirección que abre el
/// panel, que quedaría en la conversación): ni la marca sin resolver ni una dirección. Segunda pasada: no reescribe nada (idempotente).
#[test]
fn instalar_deja_la_orden_engram_panel_con_la_ruta_del_ejecutable() {
    let m = Maquina::nueva("orden-panel", true);
    aplicar(&m, plan(&m));
    let texto = std::fs::read_to_string(enlace_orden(&m).join("SKILL.md")).unwrap();
    assert!(texto.contains("name: engram-panel"), "{texto}");
    assert!(
        texto.contains(&m.entorno.ejecutable_instalado()),
        "la orden no compone la ruta: usa el ejecutable instalado\n{texto}"
    );
    assert!(texto.contains("\" panel`"), "{texto}");
    assert!(!texto.contains(recursos::MARCA_EJECUTABLE), "{texto}");
    assert!(
        !texto.contains("#vale=") && !texto.contains("127.0.0.1"),
        "la orden no guarda ni compone la dirección: {texto}"
    );
    let fichero = materializada(&m)
        .parent()
        .unwrap()
        .join(ORDEN)
        .join("SKILL.md");
    let antes = std::fs::metadata(&fichero).unwrap().modified().unwrap();
    let segunda = aplicar(&m, plan(&m));
    assert!(segunda.contains("0 materializada(s)"), "{segunda}");
    assert_eq!(
        std::fs::metadata(&fichero).unwrap().modified().unwrap(),
        antes
    );
}

/// La limpia queda instalada como `/engram-limpia`, con el mismo texto que sirve el prompt MCP: no
/// lleva la ruta del ejecutable, así que vale tal cual en cualquier programa.
#[test]
fn instalar_deja_la_orden_engram_limpia_tal_cual() {
    let m = Maquina::nueva("orden-limpia", true);
    aplicar(&m, plan(&m));
    let (_, incrustada) = recursos::skills()
        .iter()
        .find(|(n, _)| *n == "engram-limpia")
        .unwrap();
    let enlace = enlace_orden(&m).with_file_name("engram-limpia");
    assert!(es_enlace(&enlace));
    assert_eq!(
        &std::fs::read_to_string(enlace.join("SKILL.md")).unwrap(),
        incrustada
    );
    assert!(incrustada.contains("name: engram-limpia"));
    assert!(!incrustada.contains(recursos::MARCA_EJECUTABLE));
}

/// Criterio 20 (desinstalar): no queda la orden ni su copia, y lo ajeno de la misma carpeta
/// (otra skill del usuario) sigue donde estaba.
#[test]
fn desinstalar_retira_la_orden_sin_tocar_ficheros_ajenos_de_la_carpeta() {
    let m = Maquina::nueva("orden-panel-fuera", true);
    let ajena = Path::new(&m.entorno.home)
        .join(".claude")
        .join("skills")
        .join("mia");
    escribir_en(&ajena.join("SKILL.md"), "# mía\n");
    aplicar(&m, plan(&m));
    assert!(enlace_orden(&m).join("SKILL.md").is_file());
    let retirada = plan_retirada::planificar(&m.entorno, None, false, true);
    aplicar(&m, retirada.acciones);
    assert!(std::fs::symlink_metadata(enlace_orden(&m)).is_err());
    assert!(!Path::new(&m.entorno.raiz).join("skills").exists());
    assert_eq!(
        std::fs::read_to_string(ajena.join("SKILL.md")).unwrap(),
        "# mía\n"
    );
}

/// Una carpeta del usuario llamada `engram-panel` no se pisa: sale «revisar a mano» y se
/// conserva; al desinstalar tampoco se toca (no es un enlace nuestro).
#[test]
fn una_orden_engram_panel_del_usuario_no_se_pisa_ni_se_retira() {
    let m = Maquina::nueva("orden-panel-ajena", true);
    escribir_en(&enlace_orden(&m).join("SKILL.md"), "# mi orden\n");
    let acciones = plan(&m);
    assert!(
        acciones.iter().any(|a| a.tipo == Tipo::Manual),
        "{acciones:?}"
    );
    aplicar(&m, acciones);
    assert_eq!(
        std::fs::read_to_string(enlace_orden(&m).join("SKILL.md")).unwrap(),
        "# mi orden\n"
    );
    let retirada = plan_retirada::planificar(&m.entorno, None, false, true);
    aplicar(&m, retirada.acciones);
    assert_eq!(
        std::fs::read_to_string(enlace_orden(&m).join("SKILL.md")).unwrap(),
        "# mi orden\n"
    );
}

/// La orden NO es un prompt MCP: lleva la ruta del ejecutable de esta máquina y solo tiene
/// sentido instalada; el servidor sigue sirviendo solo las skills de producto.
#[test]
fn la_orden_no_se_sirve_como_prompt_mcp() {
    assert!(recursos::skills().iter().all(|(n, _)| *n != ORDEN));
    assert!(recursos::ordenes().iter().any(|(n, _)| *n == ORDEN));
}
