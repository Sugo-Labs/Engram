//! Frontera de E/S de los umbrales orgánicos: leer los anclajes del embebedor activo y derivar
//! de ellos los umbrales del recall (porte de `src/organic-config.js`), y ESCRIBIR el fichero de
//! anclajes que mide [`super::medir_anclajes`] (porte de `writeAnchors` de `src/anchors.js`).
//!
//! [`super::umbrales_organicos`] es PURO (solo fórmula). Aquí vive la parte impura que no puede
//! serlo: leer `data/anchors-<backend>.json` (que mide la orden de medición de anclajes) y
//! derivar de él los umbrales. Lector y escritor comparten UNA definición de la forma del fichero
//! ([`Anclajes`], las claves `CLAVE_*` y [`resumen_a_valor`]/[`resumen_de`]): si el fichero
//! cambia de forma, cambia aquí y los dos lados la siguen.
//!
//! Precedencia de fuentes: primero el anclaje MEDIDO por esta máquina (`anchors-<backend>.json`,
//! escala de SU corpus real); si no existe (clon limpio: corpus vacío, aún no se puede medir) cae
//! al SEED canónico versionado (`anchors-<backend>.default.json`, escala del MODELO, válida
//! desde el minuto cero). Sin ninguno devuelve `None` y quien llama cae a su default. El seed
//! evita que el fail-safe sea «a la escala VIEJA» tras cambiar de embebedor (con Qwen los
//! defaults de e5 matan el recall: la base de 0,55 queda por debajo del ruido p95 y el
//! «estricto» de 0,90 es inalcanzable).
//!
//! Dos clases de consumidor, y de ahí que haya dos puertas: el RECALL es opt-in por
//! `ENGRAM_ORGANIC_THRESHOLDS` ([`umbrales_organicos`]) porque ahí cambiar el umbral es tuning a
//! medir; el grafo, los diales del canario y las bandas del analizador son CORRECCIÓN (un corte
//! mal escalado colapsa el grafo o deja ciego al canario) y no van detrás del flag
//! ([`umbrales_del_backend`], [`diales_del_hook`], [`bandas_del_backend`]).
//!
//! Memoizado por (carpeta, backend) durante la vida del proceso: leer el JSON y derivar es
//! estable (los anclajes solo cambian al re-medir, que es una orden aparte). Los fallos de
//! lectura se memorizan como «sin umbrales», igual que Node.
//!
//! Anclajes CORTOS (A1c/A2c, medidos con consultas cortas): los cortes del `recall` cuelgan de
//! ellos y el resto de consumidores (hook, canario, grafo, escritura) de los largos de siempre.
//! Un fichero MEDIDO antiguo sin los campos cortos sigue valiendo: sus cortos se toman del SEMILLA
//! del mismo backend. Por qué del semilla y no de «sin cortos»: el ruido de una consulta corta
//! depende del MODELO (su escala de coseno) mucho más que del corpus, y el semilla es justo la
//! escala del modelo; caer a los largos reintroduciría el umbral demasiado alto que los cortos
//! corrigen. Un fichero con los cortos presentes pero incompletos queda inválido (como A3).
//!
//! Divergencia aceptada con Node: un fichero de anclajes al que le falte algún percentil se
//! descarta (se pasa al siguiente candidato); Node derivaría con `undefined` y propagaría
//! `NaN`. Ninguna medición real produce esa forma.
//!
//! Puerta pública: [`organico_activo`], [`backend_activo`], [`umbrales_del_backend`],
//! [`umbrales_organicos`], [`diales_del_hook`], [`bandas_del_backend`],
//! [`reiniciar_cache`], [`DialesDelHook`], [`umbral_de_aristas_sellado`],
//! [`UMBRAL_ARISTAS_DE_RESERVA`], [`fichero_medido`], [`anclaje_en_uso`], [`Anclajes`], [`escribir_anclajes`].
//! Los diales del hook y las bandas del canario NO leen los cortos: ver [`diales_del_hook`].

