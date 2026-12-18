#![expect(
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]
//! Arnés de vectores de los hooks: `engram hook <nombre>` frente a salidas guardadas.
//!
//! Cada vector (`engram/tests/vectores/*.json`) es un caso —una o varias llamadas con su entrada y su
//! entorno más el estado previo del cajón— con la salida ESPERADA: stdout, código de salida, stderr
//! y los ficheros que deja el hook en su carpeta temporal. El arnés lanza el ejecutable de Rust con la
//! misma entrada y entorno en un cajón aislado (carpeta temporal y registro canary propios) y compara
//! byte a byte, normalizando solo lo inherentemente variable: las marcas de tiempo.
//!
//! ORIGEN DE LOS VECTORES: hasta el relevo de la etapa 1 de la migración la salida esperada salía de
//! los guiones de Node (`bin/hook-*.js`), con los que el arnés comparaba en vivo y daba 0 diferencias
//! en fijos, azar (semilla fija), casos lentos y demonio real. Al borrar los guiones se congeló todo
//! como vectores (`<hook>.json` fijos, `<hook>-azar.json` al azar, `-lentos`, `-reales` y `-propios`).
//! Desde entonces el vector ES la especificación: un cambio de comportamiento a propósito se hace
//! editando el JSON, no regenerándolo.
//!
//! DIVERGENCIAS ACEPTADAS con Node (decisiones D-5 y D-6): ya no se normalizan aquí; los
//! vectores donde Node y Rust diferían solo por D-6 guardan la salida de Rust.
//!
//! DEMONIOS (sin Node desde el 2026-12-10, D-369): eran DECORADO, no oráculo. El falso es
//! [`demonio_falso`], en el proceso de la prueba y con la conducta del guion de Node que sustituye.
//! El real es el de Rust: el caso corre el ejecutable desde una instalación 5.0 fabricada en su cajón
//! ([`orden_bajo_prueba`]) y el propio cliente lo autoarranca desde ella, como en producción (D-1).
#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]
// Cada binario de pruebas usa un subconjunto del arnés compartido: sin esto, lo que usa solo uno daría
// «nunca usado» en los demás.
#![expect(
    dead_code,
    reason = "andamiaje de pruebas: cada prueba usa solo parte de sus ayudantes"
)]

#[path = "../../../motor/tests/comun/mod.rs"]
pub mod comun;
pub mod demonio_falso;
pub mod enormes;
pub mod mcp;

use engram_motor::hooks::cerrojo::ruta_cerrojo;
use engram_motor::json::{leer, Valor};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

/// Tiempo máximo de un proceso antes de darlo por colgado.
///
/// Con la máquina cargada (varias compilaciones o baterías a la vez) un hook sano tardaba más de
/// 20 s en terminar y el arnés lo mataba: la prueba veía «código None» en vez de `Some(0)` (vector
/// `stopfailure/transcript_resets_null`). Un cuelgue real (p. ej. `oido/toque_largo`, bloqueado
/// contra una tubería sin drenar) sigue acabando en `None`, solo que más tarde; los vectores con
/// `tope_s` propio no dependen de este valor.
const TOPE_PROCESO: Duration = Duration::from_secs(60);

/// Una invocación del hook.
#[derive(Clone, Debug, PartialEq)]
pub struct Llamada {
    /// Bytes de la entrada estándar.
    pub stdin: Vec<u8>,
    /// Variables de entorno adicionales. `{CAJON}` en un valor se sustituye por la ruta del cajón.
    pub env: Vec<(String, String)>,
}

/// Estado previo del cajón.
#[derive(Clone, Debug, PartialEq)]
pub enum Previo {
    /// Cerrojo de clave lógica; el nombre del fichero lo calcula el motor. En `contenido`,
    /// `{AHORA-N}` y `{AHORA+N}` se sustituyen por la hora actual menos/más N milisegundos.
    Cerrojo {
        clave: String,
        prefijo: String,
        contenido: String,
    },
    /// Fichero de nombre exacto en la carpeta temporal.
    Fichero { nombre: String, contenido: String },
    /// Fichero en la raíz del cajón (fuera de la carpeta temporal, así que NO se compara): para
    /// lo que el hook lee pero no deja rastro, como un transcript con marcas de tiempo.
    /// `{ISO-N}` y `{ISO+N}` se sustituyen por la hora actual menos/más N ms en ISO-8601.
    EnCajon { nombre: String, contenido: String },
}

/// Qué se exige de stderr.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ModoStderr {
    /// Idéntico. Es el modo por defecto: el texto es nuestro.
    Exacto,
    /// Node escribe un texto de V8 que no se reproduce (decisión D-5): se exige solo que
    /// ambos avisen (o ambos callen).
    Aviso,
}

