#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Pruebas del embebedor que NECESITAN el modelo y las referencias (por eso van aparte de
//! las unitarias). Variables de entorno de pruebas y su significado: ver
//! `tests/embeddings_comun/mod.rs`. Si falta algo fallan diciendo qué y dónde: saltarse en silencio
//! dejaría la paridad sin verificar. Las máquinas sin esos ficheros (la integración continua) renuncian
//! a propósito con `ENGRAM_PRUEBAS_SIN_MODELOS=1` y cada prueba omitida deja un aviso `OMITIDA` por la
//! salida de error (regla: `tests/comun/sin_modelos.rs`).
//!
//! Qué se verifica: tokenizador idéntico a llama.cpp (300 textos reales + 22 esquinas) y a
//! Node (textos largos sintéticos); vectores contra los 300 guardados, contra llama.cpp y
//! contra Node en textos largos; criterio de «no cabe en el contexto»; camino escalar frente
//! al vectorial; determinismo entre números de hilos; uso concurrente; errores tipados.

mod embeddings_comun;

use embeddings_comun::*;
use engram_motor::embeddings::tokenizador::Tokenizador;
use engram_motor::embeddings::{preparar_consulta, Embebedor, Opciones, DIMENSION, TAREA_CONSULTA};
use engram_motor::error::{ErrorEmbeddings, ErrorInferencia, ErrorModelo};
use engram_motor::inferencia::gguf::Gguf;
use engram_motor::inferencia::nucleos::Tope;
// El MISMO percentil que usa el motor para los umbrales orgánicos del recall: no se mantiene otra copia.
use engram_motor::recall::percentil;
use std::sync::{Arc, OnceLock};

/// Embebedor compartido por las pruebas (cargar cuesta 0,2 s y ~650 MB: no se repite).
fn embebedor() -> &'static Embebedor {
    static E: OnceLock<Embebedor> = OnceLock::new();
    E.get_or_init(|| Embebedor::cargar(&ruta_gguf(), Opciones::default()).unwrap())
}

fn con_opciones(opciones: Opciones) -> Embebedor {
    Embebedor::cargar(&ruta_gguf(), opciones).unwrap()
}

#[test]
fn tokenizador_identico_a_llama_cpp_en_300_textos_y_esquinas() {
    if sin_modelos::omitir_si_falta(
        "tokenizador_identico_a_llama_cpp_en_300_textos_y_esquinas",
        &[GGUF, REF_VECTORES, REF_LLAMA],
    ) {
        return;
    }
    let e = embebedor();
    let casos = casos_cortos();
    let distintos: Vec<usize> = casos
        .iter()
        .enumerate()
        .filter(|(_, c)| e.tokenizar(&c.texto) != c.tokens_llama)
        .map(|(i, _)| i)
        .collect();
    assert!(
        distintos.is_empty(),
        "textos con ids distintos de llama.cpp: {distintos:?}"
    );
    let esquinas = esquinas();
    assert_eq!(esquinas.len(), 22);
    for (texto, ids) in &esquinas {
        assert_eq!(&e.tokenizar(texto), ids, "esquina {texto:?}");
    }
}

#[test]
fn vocabulario_completo_sin_reglas_descartadas() {
    if sin_modelos::omitir_si_falta("vocabulario_completo_sin_reglas_descartadas", &[GGUF]) {
        return;
    }
    let g = Gguf::abrir(&ruta_gguf()).unwrap();
    let t = Tokenizador::desde_gguf(&g).unwrap();
    assert_eq!(t.vocabulario(), 151_669);
    assert_eq!(
        t.fusiones_descartadas(),
        0,
        "todo resultado de fusión debe ser un token"
    );
    assert_eq!(t.tokens_usuario().count(), 6);
}