use super::umbrales_organicos::Separacion;
use super::umbrales_organicos::{
    bandas_de_similitud, derivar_umbrales, AnclajesCortos, BandaDeSimilitud, Resumen, Umbrales,
};
#[cfg(test)]
use super::umbrales_organicos::{CORTE_RELATIVO, MARGEN_SOBRE_EL_RUIDO_CORTO};
use crate::config::Config;
use crate::json::{escribir_sangrado, leer, objeto, Valor};
use crate::lectura_acotada::{leer_texto_laxo, TOPE_CONFIGURACION};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

/// Backend por defecto cuando el entorno no fija otro.
pub(crate) const BACKEND_POR_DEFECTO: &str = "qwen-gguf";

type Memoria = Mutex<HashMap<(PathBuf, String), Option<Umbrales>>>;

/// Lecturas de un fichero de anclajes que fallaron por E/S (distinto de «no existe»): permisos,
/// disco, bloqueo. Para `health`: un valor distinto de cero explica por qué el recall cae al seed
/// o a las constantes aunque el fichero esté ahí.
static LECTURAS_FALLIDAS: AtomicU64 = AtomicU64::new(0);

/// Lecturas de anclajes que fallaron por E/S en este proceso.
pub fn lecturas_fallidas() -> u64 {
    LECTURAS_FALLIDAS.load(Ordering::Relaxed)
}

fn memoria() -> &'static Memoria {
    static M: OnceLock<Memoria> = OnceLock::new();
    M.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Los tres diales del carril hook/canario derivados del backend activo.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DialesDelHook {
    /// Umbral de inyección del hook = `base` (p95 del ruido).
    pub umbral: f64,
    /// Umbral «fuerte» del filtro dinámico.
    pub umbral_fuerte: f64,
    /// Umbral de ruido del filtro dinámico.
    pub umbral_ruido: f64,
}

/// ¿Está el modo orgánico activado por el entorno? Solo `1` o `true` EXACTOS (sin recortar ni
/// mayúsculas): es un flag fail-safe apagado y cualquier otra cosa lo deja apagado.
pub fn organico_activo(entorno: &Config) -> bool {
    matches!(
        entorno.texto("ENGRAM_ORGANIC_THRESHOLDS"),
        Some("1" | "true")
    )
}

/// Backend de embeddings activo. Espejo del nombre que fija el embebedor, leído aquí directo del
/// entorno para NO arrastrar el grafo del modelo dentro del núcleo que importa todo. Vacío o
/// ausente cae al backend por defecto (`||` de JavaScript).
pub fn backend_activo(entorno: &Config) -> String {
    entorno
        .texto("ENGRAM_EMBEDDING_BACKEND")
        .filter(|b| !b.is_empty())
        .unwrap_or(BACKEND_POR_DEFECTO)
        .to_string()
}

/// Claves del fichero de anclajes: ruido (A1), relevante (A2) y relacionado (A3).
const CLAVE_A1: &str = "A1_ruido";
const CLAVE_A2: &str = "A2_relevante";
const CLAVE_A3: &str = "A3_relacionado";
/// A1c: consulta corta frente a memorias no relacionadas.
const CLAVE_A1C: &str = "A1c_ruido_corto";
/// A2c: prefijo corto de la lección frente a su propio trigger.
const CLAVE_A2C: &str = "A2c_relevante_corto";

/// Un resumen completo (`mean`, `p10`, `p50`, `p90`, `p95`, `p99`, todos numéricos).
pub fn resumen_de(v: &Valor) -> Option<Resumen> {
    let n = |c: &str| v.campo(c).and_then(Valor::como_numero);
    Some(Resumen {
        media: n("mean")?,
        p10: n("p10")?,
        p50: n("p50")?,
        p90: n("p90")?,
        p95: n("p95")?,
        p99: n("p99")?,
    })
}

/// La forma en disco de un [`Resumen`] (inversa de [`resumen_de`]): el orden de las claves es el
/// de `summarize` de Node. Un `NaN` (distribución vacía) sale como `null`, como `JSON.stringify`.
pub fn resumen_a_valor(r: &Resumen) -> Valor {
    objeto([
        ("mean", Valor::Numero(r.media)),
        ("p10", Valor::Numero(r.p10)),
        ("p50", Valor::Numero(r.p50)),
        ("p90", Valor::Numero(r.p90)),
        ("p95", Valor::Numero(r.p95)),
        ("p99", Valor::Numero(r.p99)),
    ])
}

