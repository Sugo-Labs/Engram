//! Banco de la vía GPU del reranker con el modelo real (paso 17 de la especificación de la GPU,
//! condiciones de su §11): por escenario del estudio (documentos x tokens por pareja), el tiempo
//! en la GPU con cada variante, en el procesador con y sin la política G-1 y de punta a punta
//! (con la tokenización); el reparto del tiempo de la GPU por tramo; la memoria de vídeo; el
//! procesador gastado durante la espera; y el orden frente a Node con la referencia sintética.
//!
//! Uso (en `--release`; el modelo, de `ENGRAM_PRUEBAS_GGUF_RERANKER`):
//! - `cargo run --release --example medida_gpu -- [repeticiones]`: todo lo anterior. Cada tiempo
//!   es la mediana de `repeticiones` (15 por defecto) tras una de calentamiento, con su rango; el
//!   procesador sin G-1, de 3. Para repetir con la máquina tranquila, se ejecuta otra vez.
//! - `cargo run --release --example medida_gpu -- carga`: solo la primera carga por partes
//!   (contexto, emisión del PTX, traducción del controlador y subida). En frío y en caliente:
//!   con `CUDA_CACHE_PATH` apuntando a una carpeta vacía, la primera ejecución traduce el PTX y
//!   la segunda lo encuentra en esa caché (sin tocar la caché del usuario).
//! - `cargo run --release --example medida_gpu -- huella`: huellas de bits de las puntuaciones de
//!   la referencia sintética en el procesador y en la GPU con cada variante, para comparar dos
//!   sistemas (Windows y Linux) o dos versiones: mismos bits si y solo si misma huella.
//!
//! Los documentos se arman con las palabras de los textos sintéticos versionados
//! (`tests/datos/reranker_sintetico.json`), palabra a palabra hasta llegar a los tokens del
//! escenario: sin datos personales. La GPU se mide a nivel de red ([`Bert`] con su [`RedGpu`])
//! para poder forzar la variante `dp4a` y leer el reparto; el procesador y la punta a punta, con
//! el [`Reranker`] de producción.

#[path = "comun/mod.rs"]
mod comun;
#[path = "../tests/embeddings_comun/mod.rs"]
mod embeddings_comun;
#[path = "../tests/reranker_comun/mod.rs"]
mod reranker_comun;

use comun::{huella, memoria_mb, tiempo_cpu_s};
use engram_motor::inferencia::dispositivo::{
    elegir, Eleccion, Fuente, Pedido, Plataforma, Preferencia, PresupuestoProcesador, Variante,
};
use engram_motor::inferencia::gguf::Gguf;
use engram_motor::inferencia::gpu::{ptx, sondear, Contexto, Modulo};
use engram_motor::inferencia::hilos::{con_cuadrilla, hilos_por_defecto, Cuadrilla};
use engram_motor::inferencia::nucleos::{Nucleos, Tope};
use engram_motor::reranker::red::{Bert, Via};
use engram_motor::reranker::red_gpu::{RedGpu, TopeFilas, FILAS_MAXIMAS};
use engram_motor::reranker::reparto_gpu::{Reparto, Tramo};
use engram_motor::reranker::{CalibracionProcesador, Opciones, Reranker, CONTEXTO_POR_DEFECTO};
use reranker_comun::{orden_desc, referencia_sintetica, ruta_gguf_reranker};
use std::time::Instant;

/// Escenarios del estudio: (documentos, tokens por pareja).
const ESCENARIOS: [(usize, usize); 4] = [(30, 200), (10, 200), (30, 100), (1, 150)];

fn ms(segundos: f64) -> f64 {
    segundos * 1e3
}

/// Mediana y rango de una serie de tiempos en ms.
struct Serie {
    mediana: f64,
    min: f64,
    max: f64,
}

impl Serie {
    fn de(mut v: Vec<f64>) -> Serie {
        v.sort_by(f64::total_cmp);
        Serie {
            mediana: v.get(v.len() / 2).copied().unwrap_or(f64::NAN),
            min: v.first().copied().unwrap_or(f64::NAN),
            max: v.last().copied().unwrap_or(f64::NAN),
        }
    }

    fn texto(&self) -> String {
        format!("{:.1} ({:.1}-{:.1})", self.mediana, self.min, self.max)
    }
}

