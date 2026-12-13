//! Pruebas sin modelos de la configuración de [`Modelos`]: lo que se lee del entorno y cómo se
//! enchufa. El ciclo de vida con el demonio en marcha está en `tests/demonio_modelos.rs`.

use super::*;
use std::path::PathBuf;

fn config(pares: &[(&str, &str)]) -> Config {
    Config::desde_pares(pares.iter().copied())
}

#[test]
fn interruptores_del_precalentamiento() {
    let m = |pares: &[(&str, &str)]| Modelos::reales(&config(pares), Path::new("."));
    let a = m(&[]);
    assert!(!a.precargar_embebedor && !a.precargar_reranker);
    let b = m(&[("ENGRAM_WARMUP", "1"), ("ENGRAM_RERANKER", "true")]);
    assert!(b.precargar_embebedor && b.precargar_reranker);
    // `ENGRAM_WARMUP` sigue la regla común de `Config::booleano` (mayúsculas y espacios, como el
    // panel; divergencia D-712 con Node); el reranker conserva la suya, la que fija la referencia
    // grabada de Node (`TRUE` y `on` no lo encienden).
    let c = m(&[("ENGRAM_WARMUP", " TRUE"), ("ENGRAM_RERANKER", "on")]);
    assert!(c.precargar_embebedor && !c.precargar_reranker);
    let c = m(&[("ENGRAM_WARMUP", "on"), ("ENGRAM_RERANKER", "TRUE")]);
    assert!(!c.precargar_embebedor && !c.precargar_reranker);
    let d = m(&[("ENGRAM_RERANK_CPU_MS", "0")]);
    assert_eq!(d.presupuesto, PresupuestoProcesador::Ms(0));
}

#[test]
fn enchufar_rellena_los_cuatro_enchufes_y_el_modelo_ausente_es_un_fallo_de_carga() {
    let raiz = PathBuf::from("raiz-que-no-existe");
    let m = Modelos::reales(&config(&[]), &raiz);
    let mut o = Opciones::nuevas("x.db", &raiz, config(&[]));
    assert!(o.modelos.is_none());
    m.enchufar(&mut o);
    assert!(o.modelos.is_some());
    // Documentos y consultas son el MISMO embebedor: un fallo de carga, no «no disponible».
    let e = o.documentos.0.vector_de_documento("hola").unwrap_err();
    assert!(
        e.to_string().starts_with("no se pudo leer el modelo "),
        "{e}"
    );
    let e = o.consultas.0.vector_de_consulta("hola").unwrap_err();
    assert!(
        e.to_string().starts_with("no se pudo leer el modelo "),
        "{e}"
    );
    // El error del embebedor dice qué hacer: modelo sin descargar y la orden que lo baja.
    assert!(
        e.to_string().contains("no está descargado") && e.to_string().contains("engram preparar"),
        "{e}"
    );
    assert!(!m.embebedor_cargado() && !m.reranker_cargado());
    // La descarga sin nada cargado no hace nada ni falla.
    (o.descarga.descargar)();
    assert!(!m.embebedor_cargado());
}

// ── Descarga de fondo del reranker (D-570) ───────────────────────────────────────────────────

use crate::almacen::pruebas_comunes::Carpeta;
use crate::red::descarga::pruebas::{cuerpo, respuesta, servidor};
use crate::reranker::proveedor::{rerank_o_pasar, CandidatoRerank};
use std::cell::RefCell;

/// Todo lo que el hilo del precalentamiento le pasa a la descarga, con el modelo real sin cargar.
fn bajar(config: &Config, raiz: &Path) -> (bool, Vec<String>) {
    let proveedores = Proveedores::desde_config(config, raiz, None);
    let lineas = RefCell::new(Vec::new());
    let hecho = bajar_reranker_ausente(
        &proveedores.reranker,
        proveedores.presupuesto,
        config,
        raiz,
        &OpcionesRed::default(),
        &|l| lineas.borrow_mut().push(l.to_string()),
    );
    (hecho, lineas.into_inner())
}