/// Anclajes MEDIDOS del embebedor activo: la forma completa del fichero `anchors-<backend>.json`
/// que escribe la orden de medición. El lector solo necesita A1-A3 (los ficheros semilla no
/// traen el resto); el escritor los emite todos, para que quien lee el JSON a mano vea el margen.
#[derive(Debug, Clone, PartialEq)]
pub struct Anclajes {
    /// Backend medido (nombre del fichero y campo `backend`).
    pub backend: String,
    /// Memorias de la muestra.
    pub n: usize,
    /// A1: suelo de ruido (pares aleatorios trigger-trigger).
    pub a1: Resumen,
    /// A2: banda relevante (lección como consulta frente a su propio trigger).
    pub a2: Resumen,
    /// A3: relacionado (vecino más cercano trigger-trigger).
    pub a3: Resumen,
    /// ¿La mediana de A2 supera el p95 de A1? Sin ello los anclajes de lectura no son fiables.
    pub separabilidad: Separacion,
    /// Lo mismo para el lado de escritura (A3 frente a A1).
    pub separabilidad_escritura: Separacion,
    /// A1c y A2c: de ellos cuelgan los cortes del `recall`.
    pub cortos: AnclajesCortos,
    /// ¿Separan los cortos? (A2c.p50 frente a A1c.p95).
    pub separabilidad_corta: Separacion,
}

/// Nota fija del fichero (el texto de Node): dice por qué no lleva sello de tiempo.
const NOTA: &str =
    "F1 mesa umbrales-organicos: anclajes auto-medidos (sin reloj inyectable → estampar fuera)";

fn separacion_a_valor(s: &Separacion) -> Valor {
    objeto([
        ("separable", Valor::Booleano(s.separable)),
        ("margin", Valor::Numero(s.margen)),
    ])
}

impl Anclajes {
    /// El objeto JSON del fichero, con el orden de claves de `measureAnchors`.
    pub fn a_valor(&self) -> Valor {
        objeto([
            ("backend", Valor::Texto(self.backend.clone())),
            ("n", Valor::Numero(self.n as f64)),
            ("note", Valor::Texto(NOTA.to_owned())),
            (CLAVE_A1, resumen_a_valor(&self.a1)),
            (CLAVE_A2, resumen_a_valor(&self.a2)),
            (CLAVE_A3, resumen_a_valor(&self.a3)),
            (CLAVE_A1C, resumen_a_valor(&self.cortos.a1c)),
            (CLAVE_A2C, resumen_a_valor(&self.cortos.a2c)),
            (
                "frontera_natural",
                objeto([
                    ("entre_A1p95", Valor::Numero(self.a1.p95)),
                    ("y_A2p50", Valor::Numero(self.a2.p50)),
                ]),
            ),
            ("separabilidad", separacion_a_valor(&self.separabilidad)),
            (
                "separabilidad_write",
                separacion_a_valor(&self.separabilidad_escritura),
            ),
            (
                "separabilidad_corta",
                separacion_a_valor(&self.separabilidad_corta),
            ),
        ])
    }
}

/// Escribe `anchors-<backend>.json` en la carpeta de anclajes `dir` (`<raíz>/data`) y devuelve la
/// ruta. La escritura es atómica (temporal y renombrado): el demonio puede estar leyendo el
/// fichero y nunca debe ver medio JSON, y un corte a mitad no deja unos anclajes truncados que el
/// lector descartaría en silencio, cayendo al seed. Crea la carpeta si falta (Node reventaba).
///
/// La caché del lector NO se invalida: es de proceso y los anclajes solo se releen al arrancar
/// (la orden de medición vive en su propio proceso corto).
///
/// # Errors
/// El de disco al crear la carpeta o escribir el fichero.
pub fn escribir_anclajes(dir: &Path, a: &Anclajes) -> std::io::Result<PathBuf> {
    let texto = escribir_sangrado(&a.a_valor()).map_err(std::io::Error::other)?;
    std::fs::create_dir_all(dir)?;
    let destino = dir.join(fichero_medido(&a.backend));
    crate::escritura_atomica::escribir(&destino, texto.as_bytes())?;
    Ok(destino)
}

