//! Pruebas 9 y 10 de §10.2 de la especificación de la GPU: caídas forzadas al procesador con el
//! motivo y la cuenta en el estado, y ciclos de cargar, puntuar y liberar sin que crezca la
//! memoria de vídeo.
//!
//! Necesitan `ENGRAM_PRUEBAS_GPU=1` (sin ella se omiten con aviso) y el modelo real
//! (`ENGRAM_PRUEBAS_GGUF_RERANKER`; con la GPU pedida y sin él FALLAN diciendo qué falta). Toman
//! el turno de las pruebas con GPU, también porque la avería forzada es estado del proceso.
//! Conviene correrlas en `--release`.

use super::*;
use crate::error::ErrorCuda;
use crate::inferencia::dispositivo::{Fuente, Pedido, Plataforma};
use crate::inferencia::gpu::pruebas::gpu;
use crate::inferencia::gpu::ptx::ModuloPtx;
use crate::inferencia::gpu::{averiada, fallos_al_liberar, rearmar, Contexto};
use std::path::PathBuf;

const MB: usize = 1 << 20;
/// Lo que la memoria libre puede moverse por otros programas durante la medida.
const HOLGURA: usize = 64 * MB;

fn ruta() -> PathBuf {
    PathBuf::from(std::env::var("ENGRAM_PRUEBAS_GGUF_RERANKER").unwrap_or_else(|_| {
        panic!("ENGRAM_PRUEBAS_GPU=1 pide también ENGRAM_PRUEBAS_GGUF_RERANKER (ruta de bge-reranker-v2-m3-Q8_0.gguf)")
    }))
}

fn pedido(pedido: Pedido) -> Opciones {
    Opciones {
        dispositivo: Preferencia {
            pedido,
            fuente: Fuente::EngramGpu,
            avisos: Vec::new(),
        },
        ..Opciones::default()
    }
}

/// Documento de unos `veces * 12` tokens.
fn largo(veces: usize) -> String {
    "La memoria asociativa recupera recuerdos por su parecido con la situación. ".repeat(veces)
}

fn bits(v: &[f32]) -> Vec<u32> {
    v.iter().map(|x| x.to_bits()).collect()
}

/// Con la subida a la GPU de `subir` (y la GPU pedida).
fn con_subida(subir: impl FnOnce(&Bert, i32, Variante) -> Result<RedGpu, ErrorGpu>) -> Reranker {
    Reranker::cargar_con(&ruta(), pedido(Pedido::Nvidia), subir).unwrap()
}