fn con_servidor(
    extra: &[(&str, &str)],
    cuerpo_modelo: Vec<u8>,
) -> (Config, std::thread::JoinHandle<Vec<String>>) {
    let n = cuerpo_modelo.len();
    let (p, h) = servidor(1, move |_, _| {
        respuesta(
            "200 OK",
            &format!("Content-Length: {n}\r\n"),
            &cuerpo_modelo,
        )
    });
    let mut pares = vec![(
        "ENGRAM_RERANKER_GGUF_URI".to_string(),
        format!("http://127.0.0.1:{p}/r.gguf"),
    )];
    pares.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    (Config::desde_pares(pares), h)
}

#[test]
fn el_demonio_baja_el_reranker_ausente_y_no_lo_rebaja() {
    let c = Carpeta::nueva();
    let (config, h) = con_servidor(&[], cuerpo(3000));
    let (hecho, lineas) = bajar(&config, c.ruta());
    assert!(hecho, "{lineas:?}");
    assert!(lineas.iter().all(|l| l.starts_with("[engramd] reranker: ")));
    let destino = c.fichero("data/models/bge-reranker-v2-m3-Q8_0.gguf");
    assert_eq!(std::fs::read(&destino).unwrap(), cuerpo(3000));
    h.join().unwrap();
    // Segunda vez: el servidor ya no existe y no hace falta (YaPresente, sin red).
    let (hecho, lineas) = bajar(&config, c.ruta());
    assert!(!hecho && lineas.is_empty(), "{lineas:?}");
}

#[test]
fn con_g1_sin_uso_posible_no_se_baja_nada() {
    let c = Carpeta::nueva();
    // Procesador y presupuesto 0: no reordenará nunca, 650 MB para nada.
    let (config, _h) = con_servidor(&[("ENGRAM_RERANK_CPU_MS", "0")], cuerpo(10));
    let (hecho, lineas) = bajar(&config, c.ruta());
    assert!(!hecho && lineas.is_empty());
    assert!(!c
        .fichero("data/models/bge-reranker-v2-m3-Q8_0.gguf")
        .exists());
}

#[test]
fn un_fallo_de_descarga_se_registra_sin_tumbar_nada() {
    let c = Carpeta::nueva();
    // Fallo inyectado: servidor que contesta 404.
    let (p, h) = servidor(1, |_, _| {
        respuesta("404 Not Found", "Content-Length: 0\r\n", b"")
    });
    let config = Config::desde_pares([(
        "ENGRAM_RERANKER_GGUF_URI",
        format!("http://127.0.0.1:{p}/x"),
    )]);
    let (hecho, lineas) = bajar(&config, c.ruta());
    assert!(!hecho);
    assert!(
        lineas
            .iter()
            .any(|l| l.contains("descarga del reranker falló (no crítico")),
        "{lineas:?}"
    );
    h.join().unwrap();
    assert!(!c
        .fichero("data/models/bge-reranker-v2-m3-Q8_0.gguf")
        .exists());
}

struct Candidato(&'static str);
impl CandidatoRerank for Candidato {
    fn trigger(&self) -> &str {
        self.0
    }
    fn lesson(&self) -> &str {
        ""
    }
}

#[test]
fn con_el_modelo_ausente_el_recall_sigue_en_orden_denso() {
    // Sin descarga hecha (o fallida) el GGUF no está: la carga falla y el recall conserva su orden.
    let c = Carpeta::nueva();
    let proveedores = Proveedores::desde_config(&config(&[]), c.ruta(), None);
    let r = rerank_o_pasar(
        &*proveedores.reranker,
        "consulta",
        vec![Candidato("a"), Candidato("b"), Candidato("c")],
        &crate::reranker::ajustes::Ajustes::default(),
    );
    assert!(!r.aplicado);
    let orden: Vec<&str> = r.lista.iter().map(|x| x.elemento.0).collect();
    assert_eq!(orden, ["a", "b", "c"]);
    let aviso = r.aviso.expect("aviso de degradación");
    assert!(
        aviso.starts_with("[engram] reranker no disponible; recall sin re-rankear: "),
        "{aviso}"
    );
}
