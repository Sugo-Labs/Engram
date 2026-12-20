//! Pruebas de `engram doctor`.
//!
//! Contra Node (`bin/doctor.js`, casos de `tests/datos/gen_consola.mjs`) solo se compara lo
//! determinista, el estado del corpus (JSON y bloque de texto): lo demás depende de la máquina
//! donde se generó el oráculo (versión de Node, gráfica, controladores). Lo propio de Rust, el
//! dispositivo y la gráfica, se prueba con gráficas inventadas, sin tocar ningún controlador.

use std::path::Path;

use super::diagnostico::{diagnosticar, Maquina};
use super::ejecutar;
use crate::almacen::consola::banco::{con_config_de_prueba, con_entorno_de_prueba, Banco};
use crate::almacen::pruebas_comunes::Carpeta;
use crate::almacen::pruebas_sin_lesson::{base_con_todos_los_tipos, total_de_estadisticas};
use crate::config::Config;
use crate::consola::instalacion::{config_de_consola, Instalacion};
use crate::herramientas::SinEmbebedor;
use crate::inferencia::dispositivo::{DispositivoCuda, Plataforma, Sondeo};
use crate::json::{leer, Valor};
use crate::rutas::Rutas;

fn grafica(indice: i32, integrada: bool) -> DispositivoCuda {
    DispositivoCuda {
        indice,
        nombre: format!("Gráfica de prueba {indice}"),
        capacidad: (8, 9),
        multiprocesadores: 40,
        memoria_total: 8 << 30,
        modo_computo: 0,
        integrada,
    }
}

fn maquina(raiz: &Path, sondeo: Sondeo) -> Maquina {
    Maquina {
        version: "9.9.9".to_owned(),
        plataforma: "pruebas x".to_owned(),
        sistema: Plataforma::Windows,
        rutas: Rutas::desde_raiz(raiz),
        sondeo,
    }
}

fn con_gpu() -> Sondeo {
    Sondeo {
        version_controlador: Some(12080),
        dispositivos: vec![grafica(0, false)],
        error: None,
    }
}

fn config(pares: &[(&str, &str)]) -> Config {
    Config::desde_pares(pares.iter().copied())
}

fn json_de(d: &super::diagnostico::Diagnostico) -> Valor {
    d.a_json()
}

fn correr(args: &[&str], sondeo: Sondeo, raiz: &Path) -> (i32, String, String) {
    let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
    con_entorno_de_prueba(0, &SinEmbebedor, &SinEmbebedor, |entorno, out, err| {
        ejecutar(&args, entorno, &|| maquina(raiz, sondeo.clone()), out, err)
    })
}

/// El bloque de la sección del corpus del texto de Node o de Rust.
fn bloque_corpus(texto: &str) -> String {
    let i = texto
        .find("  Estado del corpus (memoria persistente)\n")
        .expect("la sección del corpus");
    let resto = &texto[i..];
    let fin = resto.find("\n\n").expect("fin de la sección");
    resto[..fin].to_owned()
}