/// Qué demonio hay al otro lado de la tubería en un caso. Los hooks que hablan con el demonio
/// exigen uno distinto de `Sin`: dejar `MCP_MEMORY_DB` sin fijar apuntaría a la base del dueño.
#[derive(Clone, Debug, PartialEq)]
pub enum Demonio {
    /// Hook que no habla con el demonio (la primera tanda): no se toca nada.
    Sin,
    /// No hay demonio ni puede haberlo: la base cuelga de un fichero, el arranque falla.
    Ninguno,
    /// El demonio real de Rust, que arranca el propio cliente (como en producción) sobre una base
    /// temporal del cajón: ver [`orden_bajo_prueba`].
    Real,
    /// El demonio falso ([`demonio_falso`]) con esta configuración JSON, ya escuchando.
    Falso(String),
}

impl Demonio {
    /// Lee el demonio de un vector. `clave_config` es el campo con la configuración del falso: los
    /// vectores de los hooks lo llaman `config` y los del servidor MCP `cfg` (dos formatos en
    /// disco, una sola regla de «qué tipo es qué»).
    ///
    /// # Panics
    /// Si el tipo no es `falso`, `ninguno` ni `real`: un vector corrupto no debe caer en un
    /// demonio por defecto (eso cambiaría lo que prueba sin avisar).
    pub fn de_vector(d: &Valor, clave_config: &str) -> Demonio {
        match de_texto(d, "tipo").as_str() {
            "falso" => Demonio::Falso(de_texto(d, clave_config)),
            "ninguno" => Demonio::Ninguno,
            "real" => Demonio::Real,
            otro => panic!("tipo de demonio desconocido en un vector: {otro}"),
        }
    }
}

/// Nombre del fichero que hace de obstáculo para el «demonio imposible».
const OBSTACULO: &str = "fichero-que-no-es-carpeta";

/// Base que ni el hook ni el servidor pueden abrir: cuelga de un fichero, no de una carpeta, así
/// que el arranque del demonio falla. Dueño único de la regla (la usaban el arnés de hooks y el
/// del servidor MCP por separado).
pub fn base_imposible(cajon: &Path) -> PathBuf {
    cajon.join(OBSTACULO).join("memorias.db")
}

/// Crea el fichero obstáculo de [`base_imposible`] y devuelve la ruta de esa base.
pub fn crear_base_imposible(cajon: &Path) -> PathBuf {
    std::fs::write(cajon.join(OBSTACULO), b"no soy una carpeta").unwrap();
    base_imposible(cajon)
}

/// Un caso de prueba.
#[derive(Clone, Debug)]
pub struct Caso {
    pub nombre: String,
    /// Nombre del hook (`pretooluse`...); el guion de Node es `bin/hook-<hook>.js`.
    pub hook: String,
    pub llamadas: Vec<Llamada>,
    pub previos: Vec<Previo>,
    /// La carpeta temporal apuntada por `TEMP`/`TMPDIR` NO existe.
    pub sin_tmp: bool,
    pub stderr: ModoStderr,
    pub demonio: Demonio,
    /// Tiempo máximo de cada llamada antes de darla por colgada. Si vence, el proceso se mata y
    /// su código queda en `None` (un hook que DEBE quedarse dormido lo prueba así).
    pub tope: Duration,
}

impl Caso {
    /// Caso de una llamada con entrada de texto.
    pub fn nuevo(hook: &str, nombre: &str, stdin: &str) -> Self {
        Self {
            nombre: nombre.to_string(),
            hook: hook.to_string(),
            llamadas: vec![Llamada {
                stdin: stdin.as_bytes().to_vec(),
                env: vec![],
            }],
            previos: vec![],
            sin_tmp: false,
            stderr: ModoStderr::Exacto,
            demonio: Demonio::Sin,
            tope: TOPE_PROCESO,
        }
    }

    /// Añade un fichero en la raíz del cajón (ver [`Previo::EnCajon`]).
    pub fn en_cajon(mut self, nombre: &str, contenido: &str) -> Self {
        self.previos.push(Previo::EnCajon {
            nombre: nombre.to_string(),
            contenido: contenido.to_string(),
        });
        self
    }
}

/// Lo que produjo una llamada.
#[derive(Clone, Debug, PartialEq)]
pub struct Salida {
    pub stdout: String,
    pub stderr: String,
    pub codigo: Option<i32>,
}

/// Todo lo observable de un caso: salidas y ficheros finales (normalizados).
#[derive(Clone, Debug, PartialEq)]
pub struct Observado {
    pub llamadas: Vec<Salida>,
    pub ficheros: BTreeMap<String, String>,
}

/// Raíz del repositorio de trabajo (donde están `bin/` y `recursos/`).
pub fn raiz() -> PathBuf {
    comun::raiz_repo()
}

fn ahora_ms() -> i64 {
    engram_motor::compat_js::ahora_ms()
}