/// Lo que trae un fichero de anclajes, ya validado.
struct Leido {
    a1: Resumen,
    a2: Resumen,
    a3: Option<Resumen>,
    cortos: Option<AnclajesCortos>,
}

/// Un campo opcional que, si está, debe ser un resumen completo: ausente o `null` es `Ok(None)` y
/// presente pero incompleto es `Err` (invalida el fichero entero).
fn resumen_opcional(a: &Valor, clave: &str) -> Result<Option<Resumen>, ()> {
    match a.campo(clave) {
        None | Some(Valor::Nulo) => Ok(None),
        Some(v) => resumen_de(v).map(Some).ok_or(()),
    }
}

/// Lee y valida un fichero de anclajes. `Ok(None)` si falta, no es JSON o no tiene la forma
/// esperada (un veredicto estable: no cambia hasta que alguien reescriba el fichero) y `Err(())`
/// si la lectura falló por E/S (transitorio: se cuenta en [`lecturas_fallidas`] y quien llama NO
/// debe memorizar la ausencia).
/// A3 (escritura trigger-trigger) es opcional: sin él se cae a A2, que es el comportamiento previo
/// (cero regresión para ficheros antiguos); un A3 presente pero incompleto invalida el fichero.
/// Con los cortos igual: los dos o ninguno, y uno solo o incompleto invalida el fichero.
fn leer_fichero(ruta: &Path) -> Result<Option<Leido>, ()> {
    let texto = match leer_texto_laxo(ruta, TOPE_CONFIGURACION) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => {
            LECTURAS_FALLIDAS.fetch_add(1, Ordering::Relaxed);
            return Err(());
        }
    };
    Ok(interpretar_fichero(&texto))
}

/// La parte pura de [`leer_fichero`]: del texto a los anclajes validados.
fn interpretar_fichero(texto: &str) -> Option<Leido> {
    let a = leer(texto).ok()?;
    let a1 = resumen_de(a.campo(CLAVE_A1)?)?;
    let a2 = resumen_de(a.campo(CLAVE_A2)?)?;
    let a3 = resumen_opcional(&a, CLAVE_A3).ok()?;
    let cortos = match (
        resumen_opcional(&a, CLAVE_A1C).ok()?,
        resumen_opcional(&a, CLAVE_A2C).ok()?,
    ) {
        (Some(a1c), Some(a2c)) => Some(AnclajesCortos { a1c, a2c }),
        (None, None) => None,
        _ => return None,
    };
    Some(Leido { a1, a2, a3, cortos })
}

/// Umbrales derivados de los anclajes de un backend ESPECÍFICO, o `None` si no hay fichero. NO
/// está gateado por el flag: lo usan los consumidores donde el corte es de CORRECCIÓN (el tejido
/// del grafo debe casar con el backend del CORPUS, los vectores GUARDADOS, no con el entorno
/// activo). `dir` es la carpeta de anclajes (`<raíz>/data`). El medido gana al seed; el primer
/// fichero válido manda.
pub fn umbrales_del_backend(backend: &str, dir: &Path) -> Option<Umbrales> {
    if backend.is_empty() {
        return None;
    }
    let clave = (dir.to_path_buf(), backend.to_string());
    // Un cerrojo envenenado solo significa que otro hilo cayó con la memoria a medias: se lee
    // el valor igualmente (es una caché, no un invariante).
    let cerrar = || memoria().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(ya) = cerrar().get(&clave) {
        return *ya;
    }
    // La E/S va FUERA del cerrojo: es global y lo comparten todos los backends y carpetas, y un
    // disco lento no debe frenar a los demás lectores. Dos hilos que lleguen a la vez leen dos
    // veces el mismo fichero y guardan el mismo valor: inofensivo.
    let fuente = fuente_en_uso(backend, dir);
    let t = fuente.en_uso.map(|(_, t)| t);
    // Un fallo de E/S no se memoriza: la ausencia sería para toda la vida del proceso por un
    // error que quizá era pasajero (bloqueo, antivirus). Solo «no existe» o «mal formado» lo son.
    if !fuente.fallo_de_es {
        cerrar().insert(clave, t);
    }
    t
}

