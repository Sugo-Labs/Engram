//! Huellas FIJAS: las mismas constantes en Windows, Linux y macOS (decisión D-43).
//!
//! Por qué existen: el motor promete que el mismo modelo da exactamente los mismos bits en
//! cualquier sistema y con cualquier número de hilos o juego de instrucciones. Una prueba que solo
//! compara «escalar frente a vectorial» dentro de una máquina no ve una deriva entre sistemas (el
//! caso que motivó la decisión: `libm` distinta en cada sistema), ni un cambio futuro del
//! compilador o de una función matemática. Estas constantes SON la especificación: la
//! integración continua, que corre en los tres sistemas, falla si cualquiera se aparta.
//!
//! - `funciones_matematicas_huellas_fijas`: sin modelos, siempre corre. Huella FNV-1a de las
//!   salidas de `exp`, `tanh`, `sin`, `cos`, `potencia` y `exp_f64` sobre un conjunto fijo de
//!   entradas.
//! - `embebedor_huellas_fijas` y `reranker_huellas_fijas`: un lote sintético pequeño por los
//!   tres topes de instrucciones (el que detecte la máquina, AVX2 y escalar) y varios números de
//!   hilos. Necesitan los modelos (`ENGRAM_PRUEBAS_GGUF` y `ENGRAM_PRUEBAS_GGUF_RERANKER`); si
//!   faltan se OMITEN con un aviso, como en la integración continua, donde no se descargan.
//!
//! Si un cambio de resultados es INTENCIONADO (nueva función matemática, otro orden de sumas), se
//! ejecuta con `-- --nocapture`: cada fallo imprime las huellas nuevas para pegarlas aquí, y el
//! cambio se anota en `MIGRACION.md`.

mod embeddings_comun;

use embeddings_comun::huella;
use engram_motor::embeddings::{Embebedor, Opciones as OpcionesEmb};
use engram_motor::inferencia::matematicas::{
    cos_f32, exp_f32, exp_f64, potencia_f32, seno_coseno_f32, sin_f32, tanh_f32,
};
use engram_motor::inferencia::nucleos::Tope;
use engram_motor::reranker::{Opciones as OpcionesRer, Reranker};
use std::path::PathBuf;

/// Huella de las salidas de las funciones matemáticas (ver `huella_de_las_funciones`).
const HUELLA_EXP: u64 = 0x3ca05fb1793a5365;
const HUELLA_TANH: u64 = 0xf04e194591499db6;
const HUELLA_SIN: u64 = 0xbdd0ce004adeb720;
const HUELLA_COS: u64 = 0xdba93c647ad31211;
const HUELLA_POTENCIA: u64 = 0x227dd46da1cd4f51;
const HUELLA_EXP_F64: u64 = 0x4872b71b55937e22;

/// Huella de los vectores del embebedor para `TEXTOS_EMBEDDINGS` por los caminos VECTORIALES
/// (AVX2 y AVX-VNNI dan los mismos bits entre sí).
const HUELLAS_EMBEDDINGS: [u64; 3] = [0xad1b843a98e90004, 0x485017a613aea59d, 0x92ddacc0cf22072f];

/// Lo mismo por el camino ESCALAR (el de ARM y el de `Tope::Escalar`). Difiere del vectorial a
/// propósito: el vectorial cuantiza las activaciones a Q8_0 como ggml y el escalar no; lo que
/// debe cumplirse es que cada familia sea la misma en TODOS los sistemas.
const HUELLAS_EMBEDDINGS_ESCALAR: [u64; 3] =
    [0x38aa7cb0eb3e4c03, 0xd184adf66e01cb55, 0x99d7675810621ddb];

/// Huella de las puntuaciones del reranker para `CONSULTA_RERANKER` y `DOCUMENTOS_RERANKER`.
const HUELLA_RERANKER: u64 = 0x724e129f804ee27b;

/// Lo mismo por el camino escalar (ver `HUELLAS_EMBEDDINGS_ESCALAR`).
const HUELLA_RERANKER_ESCALAR: u64 = 0x09f23f91ff14ed26;

/// Textos sintéticos (nada del corpus de nadie): acentos, eñe, símbolo fuera del plano básico.
const TEXTOS_EMBEDDINGS: [&str; 3] = [
    "error de caché en la tubería",
    "La lección del árbol: cada versión nueva del demonio recarga el modelo 🙂 sin perder el índice.",
    "ñandú",
];

const CONSULTA_RERANKER: &str = "por qué falla la caché";
const DOCUMENTOS_RERANKER: [&str; 3] = [
    "La caché se invalida al cambiar la versión del modelo.",
    "El corazón del hilo principal espera la señal del demonio.",
    "Receta: batir los huevos con azúcar.",
];

/// Entradas `f32` fijas: una de cada 65 537 patrones de bits (primo, no se alinea con la
/// estructura del formato), de modo que cubre todos los exponentes, los subnormales, los dos
/// signos, los infinitos y los `NaN`.
fn entradas() -> impl Iterator<Item = f32> {
    (0..65_537u64).map(|i| f32::from_bits((i * 65_537) as u32))
}

fn huella_de(f: impl Fn(f32) -> f32) -> u64 {
    let salidas: Vec<f32> = entradas().map(f).collect();
    huella(&salidas)
}

/// Valor que se imprime si la huella no coincide, para poder pegarlo en las constantes.
fn comprobar(nombre: &str, obtenida: u64, esperada: u64) {
    assert_eq!(
        obtenida, esperada,
        "huella de {nombre}: obtenida {obtenida:#018x}, esperada {esperada:#018x}"
    );
}