/// Sustituye `{AHORA-N}`/`{AHORA+N}` (milisegundos epoch) y `{ISO-N}`/`{ISO+N}` (ISO-8601 UTC)
/// por la hora actual desplazada N milisegundos.
fn expandir_tiempo(texto: &str) -> String {
    let mut salida = String::new();
    let mut resto = texto;
    loop {
        let siguiente = ["{AHORA", "{ISO"]
            .iter()
            .filter_map(|m| resto.find(m).map(|i| (i, *m)))
            .min_by_key(|(i, _)| *i);
        let Some((i, marca)) = siguiente else { break };
        salida.push_str(&resto[..i]);
        let fin = resto[i..].find('}').map_or(resto.len(), |f| i + f);
        let cuerpo = &resto[i + marca.len()..fin];
        let (signo, n) = cuerpo.split_at(1);
        let n: i64 = n.parse().unwrap();
        let ms = if signo == "-" {
            ahora_ms() - n
        } else {
            ahora_ms() + n
        };
        if marca == "{ISO" {
            salida.push_str(&engram_motor::compat_js::iso_desde_ms(ms));
        } else {
            salida.push_str(&ms.to_string());
        }
        resto = &resto[(fin + 1).min(resto.len())..];
    }
    salida.push_str(resto);
    salida
}

/// Hooks que hablan con el demonio: sin un [`Demonio`] explícito no se lanzan, porque el
/// valor por defecto de `MCP_MEMORY_DB` es la base real del dueño.
const HOOKS_DE_DEMONIO: [&str; 5] = [
    "oido",
    "stopfailure",
    "user-prompt",
    "subagent-start",
    "postmodelswitch",
];

/// Ruta que Node o Rust interpretarán como base de datos del caso, según su demonio.
fn ruta_bd(caso: &Caso, cajon: &Path) -> Option<PathBuf> {
    match &caso.demonio {
        Demonio::Sin => None,
        Demonio::Ninguno => Some(base_imposible(cajon)),
        Demonio::Real | Demonio::Falso(_) => Some(cajon.join("memorias.db")),
    }
}

/// Un demonio vivo de un caso, para apagarlo al terminar pase lo que pase. También lo usa el
/// arnés del servidor MCP (`mcp.rs`), que lo apaga a mitad de sesión a propósito.
pub struct DemonioVivo {
    falso: Option<comun::falso::Falso>,
    bd: Option<PathBuf>,
}

impl DemonioVivo {
    /// Demonio de una base dada, que arrancará el propio cliente (el real) o ya está vivo
    /// (`falso`). Se apaga al soltarlo.
    pub fn de_bd(bd: PathBuf, falso: Option<comun::falso::Falso>) -> Self {
        Self {
            falso,
            bd: Some(bd),
        }
    }

    /// Prepara el demonio del caso. El real NO se arranca: lo arranca el hook (D-1).
    fn preparar(caso: &Caso, cajon: &Path) -> Self {
        let bd = ruta_bd(caso, cajon);
        let falso = match (&caso.demonio, &bd) {
            (Demonio::Ninguno, _) => {
                crear_base_imposible(cajon);
                None
            }
            (Demonio::Falso(cfg), Some(bd)) => Some(demonio_falso::lanzar_falso(cajon, bd, cfg)),
            _ => None,
        };
        Self { falso, bd }
    }

    /// Apaga lo que haya: el falso deja de escuchar y retira su testigo; el real (si el cliente lo
    /// arrancó) se cierra por el contrato (`admin.shutdown`) y, si no obedece, por PID. Un demonio
    /// que sobreviviera retendría el cajón y ensuciaría la máquina del dueño: se comprueba que muere.
    pub fn apagar(&mut self) {
        // Soltarlo lo apaga y borra su testigo: uno huérfano haría que `apagar_por_extremo`
        // reintentase conectar con un extremo muerto hasta su tope. Un demonio real relanzado
        // después escribe el suyo, que no se toca.
        drop(self.falso.take());
        // Se CONSERVA la base: tras apagar a mitad de una sesión MCP el cliente relanza otro
        // demonio sobre la misma y hay que poder apagarlo también al soltar esto.
        let Some(bd) = self.bd.clone() else { return };
        // El extremo sale del entorno con que se lanzó el proceso bajo prueba: `TMPDIR` del cajón y
        // el `XDG_RUNTIME_DIR` que `heredar_xdg` le pasó. Se calcula con ese mismo par (no con el
        // entorno entero de esta máquina) para que el cliente mire el mismo sitio y el demonio no
        // pueda quedar huérfano reteniendo el cajón.
        // Sin extremo calculable no hay demonio que apagar: el proceso bajo prueba se lanzó con ese
        // mismo entorno y tampoco pudo calcularlo, así que no pudo arrancar ni escuchar a ninguno.
        // Es el caso de la base imposible en Unix sin `XDG_RUNTIME_DIR`: su carpeta es un fichero y
        // `<carpeta>/tmp/sugo-engram` no se puede crear (antes, `unwrap` dentro de este `Drop`).
        if let Some(dir) = bd.parent() {
            let xdg = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
            if let Ok(extremo) = comun::demonio::extremo_de(dir, &bd, xdg.as_deref()) {
                comun::demonio::apagar_por_extremo(&extremo, &bd, Duration::from_secs(10));
            }
        }
        // El cierre limpio borra el token un instante antes de soltar los ficheros.
        std::thread::sleep(Duration::from_millis(300));
    }
}