/// Una de calentamiento y `n` medidas de `f`, en ms. Un fallo corta la medida: un tiempo de algo
/// que falló no mide nada.
fn medir<T, E: std::fmt::Display>(
    n: usize,
    mut f: impl FnMut() -> Result<T, E>,
) -> Result<Serie, String> {
    f().map_err(|e| e.to_string())?;
    let mut tiempos = Vec::with_capacity(n);
    for _ in 0..n {
        let t = Instant::now();
        f().map_err(|e| e.to_string())?;
        tiempos.push(ms(t.elapsed().as_secs_f64()));
    }
    Ok(Serie::de(tiempos))
}

/// Memoria de vídeo usada en toda la gráfica según `nvidia-smi`, en MiB.
fn smi_mb(indice: i32) -> Option<f64> {
    let salida = std::process::Command::new("nvidia-smi")
        .args([
            "--query-gpu=memory.used",
            "--format=csv,noheader,nounits",
            "-i",
            &indice.to_string(),
        ])
        .output()
        .ok()?;
    String::from_utf8_lossy(&salida.stdout).trim().parse().ok()
}

fn texto_mb(v: Option<f64>) -> String {
    v.map_or("n/d".to_string(), |v| format!("{v:.0}"))
}

/// Documentos de `docs` parejas con `tokens` tokens o algo más (una palabra de holgura) frente a
/// `consulta`, con las palabras de los textos sintéticos; cada uno arranca en otra palabra.
fn documentos(
    rr: &Reranker,
    consulta: &str,
    palabras: &[&str],
    docs: usize,
    tokens: usize,
) -> Result<Vec<String>, String> {
    let mut salida = Vec::with_capacity(docs);
    for i in 0..docs {
        let mut doc = String::new();
        let mut j = i * 37;
        loop {
            let largo = rr
                .tokenizar_pareja(consulta, &doc)
                .map_err(|e| e.to_string())?
                .len();
            if largo >= tokens {
                break;
            }
            if !doc.is_empty() {
                doc.push(' ');
            }
            doc.push_str(palabras.get(j % palabras.len()).copied().unwrap_or("x"));
            j += 1;
        }
        salida.push(doc);
    }
    Ok(salida)
}

/// Exponenciales de la atención en una pasada: una por clave y consulta en cada cabeza; en la
/// última capa solo la consulta CLS.
fn exponenciales(largos: &[usize], capas: usize, cabezas: usize) -> u64 {
    largos
        .iter()
        .map(|&n| (cabezas * ((capas - 1) * n * n + n)) as u64)
        .sum()
}

fn preferencia(pedido: Pedido) -> Preferencia {
    Preferencia {
        pedido,
        fuente: Fuente::EngramGpu,
        avisos: Vec::new(),
    }
}

fn opciones(pedido: Pedido) -> Opciones {
    Opciones {
        dispositivo: preferencia(pedido),
        ..Opciones::default()
    }
}

/// La gráfica que elegiría el reranker si se pide GPU (la elección es de `dispositivo`).
fn grafica() -> Result<(i32, Variante, String), String> {
    let sondeo = sondear();
    match elegir(
        &preferencia(Pedido::Nvidia),
        Plataforma::actual(),
        &sondeo,
        false,
    ) {
        Eleccion::Gpu { indice, variante } => {
            let nombre = sondeo
                .dispositivos
                .iter()
                .find(|d| d.indice == indice)
                .map_or_else(String::new, |d| d.nombre.clone());
            Ok((indice, variante, nombre))
        }
        Eleccion::Procesador { motivo } => Err(format!("sin GPU: {motivo}")),
    }
}

fn tope() -> TopeFilas {
    TopeFilas {
        minimo: CONTEXTO_POR_DEFECTO,
        techo: FILAS_MAXIMAS,
    }
}

fn bert(g: &Gguf) -> Result<Bert, String> {
    Bert::cargar(g, Nucleos::detectar(Tope::Ninguno)).map_err(|e| e.to_string())
}

/// Primera carga por partes (modo `carga`).
fn carga() -> Result<(), String> {
    let (indice, variante, nombre) = grafica()?;
    let t = Instant::now();
    let g = Gguf::abrir(&ruta_gguf_reranker()).map_err(|e| e.to_string())?;
    let b = bert(&g)?;
    let t_modelo = t.elapsed();
    let t = Instant::now();
    let contexto = Contexto::abrir(indice).map_err(|e| e.to_string())?;
    let t_contexto = t.elapsed();
    let t = Instant::now();
    let modulo_ptx = ptx::modulo(variante).map_err(|e| e.to_string())?;
    let t_emision = t.elapsed();
    let t = Instant::now();
    let modulo = Modulo::cargar(&contexto, &modulo_ptx).map_err(|e| e.to_string())?;
    let t_traduccion = t.elapsed();
    drop(modulo);
    let t = Instant::now();
    let red = RedGpu::subir(&b, indice, variante, tope()).map_err(|e| e.to_string())?;
    let t_subida = t.elapsed();
    println!(
        "carga en {nombre} ({}), caché de traducción {}:",
        variante.nombre(),
        std::env::var("CUDA_CACHE_PATH").unwrap_or_else(|_| "la del usuario".into())
    );
    println!(
        "  GGUF y pesos en el procesador {:.0} ms | contexto {:.0} ms | emisión del PTX {:.1} ms | traducción del controlador {:.0} ms | RedGpu::subir completo (otra emisión y traducción, ya en caché, más pesos y búferes) {:.0} ms",
        ms(t_modelo.as_secs_f64()),
        ms(t_contexto.as_secs_f64()),
        ms(t_emision.as_secs_f64()),
        ms(t_traduccion.as_secs_f64()),
        ms(t_subida.as_secs_f64())
    );
    drop(red);
    Ok(())
}

