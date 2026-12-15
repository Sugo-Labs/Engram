//! Pruebas de `engram doctor`.
//!
//! Contra Node (`bin/doctor.js`, casos de `tests/datos/gen_consola.mjs`) solo se compara lo
//! determinista, el estado del corpus (JSON y bloque de texto): lo demás depende de la máquina
//! donde se generó el oráculo (versión de Node, gráfica, controladores). Lo propio de Rust, el
//! dispositivo y la gráfica, se prueba con gráficas inventadas, sin tocar ningún controlador.

use std::path::Path;

use super::diagnostico::{diagnosticar, Maquina};
use super::ejecutar;
use crate::almacen::consola::banco::{con_entorno_de_prueba, Banco};
use crate::config::Config;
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
            assert_eq!(
                rust.campo("corpus_status"),
                node.campo("corpus_status"),
                "{}: corpus_status",
                c.nombre
            );
        } else {
            assert_eq!(
                bloque_corpus(&out),
                bloque_corpus(&c.stdout),
                "{}: sección del corpus",
                c.nombre
            );
        }
    }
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

/// Corre la entrada del proceso (con `.env` de la instalación) sobre una raíz temporal y devuelve
/// el JSON del plan del acelerador. `config_proceso` hace de entorno del proceso.
fn plan_con_env(env: Option<&str>, config_proceso: &[(&str, &str)], etiqueta: &str) -> Valor {
    let raiz = std::env::temp_dir().join(format!(
        "engram-doctor-env-{etiqueta}-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(raiz.join("data")).unwrap();
    if let Some(texto) = env {
        std::fs::write(raiz.join(".env"), texto).unwrap();
    }
    let args = vec!["--json".to_owned()];
    let (codigo, out, err) = crate::almacen::consola::banco::con_raiz_de_prueba(
        &config(config_proceso),
        &raiz,
        0,
        &SinEmbebedor,
        &SinEmbebedor,
        |entorno, o, e| {
            super::ejecutar_con_instalacion(&args, entorno, &|| maquina(&raiz, con_gpu()), o, e)
        },
    );
    std::fs::remove_dir_all(&raiz).unwrap();
    assert_eq!(codigo, 0, "stderr: {err}");
    let v = leer(&out).unwrap();
    v.campo("accelerators")
        .unwrap()
        .campo("plan")
        .unwrap()
        .clone()
}

/// Causa raíz: el diagnóstico ignoraba el `.env` de la instalación y decía «vía default» aunque el
/// demonio, que sí lo lee, usara la gráfica.
#[test]
fn el_env_de_la_instalacion_cuenta_en_el_diagnostico() {
    let plan = plan_con_env(Some("ENGRAM_GPU=cuda\n"), &[], "gpu");
    assert_eq!(
        plan.campo("effective").and_then(Valor::como_texto),
        Some("gpu")
    );
    assert_eq!(
        plan.campo("source").and_then(Valor::como_texto),
        Some("ENGRAM_GPU")
    );
    // Sin `.env`, el comportamiento de siempre.
    let sin = plan_con_env(None, &[], "sin");
    assert_eq!(
        sin.campo("effective").and_then(Valor::como_texto),
        Some("cpu")
    );
    assert_eq!(
        sin.campo("source").and_then(Valor::como_texto),
        Some("default")
    );
    // El entorno del proceso manda sobre el `.env`, como en el demonio.
    let manda = plan_con_env(Some("ENGRAM_GPU=cuda\n"), &[("ENGRAM_GPU", "cpu")], "manda");
    assert_eq!(
        manda.campo("effective").and_then(Valor::como_texto),
        Some("cpu")
    );
}