impl Drop for DemonioVivo {
    fn drop(&mut self) {
        self.apagar();
    }
}

/// Orden del ejecutable bajo prueba de un caso, con el entorno aislado del cajón (`comun::entorno`).
///
/// Cuando el cliente puede tener que AUTOARRANCAR el demonio ([`Demonio::Real`], y
/// [`Demonio::Ninguno`], cuyo arranque debe fallar), el ejecutable corre desde una instalación 5.0
/// fabricada en `<cajón>/raiz` (copia del ejecutable, marcador y datos del producto, por sus dueños),
/// y por eso lanza su demonio (`<raíz>/bin/engram demonio`): desde el ejecutable del `target/` la raíz
/// sería el clon de desarrollo, cuyo `bin/` no lleva el ejecutable (`Demonio::de_la_raiz`, D-722).
/// Con el falso ya escucha alguien y con `Sin` no se contacta: basta el ejecutable del `target/`,
/// sin copiarlo. Los modelos se leen del repositorio (`ENGRAM_QWEN_GGUF` y `ENGRAM_RERANKER_GGUF` a
/// sus rutas por defecto): son los que veía el demonio de Node, y la instalación del cajón no los
/// tiene.
pub fn orden_bajo_prueba(demonio: &Demonio, cajon: &Path, tmp: &Path) -> std::process::Command {
    let exe = env!("CARGO_BIN_EXE_engram");
    if !matches!(demonio, Demonio::Real | Demonio::Ninguno) {
        return comun::entorno::aislada(exe, cajon, tmp);
    }
    let instalacion = cajon.join("raiz");
    let instalado = comun::cajon::instalar_en(&instalacion, exe);
    engram_motor::instalador::datos_producto::materializar(&instalacion).unwrap();
    let mut orden = comun::entorno::aislada(instalado, cajon, tmp);
    let repo = engram_motor::rutas::Rutas::desde_raiz(raiz());
    orden
        .env("ENGRAM_QWEN_GGUF", repo.modelo_embebedor(None))
        .env("ENGRAM_RERANKER_GGUF", repo.modelo_reranker(None));
    orden
}

/// `true` si la prueba `prueba` debe OMITIRSE porque falta el modelo del embebedor Y la ejecución renunció
/// a propósito (`ENGRAM_PRUEBAS_SIN_MODELOS=1`, regla en `comun/sin_modelos.rs`); avisa por la salida de
/// error. El modelo que mira es el MISMO que `orden_bajo_prueba` pasa al demonio
/// (`Rutas::modelo_embebedor`), así que la omisión y el arranque no pueden discrepar. Los modelos GGUF no
/// están en el repositorio ni en la integración continua; sin renuncia, la falta del modelo vuelve a
/// fallar la prueba (el demonio real no puede embeber), coherente con las suites de `motor/tests`.
pub fn omitir_sin_modelo_embebedor(prueba: &str) -> bool {
    let ruta = engram_motor::rutas::Rutas::desde_raiz(raiz()).modelo_embebedor(None);
    comun::sin_modelos::omitir_si_no_existe(prueba, "el modelo del embebedor", &ruta)
}

