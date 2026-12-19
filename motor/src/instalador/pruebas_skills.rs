//! Pruebas del paso de las skills INCRUSTADAS en el ejecutable (`skills::planificar_incrustadas`):
//! materializarlas en la instalación, enlazarlas en `~/.claude/skills`, reapuntar el enlace que
//! dejó la 4.x o uno roto, no tocar nada del usuario y deshacerlo al desinstalar. Las máquinas de
//! juguete son las de [`super::pruebas_node`] (una raíz sin `package.json`: no es un clon).

use super::accion::{Accion, Tipo};
use super::enlace::crear_enlace_de_carpeta;
use super::estilo_ruta::norm_path;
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
    planificar_incrustadas(&m.entorno, &m.entorno.cwd)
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

/// (b) El enlace que dejó la 4.x (a la carpeta de Node) se reapunta a la instalación, y la carpeta
/// de la 4.x no se toca.
#[test]
fn el_enlace_a_la_4x_se_reapunta_sin_tocar_la_carpeta_de_la_4x() {
    let m = Maquina::nueva("sk-4x", true);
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
        texto.contains("0 creados · 0 re-enlazados · 1 ya OK"),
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

/// Cuándo el paso no procede: sin Claude Code, con un workspace que ya aporta la skill (manda en
/// su nombre) o en un clon de desarrollo (no se ensucia su árbol).
#[test]
fn no_procede_sin_claude_con_la_skill_en_el_workspace_ni_en_un_clon() {
    let m = Maquina::nueva("sk-sin-claude", false);
    assert!(plan(&m).is_empty());

    let m = Maquina::nueva("sk-workspace", true);
    escribir_en(
        &Path::new(&m.entorno.cwd)
            .join(".claude")
            .join("skills")
            .join(NOMBRE)
            .join("SKILL.md"),
        "# del workspace\n",
    );
    assert!(plan(&m).is_empty());

    let m = Maquina::nueva("sk-clon", true);
    escribir_en(
        &Path::new(&m.entorno.raiz).join("package.json"),
        r#"{"name":"sugo-labs-engram"}"#,
    );
    assert!(plan(&m).is_empty());
}

/// Causa raíz: un enlace con el mismo nombre que apunta a otra carpeta con `SKILL.md` es
/// indistinguible del que dejó la 4.x, así que se reapunta; pero lo hacía sin decir de dónde a
/// dónde, y si era del usuario no se enteraba. Plan y aplicación lo dicen con las dos rutas.
#[test]
fn un_enlace_que_se_reapunta_se_dice_en_el_plan_y_al_aplicar() {
    let m = Maquina::nueva("sk-dice-reapunte", true);
    let suya = m.base.join("mis-skills").join(NOMBRE);
    escribir_en(&suya.join("SKILL.md"), "# mía\n");
    dejar_enlace(&enlace_global(&m), &suya);
    let acciones = plan(&m);
    assert_eq!(acciones.len(), 1, "{acciones:?}");
    let descripcion = &acciones[0].descripcion;
    let nueva = materializada(&m).to_string_lossy().into_owned();
    assert!(
        descripcion.contains("reapuntará")
            && descripcion.contains(&suya.to_string_lossy().into_owned())
            && descripcion.contains(&nueva),
        "{descripcion}"
    );
    let texto = aplicar(&m, acciones);
    assert!(
        texto.contains("reapuntado de") && texto.contains(&suya.to_string_lossy().into_owned()),
        "{texto}"
    );
    assert!(apunta_a(&enlace_global(&m), &materializada(&m)));
    // Sin nada que reapuntar, no se menciona.
    let m = Maquina::nueva("sk-sin-reapunte", true);
    assert!(!plan(&m)[0].descripcion.contains("reapuntará"));
}