/// Prueba 9: cada fallo deja el reranker en el procesador (o repite el lote allí), con el motivo
/// y la cuenta en el estado, sin pánicos y con los mismos bits que el procesador.
#[test]
fn gpu_las_caidas_forzadas_van_al_procesador_y_el_estado_las_cuenta() {
    let Some(g) = gpu("caídas forzadas") else {
        return;
    };
    assert_eq!(averiada(), None);
    let cpu = Reranker::cargar(&ruta(), pedido(Pedido::Procesador)).unwrap();
    let e = cpu.estado();
    assert_eq!((e.activo.as_str(), e.fallo.as_deref()), ("cpu", None));
    let consulta = "¿Cómo se libera la memoria del modelo?";
    let docs = [
        "El demonio suelta el modelo al quedarse sin clientes.",
        "Receta de tortilla.",
    ];

    // (a) Módulo con PTX inválido: el controlador lo rechaza al cargar.
    let malo = ModuloPtx {
        texto: ".version 7.0\n.target sm_80\n.address_size 64\n.visible .entry k()\n{\n\testo no es ptx;\n}\n".to_string(),
        firmas: Vec::new(),
    };
    let tope = TopeFilas {
        minimo: CONTEXTO_POR_DEFECTO,
        techo: FILAS_MAXIMAS,
    };
    let r = con_subida(|b, i, v| RedGpu::subir_modulo(b, i, (v, &malo), tope));
    let e = r.estado();
    println!("PTX inválido: {e:?}");
    assert_eq!(e.activo, "cpu");
    assert!(e.fallo.as_deref().unwrap().contains("rechazó el PTX"));
    assert_eq!(r.nivel(), cpu.nivel());
    assert_eq!(
        bits(&r.puntuar(consulta, &docs).unwrap()),
        bits(&cpu.puntuar(consulta, &docs).unwrap())
    );

    // (b) Sin memoria de vídeo para la pasada mínima.
    let imposible = TopeFilas {
        minimo: 1 << 40,
        techo: 1 << 41,
    };
    let r = con_subida(|b, i, v| RedGpu::subir(b, i, v, imposible));
    let e = r.estado();
    println!("sin memoria: {:?}", e.fallo);
    assert_eq!(e.activo, "cpu");
    assert!(e
        .fallo
        .as_deref()
        .unwrap()
        .contains("memoria de vídeo insuficiente"));

    // (c) Un lanzamiento con forma mala en la puntuación, atrapado por la validación: con un
    //     tope de 128 filas, una pareja de unos 300 tokens no cabe en la pasada.
    let corto = TopeFilas {
        minimo: 128,
        techo: 128,
    };
    let r = con_subida(|b, i, v| RedGpu::subir(b, i, v, corto));
    assert_eq!(r.estado().activo, "gpu");
    assert_eq!(r.nivel(), format!("gpu-{}", g.variante.nombre()));
    let doc_largo = largo(25);
    let con_largo = [docs[0], doc_largo.as_str()];
    assert_eq!(
        bits(&r.puntuar(consulta, &con_largo).unwrap()),
        bits(&cpu.puntuar(consulta, &con_largo).unwrap()),
        "el lote caído se repite en el procesador"
    );
    let e = r.estado();
    println!("forma mala: {e:?}");
    assert_eq!((e.activo.as_str(), e.caidas), ("gpu", 1));
    assert!(e
        .ultima_caida
        .as_deref()
        .unwrap()
        .contains("uso incorrecto"));
    assert_eq!(averiada(), None, "un error de uso no avería la GPU");
    // La GPU sigue en uso para lo que cabe.
    let en_gpu = r.puntuar(consulta, &docs).unwrap();
    assert_eq!(r.estado().caidas, 1);
    for (a, b) in en_gpu.iter().zip(cpu.puntuar(consulta, &docs).unwrap()) {
        assert!((a - b).abs() < 5e-2, "{a} frente a {b}");
    }
    // Con presupuesto, la repetición en el procesador sigue la política G-1 (un prefijo).
    // Documentos de unos 145 tokens: no caben en el tope de 128 y en el procesador caben varios.
    let doc_medio = largo(10);
    let seis: Vec<&str> = (0..6).map(|_| doc_medio.as_str()).collect();
    let calibracion = CalibracionProcesador::default();
    let tramo = r
        .puntuar_con_presupuesto(
            consulta,
            &seis,
            PresupuestoProcesador::Ms(600),
            &calibracion,
        )
        .unwrap();
    println!("G-1 tras la caída: {} de 6 documentos", tramo.len());
    assert!((2..=5).contains(&tramo.len()));
    assert_eq!(r.estado().caidas, 2);

    // (d) Un error pegajoso (inyectado: uno real dejaría CUDA inservible para el resto de la
    //     batería): la GPU queda averiada en el proceso, este reranker pasa al procesador y la
    //     siguiente carga ni la intenta.
    r.dispositivo.caida(&ErrorGpu::Cuda(ErrorCuda {
        llamada: "cuLaunchKernel",
        codigo: 700,
        nombre: "CUDA_ERROR_ILLEGAL_ADDRESS".to_string(),
        descripcion: String::new(),
        pegajoso: true,
    }));
    assert!(averiada().unwrap().contains("ILLEGAL_ADDRESS"));
    let e = r.estado();
    println!("averiada: {e:?}");
    assert_eq!((e.activo.as_str(), e.caidas), ("cpu", 3));
    assert!(e.fallo.as_deref().unwrap().contains("desactivada"));
    assert_eq!(r.nivel(), cpu.nivel());
    assert_eq!(
        bits(&r.puntuar(consulta, &docs).unwrap()),
        bits(&cpu.puntuar(consulta, &docs).unwrap())
    );
    let otra = Reranker::cargar(&ruta(), pedido(Pedido::Nvidia)).unwrap();
    assert!(otra.red.gpu().is_none() && otra.estado().fallo.unwrap().contains("desactivada"));
    assert!(!crate::inferencia::dispositivo::pide_sondeo(
        &otra.opciones().dispositivo,
        Plataforma::actual(),
        averiada().as_deref()
    ));
    rearmar();
}

/// Prueba 10: 100 ciclos de cargar en la GPU, puntuar y liberar (por el proveedor, como el
/// demonio) sin que crezca la memoria de vídeo ocupada ni fallen las liberaciones.
#[test]
fn gpu_cien_ciclos_de_cargar_puntuar_y_liberar_sin_que_crezca_la_memoria() {
    let Some(g) = gpu("ciclos del reranker") else {
        return;
    };
    const CICLOS: usize = 100;
    // Un contexto propio para medir: mantiene el primario retenido, así que lo que se ve es lo
    // que reserva y suelta cada carga (pesos, búferes y módulo).
    let ctx = Contexto::abrir(g.indice).unwrap();
    let fallos = fallos_al_liberar();
    let proveedor = ProveedorReranker::nuevo(ruta(), pedido(Pedido::Nvidia));
    let (libre_inicio, _) = ctx.memoria().unwrap();
    let mut libres = Vec::with_capacity(CICLOS);
    let mut ocupada_max = 0;
    for ciclo in 0..CICLOS {
        let r = proveedor.obtener().unwrap();
        assert_eq!(r.estado().activo, "gpu", "ciclo {ciclo}");
        let p = r
            .puntuar(
                "memoria del modelo",
                &["se libera al soltarlo", "otra cosa"],
            )
            .unwrap();
        assert_eq!(p.len(), 2);
        let (libre_cargado, _) = ctx.memoria().unwrap();
        ocupada_max = ocupada_max.max(libre_inicio.saturating_sub(libre_cargado));
        drop(r);
        proveedor.liberar();
        let (libre, _) = ctx.memoria().unwrap();
        libres.push(libre);
    }
    println!(
        "memoria ocupada con el modelo en la GPU: {} MB; libre tras liberar, primero y último ciclo: {} y {} MB",
        ocupada_max / MB,
        libres[0] / MB,
        libres[CICLOS - 1] / MB
    );
    // La carga se ve (si no, la prueba no probaría nada) y se devuelve entera en cada ciclo.
    assert!(ocupada_max > 300 * MB);
    assert!(libres[CICLOS - 1] + HOLGURA >= libre_inicio);
    assert!(libres[CICLOS - 1] + HOLGURA >= libres[0]);
    assert_eq!(fallos_al_liberar(), fallos);
    assert_eq!(averiada(), None);
}