/// Ejecuta un caso entero en un cajón nuevo y devuelve lo observado.
pub fn ejecutar(caso: &Caso) -> Observado {
    assert!(
        caso.demonio != Demonio::Sin || !HOOKS_DE_DEMONIO.contains(&caso.hook.as_str()),
        "el hook {} habla con el demonio: el caso {} debe fijar su Demonio",
        caso.hook,
        caso.nombre
    );
    let cajon = comun::dir_temporal("paridad");
    let tmp = cajon.join("tmp");
    if !caso.sin_tmp {
        std::fs::create_dir_all(&tmp).unwrap();
    }
    let canary = cajon.join("canary.jsonl");
    for p in &caso.previos {
        match p {
            Previo::Cerrojo {
                clave,
                prefijo,
                contenido,
            } => {
                assert!(!caso.sin_tmp, "un previo exige carpeta temporal");
                std::fs::write(
                    ruta_cerrojo(clave, prefijo, &tmp),
                    expandir_tiempo(contenido),
                )
                .unwrap()
            }
            Previo::Fichero { nombre, contenido } => {
                assert!(!caso.sin_tmp, "un previo exige carpeta temporal");
                std::fs::write(tmp.join(nombre), expandir_tiempo(contenido)).unwrap()
            }
            Previo::EnCajon { nombre, contenido } => {
                std::fs::write(cajon.join(nombre), expandir_tiempo(contenido)).unwrap()
            }
        }
    }
    let (llamadas, peticiones) = {
        let demonio = DemonioVivo::preparar(caso, &cajon);
        let mut llamadas: Vec<Salida> = Vec::new();
        for l in &caso.llamadas {
            llamadas.push(lanzar(caso, l, &tmp, &canary, &cajon));
        }
        let peticiones = std::fs::read(cajon.join("peticiones.jsonl"))
            .ok()
            .map(|b| String::from_utf8_lossy(&b).into_owned());
        drop(demonio);
        (llamadas, peticiones)
    };
    let mut ficheros = BTreeMap::new();
    if tmp.is_dir() {
        for e in std::fs::read_dir(&tmp).unwrap() {
            let e = e.unwrap();
            // Solo ficheros regulares: sin XDG_RUNTIME_DIR (macOS) el cliente crea
            // `tmp/sugo-engram/` con el socket dentro, y un socket o una carpeta no son
            // «lo que deja el hook» (leerlos da error de «es una carpeta»).
            if !e.file_type().unwrap().is_file() {
                continue;
            }
            let contenido = String::from_utf8_lossy(&std::fs::read(e.path()).unwrap()).into_owned();
            ficheros.insert(
                e.file_name().to_string_lossy().into_owned(),
                normalizar_fichero(&contenido),
            );
        }
    }
    if canary.is_file() {
        let contenido = String::from_utf8_lossy(&std::fs::read(&canary).unwrap()).into_owned();
        let contenido = if apunta_a_la_carpeta(caso) {
            tokens_de_carpeta_a_cero(&contenido)
        } else {
            contenido
        };
        ficheros.insert("canary.jsonl".to_string(), normalizar_canary(&contenido));
    }
    if let Some(p) = peticiones {
        ficheros.insert("peticiones.jsonl".to_string(), p);
    }
    let _ = std::fs::remove_dir_all(&cajon);
    Observado { llamadas, ficheros }
}

/// El caso `oido/toque_largo` (única entrada de la lista cerrada de `comparar`).
fn es_toque_largo(caso: &Caso) -> bool {
    caso.hook == "oido" && caso.nombre == "toque_largo"
}

/// El caso pasa el propio cajón (una carpeta) como `transcript_path`.
fn apunta_a_la_carpeta(caso: &Caso) -> bool {
    caso.llamadas
        .iter()
        .any(|l| String::from_utf8_lossy(&l.stdin).contains("\"transcript_path\":\"{CAJON}\""))
}

/// Lleva a 0 todo `tokens_est` de un caso que pasa la propia carpeta como transcript.
///
/// Causa raíz: `metadata().len()` de una carpeta lo decide el sistema de ficheros, no el hook
/// (NTFS da 0, ext4 un bloque de 4096, APFS un tamaño que crece al crear ficheros dentro), y el
/// hook lo mide en un instante, dentro de su llamada, que la prueba no puede muestrear. Node y
/// Rust coinciden entre sí en cada sistema, así que el valor no es comparable entre sistemas y se
/// normaliza sin depender de ningún tamaño observado. Solo se aplica a los casos de la lista
/// cerrada de `apunta_a_la_carpeta`; los `tokens_est` de ficheros normales se comparan tal cual.
fn tokens_de_carpeta_a_cero(canary: &str) -> String {
    const CLAVE: &str = "\"tokens_est\":";
    let mut salida = String::with_capacity(canary.len());
    let mut resto = canary;
    while let Some(pos) = resto.find(CLAVE) {
        let (hasta, desde) = resto.split_at(pos + CLAVE.len());
        salida.push_str(hasta);
        salida.push('0');
        let digitos = desde.bytes().take_while(u8::is_ascii_digit).count();
        resto = desde.get(digitos..).unwrap_or_default();
    }
    salida.push_str(resto);
    salida
}

/// Texto de la entrada de una llamada con `{CAJON}` sustituido por la ruta del cajón escapada
/// como contenido de una cadena JSON (barras invertidas dobladas): el único sitio donde las
/// entradas de los hooks llevan rutas es un campo de texto de un JSON.
fn entrada_expandida(stdin: &[u8], cajon: &Path) -> Vec<u8> {
    match std::str::from_utf8(stdin) {
        Ok(t) if t.contains("{CAJON}") => t
            .replace("{CAJON}", &cajon.to_string_lossy().replace('\\', "\\\\"))
            .into_bytes(),
        _ => stdin.to_vec(),
    }
}

