#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Pruebas del aislamiento de las pruebas (`comun::entorno`, su único dueño): lo que lance una
//! prueba no hereda el entorno de quien lanza la batería, no ve el hogar real y, si algo reapunta
//! una ruta fuera del cajón, la batería cae. Sin estas pruebas, volver a heredar un `ENGRAM_*` o el
//! `HOME` real dejaría los hooks leyendo datos del dueño sin que nada fallara.

#[path = "../../motor/tests/comun/mod.rs"]
mod comun;

use comun::entorno::{aislada_desde, comprobar_confinado, del_sistema_de, hogar_de, variables};
use engram_motor::config::Config;
use engram_motor::modelos::descarga::{asegurar, url_de_uri, ErrorDescarga, Modelo};
use engram_motor::red::http::Opciones as OpcionesRed;
use std::ffi::OsString;
use std::process::Command;

/// Variable que activa el papel del hijo (ver [`hijo_que_vuelca_el_entorno`]).
const GATE: &str = "ENGRAM_PRUEBA_VUELCO_ENTORNO";

/// Marca de las líneas del volcado: el arnés de pruebas imprime también sus propias líneas.
const MARCA: &str = "ENTORNO-DEL-HIJO:";

fn par(k: &str, v: &str) -> (OsString, OsString) {
    (k.into(), v.into())
}

/// Entorno de un lanzador «malo»: lleva cuanto puede desviar una prueba hacia datos reales.
fn envenenado() -> Vec<(OsString, OsString)> {
    vec![
        par("PATH", "ruta-de-path"),
        par("SystemRoot", "C:\\Windows"),
        par("SystemDrive", "C:"),
        par("HOME", "/hogar/real"),
        par("USERPROFILE", "C:\\Users\\real"),
        par("TEMP", "/temporal/real"),
        par("XDG_RUNTIME_DIR", "/run/user/real"),
        par("MCP_MEMORY_DB", "/instalacion/real/data/memories.db"),
        par("ENGRAM_PREFS_MIRROR", "1"),
        par("ENGRAM_PREFS_MIRROR_HOME", "/hogar/real"),
        par("ENGRAM_HOOK_LOG", "/real/canary.jsonl"),
        par("MIURA_RECALL_TOPK", "99"),
    ]
}

fn clave(v: &(OsString, OsString)) -> String {
    v.0.to_string_lossy().into_owned()
}

#[test]
fn las_variables_solo_llevan_el_sistema_minimo_y_lo_del_cajon() {
    let cajon = comun::dir_temporal("aislamiento-vars");
    let _limpieza = comun::Limpieza(cajon.clone());
    let tmp = cajon.join("tmp");
    let v = variables(&cajon, &tmp, envenenado());
    let claves: Vec<String> = v.iter().map(clave).collect();
    for ajena in [
        "MCP_MEMORY_DB",
        "ENGRAM_PREFS_MIRROR",
        "ENGRAM_PREFS_MIRROR_HOME",
        "ENGRAM_HOOK_LOG",
        "MIURA_RECALL_TOPK",
        "XDG_RUNTIME_DIR",
    ] {
        assert!(!claves.iter().any(|k| k == ajena), "{ajena} se hereda");
    }
    let valor = |nombre: &str| {
        v.iter()
            .rev()
            .find(|(k, _)| k == nombre)
            .map(|(_, x)| x.clone())
            .unwrap()
    };
    assert_eq!(valor("PATH"), OsString::from("ruta-de-path"));
    // Sin ella, Windows lista los procesos varias veces más despacio (ver `DEL_SISTEMA`).
    assert_eq!(valor("SystemDrive"), OsString::from("C:"));
    for k in ["HOME", "USERPROFILE"] {
        assert_eq!(valor(k), hogar_de(&cajon).into_os_string(), "{k}");
    }
    for k in ["TEMP", "TMP", "TMPDIR"] {
        assert_eq!(valor(k), tmp.clone().into_os_string(), "{k}");
    }
    assert!(hogar_de(&cajon).is_dir(), "el hogar propio debe existir");
}

/// Papel del HIJO: vuelca el entorno que recibió. Va con `#[ignore]` (la batería normal no la
/// cuenta como aprobada) y sin la variable-puerta no hace nada. Va en un proceso aparte porque lo que hay que probar es el
/// `env_clear` de verdad, que ningún inspector de `Command` deja ver.
#[test]
#[ignore = "papel de hijo: lo lanza la prueba del aislamiento con --ignored"]
fn hijo_que_vuelca_el_entorno() {
    if std::env::var_os(GATE).is_none() {
        return;
    }
    for (k, v) in std::env::vars_os() {
        println!("{MARCA}{}={}", k.to_string_lossy(), v.to_string_lossy());
    }
}

