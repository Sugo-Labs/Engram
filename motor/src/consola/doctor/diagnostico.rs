//! El diagnóstico de `engram doctor`: qué ve el motor de su entorno, como datos. Solo reúne y
//! decide; ni imprime ni lee la máquina por su cuenta (la máquina entra por [`Maquina`]), de modo
//! que cada combinación (con GPU, sin ella, controlador viejo...) se prueba sin gráfica.
//!
//! Los dueños de cada dato siguen siendo los suyos y aquí solo se les pregunta: el backend activo
//! es de `recall::anclajes`, la ruta del GGUF de `rutas`, el dispositivo pedido y el elegido de
//! `inferencia::dispositivo` (la misma política que usa el reranker al cargar, así lo que enseña el
//! doctor es lo que hará el motor) y la cobertura del corpus de `almacen::memorias`.
//!
//! La forma JSON conserva los nombres de campo de `bin/doctor.js --json` que siguen teniendo
//! sentido (`platform`, `embedding_backend`, `gguf_path`, `gpu`, `corpus_status`,
//! `recommendations`, `accelerators`); los que eran de Node o de `npm` se sustituyen por su
//! equivalente del ejecutable (ver D-165).

use std::path::PathBuf;

use crate::actualizador::diario::Apertura;
use crate::almacen::estadisticas::{contar_memorias, contar_pendientes};
use crate::almacen::memorias::{cobertura_leccion, Cobertura};
use crate::almacen::Lectura;
use crate::config::Config;
use crate::error::ErrorAlmacen;
use crate::inferencia::dispositivo::{
    elegir, estado, preferencia, DispositivoCuda, Eleccion, EstadoDispositivo, Plataforma, Sondeo,
};
use crate::json::{objeto, Valor};
use crate::recall::anclajes::backend_activo;
use crate::rutas::Rutas;

/// Lo que el doctor sabe del corpus: la cobertura de vectores y los recuentos de memorias y
/// pendientes. Cada cifra la da su dueño (`almacen::memorias` la cobertura, `almacen::estadisticas`
/// los recuentos, los mismos que enseñan `almacen estado` y `almacen estadisticas`): el doctor no
/// decide qué tipos cuenta, así que sus números no pueden diverger de los de esas órdenes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Corpus {
    /// Cobertura de vectores de lesson.
    pub cobertura: Cobertura,
    /// Memorias del corpus, sin pendientes ni relevos (el `total` de `almacen estadisticas`).
    pub memorias: i64,
    /// Pendientes activas, contadas aparte de las memorias.
    pub pendientes: i64,
}

impl Corpus {
    /// Lee las tres cifras en una sola lectura.
    ///
    /// # Errors
    /// [`ErrorAlmacen`] si falla alguna lectura en SQLite.
    pub fn leer(l: &Lectura<'_>) -> Result<Corpus, ErrorAlmacen> {
        Ok(Corpus {
            cobertura: cobertura_leccion(l)?,
            memorias: contar_memorias(l)?,
            pendientes: contar_pendientes(l)?,
        })
    }
}

/// Lo que la orden toma de la máquina: se rellena con lo real en el proceso y con datos
/// inventados en las pruebas.
pub struct Maquina {
    /// Versión del ejecutable.
    pub version: String,
    /// Sistema operativo y arquitectura (`<os> <arquitectura>`).
    pub plataforma: String,
    /// Sistema operativo, para la política de dispositivo.
    pub sistema: Plataforma,
    /// Rutas de la instalación (modelos).
    pub rutas: Rutas,
    /// Lo que contestó el controlador de la gráfica.
    pub sondeo: Sondeo,
}

/// El informe completo.
pub struct Diagnostico {
    /// Versión del ejecutable.
    pub version: String,
    /// Sistema operativo y arquitectura.
    pub plataforma: String,
    /// Backend de inferencia en uso.
    pub backend: String,
    /// Ruta del modelo GGUF.
    pub gguf: PathBuf,
    /// El fichero del modelo existe.
    pub gguf_existe: bool,
    /// Gráfica principal, si hay.
    pub gpu: Option<Gpu>,
    /// Versión del controlador CUDA en texto.
    pub version_cuda_controlador: Option<String>,
    /// La cobertura del corpus o el motivo de no haberla podido leer.
    pub corpus: Result<Corpus, String>,
    /// Qué conviene hacer, ya redactado para el usuario.
    pub recomendaciones: Vec<String>,
    /// Gráficas que enumeró el controlador.
    pub graficas: Vec<DispositivoCuda>,
    /// Errores del sondeo de la gráfica (sin controlador, biblioteca que no abre...).
    pub errores: Vec<String>,
    /// Qué dispositivo se pidió y cuál se usa.
    pub plan: EstadoDispositivo,
    /// Valor de `ENGRAM_DEVICE` tal cual (para enseñarlo).
    pub variable_dispositivo: Option<String>,
}

