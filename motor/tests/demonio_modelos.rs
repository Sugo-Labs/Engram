//! Ciclo de vida de los modelos DENTRO del demonio (`demonio::modelos`), por la tubería real.
//!
//! Con dobles deterministas (sin modelos): una sola carga ante peticiones simultáneas, fallo y
//! reintento con el texto del error antepuesto por la herramienta, y un apagado que termina con una
//! carga en curso. Con los modelos de producción apuntando a ficheros que no existen: el
//! precalentamiento deja sus líneas «no crítico», el recall responde el fallo de carga y degrada el
//! reranker, y `admin.status` dice la verdad.
//!
//! Con los modelos REALES (`#[ignore]`; `ENGRAM_PRUEBAS_GGUF` y `ENGRAM_PRUEBAS_GGUF_RERANKER`):
//! un recall de extremo a extremo con embebedor y reranker sobre una base temporal sintética, con
//! los tiempos de la primera llamada (carga incluida) y de las siguientes, y la descarga por
//! inactividad con su recarga perezosa.

mod comun;

use comun::armado::Armado;
use comun::cruda::json;
use comun::herramientas::{con_variables, herramienta, UnCubo};
use engram_motor::demonio::{Consultas, Documentos, Modelos};
use engram_motor::error::{ErrorEmbeddings, ErrorModelo};
use engram_motor::herramientas::FuenteDeDocumento;
use engram_motor::inferencia::carga_unica::CargaUnica;
use engram_motor::json::Valor;
use engram_motor::recall::FuenteDeConsulta;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Embebedor de mentira con carga perezosa por la MISMA carga única que los modelos reales: cada
/// carga tarda `retardo` y las `fallos` primeras fallan.
struct CuboPerezoso {
    carga: CargaUnica<UnCubo, ErrorEmbeddings>,
    cargas: AtomicUsize,
    fallos: AtomicUsize,
    retardo: Duration,
}

impl CuboPerezoso {
    fn nuevo(retardo: Duration, fallos: usize) -> Arc<Self> {
        Arc::new(CuboPerezoso {
            carga: CargaUnica::nueva(Duration::from_secs(30)),
            cargas: AtomicUsize::new(0),
            fallos: AtomicUsize::new(fallos),
            retardo,
        })
    }

    fn modelo(&self) -> Result<Arc<UnCubo>, ErrorEmbeddings> {
        let o = self.carga.obtener(|| {
            self.cargas.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(self.retardo);
            let quedan = self.fallos.load(Ordering::SeqCst);
            if quedan > 0 {
                self.fallos.store(quedan - 1, Ordering::SeqCst);
                return Err(ErrorModelo::opcion_invalida("disco lento de mentira").into());
            }
            Ok(UnCubo)
        })?;
        Ok(o.modelo)
    }
}

impl FuenteDeDocumento for CuboPerezoso {
    fn vector_de_documento(&self, texto: &str) -> Result<Vec<f32>, ErrorEmbeddings> {
        self.modelo()?.vector_de_documento(texto)
    }
}

impl FuenteDeConsulta for CuboPerezoso {
    fn vector_de_consulta(&self, texto: &str) -> Result<Vec<f32>, ErrorEmbeddings> {
        self.modelo()?.vector_de_consulta(texto)
    }
}

fn enchufar(o: &mut engram_motor::demonio::Opciones, m: &Arc<CuboPerezoso>) {
    o.documentos = Documentos(m.clone());
    o.consultas = Consultas(m.clone());
}