#[test]
fn un_proceso_aislado_no_recibe_nada_del_entorno_del_lanzador() {
    let cajon = comun::dir_temporal("aislamiento-hijo");
    let _limpieza = comun::Limpieza(cajon.clone());
    let tmp = cajon.join("tmp");
    // Las variables del sistema, las reales: el proceso hijo tiene que poder arrancar en este sistema.
    let mut origen = envenenado();
    origen.retain(|(k, _)| k != "PATH" && k != "SystemRoot" && k != "SystemDrive");
    origen.extend(del_sistema_de(std::env::vars_os()));
    let mut orden = aislada_desde(std::env::current_exe().unwrap(), &cajon, &tmp, origen);
    orden
        .args([
            "--exact",
            "hijo_que_vuelca_el_entorno",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(GATE, "1");
    let salida = comun::proceso::ejecutar_con_plazo(&mut orden, None, comun::proceso::PLAZO_ORDEN);
    let texto = String::from_utf8_lossy(&salida.stdout).into_owned();
    let vuelco: Vec<(String, String)> = texto
        .lines()
        .filter_map(|l| l.strip_prefix(MARCA))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    assert!(!vuelco.is_empty(), "el hijo no volcó nada:\n{texto}");
    for (k, v) in &vuelco {
        let k = k.to_ascii_uppercase();
        assert!(
            !k.starts_with("ENGRAM_") || k == GATE,
            "{k}={v} llegó al hijo desde el lanzador"
        );
        assert!(!k.starts_with("MCP_") && !k.starts_with("MIURA_"), "{k}");
        assert_ne!(k, "XDG_RUNTIME_DIR");
    }
    let de = |nombre: &str| {
        vuelco
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(nombre))
            .map(|(_, v)| v.clone())
    };
    let hogar = hogar_de(&cajon).to_string_lossy().into_owned();
    assert_eq!(de("HOME").as_deref(), Some(hogar.as_str()));
    assert_eq!(de("USERPROFILE").as_deref(), Some(hogar.as_str()));
}

#[test]
fn una_orden_confinada_al_cajon_pasa() {
    let cajon = &std::env::temp_dir().join("aislamiento-cajon");
    let mut orden = Command::new("x");
    orden
        .env("HOME", cajon.join("hogar"))
        .env("MCP_MEMORY_DB", cajon.join("memorias.db"))
        .env("ENGRAM_HOOK_LOG", cajon.join("canary.jsonl"))
        // Lo que no es una ruta confinada no se mira.
        .env("ENGRAM_HIVE", "0");
    comprobar_confinado(&orden, cajon);
}

/// FALLO INYECTADO permanente: un caso (o el `env` de un vector) que reapunte la base al corpus de
/// otra instalación tiene que tumbar la batería, no hablar con un demonio ajeno.
#[test]
#[should_panic(expected = "aislamiento roto: MCP_MEMORY_DB")]
fn una_base_fuera_del_cajon_tumba_la_prueba() {
    let cajon = &std::env::temp_dir().join("aislamiento-cajon");
    let mut orden = Command::new("x");
    orden.env(
        "MCP_MEMORY_DB",
        std::env::temp_dir()
            .join("otra-instalacion")
            .join("memories.db"),
    );
    comprobar_confinado(&orden, cajon);
}

#[test]
#[should_panic(expected = "aislamiento roto: HOME")]
fn un_hogar_fuera_del_cajon_tumba_la_prueba() {
    let cajon = &std::env::temp_dir().join("aislamiento-cajon");
    let mut orden = Command::new("x");
    orden.env("HOME", std::env::temp_dir().join("hogar-real"));
    comprobar_confinado(&orden, cajon);
}

// ── Ningún demonio de pruebas puede bajar modelos de la red real (D-570) ─────────────────────
// Causa raíz del incidente: el demonio baja el GGUF del reranker si falta y `ENGRAM_RERANKER`
// está activo; una prueba de precalentamiento con el modelo ausente empezó a descargar 600 MiB de
// la URI por defecto. El aislamiento fija `HF_ENDPOINT` a un puerto sin servidor; estas pruebas
// guardan que ese cierre existe y que de verdad impide la descarga.

/// Falla (pánico) si, con `config`, la URI por defecto de algún modelo saldría de un servidor
/// que no es el inexistente del aislamiento: es la comprobación que hace caer la guardia.
fn exigir_sin_red(config: &Config) {
    for modelo in [Modelo::Embebedor, Modelo::Reranker] {
        let url = url_de_uri(&modelo.uri(config), config).unwrap();
        assert!(
            url.starts_with(comun::entorno::ENDPOINT_SIN_RED),
            "{modelo:?} bajaría de la red real: {url}"
        );
    }
}

#[test]
fn el_entorno_aislado_y_el_montaje_en_proceso_apuntan_los_modelos_a_ningun_sitio() {
    let cajon = comun::dir_temporal("aislamiento-sin-red");
    let _limpieza = comun::Limpieza(cajon.clone());
    // Un lanzador con un espejo real configurado no puede colarlo.
    let mut origen = envenenado();
    origen.push(par("HF_ENDPOINT", "https://espejo-real.example"));
    origen.push(par("MODEL_ENDPOINT", "https://espejo-real.example"));
    let v = variables(&cajon, &cajon.join("tmp"), origen);
    assert!(!v.iter().any(|(k, _)| k == "MODEL_ENDPOINT"));
    let heredado = Config::desde_pares(v.iter().map(|(k, v)| {
        (
            k.to_string_lossy().into_owned(),
            v.to_string_lossy().into_owned(),
        )
    }));
    exigir_sin_red(&heredado);
    exigir_sin_red(&comun::armado::Armado::nuevo("aislamiento-armado").config);
}

#[test]
fn con_el_aislamiento_la_descarga_por_defecto_falla_sin_red_y_sin_fichero() {
    let armado = comun::armado::Armado::nuevo("aislamiento-descarga");
    exigir_sin_red(&armado.config);
    let e = asegurar(
        Modelo::Reranker,
        &armado.config,
        &armado.dir,
        &OpcionesRed::default(),
        &mut |_| {},
    )
    .unwrap_err();
    assert!(matches!(e, ErrorDescarga::Fichero(_)), "{e}");
    let destino = Modelo::Reranker.ruta(&armado.config, &armado.dir);
    assert!(!destino.exists());
}

/// FALLO INYECTADO permanente: sin la protección (configuración sin `HF_ENDPOINT` aislado) la
/// guardia tiene que caer.
#[test]
#[should_panic(expected = "bajaría de la red real")]
fn sin_la_proteccion_la_guardia_cae() {
    exigir_sin_red(&Config::desde_pares::<[(&str, &str); 0], &str, &str>([]));
}