/// La fuente de anclajes en uso y si alguna lectura falló por E/S al buscarla.
struct Fuente {
    en_uso: Option<(String, Umbrales)>,
    fallo_de_es: bool,
}

/// El primer anclaje válido de `backend` (el medido y, si no, el semilla) con sus umbrales. Una
/// sola regla de «qué anclaje está en uso» para quien deriva y para quien lo informa.
///
/// Los cortos de un fichero que no los trae (un medido anterior a los anclajes cortos) salen del
/// semilla del backend; ver la cabecera del módulo.
fn fuente_en_uso(backend: &str, dir: &Path) -> Fuente {
    let semilla = fichero_semilla(backend);
    let mut fallo_de_es = false;
    let mut hallado = None;
    for nombre in [fichero_medido(backend), semilla.clone()] {
        match leer_fichero(&dir.join(&nombre)) {
            Ok(Some(l)) => {
                hallado = Some((nombre, l));
                break;
            }
            Ok(None) => {}
            Err(()) => fallo_de_es = true,
        }
    }
    let en_uso = hallado.map(|(nombre, l)| {
        let cortos = l
            .cortos
            .or_else(|| match leer_fichero(&dir.join(&semilla)) {
                Ok(s) => s.and_then(|s| s.cortos),
                Err(()) => {
                    fallo_de_es = true;
                    None
                }
            });
        (
            nombre,
            derivar_umbrales(&l.a1, &l.a2, l.a3.as_ref(), cortos.as_ref()),
        )
    });
    Fuente {
        en_uso,
        fallo_de_es,
    }
}

/// Nombre del fichero de anclajes que el recall USA para `backend` en `dir` (`<raíz>/data`): el
/// medido o, si no hay, el semilla; `None` si ninguno es válido. Lo consulta la salud en vez de
/// mirar un fichero por su cuenta: si solo miraba el medido, avisaba de «sin anclajes» con el
/// semilla en uso. Lee del disco, sin la caché de [`umbrales_del_backend`].
pub fn anclaje_en_uso(backend: &str, dir: &Path) -> Option<String> {
    if backend.is_empty() {
        return None;
    }
    fuente_en_uso(backend, dir).en_uso.map(|(nombre, _)| nombre)
}

/// Nombre del anclaje SEMILLA de `backend` (versionado con el producto; el instalador lo
/// materializa en `data/` si falta, ver `instalador::datos_producto`).
pub fn fichero_semilla(backend: &str) -> String {
    format!("anchors-{backend}.default.json")
}

/// Nombre del anclaje MEDIDO por esta máquina para `backend` (el que escribe la orden de medición
/// y el que `health` exige con el modo orgánico encendido).
pub fn fichero_medido(backend: &str) -> String {
    format!("anchors-{backend}.json")
}

/// Corte semántico de reserva cuando el backend sellado no tiene anclajes (e5 clásico, como Node).
pub const UMBRAL_ARISTAS_DE_RESERVA: f64 = 0.82;

/// Corte de las aristas semánticas para retejer el grafo: el del backend SELLADO en el corpus
/// (`sellado`, el `embed_backend` de `corpus_meta`), con [`UMBRAL_ARISTAS_DE_RESERVA`] si no hay
/// sello, carpeta de anclajes o anclajes de ese backend (`buildSemanticEdges` sin `threshold`).
///
/// Es de CORRECCIÓN y no de preferencia: debe casar con los vectores GUARDADOS, no con el
/// embebedor del entorno. Un corte de otra escala colapsa el grafo (en Node, el 0,82 de e5 sobre
/// vectores de Qwen dejó unas 1426 aristas en 5). Dueño único para el cierre del demonio y la
/// herramienta `repair`.
pub fn umbral_de_aristas_sellado(sellado: Option<&str>, dir: Option<&Path>) -> f64 {
    sellado
        .zip(dir)
        .and_then(|(b, d)| umbrales_del_backend(b, d))
        .map_or(UMBRAL_ARISTAS_DE_RESERVA, |u| u.aristas_semanticas)
}