fn lanzar(caso: &Caso, llamada: &Llamada, tmp: &Path, canary: &Path, cajon: &Path) -> Salida {
    let hook = caso.hook.as_str();
    // Aislamiento (entorno desde vacío, hogar y temporal del cajón) con UN dueño: `comun::entorno`.
    let mut orden = orden_bajo_prueba(&caso.demonio, cajon, tmp);
    // La línea de estado no es un hook: tiene su propia orden.
    if hook == "statusline" {
        orden.arg("statusline");
    } else {
        orden.arg("hook").arg(hook);
    }
    orden.current_dir(raiz());
    comun::entorno::heredar_xdg(&mut orden);
    orden
        .env("ENGRAM_HOOK_LOG", canary)
        .env("ENGRAM_DISABLE_UPDATE_CHECK", "1");
    if let Some(bd) = ruta_bd(caso, cajon) {
        // Todo lo que un demonio lanzado por el hook heredaría: base temporal propia y sin
        // colmena, REST ni precarga del modelo (como `tests/daemon-e2e.test.js`). El ámbito
        // fijo evita que los vectores dependan del nombre de la carpeta del repositorio.
        comun::entorno::apagar_lo_del_demonio(&mut orden);
        orden
            .env("MCP_MEMORY_DB", bd)
            .env("ENGRAM_PROJECT_SCOPE", "proyecto-prueba");
    }
    for (k, v) in &llamada.env {
        let v = v.replace("{CAJON}", &cajon.to_string_lossy());
        orden.env(k, v);
    }
    // Red final: ni la base, ni el hogar, ni el temporal, ni lo que traiga el vector reapuntan fuera.
    comun::entorno::comprobar_confinado(&orden, cajon);
    // La entrada va en un FICHERO y no por una tubería con un hilo escritor: el hook corta su
    // lectura a los 200 ms de empezar a leer, y con la máquina cargada el hilo escritor podía
    // llegar tarde, el hook veía la entrada vacía y devolvía otra salida (caso `stop/azar_0`:
    // sin transcript no detecta el cierre de sesión y falta el bloque de handoff). Con un fichero
    // los datos y el fin de entrada ya están al abrirlo; no queda ningún hilo ni plazo en la prueba.
    let ruta_entrada = cajon.join("entrada.bin");
    std::fs::write(&ruta_entrada, entrada_expandida(&llamada.stdin, cajon)).unwrap();
    let mut hijo = comun::proceso::lanzar_hijo(
        orden
            .stdin(Stdio::from(std::fs::File::open(&ruta_entrada).unwrap()))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    )
    .unwrap();
    // Las tuberías se leen DESPUÉS de esperar a propósito: el vector `oido/toque_largo` (salida de
    // Node, ya no regenerable) graba el código `None` de un hook bloqueado contra una tubería sin
    // drenar. Drenar con `comun::proceso::capturar_con_plazo` cambiaría ese caso a `Some(2)` y exige
    // volver a fijar el vector; es decisión pendiente (hallazgo B-06), no un descuido.
    let inicio = Instant::now();
    let estado = loop {
        if let Some(e) = hijo.try_wait().unwrap() {
            break Some(e);
        }
        if inicio.elapsed() > caso.tope {
            let _ = hijo.kill();
            let _ = hijo.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    if let Some(mut o) = hijo.stdout.take() {
        let _ = o.read_to_end(&mut out);
    }
    if let Some(mut e) = hijo.stderr.take() {
        let _ = e.read_to_end(&mut err);
    }
    Salida {
        stdout: normalizar_stdout(&String::from_utf8_lossy(&out)),
        stderr: String::from_utf8_lossy(&err).into_owned(),
        codigo: estado.and_then(|e| e.code()),
    }
}

/// Normaliza lo inherentemente variable de lo que sale por stdout: la línea de fecha y hora
/// que el demonio antepone al contexto de `UserPromptSubmit` (`🕐 Fecha y hora actual ...`)
/// cambia cada segundo; sus dígitos pasan a `#`, el nombre del día de la semana a `<día>` (un
/// vector guardado un sábado fallaba el domingo), la zona a `<zona>` y el resto de la línea se
/// conserva. La zona es configuración de la máquina, no del hook: el demonio de Node la nombraba
/// por IANA (`Europe/Madrid`) y el de Rust, sin base de zonas, por su desfase (`UTC+01:00`, D-115).
/// Es idempotente: se aplica también a lo esperado que viene de un vector, que ya la traía a medias.
fn normalizar_stdout(texto: &str) -> String {
    texto
        .split_inclusive('\n')
        .map(|l| {
            if !l.starts_with("🕐 Fecha y hora actual") {
                return l.to_string();
            }
            let sin_digitos: String = l
                .chars()
                .map(|c| if c.is_ascii_digit() { '#' } else { c })
                .collect();
            // «...(Europe/Madrid): <día>, ##/##/####, ##:##:##»: la zona va entre el primer «(» y
            // «): », y el día entre «): » y la primera coma.
            match (
                sin_digitos.find('('),
                sin_digitos.find("): "),
                sin_digitos.find(", "),
            ) {
                (Some(z), Some(i), Some(j)) if z < i && i + 3 <= j => {
                    format!("{}<zona>): <día>{}", &sin_digitos[..=z], &sin_digitos[j..])
                }
                _ => sin_digitos,
            }
        })
        .collect()
}

fn es_iso(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 24
        && b[4] == b'-'
        && b[7] == b'-'
        && b[10] == b'T'
        && b[13] == b':'
        && b[16] == b':'
        && b[19] == b'.'
        && b[23] == b'Z'
        && b.iter()
            .enumerate()
            .all(|(i, c)| matches!(i, 4 | 7 | 10 | 13 | 16 | 19 | 23) || c.is_ascii_digit())
}

/// Sustituye una marca de tiempo de 13 dígitos (sello de cerrojo) por `<TS>`, conservando
/// el espacio en blanco final (un cerrojo previo puede llevar salto de línea y no se reescribe).
fn normalizar_fichero(contenido: &str) -> String {
    let sin_cola = contenido.trim_end();
    if sin_cola.len() == 13 && sin_cola.bytes().all(|c| c.is_ascii_digit()) {
        return format!("<TS>{}", &contenido[13..]);
    }
    contenido.to_string()
}

/// Sustituye el `ts` ISO de cada línea del registro por `<TS>` (y exige que sea ISO válido).
fn normalizar_canary(contenido: &str) -> String {
    contenido
        .split_inclusive('\n')
        .map(|linea| {
            let inicio = "{\"ts\":\"";
            match linea.strip_prefix(inicio) {
                Some(resto) if resto.len() >= 24 && es_iso(&resto[..24]) => {
                    format!("{inicio}<TS>{}", &resto[24..])
                }
                _ => format!("LINEA-SIN-TS-VALIDO:{linea}"),
            }
        })
        .collect()
}

/// Compara lo observado con lo esperado; `Err` con la primera diferencia.
pub fn comparar(caso: &Caso, esperado: &Observado, obtenido: &Observado) -> Result<(), String> {
    if esperado.llamadas.len() != obtenido.llamadas.len() {
        return Err("distinto número de llamadas".to_string());
    }
    for (i, (e, o)) in esperado.llamadas.iter().zip(&obtenido.llamadas).enumerate() {
        if e.stdout != o.stdout {
            return Err(format!(
                "llamada {i}: stdout\n  esperado: {:?}\n  obtenido: {:?}",
                e.stdout, o.stdout
            ));
        }
        if e.codigo != o.codigo {
            return Err(format!(
                "llamada {i}: código {:?} frente a {:?}",
                e.codigo, o.codigo
            ));
        }
        match caso.stderr {
            // Lista cerrada: un proceso matado por el tope deja en stderr lo que cupo en la tubería
            // antes de morir, y eso lo decide el sistema (Windows: nada; Linux: 64 KiB). Solo el caso
            // de un toque de 80.000 caracteres, que se queda escribiendo contra un lector que no
            // lee hasta que el hijo termina, está en ese caso: se compara código y stdout.
            ModoStderr::Exacto
                if e.stderr != o.stderr && !(o.codigo.is_none() && es_toque_largo(caso)) =>
            {
                return Err(format!(
                    "llamada {i}: stderr\n  esperado: {:?}\n  obtenido: {:?}",
                    e.stderr, o.stderr
                ));
            }
            ModoStderr::Aviso if e.stderr.is_empty() != o.stderr.is_empty() => {
                return Err(format!(
                    "llamada {i}: uno avisa y el otro no: {:?} / {:?}",
                    e.stderr, o.stderr
                ));
            }
            _ => {}
        }
    }
    if esperado.ficheros != obtenido.ficheros {
        return Err(format!(
            "ficheros distintos\n  esperados: {:?}\n  obtenidos: {:?}",
            esperado.ficheros, obtenido.ficheros
        ));
    }
    Ok(())
}

/// Reproduce los vectores guardados de un hook y exige al menos `minimo`.
pub fn vectores_de(hook: &str, minimo: usize) {
    vectores_en(hook, hook, minimo);
}

/// Como [`vectores_de`] con el fichero de vectores (`<archivo>.json`) distinto del nombre del hook:
/// los casos al azar, lentos, reales y propios viven en ficheros aparte.
pub fn vectores_en(hook: &str, archivo: &str, minimo: usize) {
    let (fallos, total, no_comparables) = comprobar_vectores_en(hook, archivo);
    assert!(
        total >= minimo,
        "{archivo}: solo {total} vectores guardados"
    );
    // Los casos sin equivalente en Rust (D-731) se saltan, pero no pueden vaciar la prueba: como
    // mucho una cuarta parte.
    assert!(
        no_comparables * 4 <= total,
        "{archivo}: {no_comparables} de {total} vectores sin equivalente"
    );
    assert!(
        fallos.is_empty(),
        "{} fallos:\n{}",
        fallos.len(),
        fallos.join("\n")
    );
}

// ---------------------------------------------------------------------------
// Vectores guardados
// ---------------------------------------------------------------------------

/// Carpeta de los vectores guardados.
pub fn dir_vectores() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("vectores")
}

/// Texto del campo `campo` de un vector. Dueño único: lo usan también los vectores del servidor MCP.
///
/// # Panics
/// Si falta o no es texto: el vector está corrupto.
fn de_texto(v: &Valor, campo: &str) -> String {
    v.campo(campo)
        .and_then(Valor::como_texto)
        .unwrap_or_else(|| panic!("vector sin `{campo}`"))
        .to_string()
}

fn valor_a_caso(hook: &str, v: &Valor) -> (Caso, Observado) {
    let mut llamadas = Vec::new();
    let mut salidas = Vec::new();
    for l in v.campo("llamadas").and_then(Valor::como_lista).unwrap() {
        let stdin = match l.campo("stdin").and_then(Valor::como_texto) {
            Some(t) => t.as_bytes().to_vec(),
            None => engram_motor::cifra::hex_decodificar(&de_texto(l, "stdin_hex")).unwrap(),
        };
        let env = l
            .campo("env")
            .and_then(Valor::como_objeto)
            .unwrap()
            .iter()
            .map(|(k, v)| (k.to_string(), v.como_texto().unwrap().to_string()))
            .collect();
        llamadas.push(Llamada { stdin, env });
        salidas.push(Salida {
            stdout: normalizar_stdout(&de_texto(l, "stdout")),
            stderr: de_texto(l, "stderr"),
            codigo: l
                .campo("codigo")
                .and_then(Valor::como_numero)
                .map(|n| n as i32),
        });
    }
    let previos = v
        .campo("previos")
        .and_then(Valor::como_lista)
        .unwrap()
        .iter()
        .map(|p| match (p.campo("clave"), p.campo("en_cajon")) {
            (Some(_), _) => Previo::Cerrojo {
                clave: de_texto(p, "clave"),
                prefijo: de_texto(p, "prefijo"),
                contenido: de_texto(p, "contenido"),
            },
            (None, Some(_)) => Previo::EnCajon {
                nombre: de_texto(p, "nombre"),
                contenido: de_texto(p, "contenido"),
            },
            (None, None) => Previo::Fichero {
                nombre: de_texto(p, "nombre"),
                contenido: de_texto(p, "contenido"),
            },
        })
        .collect();
    let ficheros = v
        .campo("ficheros")
        .and_then(Valor::como_objeto)
        .unwrap()
        .iter()
        .map(|(k, v)| (k.to_string(), v.como_texto().unwrap().to_string()))
        .collect();
    let caso = Caso {
        nombre: de_texto(v, "nombre"),
        hook: hook.to_string(),
        llamadas,
        previos,
        sin_tmp: v.campo("sin_tmp").and_then(Valor::como_booleano).unwrap(),
        stderr: if de_texto(v, "stderr") == "exacto" {
            ModoStderr::Exacto
        } else {
            ModoStderr::Aviso
        },
        demonio: v
            .campo("demonio")
            .map_or(Demonio::Sin, |d| Demonio::de_vector(d, "config")),
        tope: v
            .campo("tope_s")
            .and_then(Valor::como_numero)
            .map_or(TOPE_PROCESO, |s| Duration::from_secs(s as u64)),
    };
    (
        caso,
        Observado {
            llamadas: salidas,
            ficheros,
        },
    )
}

/// Reproduce los vectores de `<archivo>.json` y devuelve los fallos, cuántos casos hay y cuántos
/// se saltaron por llevar un valor del `.env` sin equivalente en Rust (D-731,
/// `catalogo::entorno_de_node`); los demás llegan con el valor equivalente.
pub fn comprobar_vectores_en(hook: &str, archivo: &str) -> (Vec<String>, usize, usize) {
    let ruta = dir_vectores().join(format!("{archivo}.json"));
    let contenido = std::fs::read_to_string(&ruta)
        .unwrap_or_else(|e| panic!("faltan los vectores {}: {e}", ruta.display()));
    let doc = leer(&contenido).unwrap();
    let lista = doc.como_lista().unwrap();
    let mut fallos = Vec::new();
    let mut no_comparables = 0;
    for v in lista {
        let (mut caso, esperado) = valor_a_caso(hook, v);
        if !a_entorno_de_rust(&mut caso) {
            no_comparables += 1;
            continue;
        }
        let obtenido = ejecutar(&caso);
        if let Err(e) = comparar(&caso, &esperado, &obtenido) {
            fallos.push(format!("[{hook}/{}] {e}", caso.nombre));
        }
    }
    (fallos, lista.len(), no_comparables)
}

/// Lleva el entorno de Node de cada llamada al texto con el mismo efecto en Rust; `false` si
/// algún valor no tiene equivalente (el caso no es comparable).
fn a_entorno_de_rust(caso: &mut Caso) -> bool {
    use engram_motor::catalogo::entorno_de_node::{traducir, Traduccion};
    for llamada in &mut caso.llamadas {
        for (k, v) in &mut llamada.env {
            match traducir(k, v) {
                Traduccion::Texto(t) => *v = t,
                Traduccion::NoComparable => return false,
            }
        }
    }
    true
}