/// La gráfica principal tal como la enseñaba `detectGPU` (campos de `gpu` del JSON).
pub struct Gpu {
    /// Nombre de la gráfica.
    pub modelo: String,
    /// Memoria de vídeo, en MiB.
    pub vram_mb: u64,
    /// Gráficas detectadas.
    pub cantidad: usize,
}

/// Mebibytes de una memoria en bytes (lo que daba `memory.total` de `nvidia-smi`).
fn mib(bytes: usize) -> u64 {
    (bytes / (1024 * 1024)) as u64
}

/// «12.4» de la versión de CUDA que soporta el controlador (`12040`).
fn version_cuda(v: i32) -> String {
    format!("{}.{}", v / 1000, (v % 1000) / 10)
}

/// Arma el diagnóstico. `corpus` es el resultado de leer la cobertura (la base no la abre este
/// módulo: es de la cáscara).
pub fn diagnosticar(
    config: &Config,
    maquina: &Maquina,
    corpus: Result<Corpus, String>,
) -> Diagnostico {
    let gguf = maquina
        .rutas
        .modelo_embebedor(config.texto("ENGRAM_QWEN_GGUF"));
    let preferencia = preferencia(config);
    // Se sondea siempre (aunque no se haya pedido GPU): el doctor enseña lo que HAY, no solo lo
    // que el motor miraría.
    let eleccion = elegir(&preferencia, maquina.sistema, &maquina.sondeo, false);
    let nombre = match &eleccion {
        Eleccion::Gpu { indice, .. } => maquina
            .sondeo
            .dispositivos
            .iter()
            .find(|d| d.indice == *indice)
            .map(|d| d.nombre.clone()),
        Eleccion::Procesador { .. } => None,
    };
    let plan = estado(&preferencia, &eleccion, nombre.as_deref());
    let gpu = maquina.sondeo.dispositivos.first().map(|d| Gpu {
        modelo: d.nombre.clone(),
        vram_mb: mib(d.memoria_total),
        cantidad: maquina.sondeo.dispositivos.len(),
    });
    let mut recomendaciones = recomendaciones(gpu.as_ref(), &plan);
    // La guarda de apertura es del diario del actualizador: aquí solo se pregunta y se dice, y
    // solo si niega (con el diario en paz el informe es el de siempre).
    if let Some(aviso) = Apertura::en(&maquina.rutas.datos()).aviso() {
        recomendaciones.insert(0, aviso);
    }
    Diagnostico {
        version: maquina.version.clone(),
        plataforma: maquina.plataforma.clone(),
        backend: backend_activo(config),
        gguf_existe: gguf.is_file(),
        gguf,
        gpu,
        version_cuda_controlador: maquina.sondeo.version_controlador.map(version_cuda),
        corpus,
        recomendaciones,
        graficas: maquina.sondeo.dispositivos.clone(),
        errores: maquina.sondeo.error.iter().cloned().collect(),
        plan,
        variable_dispositivo: config.texto("ENGRAM_DEVICE").map(str::to_owned),
    }
}

/// Recomendaciones informativas (las de `buildRecommendations`, sin lo que era de Node).
///
/// Por qué no dicen nada de tiempos típicos: la cifra de Node (remember 13 ms, recall 16-18 ms)
/// era de aquel runtime y no se ha medido con este.
fn recomendaciones(gpu: Option<&Gpu>, plan: &EstadoDispositivo) -> Vec<String> {
    vec![match gpu {
        None => "No se detecta GPU NVIDIA (sin controlador CUDA o sin dispositivos): Engram corre en el procesador. Es lo esperado en equipos sin GPU NVIDIA.".to_owned(),
        // Tres estados con GPU: en uso, apagada a propósito por el usuario y disponible sin pedir.
        // El instalador activa la GPU solo si no hay elección previa, así que «apagada» es siempre
        // una decisión suya y aquí se dice cómo cambiarla.
        Some(g) if plan.activo == "gpu" => format!(
            "GPU detectada ({}, {} MB VRAM), en uso: el reranker la usa; el embebedor corre siempre en el procesador. Para apagarla: `ENGRAM_GPU=off` en el .env.",
            g.modelo, g.vram_mb
        ),
        Some(g) if plan.pedido == "cpu" && plan.fuente != "default" => format!(
            "GPU detectada ({}, {} MB VRAM), disponible pero apagada por ti ({}): el reranker corre en el procesador. Para activarla: `ENGRAM_GPU=cuda` en el .env.",
            g.modelo, g.vram_mb, plan.fuente
        ),
        Some(g) => format!(
            "GPU detectada ({}, {} MB VRAM). El embebedor corre siempre en el procesador; el reranker usa la GPU solo si se pide con `ENGRAM_DEVICE=gpu` (o `ENGRAM_GPU=cuda`) y la gráfica es utilizable (ver «Aceleradores» de este informe).",
            g.modelo, g.vram_mb
        ),
    }]
}