#[test]
fn vectores_de_los_300_textos_contra_guardados_y_llama_cpp() {
    if sin_modelos::omitir_si_falta(
        "vectores_de_los_300_textos_contra_guardados_y_llama_cpp",
        &[GGUF, REF_VECTORES, REF_LLAMA],
    ) {
        return;
    }
    let e = embebedor();
    let casos = casos_cortos();
    let textos: Vec<&str> = casos.iter().map(|c| c.texto.as_str()).collect();
    let vectores = e.embeber_lote(&textos).unwrap();
    let guardado: Vec<f64> = vectores
        .iter()
        .zip(&casos)
        .map(|(v, c)| coseno(v, &c.guardado))
        .collect();
    let llama: Vec<f64> = vectores
        .iter()
        .zip(&casos)
        .map(|(v, c)| coseno(v, &c.vector_llama))
        .collect();
    eprintln!(
        "vs guardado: min {:.6} media {:.6} | vs llama.cpp: min {:.6} media {:.6}",
        percentil(&guardado, 0.0),
        media(&guardado),
        percentil(&llama, 0.0),
        media(&llama)
    );
    // Umbrales (media vs guardados, mínimo vs guardados, media vs llama.cpp). Con núcleos
    // vectoriales: las cifras del prototipo. Sin ellos (procesador sin AVX2, ARM o
    // compilación con `--cfg engram_sin_simd`) el orden de las sumas cambia y con él la
    // realización del ruido numérico: medido 0,999652 / 0,998623 / 0,999705.
    let umbral = if e.nivel() == "escalar" {
        (0.99960, 0.9985, 0.99965)
    } else {
        (0.999654, 0.99905, 0.99971)
    };
    // Cifras del prototipo con el que se verificó la paridad: media 0,999655 y mínimo
    // 0,999100 contra los guardados; media 0,999721 contra llama.cpp.
    assert!(
        media(&guardado) >= umbral.0,
        "media vs guardados {}",
        media(&guardado)
    );
    assert!(
        percentil(&guardado, 0.0) >= umbral.1,
        "mínimo vs guardados {}",
        percentil(&guardado, 0.0)
    );
    assert!(
        media(&llama) >= umbral.2,
        "media vs llama.cpp {}",
        media(&llama)
    );
    for v in &vectores {
        assert_eq!(v.len(), DIMENSION);
        let norma: f64 = v.iter().map(|x| (*x as f64).powi(2)).sum::<f64>().sqrt();
        assert!((norma - 1.0).abs() < 1e-5, "norma {norma}");
    }
}

#[test]
fn textos_largos_contra_node_incluido_el_que_no_cabe() {
    if sin_modelos::omitir_si_falta("textos_largos_contra_node_incluido_el_que_no_cabe", &[GGUF]) {
        return;
    }
    let e = embebedor();
    let casos = casos_largos();
    assert!(
        casos.len() >= 34,
        "la referencia de largos debería traer 34 casos"
    );
    let (mut cosenos, mut rechazados) = (Vec::new(), 0);
    for c in &casos {
        assert_eq!(
            e.tokenizar(&c.texto),
            c.ids,
            "ids distintos de Node en {}",
            c.etiqueta
        );
        let r = e.embeber(&c.texto);
        match (&c.vector, &c.error) {
            (Some(esperado), None) => {
                let v = r.unwrap_or_else(|err| panic!("{}: {err}", c.etiqueta));
                let cos = coseno(&v, esperado);
                eprintln!(
                    "{:<32} {:>5} tokens  coseno {:.6}",
                    c.etiqueta,
                    c.ids.len(),
                    cos
                );
                cosenos.push(cos);
            }
            (None, Some(mensaje)) => {
                // Node rechaza con «Input is longer than the usable context size»: aquí, el
                // mismo criterio (`tokens >= contexto`) con error tipado y sin truncar.
                assert!(
                    mensaje.contains("longer than the usable context"),
                    "{mensaje}"
                );
                assert_eq!(
                    r,
                    Err(ErrorEmbeddings::TextoExcedeContexto {
                        tokens: c.ids.len(),
                        contexto: 4096
                    }),
                    "{}",
                    c.etiqueta
                );
                rechazados += 1;
            }
            _ => panic!("referencia incoherente en {}", c.etiqueta),
        }
    }
    assert_eq!(rechazados, 3, "4096, 4500 y 6000 tokens no caben");
    let minimo = percentil(&cosenos, 0.0);
    eprintln!(
        "textos largos: mínimo {minimo:.6} media {:.6}",
        media(&cosenos)
    );
    assert!(minimo >= 0.9990, "peor coseno contra Node {minimo}");
}