/// Umbrales ORGÁNICOS del embebedor ACTIVO, o `None` si el flag está apagado o no hay anclajes.
/// Lo usa el RECALL, donde cambiar el umbral es tuning a medir antes de volverlo default.
pub fn umbrales_organicos(entorno: &Config, dir: &Path) -> Option<Umbrales> {
    if !organico_activo(entorno) {
        return None;
    }
    umbrales_del_backend(&backend_activo(entorno), dir)
}

/// Defaults de los tres diales del hook/canario derivados del backend ACTIVO, o `None` sin
/// anclajes. NO gateado por el flag: bajo un embebedor nuevo el umbral de e5 (0,78/0,85/0,80) no
/// es tuning sino CEGUERA (lo relevante de Qwen ronda 0,64, por debajo de 0,78: el canario no
/// mediría nada). El umbral de inyección es `base` (p95 del ruido), el mismo suelo que el recall
/// por defecto, y conserva la jerarquía inyección < ruido < fuerte de e5.
///
/// DESACOPLADO del `recall` a propósito: los tres diales salen de los campos de los anclajes
/// LARGOS (`Umbrales::base`, `umbral_fuerte`, `umbral_ruido`), que no cambian con los cortos; el
/// suelo del `recall` es `Umbrales::recall`, otro campo. Recalibrar el `recall` con consultas
/// cortas no debe mover lo que el hook inyecta (el hook compara contra el texto largo del turno).
/// Lo fija la prueba `el_hook_y_las_bandas_no_se_mueven_con_los_cortos`.
pub fn diales_del_hook(entorno: &Config, dir: &Path) -> Option<DialesDelHook> {
    let t = umbrales_del_backend(&backend_activo(entorno), dir)?;
    Some(DialesDelHook {
        umbral: t.base,
        umbral_fuerte: t.umbral_fuerte,
        umbral_ruido: t.umbral_ruido,
    })
}

/// Bandas de similitud del analizador del canario derivadas de los anclajes del backend ACTIVO.
/// NO gateado por el flag: un analizador con cubos en escala vieja deja ciega la telemetría que
/// decide el empuje automático. `None` sin anclajes (el llamador usa su lista fija de e5) o si la
/// derivación no da ni un cubo. Como los diales del hook, NO se mueve con los anclajes cortos.
pub fn bandas_del_backend(entorno: &Config, dir: &Path) -> Option<Vec<BandaDeSimilitud>> {
    let t = umbrales_del_backend(&backend_activo(entorno), dir)?;
    let bandas = bandas_de_similitud(&t);
    (!bandas.is_empty()).then_some(bandas)
}

