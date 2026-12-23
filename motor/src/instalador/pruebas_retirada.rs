//! Pruebas del plan de desinstalación sobre carpetas de proyecto que no son la de trabajo: las que
//! apunta el registro de carpetas cableadas ([`super::carpetas_cableadas`]), las que solo conoce
//! Claude Code y la retirada del propio registro. Las máquinas de juguete son las de
//! [`super::pruebas_node`].

use super::accion::{Accion, Efecto, Tipo};
use super::bloques::{generar_claude_md, upsert_bloque};
use super::carpetas_cableadas;
use super::plan_retirada::planificar;
use super::pruebas_node::{aplicar, escribir_en, js, una, Maquina};
use std::path::{Path, PathBuf};

/// La entrada «engram» de ESTA instalación en un `.mcp.json`.
fn entrada_propia(m: &Maquina) -> String {
    format!(
        r#"{{"command":{},"args":["mcp"]}}"#,
        js(&m.entorno.ejecutable_instalado())
    )
}

/// Unos ajustes de Claude Code con un hook de esta instalación.
fn ajustes_propios(m: &Maquina) -> String {
    let orden = format!("\"{}\" hook stop", m.entorno.ejecutable_instalado());
    format!(
        r#"{{"hooks":{{"Stop":[{{"hooks":[{{"type":"command","command":{}}}]}}]}}}}"#,
        js(&orden)
    )
}

/// Deja en `carpeta` todo lo que un `instalar` lanzado desde ella dejaría.
fn cablear(m: &Maquina, carpeta: &Path) {
    escribir_en(
        &carpeta.join(".mcp.json"),
        &format!(
            r#"{{"mcpServers":{{"otro":{{"command":"otro"}},"engram":{}}}}}"#,
            entrada_propia(m)
        ),
    );
    escribir_en(
        &carpeta.join(".claude").join("settings.json"),
        &ajustes_propios(m),
    );
    escribir_en(
        &carpeta.join("AGENTS.md"),
        &upsert_bloque("# Proyecto\n", "reglas").unwrap(),
    );
    escribir_en(
        &carpeta.join(".claude").join("CLAUDE.md"),
        &generar_claude_md(false, ""),
    );
}

/// Las acciones del plan de desinstalación que tocan algo dentro de `carpeta`.
fn de_la_carpeta(m: &Maquina, carpeta: &Path, borrar_datos: bool) -> Vec<Accion> {
    let c = carpeta.to_string_lossy().into_owned();
    planificar(&m.entorno, None, borrar_datos, true)
        .acciones
        .into_iter()
        .filter(|a| a.ruta.starts_with(&c))
        .collect()
}

/// Causa raíz del registro: una carpeta donde se instaló y que Claude Code no registró recibe la
/// misma retirada completa que la de trabajo; sin el apunte, nada.
#[test]
fn una_carpeta_apuntada_que_claude_code_no_conoce_recibe_la_retirada_completa() {
    let m = Maquina::nueva("ret-apuntada", false);
    let a = m.proyecto("a");
    cablear(&m, &a);
    assert!(
        de_la_carpeta(&m, &a, false).is_empty(),
        "sin apunte ni registro de Claude Code no se ve"
    );
    carpetas_cableadas::apuntar(Path::new(&m.entorno.raiz), &a).unwrap();
    let acciones = de_la_carpeta(&m, &a, false);
    let tipo = |fichero: &str| {
        let r = una(&acciones, &a.join(fichero));
        assert_eq!(r.len(), 1, "{fichero}: {acciones:?}");
        r[0].tipo
    };
    assert_eq!(tipo(".mcp.json"), Tipo::Retirar);
    assert_eq!(tipo(".claude/settings.json"), Tipo::Retirar);
    assert_eq!(tipo("AGENTS.md"), Tipo::Retirar);
    assert_eq!(tipo(".claude/CLAUDE.md"), Tipo::Borrar);
    aplicar(&m, acciones);
    let mcp = std::fs::read_to_string(a.join(".mcp.json")).unwrap();
    assert!(mcp.contains("otro") && !mcp.contains("engram"), "{mcp}");
    assert!(!a.join(".claude").join("CLAUDE.md").exists());
    let agents = std::fs::read_to_string(a.join("AGENTS.md")).unwrap();
    assert!(
        agents.contains("# Proyecto") && !agents.contains("reglas"),
        "{agents}"
    );
}