#[test]
fn camino_escalar_frente_al_vectorial() {
    if sin_modelos::omitir_si_falta(
        "camino_escalar_frente_al_vectorial",
        &[GGUF, REF_VECTORES, REF_LLAMA],
    ) {
        return;
    }
    let casos = casos_cortos();
    let largo = casos_largos()
        .into_iter()
        .find(|c| c.ids.len() > 250 && c.ids.len() < 400 && c.vector.is_some())
        .unwrap();
    let mut textos: Vec<&str> = casos.iter().step_by(40).map(|c| c.texto.as_str()).collect();
    let n_cortos = textos.len();
    textos.push(&largo.texto);
    let con_tope = |tope| {
        con_opciones(Opciones {
            tope,
            ..Opciones::default()
        })
        .embeber_lote(&textos)
        .unwrap()
    };
    let (mejor, avx2, escalar) = (
        con_tope(Tope::Ninguno),
        con_tope(Tope::Avx2),
        con_tope(Tope::Escalar),
    );
    // AVX2 y AVX-VNNI hacen la misma suma entera y se acumulan en el mismo orden: idénticos
    // al bit (si el procesador no tiene VNNI, `mejor` ya es AVX2 y la igualdad es trivial).
    assert_eq!(mejor, avx2, "AVX2 y AVX-VNNI deben coincidir exactamente");
    // El camino escalar suma en otro orden y sin FMA. Eso NO es un error: el vector final es
    // sensible al último bit de cada producto (la cuantización Q8_0 de las activaciones
    // convierte diferencias de 1 ulp en saltos de redondeo que 28 capas amplifican), de modo
    // que cualquier variante numérica distinta cae a ~3e-4 de las demás, igual que llama.cpp
    // frente a Node. Lo que se exige es que el camino escalar esté tan cerca de las
    // referencias externas como el vectorial, no que sea idéntico a él.
    let peor = mejor
        .iter()
        .zip(&escalar)
        .map(|(a, b)| coseno(a, b))
        .fold(f64::MAX, f64::min);
    eprintln!("escalar frente a vectorial: peor coseno {peor:.6}");
    assert!(peor >= 0.9995, "escalar vs vectorial {peor}");
    for (i, v) in escalar.iter().enumerate().take(n_cortos) {
        let c = &casos[i * 40];
        assert!(
            coseno(v, &c.vector_llama) >= 0.9993,
            "escalar vs llama.cpp, texto {}",
            i * 40
        );
        assert!(
            coseno(v, &c.guardado) >= 0.9990,
            "escalar vs guardado, texto {}",
            i * 40
        );
    }
    let node = largo.vector.as_ref().unwrap();
    assert!(
        coseno(&escalar[n_cortos], node) >= 0.9993,
        "escalar vs Node en texto largo"
    );
}

#[test]
fn el_resultado_no_depende_del_numero_de_hilos() {
    if sin_modelos::omitir_si_falta(
        "el_resultado_no_depende_del_numero_de_hilos",
        &[GGUF, REF_VECTORES, REF_LLAMA],
    ) {
        return;
    }
    let casos = casos_cortos();
    let textos: Vec<&str> = casos.iter().take(6).map(|c| c.texto.as_str()).collect();
    let uno = con_opciones(Opciones {
        hilos: 1,
        ..Opciones::default()
    })
    .embeber_lote(&textos)
    .unwrap();
    for hilos in [3usize, 6, 20] {
        let varios = con_opciones(Opciones {
            hilos,
            ..Opciones::default()
        })
        .embeber_lote(&textos)
        .unwrap();
        assert_eq!(uno, varios, "con {hilos} hilos");
    }
}

