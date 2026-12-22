//! Fallos inyectados de los eventos de hook: un hook jamás rompe el turno del usuario. Con el
//! almacén caído, cada evento sigue contestando (vacío o con lo que no necesita la base) y deja la
//! causa en el registro del demonio; con el embebedor caído, el hook de turno sigue y anota.
//!
//! La paridad con Node la prueba [`super::diferencial`]; aquí solo lo que Node no puede mostrar
//! (un almacén que falla a voluntad).

use super::subagente::TEXTO_COSECHA;
use super::zona::zona_del_usuario;
use super::{
    post_model_switch, session_start, subagent_start, toque_limite, user_prompt, EntornoEvento,
    Entrada,
};
use crate::almacen::Almacen;
use crate::config::Config;
use crate::demonio::reloj_toques::Reloj;
use crate::error::{ErrorAlmacen, ErrorEmbeddings};
use crate::herramientas::contexto::Base;
use crate::herramientas::diferencial::dobles::EmbebedorSintetico;
use crate::herramientas::{EntornoHerramientas, FuenteDeDocumento};
use crate::json::{leer, Valor};
use crate::recall::FuenteDeConsulta;
use std::path::PathBuf;

/// Un almacén que falla siempre.
struct BaseCaida;

impl Base for BaseCaida {
    fn con<T>(
        &self,
        _f: impl FnOnce(&mut Almacen) -> Result<T, ErrorAlmacen>,
    ) -> Result<T, ErrorAlmacen> {
        Err(ErrorAlmacen::regla("almacén caído a propósito"))
    }
}

fn payload(json: &str) -> Valor {
    leer(json).unwrap()
}