/// Reparto por recall (media de `n` pasadas medidas) en ms por tramo, el tiempo de pared por
/// recall con esas esperas y el procesador gastado (fracción de un núcleo). Con la medida activa
/// cada tramo espera con `cuCtxSynchronize` (bloqueante) y la bajada ya no espera a nadie: si el
/// procesador baja mucho frente al bucle normal, el gasto de este estaba en la espera de la bajada.
fn reparto_por_recall(
    b: &Bert,
    cuad: &Cuadrilla,
    entradas: &[&[u32]],
    n: usize,
) -> Result<(Reparto, f64, f64), String> {
    let red = b.gpu().ok_or("modelo sin GPU")?;
    red.medir_reparto(true);
    let cpu_0 = tiempo_cpu_s();
    let t = Instant::now();
    for _ in 0..n {
        b.puntuar_lote(cuad, entradas, 0, Via::Gpu)
            .map_err(|e| e.to_string())?;
    }
    let segundos = t.elapsed().as_secs_f64();
    let cpu = (tiempo_cpu_s() - cpu_0) / segundos;
    let reparto = red.reparto().ok_or("reparto apagado")?;
    red.medir_reparto(false);
    Ok((reparto, ms(segundos) / n as f64, cpu))
}

fn texto_reparto(r: &Reparto, n: usize) -> String {
    let por = |t: Tramo| ms(r.tiempo(t).as_secs_f64()) / n as f64;
    let partes: Vec<String> = Tramo::TODOS
        .iter()
        .map(|&t| format!("{} {:.2}", t.nombre(), por(t)))
        .collect();
    format!(
        "{} | suma {:.1} ms",
        partes.join(" | "),
        ms(r.total().as_secs_f64()) / n as f64
    )
}

/// Orden frente a Node con la referencia sintética (lotes de ranking).
fn frente_a_node(nombre: &str, rr: &Reranker) -> Result<(), String> {
    let r = referencia_sintetica();
    let (mut max, mut suma, mut docs, mut lotes, mut iguales, mut primeros) =
        (0f64, 0f64, 0usize, 0usize, 0usize, 0usize);
    for caso in r
        .puntuaciones
        .iter()
        .filter(|c| c.etiqueta.starts_with("lote-sint-") || c.etiqueta.starts_with("tipico-"))
    {
        let Some(node) = &caso.scores else { continue };
        let d: Vec<&str> = caso.docs.iter().map(String::as_str).collect();
        let rust: Vec<f64> = rr
            .puntuar(&caso.consulta, &d)
            .map_err(|e| e.to_string())?
            .iter()
            .map(|&x| f64::from(x))
            .collect();
        for (a, b) in rust.iter().zip(node) {
            max = max.max((a - b).abs());
            suma += (a - b).abs();
            docs += 1;
        }
        lotes += 1;
        iguales += usize::from(orden_desc(&rust) == orden_desc(node));
        primeros += usize::from(orden_desc(&rust).first() == orden_desc(node).first());
    }
    println!(
        "frente a Node ({nombre}): {lotes} lotes, {docs} documentos | error absoluto medio {:.2e}, máximo {max:.2e} | mismo orden {iguales}/{lotes} | mismo primero {primeros}/{lotes}",
        suma / docs.max(1) as f64
    );
    Ok(())
}