/// Espera (con tope) a que el registro contenga `trozo`.
fn esperar_en_log(a: &Armado, trozo: &str, tope: Duration) -> bool {
    let limite = Instant::now() + tope;
    while Instant::now() < limite {
        if a.log().contains(trozo) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

#[test]
fn peticiones_simultaneas_con_el_modelo_frio_comparten_una_sola_carga() {
    let mut a = Armado::nuevo("dm-una-carga");
    let m = CuboPerezoso::nuevo(Duration::from_millis(300), 0);
    a.arrancar_con(|o| enchufar(o, &m));
    let hilos: Vec<_> = (0..6)
        .map(|i| {
            let mut c = a.cruda_autenticada();
            std::thread::spawn(move || {
                herramienta(
                    &mut c,
                    1.0,
                    &format!("S{i}"),
                    "recall",
                    r#"{"query":"riego por goteo"}"#,
                )
            })
        })
        .collect();
    for h in hilos {
        let (t, error) = h.join().unwrap();
        assert!(
            !error && t.starts_with("**🧠 SUGO Engram — 0 Sparks**"),
            "{t}"
        );
    }
    assert_eq!(m.cargas.load(Ordering::SeqCst), 1);
}

#[test]
fn un_fallo_de_carga_llega_con_el_prefijo_de_la_herramienta_y_se_reintenta() {
    let mut a = Armado::nuevo("dm-fallo");
    let m = CuboPerezoso::nuevo(Duration::ZERO, 1);
    a.arrancar_con(|o| enchufar(o, &m));
    let mut c = a.cruda_autenticada();
    let (t, error) = herramienta(&mut c, 1.0, "S1", "recall", r#"{"query":"q"}"#);
    assert!(error, "{t}");
    assert_eq!(t, "recall: opción inválida: disco lento de mentira");
    // El fallo no quedó memorizado: la siguiente petición vuelve a cargar y sirve.
    let (t, error) = herramienta(
        &mut c,
        2.0,
        "S1",
        "remember",
        r#"{"trigger":"riego por goteo","lesson":"l","evidence":"e","force":true}"#,
    );
    assert!(!error, "{t}");
    let (t, error) = herramienta(
        &mut c,
        3.0,
        "S1",
        "recall",
        r#"{"query":"riego por goteo"}"#,
    );
    assert!(!error && t.contains("L: l"), "{t}");
    assert_eq!(m.cargas.load(Ordering::SeqCst), 2);
}

#[test]
fn el_apagado_termina_con_una_carga_en_curso() {
    let mut a = Armado::nuevo("dm-apagado");
    let m = CuboPerezoso::nuevo(Duration::from_secs(4), 0);
    a.arrancar_con(|o| {
        enchufar(o, &m);
        o.limites.espera_en_vuelo = Duration::from_millis(200);
        o.limites.espera_hilos = Duration::from_millis(200);
    });
    let mut c = a.cruda_autenticada();
    let cliente = std::thread::spawn(move || {
        // La respuesta no llega: el demonio se apaga debajo y la conexión se cierra.
        c.enviar(&json(
            r#"{"id":1,"method":"tool.call","params":{"name":"recall","args":{"query":"q"},"session_id":"S1"}}"#,
        ));
        c.cierra(Duration::from_secs(10))
    });
    let limite = Instant::now() + Duration::from_secs(5);
    while m.cargas.load(Ordering::SeqCst) == 0 && Instant::now() < limite {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        m.cargas.load(Ordering::SeqCst),
        1,
        "la carga no llegó a empezar"
    );
    let inicio = Instant::now();
    a.apagar();
    let tardo = inicio.elapsed();
    assert!(
        tardo < Duration::from_secs(2),
        "el apagado esperó a la carga: {tardo:?}"
    );
    assert!(cliente.join().unwrap(), "la conexión no se cerró");
}

#[test]
fn modelos_de_produccion_ausentes_precalentamiento_recall_y_estado() {
    let mut a = Armado::nuevo("dm-ausentes");
    let qwen = a.dir.join("no-esta-qwen.gguf");
    let bge = a.dir.join("no-esta-bge.gguf");
    let canario = a.dir.join("canario.jsonl");
    a.config = con_variables(
        &a.config,
        &[
            ("ENGRAM_QWEN_GGUF", &qwen.to_string_lossy()),
            ("ENGRAM_RERANKER_GGUF", &bge.to_string_lossy()),
            ("ENGRAM_WARMUP", "1"),
            ("ENGRAM_RERANKER", "1"),
            ("ENGRAM_HOOK_LOG", &canario.to_string_lossy()),
        ],
    );
    let modelos = Modelos::reales(&a.config, &a.dir);
    a.arrancar_con(|o| modelos.enchufar(o));
    let leer = format!("no se pudo leer el modelo {}", qwen.display());
    assert!(
        esperar_en_log(
            &a,
            &format!("[engramd] warmup falló (no crítico): {leer}"),
            Duration::from_secs(10)
        ),
        "{}",
        a.log()
    );
    assert!(
        esperar_en_log(
            &a,
            &format!(
                "[engramd] warmup del reranker falló (no crítico): no se pudo leer el modelo {}",
                bge.display()
            ),
            Duration::from_secs(10)
        ),
        "{}",
        a.log()
    );
    let mut c = a.cruda_autenticada();
    let (t, error) = herramienta(&mut c, 1.0, "S1", "recall", r#"{"query":"q"}"#);
    assert!(error && t.starts_with(&format!("recall: {leer}: ")), "{t}");
    let (t, error) = herramienta(
        &mut c,
        2.0,
        "S1",
        "remember",
        r#"{"trigger":"t","lesson":"l","evidence":"e"}"#,
    );
    assert!(error && t.contains(&leer), "{t}");
    let s = c.llamar(3.0, "admin.status", json("{}"));
    let emb = s.campo("result").and_then(|r| r.campo("embedder")).unwrap();
    assert_eq!(
        emb.campo("loaded").and_then(Valor::como_booleano),
        Some(false)
    );
    assert_eq!(
        emb.campo("runtime").and_then(Valor::como_texto),
        Some("engram-motor")
    );
    assert_eq!(
        emb.campo("gguf").and_then(Valor::como_texto),
        Some(qwen.to_string_lossy().as_ref())
    );
    assert!(!modelos.embebedor_cargado() && !modelos.reranker_cargado());
}

/// Ruta de un modelo de pruebas o fallo con instrucciones (patrón de `embeddings_comun`).
fn ruta_modelo(variable: &str) -> std::path::PathBuf {
    let valor = std::env::var(variable).unwrap_or_default();
    assert!(
        !valor.is_empty(),
        "falta la variable de entorno {variable}: debe apuntar al GGUF"
    );
    let ruta = std::path::PathBuf::from(valor);
    assert!(ruta.is_file(), "no existe el GGUF {}", ruta.display());
    ruta
}

/// Consulta del recall real: umbral bajo para que haya varios candidatos que reordenar.
const CONSULTA_REAL: &str = r#"{"query":"cómo riego el huerto","threshold":0.3,"rerank":true}"#;

#[test]
#[ignore = "modelos reales: ENGRAM_PRUEBAS_GGUF y ENGRAM_PRUEBAS_GGUF_RERANKER (cargo test --release --test demonio_modelos -- --ignored --nocapture)"]
fn recall_de_extremo_a_extremo_con_los_modelos_reales() {
    let qwen = ruta_modelo("ENGRAM_PRUEBAS_GGUF");
    let bge = ruta_modelo("ENGRAM_PRUEBAS_GGUF_RERANKER");
    let mut a = Armado::nuevo("dm-reales");
    let canario = a.dir.join("canario.jsonl");
    a.config = con_variables(
        &a.config,
        &[
            ("ENGRAM_QWEN_GGUF", &qwen.to_string_lossy()),
            ("ENGRAM_RERANKER_GGUF", &bge.to_string_lossy()),
            ("ENGRAM_HOOK_LOG", &canario.to_string_lossy()),
        ],
    );
    // Sin `ENGRAM_RERANKER` en el entorno (que lo precargaría al arrancar, como Node): la compuerta
    // se abre por llamada (`rerank: true`) y así el primer recall paga la carga del reranker.
    let modelos = Modelos::reales(&a.config, &a.dir);
    a.arrancar_con(|o| {
        modelos.enchufar(o);
        o.descarga.activa = true;
        o.descarga.gracia = Duration::from_millis(300);
    });
    let mut c = a.cruda_autenticada();
    // Varias memorias del mismo tema (cercanas entre sí, para que el recall tenga candidatos que
    // reordenar) y dos ajenas.
    let siembra = [
        (
            "riego por goteo en el huerto",
            "abrir la llave media vuelta y revisar los goteros",
        ),
        (
            "regar el huerto en verano",
            "regar al amanecer para que el agua no se evapore",
        ),
        (
            "programar el riego del huerto",
            "dos turnos cortos al amanecer con el programador",
        ),
        (
            "goteros obstruidos en el huerto",
            "limpiar los goteros con vinagre una vez al mes",
        ),
        (
            "el demonio no arranca tras actualizar",
            "borrar el testigo huérfano y relanzar el servicio",
        ),
        (
            "compilar en modo release",
            "cargo build --release con lto y una sola unidad",
        ),
    ];
    let inicio = Instant::now();
    for (i, (t, l)) in siembra.iter().enumerate() {
        let args =
            format!(r#"{{"trigger":"{t}","lesson":"{l}","evidence":"prueba","force":true}}"#);
        let (r, error) = herramienta(&mut c, i as f64 + 1.0, "S1", "remember", &args);
        assert!(!error, "{r}");
        if i == 0 {
            eprintln!("remember con carga del embebedor: {:?}", inicio.elapsed());
        }
    }
    let mut tiempos = Vec::new();
    for i in 0..3 {
        let inicio = Instant::now();
        let (t, error) = herramienta(
            &mut c,
            100.0 + f64::from(i),
            &format!("R{i}"),
            "recall",
            CONSULTA_REAL,
        );
        tiempos.push(inicio.elapsed());
        assert!(!error, "{t}");
        assert!(t.contains("riego por goteo"), "{t}");
    }
    eprintln!("recall (1.º con carga del reranker, luego en caliente): {tiempos:?}");
    let eventos = std::fs::read_to_string(&canario).unwrap();
    assert!(
        modelos.embebedor_cargado() && modelos.reranker_cargado(),
        "{eventos}
{}",
        a.log()
    );
    let ultimo = json(eventos.lines().last().unwrap());
    assert_eq!(
        ultimo
            .campo("rerank")
            .and_then(|r| r.campo("applied"))
            .and_then(Valor::como_booleano),
        Some(true),
        "{ultimo:?}\n{}",
        a.log()
    );
    // Sin clientes, la descarga suelta los dos; la siguiente petición recarga sola.
    drop(c);
    let limite = Instant::now() + Duration::from_secs(10);
    while modelos.embebedor_cargado() && Instant::now() < limite {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!modelos.embebedor_cargado() && !modelos.reranker_cargado());
    let mut c = a.cruda_autenticada();
    let inicio = Instant::now();
    let (t, error) = herramienta(&mut c, 200.0, "R9", "recall", CONSULTA_REAL);
    assert!(!error, "{t}");
    eprintln!(
        "recall tras la descarga (recarga de los dos): {:?}",
        inicio.elapsed()
    );
    eprintln!("{}", a.log());
}