fn texto(t: &str) -> Valor {
    Valor::Texto(t.to_owned())
}

fn opcional(t: Option<&str>) -> Valor {
    t.map_or(Valor::Nulo, texto)
}

impl Diagnostico {
    /// El JSON de `doctor --json`.
    pub fn a_json(&self) -> Valor {
        let gpu = match &self.gpu {
            Some(g) => objeto([
                ("available", Valor::Booleano(true)),
                ("vendor", texto("nvidia")),
                ("model", texto(&g.modelo)),
                ("vram_mb", Valor::Numero(g.vram_mb as f64)),
                ("gpu_count", Valor::Numero(g.cantidad as f64)),
            ]),
            None => objeto([
                ("available", Valor::Booleano(false)),
                ("vendor", Valor::Nulo),
                ("model", Valor::Nulo),
                ("vram_mb", Valor::Nulo),
                ("gpu_count", Valor::Numero(0.0)),
            ]),
        };
        let corpus = match &self.corpus {
            Ok(c) => objeto([
                // El mismo recuento que `almacen estadisticas` (sin pendientes ni relevos), con las
                // pendientes aparte en `pending_memories`.
                ("total_memories", Valor::Numero(c.memorias as f64)),
                ("pending_memories", Valor::Numero(c.pendientes as f64)),
                (
                    "has_lesson_vectors",
                    Valor::Numero(c.cobertura.vectores_lesson as f64),
                ),
                // El porcentaje es sobre las filas que deben llevar lesson (H3). El nombre
                // `embeddable_memories` se conserva por los lectores externos de este JSON.
                (
                    "embeddable_memories",
                    Valor::Numero(c.cobertura.total_con_lesson as f64),
                ),
                (
                    "coverage_percent",
                    Valor::Numero(c.cobertura.porcentaje_con_lesson),
                ),
            ]),
            Err(e) => objeto([("error", texto(e))]),
        };
        let graficas = self
            .graficas
            .iter()
            .map(|d| {
                objeto([
                    ("index", Valor::Numero(f64::from(d.indice))),
                    ("name", texto(&d.nombre)),
                    (
                        "kind",
                        texto(if d.integrada {
                            "integrated"
                        } else {
                            "discrete"
                        }),
                    ),
                    ("vram_mb", Valor::Numero(mib(d.memoria_total) as f64)),
                    (
                        "compute_capability",
                        texto(&format!("{}.{}", d.capacidad.0, d.capacidad.1)),
                    ),
                ])
            })
            .collect();
        let plan = self.plan.a_json();
        objeto([
            ("engram_version", texto(&self.version)),
            ("platform", texto(&self.plataforma)),
            ("embedding_backend", texto(&self.backend)),
            ("gguf_path", texto(&self.gguf.display().to_string())),
            ("gguf_exists", Valor::Booleano(self.gguf_existe)),
            (
                "runtime",
                texto("inferencia propia del ejecutable (sin llama.cpp ni Node)"),
            ),
            ("gpu", gpu),
            (
                "cuda_driver_version",
                opcional(self.version_cuda_controlador.as_deref()),
            ),
            ("corpus_status", corpus),
            (
                "recommendations",
                Valor::Lista(self.recomendaciones.iter().map(|r| texto(r)).collect()),
            ),
            (
                "accelerators",
                objeto([
                    (
                        "hardware",
                        objeto([
                            ("gpus", Valor::Lista(graficas)),
                            ("npus", Valor::Lista(Vec::new())),
                            (
                                "errors",
                                Valor::Lista(self.errores.iter().map(|e| texto(e)).collect()),
                            ),
                        ]),
                    ),
                    ("plan", plan),
                ]),
            ),
        ])
    }
}