fn todo(repeticiones: usize) -> Result<(), String> {
    let (indice, variante, nombre) = grafica()?;
    println!(
        "GPU {nombre} (índice {indice}, variante propia {}); {} hilos; {repeticiones} repeticiones",
        variante.nombre(),
        hilos_por_defecto()
    );

    // Memoria de vídeo: antes de abrir nada, con el contexto y con la red de tensores subida.
    let smi_0 = smi_mb(indice);
    let g = Gguf::abrir(&ruta_gguf_reranker()).map_err(|e| e.to_string())?;
    let mut bert_t = bert(&g)?;
    let mut bert_d = bert(&g)?;
    let contexto = Contexto::abrir(indice).map_err(|e| e.to_string())?;
    let smi_1 = smi_mb(indice);
    let (libre_1, total) = contexto.memoria().map_err(|e| e.to_string())?;
    let red_t =
        RedGpu::subir(&bert_t, indice, Variante::Tensores, tope()).map_err(|e| e.to_string())?;
    let smi_2 = smi_mb(indice);
    let (libre_2, _) = contexto.memoria().map_err(|e| e.to_string())?;
    println!(
        "memoria de vídeo (MiB): gráfica {} total | nvidia-smi usada: antes {}, con el contexto {}, con la red {} | cuMemGetInfo: la red (pesos, tablas y búferes de {} filas) ocupa {:.0}",
        total >> 20,
        texto_mb(smi_0),
        texto_mb(smi_1),
        texto_mb(smi_2),
        red_t.filas_por_pasada(),
        (libre_1.saturating_sub(libre_2)) as f64 / 1048576.0
    );
    bert_t.usar_gpu(red_t);
    let red_d =
        RedGpu::subir(&bert_d, indice, Variante::Dp4a, tope()).map_err(|e| e.to_string())?;
    bert_d.usar_gpu(red_d);
    println!(
        "memoria del proceso tras subir las dos redes: {:.0} MB residentes",
        memoria_mb().0
    );

    let rr_cpu = Reranker::cargar(&ruta_gguf_reranker(), opciones(Pedido::Procesador))
        .map_err(|e| e.to_string())?;
    let rr_gpu = Reranker::cargar(&ruta_gguf_reranker(), opciones(Pedido::Nvidia))
        .map_err(|e| e.to_string())?;
    println!(
        "reranker de producción con GPU pedida: nivel {}",
        rr_gpu.nivel()
    );
    let calibracion = CalibracionProcesador::default();
    let coste = calibracion.coste(&rr_cpu).map_err(|e| e.to_string())?;
    println!(
        "calibración G-1: {:.3} ms por token",
        coste.ms(1_000_000) / 1e6
    );

    let referencia = referencia_sintetica();
    let palabras: Vec<&str> = referencia
        .textos
        .iter()
        .flat_map(|(t, _)| t.split_whitespace())
        .collect();
    let consulta =
        "When the last client disconnects, the daemon unloads the models and frees the memory.";
    let (capas, cabezas) = (bert_t.config().n_capas, bert_t.config().n_cab);

    for (docs, tokens) in ESCENARIOS {
        let textos = documentos(&rr_cpu, consulta, &palabras, docs, tokens)?;
        let refs_textos: Vec<&str> = textos.iter().map(String::as_str).collect();
        let entradas: Vec<Vec<u32>> = textos
            .iter()
            .map(|d| rr_cpu.tokenizar_pareja(consulta, d))
            .collect::<Result<_, _>>()
            .map_err(|e| e.to_string())?;
        let largos: Vec<usize> = entradas.iter().map(Vec::len).collect();
        let e: Vec<&[u32]> = entradas.iter().map(Vec::as_slice).collect();
        let medio = largos.iter().sum::<usize>() as f64 / largos.len() as f64;
        println!(
            "\n== {docs} x {tokens} (tokens por pareja: media {medio:.1}, máximo {}) ==",
            largos.iter().max().copied().unwrap_or(0)
        );

        con_cuadrilla(hilos_por_defecto(), |cuad| -> Result<(), String> {
            for (b, nombre) in [(&bert_t, "tensores"), (&bert_d, "dp4a")] {
                let cpu_0 = tiempo_cpu_s();
                let pared_0 = Instant::now();
                let serie = medir(repeticiones, || b.puntuar_lote(cuad, &e, 0, Via::Gpu))?;
                let cpu = tiempo_cpu_s() - cpu_0;
                let pared = pared_0.elapsed().as_secs_f64();
                let (reparto, con_espera, cpu_espera) = reparto_por_recall(b, cuad, &e, 5)?;
                println!(
                    "GPU {nombre}: {} ms | procesador del proceso durante el bucle: {:.2} s de CPU en {:.2} s ({:.0} % de un núcleo; con esperas bloqueantes por tramo, {:.0} %) | con espera por tramo {con_espera:.1} ms: {}",
                    serie.texto(),
                    cpu,
                    pared,
                    100.0 * cpu / pared,
                    100.0 * cpu_espera,
                    texto_reparto(&reparto, 5)
                );
            }
            Ok(())
        })?;
        println!(
            "exponenciales de la atención por recall: {:.1} millones",
            exponenciales(&largos, capas, cabezas) as f64 / 1e6
        );

        let e2e = medir(repeticiones, || rr_gpu.puntuar(consulta, &refs_textos))?;
        println!(
            "punta a punta con la GPU (Reranker::puntuar, con tokenización): {} ms",
            e2e.texto()
        );
        let n_cpu = if docs * tokens > 3000 {
            3
        } else {
            repeticiones
        };
        let sin_g1 = medir(n_cpu, || {
            rr_cpu.puntuar_con_presupuesto(
                consulta,
                &refs_textos,
                PresupuestoProcesador::SinLimite,
                &calibracion,
            )
        })?;
        // Con G-1 puede no reordenarse nada (menos de dos documentos caben o hay menos de
        // dos): es la conducta prevista, se dice y no se cronometra.
        let presupuesto = PresupuestoProcesador::Ms(600);
        let con_g1 =
            match rr_cpu.puntuar_con_presupuesto(consulta, &refs_textos, presupuesto, &calibracion)
            {
                Ok(p) => {
                    let serie = medir(repeticiones, || {
                        rr_cpu.puntuar_con_presupuesto(
                            consulta,
                            &refs_textos,
                            presupuesto,
                            &calibracion,
                        )
                    })?;
                    format!("reordena {}: {} ms", p.len(), serie.texto())
                }
                Err(e) => format!("no reordena ({e})"),
            };
        println!(
            "procesador sin G-1 (todos): {} ms | con G-1 (600 ms) {con_g1}",
            sin_g1.texto()
        );
    }

    println!();
    frente_a_node("GPU", &rr_gpu)?;
    frente_a_node("procesador", &rr_cpu)?;
    println!(
        "caídas de la GPU del reranker de producción en todo el banco: {}",
        rr_gpu.estado().caidas
    );
    Ok(())
}