#[test]
fn una_carpeta_apuntada_que_ya_no_existe_se_ignora() {
    let m = Maquina::nueva("ret-fantasma", false);
    let fantasma = m.base.join("fantasma");
    carpetas_cableadas::apuntar(Path::new(&m.entorno.raiz), &fantasma).unwrap();
    assert!(de_la_carpeta(&m, &fantasma, false).is_empty());
}

/// Lo que no es de esta instalación (la entrada de otra, un `CLAUDE.md` del usuario, un `AGENTS.md`
/// sin nuestro bloque) no se retira aunque la carpeta esté apuntada.
#[test]
fn lo_ajeno_de_una_carpeta_apuntada_no_se_toca() {
    let m = Maquina::nueva("ret-ajeno", false);
    let a = m.proyecto("a");
    escribir_en(
        &a.join(".mcp.json"),
        r#"{"mcpServers":{"engram":{"command":"/otra/bin/engram","args":["mcp"]}}}"#,
    );
    escribir_en(&a.join("AGENTS.md"), "# mío\n");
    escribir_en(&a.join(".claude").join("CLAUDE.md"), "# Mis reglas\n");
    carpetas_cableadas::apuntar(Path::new(&m.entorno.raiz), &a).unwrap();
    let acciones = de_la_carpeta(&m, &a, false);
    assert!(
        acciones
            .iter()
            .all(|x| !matches!(x.tipo, Tipo::Retirar | Tipo::Borrar)),
        "{acciones:?}"
    );
    let mcp = una(&acciones, &a.join(".mcp.json"));
    assert!(mcp.len() == 1 && mcp[0].tipo == Tipo::Manual, "{mcp:?}");
    aplicar(&m, acciones);
    assert_eq!(
        std::fs::read_to_string(a.join("AGENTS.md")).unwrap(),
        "# mío\n"
    );
    assert_eq!(
        std::fs::read_to_string(a.join(".claude").join("CLAUDE.md")).unwrap(),
        "# Mis reglas\n"
    );
}

/// Una carpeta que está a la vez en el registro y en `~/.claude.json` se retira una sola vez.
#[test]
fn una_carpeta_en_las_dos_fuentes_cuenta_una_vez() {
    let m = Maquina::nueva("ret-dos-fuentes", false);
    let a = m.proyecto("a");
    cablear(&m, &a);
    carpetas_cableadas::apuntar(Path::new(&m.entorno.raiz), &a).unwrap();
    m.proyectos(&[&a], None);
    let acciones = de_la_carpeta(&m, &a, false);
    assert_eq!(
        una(&acciones, &a.join(".mcp.json")).len(),
        1,
        "{acciones:?}"
    );
    assert_eq!(
        una(&acciones, &a.join("AGENTS.md")).len(),
        1,
        "{acciones:?}"
    );
}

/// Una carpeta que solo conoce Claude Code conserva su retirada de siempre: `.mcp.json` y ajustes,
/// sin tocar su `AGENTS.md` ni su `.claude/CLAUDE.md`.
#[test]
fn una_carpeta_que_solo_conoce_claude_code_no_cambia() {
    let m = Maquina::nueva("ret-solo-claude", false);
    let a = m.proyecto("a");
    cablear(&m, &a);
    m.proyectos(&[&a], None);
    let acciones = de_la_carpeta(&m, &a, false);
    assert_eq!(
        una(&acciones, &a.join(".mcp.json")).len(),
        1,
        "{acciones:?}"
    );
    assert_eq!(
        una(&acciones, &a.join(".claude").join("settings.json")).len(),
        1
    );
    assert!(una(&acciones, &a.join("AGENTS.md")).is_empty());
    assert!(una(&acciones, &a.join(".claude").join("CLAUDE.md")).is_empty());
}

/// Un registro ilegible no bloquea: se enseña a mano con su ruta, no se borra y las demás fuentes
/// siguen retirándose.
#[test]
fn un_registro_ilegible_se_avisa_y_no_bloquea_las_demas_fuentes() {
    let m = Maquina::nueva("ret-ilegible", false);
    let b = m.proyecto("b");
    cablear(&m, &b);
    m.proyectos(&[&b], None);
    let raiz = PathBuf::from(&m.entorno.raiz);
    escribir_en(&carpetas_cableadas::ruta(&raiz), "{ roto");
    let plan = planificar(&m.entorno, None, false, true);
    let registro: Vec<_> = plan
        .acciones
        .iter()
        .filter(|a| a.titulo == "Registro de carpetas cableadas")
        .collect();
    assert!(
        registro.len() == 1
            && registro[0].tipo == Tipo::Manual
            && registro[0].descripcion.contains(carpetas_cableadas::NOMBRE),
        "{registro:?}"
    );
    assert!(plan
        .acciones
        .iter()
        .all(|a| !matches!(a.efecto, Efecto::OlvidarCarpetas { .. })));
    assert_eq!(una(&plan.acciones, &b.join(".mcp.json")).len(), 1);
}