#[test]
fn uso_concurrente_desde_varios_hilos() {
    if sin_modelos::omitir_si_falta(
        "uso_concurrente_desde_varios_hilos",
        &[GGUF, REF_VECTORES, REF_LLAMA],
    ) {
        return;
    }
    let e = Arc::new(con_opciones(Opciones {
        hilos: 4,
        ..Opciones::default()
    }));
    let casos = casos_cortos();
    let textos: Vec<String> = casos.iter().take(8).map(|c| c.texto.clone()).collect();
    let esperado: Vec<Vec<f32>> = textos.iter().map(|t| e.embeber(t).unwrap()).collect();
    let manejadores: Vec<_> = (0..4)
        .map(|k| {
            let (e, textos) = (Arc::clone(&e), textos.clone());
            std::thread::spawn(move || {
                // Cada hilo recorre los textos en un orden distinto.
                (0..textos.len())
                    .map(|i| {
                        let j = (i + 2 * k) % textos.len();
                        (j, e.embeber(&textos[j]).unwrap())
                    })
                    .collect::<Vec<_>>()
            })
        })
        .collect();
    for m in manejadores {
        for (j, v) in m.join().unwrap() {
            assert_eq!(v, esperado[j]);
        }
    }
}

#[test]
fn consulta_con_instruccion_y_errores_de_entrada() {
    if sin_modelos::omitir_si_falta("consulta_con_instruccion_y_errores_de_entrada", &[GGUF]) {
        return;
    }
    let e = embebedor();
    assert_eq!(
        preparar_consulta("tarea", "hola"),
        "Instruct: tarea\nQuery:hola"
    );
    let (q, doc) = (
        e.embeber_consulta("hola mundo", None).unwrap(),
        e.embeber("hola mundo").unwrap(),
    );
    assert_eq!(
        q,
        e.embeber(&preparar_consulta(TAREA_CONSULTA, "hola mundo"))
            .unwrap()
    );
    assert!(
        coseno(&q, &doc) < 0.999,
        "la instrucción debe cambiar el vector"
    );
    assert_eq!(e.embeber(""), Err(ErrorEmbeddings::TextoVacio));
    assert_eq!(
        e.embeber_consulta("", None),
        Err(ErrorEmbeddings::TextoVacio)
    );
    assert_eq!(
        e.embeber_lote(&["ok", ""]),
        Err(ErrorEmbeddings::TextoVacio)
    );
    // Un texto de solo blancos NO es vacío (Node lo acepta).
    assert!(e.embeber("   ").is_ok());
    // El límite es estricto (`>=`, como Node): con contexto = n tokens el texto NO cabe y con
    // n + 1 sí.
    let texto = "uno dos tres cuatro cinco seis";
    let n = e.contar_tokens(texto);
    let justo = con_opciones(Opciones {
        contexto: n + 1,
        hilos: 2,
        ..Opciones::default()
    });
    assert!(justo.embeber(texto).is_ok());
    let corto = con_opciones(Opciones {
        contexto: n,
        hilos: 2,
        ..Opciones::default()
    });
    assert_eq!(
        corto.embeber(texto),
        Err(ErrorEmbeddings::TextoExcedeContexto {
            tokens: n,
            contexto: n
        })
    );
}

#[test]
fn errores_de_carga_tipados() {
    if sin_modelos::omitir_si_falta("errores_de_carga_tipados", &[GGUF]) {
        return;
    }
    let ruta = ruta_gguf();
    for opciones in [
        Opciones {
            hilos: 0,
            ..Opciones::default()
        },
        Opciones {
            contexto: 1,
            ..Opciones::default()
        },
        Opciones {
            contexto: 1_000_000,
            ..Opciones::default()
        },
    ] {
        assert!(matches!(
            Embebedor::cargar(&ruta, opciones),
            Err(ErrorEmbeddings::Modelo(ErrorModelo::OpcionInvalida { .. }))
        ));
    }
    let ausente = ruta.with_file_name("no-existe.gguf");
    assert!(matches!(
        Embebedor::cargar(&ausente, Opciones::default()),
        Err(ErrorEmbeddings::Modelo(ErrorModelo::Inferencia(
            ErrorInferencia::ModeloAusente { .. }
        )))
    ));
    // Un fichero que no es GGUF (este mismo código fuente) da error de formato, no un pánico.
    let basura = std::path::PathBuf::from(file!());
    let basura = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(basura);
    let r = Embebedor::cargar(&basura, Opciones::default());
    assert!(
        matches!(
            r,
            Err(ErrorEmbeddings::Modelo(ErrorModelo::Inferencia(
                ErrorInferencia::Formato { .. }
            )))
        ),
        "{:?}",
        r.err()
    );
}