/// Huellas de las puntuaciones de la referencia sintética (modo `huella`): las parejas de los lotes
/// que Node pudo puntuar que llegan a la red, en un solo lote (el resultado no depende del
/// agrupamiento).
fn huellas() -> Result<(), String> {
    let (indice, _, nombre) = grafica()?;
    let g = Gguf::abrir(&ruta_gguf_reranker()).map_err(|e| e.to_string())?;
    let (mut bert_t, mut bert_d) = (bert(&g)?, bert(&g)?);
    let red_t =
        RedGpu::subir(&bert_t, indice, Variante::Tensores, tope()).map_err(|e| e.to_string())?;
    bert_t.usar_gpu(red_t);
    let red_d =
        RedGpu::subir(&bert_d, indice, Variante::Dp4a, tope()).map_err(|e| e.to_string())?;
    bert_d.usar_gpu(red_d);
    let rr = Reranker::cargar(&ruta_gguf_reranker(), opciones(Pedido::Procesador))
        .map_err(|e| e.to_string())?;
    let mut entradas = Vec::new();
    for caso in referencia_sintetica()
        .puntuaciones
        .iter()
        .filter(|c| c.scores.is_some())
    {
        for d in &caso.docs {
            // Las parejas vacías o que no caben las resuelve el `Reranker` antes de la red.
            let pareja = rr
                .tokenizar_pareja(&caso.consulta, d)
                .map_err(|e| e.to_string())?;
            if !pareja.is_empty() && pareja.len() < CONTEXTO_POR_DEFECTO {
                entradas.push(pareja);
            }
        }
    }
    let e: Vec<&[u32]> = entradas.iter().map(Vec::as_slice).collect();
    println!(
        "{} ({}), {} parejas:",
        nombre,
        std::env::consts::OS,
        e.len()
    );
    con_cuadrilla(hilos_por_defecto(), |cuad| -> Result<(), String> {
        for (via_nombre, b, v) in [
            ("procesador", &bert_t, Via::Procesador),
            ("gpu tensores", &bert_t, Via::Gpu),
            ("gpu dp4a", &bert_d, Via::Gpu),
        ] {
            let p = b.puntuar_lote(cuad, &e, 0, v).map_err(|e| e.to_string())?;
            println!("  {via_nombre:<13} huella {:016x}", huella(&p));
        }
        Ok(())
    })
}

fn main() -> Result<(), String> {
    match std::env::args().nth(1).as_deref() {
        Some("carga") => carga(),
        Some("huella") => huellas(),
        otro => todo(otro.and_then(|v| v.parse().ok()).unwrap_or(15)),
    }
}