#[test]
fn funciones_matematicas_huellas_fijas() {
    let exp = huella_de(exp_f32);
    let tanh = huella_de(tanh_f32);
    let sin = huella_de(sin_f32);
    let cos = huella_de(cos_f32);
    let potencia = huella_de(|x| potencia_f32(x.abs(), -0.015_625));
    // `exp` de `f64` sobre las mismas entradas ensanchadas, con las salidas partidas en
    // dos `f32` (parte alta y baja de los bits) para reutilizar la misma huella.
    let salidas: Vec<f32> = entradas()
        .map(|x| exp_f64(f64::from(x)).to_bits())
        .flat_map(|b| [f32::from_bits((b >> 32) as u32), f32::from_bits(b as u32)])
        .collect();
    let exp64 = huella(&salidas);
    // La pareja del RoPE debe coincidir con las funciones sueltas.
    for x in entradas() {
        let (s, c) = seno_coseno_f32(x);
        assert_eq!(s.to_bits(), sin_f32(x).to_bits(), "sin {x:e}");
        assert_eq!(c.to_bits(), cos_f32(x).to_bits(), "cos {x:e}");
    }
    println!(
        "const HUELLA_EXP: u64 = {exp:#018x};\nconst HUELLA_TANH: u64 = {tanh:#018x};\n\
         const HUELLA_SIN: u64 = {sin:#018x};\nconst HUELLA_COS: u64 = {cos:#018x};\n\
         const HUELLA_POTENCIA: u64 = {potencia:#018x};\nconst HUELLA_EXP_F64: u64 = {exp64:#018x};"
    );
    comprobar("exp_f32", exp, HUELLA_EXP);
    comprobar("tanh_f32", tanh, HUELLA_TANH);
    comprobar("sin_f32", sin, HUELLA_SIN);
    comprobar("cos_f32", cos, HUELLA_COS);
    comprobar("potencia_f32", potencia, HUELLA_POTENCIA);
    comprobar("exp_f64", exp64, HUELLA_EXP_F64);
}

/// Ruta de un modelo de pruebas, o `None` (con aviso) si la variable no está puesta.
fn modelo(variable: &str) -> Option<PathBuf> {
    match std::env::var(variable) {
        Ok(ruta) => {
            let ruta = PathBuf::from(ruta);
            assert!(
                ruta.is_file(),
                "{variable} no apunta a un fichero: {}",
                ruta.display()
            );
            Some(ruta)
        }
        Err(_) => {
            eprintln!(
                "AVISO: prueba de huellas fijas OMITIDA: falta la variable {variable} \
                 (ruta del GGUF de pruebas)"
            );
            None
        }
    }
}

/// Topes y números de hilos que deben dar los mismos bits. El escalar es lento, por eso el
/// lote es pequeño; los hilos distintos prueban el reparto dinámico.
const CONFIGURACIONES: [(Tope, usize); 5] = [
    (Tope::Ninguno, 1),
    (Tope::Ninguno, 7),
    (Tope::Avx2, 3),
    (Tope::Escalar, 1),
    (Tope::Escalar, 5),
];

#[test]
fn embebedor_huellas_fijas() {
    let Some(ruta) = modelo("ENGRAM_PRUEBAS_GGUF") else {
        return;
    };
    for (tope, hilos) in CONFIGURACIONES {
        let e = Embebedor::cargar(
            &ruta,
            OpcionesEmb {
                hilos,
                tope,
                ..OpcionesEmb::default()
            },
        )
        .unwrap();
        // La familia la decide el nivel REAL que eligió la máquina (en ARM `Ninguno` es escalar).
        let esperadas = if e.nivel() == "escalar" {
            HUELLAS_EMBEDDINGS_ESCALAR
        } else {
            HUELLAS_EMBEDDINGS
        };
        let obtenidas: Vec<u64> = TEXTOS_EMBEDDINGS
            .iter()
            .map(|t| huella(&e.embeber(t).unwrap()))
            .collect();
        println!(
            "embeddings tope={tope:?} hilos={hilos} nivel={}: {obtenidas:#018x?}",
            e.nivel()
        );
        assert_eq!(
            obtenidas, esperadas,
            "embeddings tope={tope:?} hilos={hilos}: huellas {obtenidas:#018x?}"
        );
    }
}

#[test]
fn reranker_huellas_fijas() {
    let Some(ruta) = modelo("ENGRAM_PRUEBAS_GGUF_RERANKER") else {
        return;
    };
    for (tope, hilos) in CONFIGURACIONES {
        let r = Reranker::cargar(
            &ruta,
            OpcionesRer {
                hilos,
                tope,
                ..OpcionesRer::default()
            },
        )
        .unwrap();
        let puntos = r.puntuar(CONSULTA_RERANKER, &DOCUMENTOS_RERANKER).unwrap();
        let obtenida = huella(&puntos);
        let esperada = if r.nivel() == "escalar" {
            HUELLA_RERANKER_ESCALAR
        } else {
            HUELLA_RERANKER
        };
        println!(
            "reranker tope={tope:?} hilos={hilos} nivel={}: {obtenida:#018x} {puntos:?}",
            r.nivel()
        );
        comprobar(
            &format!("reranker tope={tope:?} hilos={hilos}"),
            obtenida,
            esperada,
        );
    }
}