/// Vacía la memoria. Solo para pruebas que cambian ficheros entre casos; no usar en producción.
pub fn reiniciar_cache() {
    memoria().lock().unwrap_or_else(|e| e.into_inner()).clear();
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn carpeta(nombre: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("engram-anclajes-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::create_dir_all(&d);
        d
    }

    const COMPLETO: &str = r#"{"A1_ruido":{"mean":0.3,"p10":0.1,"p50":0.3,"p90":0.5,"p95":0.55,"p99":0.6},
        "A2_relevante":{"mean":0.6,"p10":0.4,"p50":0.6,"p90":0.7,"p95":0.75,"p99":0.8}}"#;

    #[test]
    fn el_medido_gana_al_seed_y_se_memoriza() {
        let d = carpeta("medido");
        let _ = std::fs::write(d.join("anchors-b.default.json"), COMPLETO);
        let seed = umbrales_del_backend("b", &d).map(|t| t.base);
        assert_eq!(seed, Some(0.55));
        // Aunque aparezca un medido después, la caché manda hasta reiniciarla.
        let _ = std::fs::write(d.join("anchors-b.json"), COMPLETO.replace("0.55", "0.56"));
        assert_eq!(umbrales_del_backend("b", &d).map(|t| t.base), Some(0.55));
        reiniciar_cache();
        assert_eq!(umbrales_del_backend("b", &d).map(|t| t.base), Some(0.56));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn el_anclaje_en_uso_es_el_medido_y_si_no_el_semilla() {
        let d = carpeta("en-uso");
        assert_eq!(anclaje_en_uso("u", &d), None);
        let _ = std::fs::write(d.join("anchors-u.default.json"), COMPLETO);
        assert_eq!(
            anclaje_en_uso("u", &d).as_deref(),
            Some("anchors-u.default.json")
        );
        // Un medido corrupto no cuenta: el recall cae al semilla.
        let _ = std::fs::write(d.join("anchors-u.json"), "{");
        assert_eq!(
            anclaje_en_uso("u", &d).as_deref(),
            Some("anchors-u.default.json")
        );
        let _ = std::fs::write(d.join("anchors-u.json"), COMPLETO);
        assert_eq!(anclaje_en_uso("u", &d).as_deref(), Some("anchors-u.json"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn sin_ficheros_o_corruptos_no_hay_umbrales() {
        let d = carpeta("vacio");
        assert_eq!(umbrales_del_backend("x", &d), None);
        let _ = std::fs::write(d.join("anchors-y.json"), "{");
        assert_eq!(umbrales_del_backend("y", &d), None);
        assert_eq!(umbrales_del_backend("", &d), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    fn resumen(base: f64) -> Resumen {
        Resumen {
            media: base,
            p10: base - 0.1,
            p50: base,
            p90: base + 0.1,
            p95: base + 0.15,
            p99: base + 0.2,
        }
    }

    fn medidos(a3: Resumen) -> Anclajes {
        Anclajes {
            backend: "w".to_owned(),
            n: 7,
            a1: resumen(0.3),
            a2: resumen(0.6),
            a3,
            separabilidad: Separacion {
                separable: true,
                margen: 0.15,
            },
            separabilidad_escritura: Separacion {
                separable: true,
                margen: 0.25,
            },
            cortos: AnclajesCortos {
                a1c: resumen(0.2),
                a2c: resumen(0.45),
            },
            separabilidad_corta: Separacion {
                separable: true,
                margen: 0.1,
            },
        }
    }

    #[test]
    fn lo_escrito_lo_lee_el_lector_y_la_escritura_es_sangrada() {
        let d = carpeta("escribir");
        let ruta = escribir_anclajes(&d, &medidos(resumen(0.5))).unwrap();
        assert_eq!(ruta, d.join("anchors-w.json"));
        let texto = std::fs::read_to_string(&ruta).unwrap();
        assert!(
            texto.starts_with(
                "{
  \"backend\": \"w\",
  \"n\": 7,"
            ),
            "{texto}"
        );
        // El lector deriva de A1 (ruido) y A3 (escritura): el orden de claves no importa, la forma sí.
        let t = umbrales_del_backend("w", &d).unwrap();
        assert_eq!(t.base, 0.3 + 0.15);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn una_distribucion_vacia_se_escribe_como_null_y_el_lector_descarta_el_fichero() {
        let d = carpeta("nan");
        let vacia = resumen(f64::NAN);
        let ruta = escribir_anclajes(&d, &medidos(vacia)).unwrap();
        assert!(std::fs::read_to_string(&ruta)
            .unwrap()
            .contains("\"mean\": null"));
        reiniciar_cache();
        assert_eq!(umbrales_del_backend("w", &d), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn el_flag_es_exacto() {
        let con = |v: &str| Config::desde_pares([("ENGRAM_ORGANIC_THRESHOLDS", v)]);
        assert!(organico_activo(&con("1")) && organico_activo(&con("true")));
        assert!(!organico_activo(&con("TRUE")) && !organico_activo(&con(" 1")));
        assert!(!organico_activo(&Config::desde_pares::<
            [(&str, &str); 0],
            _,
            _,
        >([])));
    }

    /// Un fichero a mano con A1/A2 fijos y, si se piden, los cortos A1c/A2c.
    fn fichero(con_cortos: Option<(&str, &str)>) -> String {
        let cortos = con_cortos.map_or_else(String::new, |(a1c, a2c)| {
            format!(r#","A1c_ruido_corto":{a1c},"A2c_relevante_corto":{a2c}"#)
        });
        let abierto = COMPLETO.trim_end().strip_suffix('}').unwrap_or(COMPLETO);
        format!("{abierto}{cortos}}}")
    }

    const A1C: &str = r#"{"mean":0.3,"p10":0.2,"p50":0.3,"p90":0.38,"p95":0.43,"p99":0.5}"#;
    const A2C: &str = r#"{"mean":0.56,"p10":0.4,"p50":0.56,"p90":0.7,"p95":0.74,"p99":0.8}"#;

    #[test]
    fn el_recall_deriva_de_los_cortos_medidos_y_lo_escrito_se_lee_de_vuelta() {
        let d = carpeta("cortos");
        escribir_anclajes(&d, &medidos(resumen(0.5))).unwrap();
        let t = umbrales_del_backend("w", &d).unwrap();
        // A1c.p95 = 0,2 + 0,15 y el margen del recall.
        assert_eq!(t.recall.base, 0.35 + MARGEN_SOBRE_EL_RUIDO_CORTO);
        assert_eq!(t.recall.corte_relativo, Some(CORTE_RELATIVO));
        // Los largos de siempre no se mueven: la base del hook sigue siendo A1.p95.
        assert_eq!(t.base, 0.3 + 0.15);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn un_medido_antiguo_sin_cortos_toma_los_del_semilla() {
        let d = carpeta("sin-cortos");
        let _ = std::fs::write(d.join("anchors-s.default.json"), fichero(Some((A1C, A2C))));
        let _ = std::fs::write(d.join("anchors-s.json"), fichero(None));
        let t = umbrales_del_backend("s", &d).unwrap();
        assert_eq!(t.recall.base, 0.43 + MARGEN_SOBRE_EL_RUIDO_CORTO);
        // Sin cortos en NINGUNO de los dos: comportamiento antiguo, sin corte relativo.
        // (Otro backend en vez de `reiniciar_cache`: la memoria es global y vaciarla desde aquí
        // alimenta el flake de `el_medido_gana_al_seed_y_se_memoriza`.)
        let _ = std::fs::write(d.join("anchors-s2.default.json"), fichero(None));
        let t = umbrales_del_backend("s2", &d).unwrap();
        assert_eq!((t.recall.base, t.recall.corte_relativo), (0.55, None));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn unos_cortos_incompletos_invalidan_el_fichero() {
        let d = carpeta("cortos-rotos");
        // Solo A1c, o con un percentil de menos: el fichero no vale y no hay otro candidato.
        let _ = std::fs::write(d.join("anchors-r.json"), {
            let c = fichero(Some((A1C, A2C)));
            c.replace(r#","A2c_relevante_corto":"#, r#","otra":"#)
        });
        assert_eq!(umbrales_del_backend("r", &d), None);
        let _ = std::fs::write(
            d.join("anchors-q.json"),
            fichero(Some((r#"{"mean":0.3}"#, A2C))),
        );
        assert_eq!(umbrales_del_backend("q", &d), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// D-580: el hook y las bandas del canario NO se mueven con los anclajes cortos. Los valores
    /// son los que dan las fórmulas de siempre sobre A1/A2 (base = A1.p95, fuerte = A2.p90,
    /// ruido = A2.p50); si alguien reconecta el hook al bloque del `recall`, esta prueba cae.
    #[test]
    fn el_hook_y_las_bandas_no_se_mueven_con_los_cortos() {
        let entorno = Config::desde_pares([("ENGRAM_EMBEDDING_BACKEND", "h")]);
        let con = carpeta("hook-con");
        let sin = carpeta("hook-sin");
        let _ = std::fs::write(con.join("anchors-h.json"), fichero(Some((A1C, A2C))));
        let _ = std::fs::write(sin.join("anchors-h.json"), fichero(None));
        let esperado = Some(DialesDelHook {
            umbral: 0.55,
            umbral_fuerte: 0.7,
            umbral_ruido: 0.6,
        });
        assert_eq!(diales_del_hook(&entorno, &con), esperado);
        assert_eq!(diales_del_hook(&entorno, &sin), esperado);
        assert_eq!(
            bandas_del_backend(&entorno, &con),
            bandas_del_backend(&entorno, &sin)
        );
        // Y el recall SÍ cambia: es lo que se recalibra.
        let r = |d: &Path| umbrales_del_backend("h", d).unwrap().recall.base;
        assert_ne!(r(&con), r(&sin));
        let _ = std::fs::remove_dir_all(&con);
        let _ = std::fs::remove_dir_all(&sin);
    }
}
