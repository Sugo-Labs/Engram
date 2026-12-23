//! Pruebas de `engram preparar-vscode`: DIFERENCIAL contra `bin/setup-vscode.js` de Node (casos
//! `vscode-*` de `tests/datos/gen_consola.mjs`: salida y contenido final de
//! `.vscode/settings.json`, byte a byte salvo la raíz de la instalación, que cada ejecución
//! pone en su carpeta) y pruebas solo de Rust (ajustes ilegibles, estructura inesperada).

use super::pruebas::Escenario;
use crate::almacen::consola::banco::{igual, Banco};
use crate::instalador::consola::Consola;
use crate::instalador::vscode::ejecutar;
use std::collections::HashMap;

const AJUSTES: &str = ".vscode/settings.json";
/// Casos del banco que divergen de Node a propósito: su `engram` previo no es de Engram. Los dos
/// llevan un `command` de relleno (`viejo`, `c`) que ni es `node …/src/server.js` (forma 4.x) ni
/// `…/bin/engram mcp` (5.0): una instalación real nunca escribió eso.
const CASOS_ENTRADA_AJENA: [&str; 2] = ["vscode-con-ajustes-ajenos", "vscode-segunda-pasada"];
/// Caso que diverge de Node solo en el texto del aviso (M8-16, D-717): con el fichero vacío Node
/// decía «corrupto, regenerando» y Rust dice que está vacío. El resto se compara byte a byte.
const CASOS_TEXTO_VACIO: [&str; 1] = ["vscode-solo-espacios"];
const AVISO_VACIO_NODE: &str = "settings.json corrupto, regenerando...";
const AVISO_VACIO_RUST: &str = "settings.json vacío: se crea de nuevo.";

/// Divergencia con Node: su entrada lleva `ENGRAM_ROOT` en el `env`, que Rust no escribe (no la
/// lee nadie). Se exige que siga en el oráculo, para que la divergencia no quede declarada en vacío.
fn sin_raiz_en_env(node: &str) -> String {
    let inicio = node.find("\"env\": {").expect("Node escribe un env");
    let fin = inicio + node[inicio..].find('}').expect("env cerrado") + 1;
    assert!(node[inicio..fin].contains("\"ENGRAM_ROOT\""), "{node}");
    format!("{}\"env\": {{}}{}", &node[..inicio], &node[fin..])
}

/// Lo que Node dejó en `.vscode/settings.json` tras el caso (`None`: no existía).
fn ajustes_de_node(c: &crate::almacen::consola::banco::Caso) -> Option<String> {
    c.raiz_tras
        .iter()
        .find(|(k, _)| k == AJUSTES)
        .and_then(|(_, v)| v.clone())
}

#[test]
fn preparar_vscode_da_lo_mismo_que_setup_vscode_js() {
    let banco = Banco::cargar();
    for c in banco.casos("preparar-vscode") {
        let e = Escenario::montar(&banco, &c);
        for (ruta, contenido) in &c.raiz_previa {
            let destino = e.raiz.join(ruta);
            std::fs::create_dir_all(destino.parent().expect("padre")).expect("carpeta");
            std::fs::write(destino, contenido).expect("ajustes previos");
        }
        let entorno = e.entorno(HashMap::new());
        let (mut consola, memoria) = Consola::en_memoria();
        let resultado = ejecutar(&entorno, &mut consola);
        let codigo = i32::from(resultado.is_err());
        assert_eq!(codigo, c.codigo, "{}: código ({resultado:?})", c.nombre);
        // El oráculo ya trae sus rutas con marcadores; las de Rust pasan por los mismos.
        let rust = std::fs::read_to_string(e.raiz.join(AJUSTES)).ok();
        let marcadores = e.marcadores();
        if CASOS_ENTRADA_AJENA.contains(&c.nombre.as_str()) {
            // Divergencia ADOPTADA con Node (M8-09, D-717), acotada a estos casos: su `engram` previo
            // no es de Engram, Node lo sobrescribía y Rust lo respeta y avisa. Se exige
            // el fichero intacto y el aviso; el resto de los casos sigue byte a byte.
            let previo = &c.raiz_previa[0].1;
            assert_eq!(
                rust.as_deref(),
                Some(previo.as_str()),
                "{}: ajustes",
                c.nombre
            );
            assert!(
                memoria.texto().contains("que no es de SUGO Engram ("),
                "{}: aviso",
                c.nombre
            );
            continue;
        }
        let esperado = if CASOS_TEXTO_VACIO.contains(&c.nombre.as_str()) {
            c.stdout.replace(AVISO_VACIO_NODE, AVISO_VACIO_RUST)
        } else {
            c.stdout.clone()
        };
        igual(
            &format!("{}: stdout", c.nombre),
            &marcadores.marcar(&memoria.texto()),
            &esperado,
        );
        igual(
            &format!("{}: {AJUSTES}", c.nombre),
            &marcadores.marcar(rust.as_deref().unwrap_or("<ausente>")),
            &sin_raiz_en_env(&ajustes_de_node(&c).expect("Node deja ajustes")),
        );
    }
}

#[test]
fn ajustes_ilegibles_fallan_sin_tocar_el_fichero() {
    // Un JSON roto no se pisa: el usuario perdería el resto de sus ajustes de VS Code.
    let banco = Banco::cargar();
    let c = banco.casos("preparar-vscode").remove(0);
    let e = Escenario::montar(&banco, &c);
    let ruta = e.raiz.join(AJUSTES);
    std::fs::create_dir_all(ruta.parent().expect("padre")).expect("carpeta");
    std::fs::write(&ruta, "{ esto no es json").expect("previo");
    let (mut consola, _) = Consola::en_memoria();
    assert!(ejecutar(&e.entorno(HashMap::new()), &mut consola).is_err());
    assert_eq!(
        std::fs::read_to_string(&ruta).expect("sigue"),
        "{ esto no es json"
    );
}

#[test]
fn servidores_que_no_son_objeto_fallan_sin_tocar_el_fichero() {
    let banco = Banco::cargar();
    let c = banco.casos("preparar-vscode").remove(0);
    let e = Escenario::montar(&banco, &c);
    let ruta = e.raiz.join(AJUSTES);
    std::fs::create_dir_all(ruta.parent().expect("padre")).expect("carpeta");
    let previo = "{\"claude.mcp.servers\": [1, 2]}";
    std::fs::write(&ruta, previo).expect("previo");
    let (mut consola, _) = Consola::en_memoria();
    assert!(ejecutar(&e.entorno(HashMap::new()), &mut consola).is_err());
    assert_eq!(std::fs::read_to_string(&ruta).expect("sigue"), previo);
}