/// Corre `f` con un entorno sobre el almacén caído, con la raíz y la configuración dadas, y
/// devuelve lo que anotó.
fn con_entorno<R>(
    raiz: &std::path::Path,
    pares: &[(&str, &str)],
    f: impl FnOnce(&EntornoEvento<'_, BaseCaida>) -> R,
) -> (R, Vec<String>) {
    con_entorno_y_refresco(raiz, pares, None, f)
}

/// Como [`con_entorno`] y con el lanzador del refresco de la caché de versión enchufado (o no).
fn con_entorno_y_refresco<R>(
    raiz: &std::path::Path,
    pares: &[(&str, &str)],
    refrescador: Option<&dyn Fn()>,
    f: impl FnOnce(&EntornoEvento<'_, BaseCaida>) -> R,
) -> (R, Vec<String>) {
    let config = Config::desde_pares(pares.iter().copied());
    let herramientas = EntornoHerramientas::nuevo(&config, None, None);
    let e = EntornoEvento::nuevo(
        &BaseCaida,
        &herramientas,
        &config,
        raiz,
        raiz,
        &EmbebedorSintetico,
        &EmbebedorSintetico,
        1_780_000_000_000,
        zona_del_usuario(&config, 1_780_000_000_000),
    );
    let e = match refrescador {
        Some(lanzar) => e.con_refrescador(lanzar),
        None => e,
    };
    let r = f(&e);
    (r, e.registro())
}

/// Corre `f` con un entorno sobre el almacén caído y devuelve lo que anotó.
fn con_base_caida<R>(f: impl FnOnce(&EntornoEvento<'_, BaseCaida>) -> R) -> (R, Vec<String>) {
    let raiz = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    con_entorno(&raiz, &[("ENGRAM_DISABLE_STARTUP_NOTICES", "1")], f)
}

#[test]
fn con_el_almacen_caido_el_turno_sigue_con_la_linea_de_hora() {
    let p = payload(r#"{"prompt":"hola mundo, probando","session_id":"S"}"#);
    let (salida, registro) = con_base_caida(|e| {
        user_prompt(
            e,
            &Entrada {
                payload: Some(&p),
                client_id: Some("claude-code"),
                ..Entrada::default()
            },
        )
    });
    assert!(salida.starts_with("🕐 Fecha y hora actual"), "{salida}");
    assert!(
        registro
            .iter()
            .any(|l| l.starts_with("[SessionStartHandler] error: ")),
        "{registro:?}"
    );
}

/// Un transcript que supera de largo lo que fue el umbral de aviso por tamaño: cientos de KB y un
/// `usage` de más de 140 000 tokens en la última respuesta.
fn transcript_enorme(dir: &std::path::Path) -> PathBuf {
    let relleno = "x".repeat(2_000);
    let mut texto = String::new();
    for _ in 0..400 {
        texto.push_str(&format!(
            "{{\"type\":\"user\",\"message\":{{\"content\":\"{relleno}\"}}}}\n"
        ));
    }
    texto.push_str("{\"type\":\"assistant\",\"message\":{\"model\":\"claude-opus-4-8\",\"usage\":{\"input_tokens\":150000},\"content\":[{\"type\":\"text\",\"text\":\"ok\"}]}}\n");
    let ruta = dir.join("t.jsonl");
    std::fs::write(&ruta, texto).unwrap();
    ruta
}

#[test]
fn un_transcript_enorme_no_hace_que_el_turno_avise_de_higiene() {
    let dir = std::env::temp_dir().join(format!("engram-turno-enorme-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let transcript = transcript_enorme(&dir);
    let p = leer(&format!(
        "{{\"prompt\":\"hola mundo, probando\",\"session_id\":\"S-enorme\",\"transcript_path\":{:?}}}",
        transcript.to_string_lossy()
    ))
    .unwrap();
    let pares = [("ENGRAM_DISABLE_STARTUP_NOTICES", "1")];
    let (salida, _) = con_entorno(&dir, &pares, |e| {
        user_prompt(
            e,
            &Entrada {
                payload: Some(&p),
                client_id: Some("claude-code"),
                ..Entrada::default()
            },
        )
    });
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!salida.contains("🧭"), "{salida}");
    assert!(
        !salida.to_lowercase().contains("higiene de sesión"),
        "{salida}"
    );
    assert!(!salida.contains("/compact"), "{salida}");
}

#[test]
fn con_el_almacen_caido_el_inicio_de_sesion_calla_y_lo_anota() {
    let p = payload(r#"{"source":"startup"}"#);
    let (salida, registro) = con_base_caida(|e| {
        session_start(
            e,
            &Entrada {
                payload: Some(&p),
                ..Entrada::default()
            },
        )
    });
    assert_eq!(salida, "");
    assert!(
        registro.iter().any(|l| l.contains("almacén caído")),
        "{registro:?}"
    );
}

#[test]
fn con_el_almacen_caido_el_cambio_de_modelo_no_rompe() {
    let p = payload(r#"{"to_model":"opus","session_id":"S"}"#);
    let (salida, registro) = con_base_caida(|e| {
        post_model_switch(
            e,
            &Entrada {
                payload: Some(&p),
                ..Entrada::default()
            },
        )
    });
    assert_eq!(salida, "");
    assert!(
        registro
            .iter()
            .any(|l| l.starts_with("[engram hook] PostModelSwitch omitido")),
        "{registro:?}"
    );
}

#[test]
fn con_el_almacen_caido_el_subagente_no_rompe() {
    let p = payload(r#"{"agent_type":"Plan","cwd":"/x/proyecto","prompt":"algo de pagos"}"#);
    let (salida, registro) = con_base_caida(|e| {
        subagent_start(
            e,
            &Entrada {
                payload: Some(&p),
                ..Entrada::default()
            },
        )
    });
    // La cosecha no depende del almacén: llega aunque las preferencias fallen, y solo ellas anotan.
    assert!(salida.contains("cosecha"), "{salida}");
    assert_eq!(
        registro.len(),
        1,
        "solo las preferencias anotan: {registro:?}"
    );
    assert!(
        registro[0].contains("preferencias de subagente omitidas"),
        "{registro:?}"
    );
}

/// Embebedor que cuenta las llamadas: el arranque del subagente no debe hacer ninguna.
struct EmbebedorContado(std::cell::Cell<usize>);

impl FuenteDeConsulta for EmbebedorContado {
    fn vector_de_consulta(&self, _texto: &str) -> Result<Vec<f32>, ErrorEmbeddings> {
        self.0.set(self.0.get() + 1);
        Ok(vec![0.0])
    }
}

impl FuenteDeDocumento for EmbebedorContado {
    fn vector_de_documento(&self, _texto: &str) -> Result<Vec<f32>, ErrorEmbeddings> {
        self.0.set(self.0.get() + 1);
        Ok(vec![0.0])
    }
}

/// Arranque de un subagente con el almacén caído y el embebedor contado: devuelve la
/// salida, el registro y las llamadas al embebedor.
fn arranque_de(payload_json: &str, pares: &[(&str, &str)]) -> (String, Vec<String>, usize) {
    let p = payload(payload_json);
    let raiz = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let config = Config::desde_pares(pares.iter().copied());
    let herramientas = EntornoHerramientas::nuevo(&config, None, None);
    let embebedor = EmbebedorContado(std::cell::Cell::new(0));
    let e = EntornoEvento::nuevo(
        &BaseCaida,
        &herramientas,
        &config,
        &raiz,
        &raiz,
        &embebedor,
        &embebedor,
        1_780_000_000_000,
        zona_del_usuario(&config, 1_780_000_000_000),
    );
    let salida = subagent_start(
        &e,
        &Entrada {
            payload: Some(&p),
            ..Entrada::default()
        },
    );
    (salida, e.registro(), embebedor.0.get())
}

/// El `additionalContext` de una salida del hook.
fn contexto_de(salida: &str) -> String {
    leer(salida)
        .unwrap()
        .campo("hookSpecificOutput")
        .and_then(|h| h.campo("additionalContext"))
        .and_then(Valor::como_texto)
        .unwrap()
        .to_string()
}

#[test]
fn el_subagente_con_claude_md_recibe_solo_la_cosecha_y_no_toca_el_corpus() {
    let (salida, registro, llamadas) = arranque_de(
        r#"{"agent_type":"general-purpose","cwd":"/x/proyecto","prompt":"algo de pagos"}"#,
        &[],
    );
    assert_eq!(contexto_de(&salida), TEXTO_COSECHA);
    assert!(registro.is_empty(), "{registro:?}");
    assert_eq!(llamadas, 0, "el arranque no embebe");
}

#[test]
fn el_subagente_sin_claude_md_recibe_primero_la_cosecha_y_despues_el_puntero() {
    let (salida, _, llamadas) = arranque_de(
        r#"{"agent_type":"Plan","cwd":"/x/proyecto"}"#,
        &[("ENGRAM_SUBAGENT_PREFS", "pointer")],
    );
    let texto = contexto_de(&salida);
    let (cosecha, resto) = texto.split_once("\n\n---\n\n").unwrap();
    assert_eq!(cosecha, TEXTO_COSECHA);
    assert!(
        resto.starts_with("## 🎯 Preferencias del usuario"),
        "{resto}"
    );
    assert_eq!(llamadas, 0);
}

#[test]
fn los_interruptores_del_subagente_apagan_la_cosecha_o_todo_el_evento() {
    let general = r#"{"agent_type":"general-purpose","cwd":"/x/proyecto"}"#;
    let (sin_cosecha, _, _) = arranque_de(general, &[("ENGRAM_SUBAGENT_STOP_DISABLE", "1")]);
    assert_eq!(sin_cosecha, "");
    let (apagado, _, _) = arranque_de(general, &[("ENGRAM_SUBAGENT_HOOK_DISABLE", "1")]);
    assert_eq!(apagado, "");
    // Con la cosecha apagada, un agente sin CLAUDE.md sigue recibiendo sus preferencias.
    let (solo_prefs, _, _) = arranque_de(
        r#"{"agent_type":"Plan","cwd":"/x/proyecto"}"#,
        &[
            ("ENGRAM_SUBAGENT_STOP_DISABLE", "1"),
            ("ENGRAM_SUBAGENT_PREFS", "pointer"),
        ],
    );
    assert!(!contexto_de(&solo_prefs).contains("cosecha"));
}

#[test]
fn con_el_almacen_caido_el_toque_de_limite_no_programa_nada() {
    let p = payload(r#"{"resetsAtMs":1780000600000}"#);
    let s = Valor::Texto("S".into());
    let (programada, registro) = con_base_caida(|e| {
        toque_limite(
            e,
            &Reloj::new(),
            &Entrada {
                payload: Some(&p),
                session_id: Some(&s),
                ..Entrada::default()
            },
        )
    });
    assert!(!programada);
    assert!(
        registro
            .iter()
            .any(|l| l.starts_with("[engram hook] toque-limite omitido")),
        "{registro:?}"
    );
}

#[test]
fn los_avisos_de_arranque_se_apagan_con_su_interruptor() {
    let (avisos, _) = con_base_caida(super::avisos::avisos_de_arranque);
    assert!(avisos.is_empty());
}

/// Una raíz temporal con la caché de versión de Node/Rust escrita a mano, sin `package.json`.
fn raiz_con_cache(nombre: &str, contenido: &str) -> PathBuf {
    let raiz = std::env::temp_dir().join(format!("engram-aviso-{nombre}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&raiz);
    std::fs::create_dir_all(raiz.join("data")).unwrap();
    std::fs::write(raiz.join("data").join("update-check.json"), contenido).unwrap();
    raiz
}

const CACHE_CON_VERSION_NUEVA: &str =
    r#"{"checked_at":1,"current":"4.22.1","latest":"v999.0.0","error":null}"#;

fn avisos_de_version(raiz: &std::path::Path, pares: &[(&str, &str)]) -> Vec<String> {
    let (avisos, _) = con_entorno(raiz, pares, super::avisos::avisos_de_arranque);
    avisos
        .into_iter()
        .filter(|a| a.contains("actualización disponible"))
        .collect()
}

#[test]
fn el_aviso_de_version_sale_de_la_cache_local_y_respeta_los_interruptores() {
    let raiz = raiz_con_cache("sale", CACHE_CON_VERSION_NUEVA);
    let avisos = avisos_de_version(&raiz, &[]);
    assert_eq!(avisos.len(), 1, "{avisos:?}");
    assert!(avisos[0].contains("**v999.0.0**"), "{}", avisos[0]);
    assert!(avisos[0].contains("`engram actualizar`"));
    // Los dos interruptores globales y el propio del aviso lo apagan.
    for var in [
        "ENGRAM_DISABLE_UPDATE_CHECK",
        "ENGRAM_DISABLE_STARTUP_NOTICES",
    ] {
        assert!(avisos_de_version(&raiz, &[(var, "1")]).is_empty(), "{var}");
        assert!(
            avisos_de_version(&raiz, &[(var, "true")]).is_empty(),
            "{var}"
        );
    }
    let _ = std::fs::remove_dir_all(&raiz);
}

/// Una carpeta abierta llega a quien no abre ni el registro ni `verificar`; ya cerrada, calla.
#[cfg(unix)]
#[test]
fn la_carpeta_abierta_se_dice_al_empezar_la_sesion_y_calla_al_cerrarla() {
    use std::os::unix::fs::PermissionsExt;
    let raiz = raiz_con_cache("abierta", "{}");
    std::fs::set_permissions(&raiz, std::fs::Permissions::from_mode(0o700)).unwrap();
    let datos = raiz.join("data");
    let avisos = |modo: u32, pares: &[(&str, &str)]| {
        std::fs::set_permissions(&datos, std::fs::Permissions::from_mode(modo)).unwrap();
        con_entorno(&raiz, pares, super::avisos::aviso_de_carpeta_abierta).0
    };
    let abierta = avisos(0o755, &[]).unwrap();
    let ruta = datos.to_string_lossy();
    assert!(abierta.contains(&*ruta) && abierta.contains("engram instalar --apply"));
    for interruptor in [
        "ENGRAM_DISABLE_UPDATE_CHECK",
        "ENGRAM_DISABLE_STARTUP_NOTICES",
    ] {
        assert_eq!(avisos(0o755, &[(interruptor, "1")]), None, "{interruptor}");
    }
    assert_eq!(avisos(0o700, &[]), None);
    let _ = std::fs::remove_dir_all(&raiz);
}

#[test]
fn sin_cache_o_con_cache_corrupta_no_hay_aviso_de_version() {
    let raiz = raiz_con_cache("corrupta", "{ esto no es json");
    assert!(avisos_de_version(&raiz, &[]).is_empty());
    let _ = std::fs::remove_file(raiz.join("data").join("update-check.json"));
    assert!(avisos_de_version(&raiz, &[]).is_empty());
    let _ = std::fs::remove_dir_all(&raiz);
}

/// Cuántas veces pide el aviso de arranque refrescar la caché de versión con `contenido` en
/// `data/update-check.json` (o sin fichero si es `None`) y esos interruptores.
fn peticiones_de_refresco(nombre: &str, contenido: Option<&str>, pares: &[(&str, &str)]) -> usize {
    let raiz = raiz_con_cache(nombre, contenido.unwrap_or(""));
    if contenido.is_none() {
        let _ = std::fs::remove_file(raiz.join("data").join("update-check.json"));
    }
    let pedidas = std::cell::Cell::new(0);
    let lanzar = || pedidas.set(pedidas.get() + 1);
    let _ = con_entorno_y_refresco(
        &raiz,
        pares,
        Some(&lanzar),
        super::avisos::avisos_de_arranque,
    );
    let _ = std::fs::remove_dir_all(&raiz);
    pedidas.get()
}

/// Caza: un aviso que toca la red (o no refresca nunca): con la caché rancia o ausente PIDE el
/// refresco (una vez) a quien lo hace en su hilo; con la caché vigente no; y con el interruptor
/// apagado, jamás. Las pruebas no enchufan el lanzador real: aquí no se abre ninguna red.
#[test]
fn el_aviso_pide_el_refresco_solo_con_la_cache_rancia() {
    // `ahora` de la prueba: 1_780_000_000_000. Rancia (checked_at = 1) y ausente piden.
    assert_eq!(
        peticiones_de_refresco("rancia", Some(CACHE_CON_VERSION_NUEVA), &[]),
        1
    );
    assert_eq!(peticiones_de_refresco("ausente", None, &[]), 1);
    // Vigente (hace 1 h): no pide.
    let vigente =
        r#"{"checked_at":1779996400000,"current":"4.22.1","latest":"v999.0.0","error":null}"#;
    assert_eq!(peticiones_de_refresco("vigente", Some(vigente), &[]), 0);
    // Apagado (los dos interruptores globales): no pide aunque esté rancia.
    for var in [
        "ENGRAM_DISABLE_UPDATE_CHECK",
        "ENGRAM_DISABLE_STARTUP_NOTICES",
    ] {
        assert_eq!(
            peticiones_de_refresco("apagado", Some(CACHE_CON_VERSION_NUEVA), &[(var, "1")]),
            0,
            "{var}"
        );
    }
}