/// El bloque sin la línea de la cobertura de lesson, que difiere a propósito de la de Node (H3), ni
/// la de pendientes, que Node no tiene.
fn sin_la_linea_de_lesson(bloque: &str) -> String {
    bloque
        .lines()
        .filter(|l| {
            !l.contains("vectores dual (lesson)") && !l.trim_start().starts_with("pendientes")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Filas embebibles que debe contar el doctor en cada base del banco: todas, salvo en «datos»,
/// que lleva dos preferencias (14 filas, 12 embebibles).
fn embebibles_esperadas(base: &str, total: f64) -> f64 {
    if base == "datos" {
        12.0
    } else {
        total
    }
}

/// DIVERGENCIA DELIBERADA con Node (H3): la cifra «lesson N/M» divide por las filas que pueden
/// llevar vector, no por todas (Node decía 12/14 = 86 % en un corpus con sus 12 vectores todos
/// presentes). El resto del bloque del corpus, igual que Node.
#[test]
fn el_corpus_es_el_de_node() {
    let banco = Banco::cargar();
    let casos = banco.casos("doctor");
    assert!(casos.len() >= 4);
    for c in casos {
        let (carpeta, ruta) = banco.montar_base(c.base.as_deref().unwrap());
        let json = c.args.iter().any(|a| a == "--json");
        let mut args = vec!["--db", ruta.to_str().unwrap()];
        if json {
            args.push("--json");
        }
        let (codigo, out, err) = correr(&args, Sondeo::default(), &carpeta.fichero("raiz"));
        assert_eq!((codigo, err.as_str()), (0, ""), "{}", c.nombre);
        assert_eq!(c.codigo, 0, "{}", c.nombre);
        if json {
            let node = leer(&c.stdout).unwrap();
            let rust = leer(&out).unwrap();
            let (n, r) = (
                node.campo("corpus_status").unwrap(),
                rust.campo("corpus_status").unwrap(),
            );
            for clave in ["total_memories", "has_lesson_vectors"] {
                assert_eq!(r.campo(clave), n.campo(clave), "{}: {clave}", c.nombre);
            }
            let numero = |v: &Valor, k: &str| v.campo(k).and_then(Valor::como_numero).unwrap();
            let (total, con) = (numero(r, "total_memories"), numero(r, "has_lesson_vectors"));
            let emb = numero(r, "embeddable_memories");
            assert_eq!(
                emb,
                embebibles_esperadas(c.base.as_deref().unwrap(), total),
                "{}",
                c.nombre
            );
            let pct = if emb > 0.0 {
                (con / emb * 100.0).round()
            } else {
                0.0
            };
            assert_eq!(
                numero(r, "coverage_percent"),
                pct,
                "{}: porcentaje",
                c.nombre
            );
            if emb == total {
                // Sin filas no embebibles no hay divergencia: el porcentaje es el de Node.
                assert_eq!(r.campo("coverage_percent"), n.campo("coverage_percent"));
            }
        } else {
            let (rust, node) = (bloque_corpus(&out), bloque_corpus(&c.stdout));
            assert_eq!(
                sin_la_linea_de_lesson(&rust),
                sin_la_linea_de_lesson(&node),
                "{}: sección del corpus",
                c.nombre
            );
            // «datos»: 12 vectores sobre 12 filas embebibles (de 14), no 12/14.
            assert!(rust.contains("12/12 (100%)"), "{rust}");
            assert!(node.contains("12/14 (86%)"), "{node}");
        }
    }
}

/// El texto del doctor sobre una base con todos los tipos de memoria.
fn texto_de(con_lesson: usize, sin_lesson: usize) -> (String, i64) {
    let dir = Carpeta::nueva();
    let ruta = base_con_todos_los_tipos(&dir, con_lesson, sin_lesson);
    // La cifra que debe repetir el doctor es la de `almacen estadisticas`, pedida a su dueño.
    let total = total_de_estadisticas(&dir);
    let (codigo, out, err) = correr(
        &["--db", ruta.to_str().unwrap()],
        Sondeo::default(),
        &dir.fichero("raiz"),
    );
    assert_eq!((codigo, err.as_str()), (0, ""));
    (bloque_corpus(&out), total)
}

/// Normales, preferencias, relevos y pendientes: con todas las normales con lesson el doctor da
/// N/N al 100 %, su total es el de `almacen estadisticas` (sin pendientes ni relevos) y las
/// pendientes salen aparte.
#[test]
fn el_doctor_da_cien_por_cien_y_el_mismo_total_que_las_estadisticas_con_todos_los_tipos() {
    let (bloque, total) = texto_de(3, 0);
    assert_eq!(
        total,
        3 + 2,
        "normales y preferencias; sin relevo ni pendientes"
    );
    assert!(
        bloque.contains(&format!("total memorias             {total}")),
        "{bloque}"
    );
    assert!(bloque.contains("pendientes                 2"), "{bloque}");
    assert!(bloque.contains("3/3 (100%)"), "{bloque}");
    assert!(!bloque.contains("sin vector de lesson"), "{bloque}");
}

/// Una normal sin vector de lesson es un hueco visible (N-1/N), y el consejo nombra la orden que
/// de verdad lo rellena: `reparar` solo retira vectores y rellena triggers.
#[test]
fn una_normal_sin_lesson_sale_como_hueco_con_el_consejo_de_reindexar() {
    let (bloque, _) = texto_de(2, 1);
    assert!(bloque.contains("2/3 (67%)"), "{bloque}");
    assert!(bloque.contains("engram almacen reindexar"), "{bloque}");
    assert!(!bloque.contains("almacen reparar"), "{bloque}");
}

#[test]
fn sin_gpu_el_doctor_lo_dice_y_usa_el_procesador() {
    let c = Config::desde_pares::<[(&str, &str); 0], &str, &str>([]);
    let d = diagnosticar(
        &c,
        &maquina(Path::new("raiz-x"), Sondeo::default()),
        Err("sin base".into()),
    );
    let v = json_de(&d);
    assert_eq!(
        v.campo("gpu").unwrap().campo("available"),
        Some(&Valor::Booleano(false))
    );
    let plan = v.campo("accelerators").unwrap().campo("plan").unwrap();
    assert_eq!(
        plan.campo("effective").and_then(Valor::como_texto),
        Some("cpu")
    );
    assert_eq!(
        plan.campo("source").and_then(Valor::como_texto),
        Some("default")
    );
    assert_eq!(
        v.campo("corpus_status")
            .unwrap()
            .campo("error")
            .and_then(Valor::como_texto),
        Some("sin base")
    );
    assert!(d.recomendaciones[0].contains("No se detecta GPU"));
}

#[test]
fn con_gpu_pedida_el_plan_la_nombra_y_sin_pedirla_no() {
    let sondeo = con_gpu();
    let raiz = Path::new("raiz-x");
    let pedida = diagnosticar(
        &config(&[("ENGRAM_DEVICE", "gpu")]),
        &maquina(raiz, sondeo.clone()),
        Err(String::new()),
    );
    assert_eq!(pedida.plan.activo, "gpu");
    assert_eq!(pedida.plan.nombre.as_deref(), Some("Gráfica de prueba 0"));
    assert_eq!(pedida.plan.fuente, "ENGRAM_DEVICE");
    let gpu = pedida.gpu.as_ref().unwrap();
    assert_eq!((gpu.vram_mb, gpu.cantidad), (8192, 1));
    assert_eq!(pedida.version_cuda_controlador.as_deref(), Some("12.8"));
    assert!(pedida.recomendaciones[0].contains("GPU detectada (Gráfica de prueba 0, 8192 MB"));
    // Sin pedirla, la gráfica existe y se enseña pero el motor usa el procesador.
    let no_pedida = diagnosticar(&config(&[]), &maquina(raiz, sondeo), Err(String::new()));
    assert_eq!(no_pedida.plan.activo, "cpu");
    assert!(no_pedida.plan.fallo.is_none());
    assert!(no_pedida.gpu.is_some());
}

#[test]
fn pedir_lo_que_no_hay_da_el_motivo_y_un_valor_raro_un_aviso() {
    let raiz = Path::new("raiz-x");
    let igpu = diagnosticar(
        &config(&[("ENGRAM_DEVICE", "igpu")]),
        &maquina(raiz, con_gpu()),
        Err(String::new()),
    );
    assert_eq!(igpu.plan.activo, "cpu");
    assert!(igpu
        .plan
        .fallo
        .as_deref()
        .unwrap()
        .contains("GPU integrada"));
    let sin = diagnosticar(
        &config(&[("ENGRAM_GPU", "cuda")]),
        &maquina(raiz, Sondeo::default()),
        Err(String::new()),
    );
    assert_eq!(sin.plan.fallo.as_deref(), Some("sin controlador NVIDIA"));
    let rara = diagnosticar(
        &config(&[("ENGRAM_DEVICE", "xyz")]),
        &maquina(raiz, con_gpu()),
        Err(String::new()),
    );
    assert_eq!(rara.plan.avisos.len(), 1);
    // Un fallo del propio sondeo sale en `errors`.
    let averiado = Sondeo {
        error: Some("no abre la biblioteca".into()),
        ..Sondeo::default()
    };
    let d = diagnosticar(&config(&[]), &maquina(raiz, averiado), Err(String::new()));
    let hw = json_de(&d);
    let errores = hw
        .campo("accelerators")
        .unwrap()
        .campo("hardware")
        .unwrap()
        .campo("errors")
        .unwrap();
    assert_eq!(errores.como_lista().unwrap().len(), 1);
}

#[test]
fn el_modelo_se_busca_en_la_raiz_o_en_la_variable() {
    let carpeta = crate::almacen::pruebas_comunes::Carpeta::nueva();
    let raiz = carpeta.fichero("raiz");
    let modelos = raiz.join("data").join("models");
    std::fs::create_dir_all(&modelos).unwrap();
    let ausente = diagnosticar(
        &config(&[]),
        &maquina(&raiz, Sondeo::default()),
        Err(String::new()),
    );
    assert!(!ausente.gguf_existe);
    assert!(ausente.gguf.starts_with(&modelos));
    std::fs::write(&ausente.gguf, b"x").unwrap();
    let presente = diagnosticar(
        &config(&[]),
        &maquina(&raiz, Sondeo::default()),
        Err(String::new()),
    );
    assert!(presente.gguf_existe);
    let otra = carpeta.fichero("otro.gguf");
    std::fs::write(&otra, b"x").unwrap();
    let por_variable = diagnosticar(
        &config(&[("ENGRAM_QWEN_GGUF", otra.to_str().unwrap())]),
        &maquina(&raiz, Sondeo::default()),
        Err(String::new()),
    );
    assert_eq!(por_variable.gguf, otra);
    assert!(por_variable.gguf_existe);
}

#[test]
fn texto_json_ayuda_argumentos_y_base_ausente() {
    let carpeta = crate::almacen::pruebas_comunes::Carpeta::nueva();
    let raiz = carpeta.fichero("raiz");
    // La base por defecto no se usa en pruebas (el arnés la prohíbe): sale en el informe.
    let (c, out, _) = correr(&[], con_gpu(), &raiz);
    assert_eq!(c, 0);
    assert!(
        out.contains("SUGO Engram — Diagnóstico (doctor)") && out.contains("Gráfica de prueba 0"),
        "{out}"
    );
    assert!(out.contains("error: ruta por defecto"), "{out}");
    let (c, out, _) = correr(&["--json"], con_gpu(), &raiz);
    assert_eq!(c, 0);
    assert!(leer(&out).unwrap().campo("engram_version").is_some());
    let (c, out, _) = correr(&["--ayuda"], con_gpu(), &raiz);
    assert_eq!(c, 0);
    assert!(out.contains("engram doctor"));
    let (c, out, err) = correr(&["--nada"], con_gpu(), &raiz);
    assert_eq!(c, 2);
    assert!(
        out.is_empty() && err.contains("--nada") && err.contains("--help"),
        "{out}{err}"
    );
    let (c, _, _) = correr(&["--db", "no/existe.db"], con_gpu(), &raiz);
    assert_eq!(c, 3);
    assert!(!Path::new("no/existe.db").exists());
}

#[test]
fn la_recomendacion_distingue_gpu_en_uso_apagada_por_el_usuario_y_sin_gpu() {
    let raiz = Path::new("raiz-x");
    let r = |pares: &[(&str, &str)], sondeo: Sondeo| {
        diagnosticar(&config(pares), &maquina(raiz, sondeo), Err(String::new())).recomendaciones[0]
            .clone()
    };
    let en_uso = r(&[("ENGRAM_GPU", "cuda")], con_gpu());
    assert!(
        en_uso.contains("en uso") && en_uso.contains("ENGRAM_GPU=off"),
        "{en_uso}"
    );
    let apagada = r(&[("ENGRAM_GPU", "off")], con_gpu());
    assert!(
        apagada.contains("apagada por ti") && apagada.contains("ENGRAM_GPU=cuda"),
        "{apagada}"
    );
    // Sin elegir nada el texto es el de siempre; sin gráfica, el de «sin GPU».
    assert!(r(&[], con_gpu()).contains("solo si se pide"));
    assert!(r(&[("ENGRAM_GPU", "cuda")], Sondeo::default()).contains("No se detecta GPU"));
}

/// Una base de Node sin migrar (esquema 1, vectores en `vec0`) no tiene aún las tablas de vectores
/// que cuenta la cobertura: el informe pide migrarla en vez de dar el error crudo de SQLite
/// («no such table: memory_vectors_lesson»).
#[test]
fn una_base_sin_migrar_pide_migrarla() {
    use crate::almacen::pruebas_comunes::{caso, construir, leer_referencia, Carpeta};
    let carpeta = Carpeta::nueva();
    let referencia = leer_referencia("vec0_node.json");
    drop(construir(&carpeta, caso(&referencia, "basica")));
    let ruta = carpeta.fichero("t.db");
    let (codigo, out, err) = correr(
        &["--db", ruta.to_str().unwrap()],
        Sondeo::default(),
        &carpeta.fichero("raiz"),
    );
    assert_eq!((codigo, err.as_str()), (0, ""));
    assert!(
        bloque_corpus(&out).contains("base sin migrar: ejecuta `engram almacen migrar`"),
        "{out}"
    );
}

/// Causa raíz: el diagnóstico decía «vía default» aunque el `.env` de la instalación pidiera la
/// gráfica y el demonio (que sí lo lee) la usara. La configuración de consola ya trae el `.env`
/// (`config_de_consola`); el doctor solo diagnostica con ella.
#[test]
fn con_el_env_de_la_instalacion_el_plan_nombra_la_variable() {
    let raiz = std::env::temp_dir().join(format!("engram-doctor-env-{}", std::process::id()));
    std::fs::create_dir_all(&raiz).unwrap();
    std::fs::write(raiz.join(".env"), "ENGRAM_GPU=cuda\n").unwrap();
    let instalacion = Instalacion::de_raiz(&raiz);
    let efectiva = config_de_consola(config(&[]), Some(&instalacion), &mut Vec::new());
    let (codigo, out, err) = con_config_de_prueba(
        &efectiva,
        0,
        &SinEmbebedor,
        &SinEmbebedor,
        |entorno, o, e| {
            let args = vec!["--json".to_owned()];
            ejecutar(&args, entorno, &|| maquina(&raiz, con_gpu()), o, e)
        },
    );
    std::fs::remove_dir_all(&raiz).unwrap();
    assert_eq!(codigo, 0, "stderr: {err}");
    let v = leer(&out).unwrap();
    let plan = v.campo("accelerators").unwrap().campo("plan").unwrap();
    assert_eq!(
        plan.campo("effective").and_then(Valor::como_texto),
        Some("gpu")
    );
    assert_eq!(
        plan.campo("source").and_then(Valor::como_texto),
        Some("ENGRAM_GPU")
    );
}