/// El registro se borra como una acción más, DESPUÉS del punto de no retorno (si una retirada
/// falla, el plan se retiene y el registro queda para repetir la orden); con `--borrar-datos` se va
/// con `data/` y no se planifica aparte.
#[test]
fn las_entradas_relativas_del_registro_se_dicen_con_cuantas_cuales_y_donde() {
    let m = Maquina::nueva("ret-relativas", false);
    let raiz = PathBuf::from(&m.entorno.raiz);
    escribir_en(
        &carpetas_cableadas::ruta(&raiz),
        r#"{"formato":1,"carpetas":["proyecto-relativo","../otro"]}"#,
    );
    let plan = planificar(&m.entorno, None, false, true);
    let registro: Vec<_> = plan
        .acciones
        .iter()
        .filter(|a| a.titulo == "Registro de carpetas cableadas" && a.tipo == Tipo::Manual)
        .collect();
    assert_eq!(registro.len(), 1);
    let texto = &registro[0].descripcion;
    assert!(
        texto.starts_with("2 entrada(s)")
            && texto.contains("«proyecto-relativo», «../otro»")
            && texto.contains(carpetas_cableadas::NOMBRE),
        "{texto}"
    );
}

#[test]
fn el_registro_se_borra_al_final_y_con_borrar_datos_se_va_con_data() {
    let m = Maquina::nueva("ret-olvido", false);
    let a = m.proyecto("a");
    carpetas_cableadas::apuntar(Path::new(&m.entorno.raiz), &a).unwrap();
    let plan = planificar(&m.entorno, None, false, true);
    let olvido = plan
        .acciones
        .iter()
        .position(|x| matches!(x.efecto, Efecto::OlvidarCarpetas { .. }))
        .expect("falta el borrado del registro");
    assert_eq!(plan.acciones[olvido].tipo, Tipo::Borrar);
    assert!(
        plan.irreversible_desde.is_some_and(|i| olvido >= i),
        "debe ir tras el punto de no retorno"
    );
    let con_datos = planificar(&m.entorno, None, true, true);
    assert!(con_datos
        .acciones
        .iter()
        .all(|x| !matches!(x.efecto, Efecto::OlvidarCarpetas { .. })));
    assert!(con_datos
        .acciones
        .iter()
        .any(|x| matches!(x.efecto, Efecto::BorrarDatos { .. })));
}

/// Una sola regla de «qué se retira de una carpeta de proyecto»: la carpeta de trabajo y una del
/// registro con el MISMO contenido reciben el mismo conjunto de acciones (con la ruta de la carpeta
/// abstraída). Si alguien añade una pieza solo a una de las dos vías, esta prueba falla.
#[test]
fn la_carpeta_de_trabajo_y_una_del_registro_reciben_las_mismas_acciones() {
    let m = Maquina::nueva("ret-misma-regla", false);
    let trabajo = PathBuf::from(&m.entorno.cwd);
    let otra = m.proyecto("otra");
    cablear(&m, &trabajo);
    cablear(&m, &otra);
    carpetas_cableadas::apuntar(Path::new(&m.entorno.raiz), &otra).unwrap();
    let plan = planificar(&m.entorno, None, false, true);
    let de = |carpeta: &Path| -> Vec<String> {
        let prefijo = carpeta.to_string_lossy().into_owned();
        let mut v: Vec<String> = plan
            .acciones
            .iter()
            .filter(|a| a.ruta.starts_with(&prefijo))
            .map(|a| {
                format!(
                    "{}|{:?}|{}|{}",
                    a.titulo,
                    a.tipo,
                    a.ruta.replace(&prefijo, "<C>"),
                    a.descripcion.replace(&prefijo, "<C>")
                )
            })
            .collect();
        v.sort();
        v
    };
    let (a, b) = (de(&trabajo), de(&otra));
    assert!(a.len() >= 4, "la prueba no prueba nada: {a:?}");
    assert_eq!(a, b);
}
