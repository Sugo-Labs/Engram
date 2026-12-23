//! Banco común de las pruebas DIFERENCIALES de las órdenes de consola (solo `cargo test`).
//!
//! La otra mitad es `tests/datos/gen_consola.mjs`: ejecuta los `bin/*.js` de Node sobre bases
//! sintéticas y guarda en `consola_node.json` cada caso (argumentos de Node, reloj, código de
//! salida, stdout, stderr y, en las órdenes que escriben, el estado de las tablas después). Este
//! módulo lee ese fichero y monta las bases de cada caso con el código real de Rust (volcado de
//! Node reconstruido y MIGRADO con la puerta del almacén, como haría `Almacen::abrir` con un
//! fichero de verdad). Cada orden traduce los argumentos de Node a los suyos en su propia prueba.
//!
//! DIFERENCIA DELIBERADA CON NODE desde la 5.1.0 (guardas de las capas de preferencias): el bloque de
//! hooks que imprime `preparar` lleva, en `PreToolUse`, las herramientas de escritura y
//! `mcp__engram__set_preference` añadidas al matcher de los reflejos y, en `PostToolUse`, un matcher
//! `mcp__engram__get_preferences` que Node no tenía (sin ellas Claude Code no lanzaría el hook para un
//! `Write` y el freno no actuaría). Las ocho líneas afectadas de `consola_node.json` se editaron A
//! PROPÓSITO; no se regenera desde Node, que perdería el cambio.
//!
//! DIFERENCIA DELIBERADA CON NODE (qué carga cada gancho): la fila del coste de arranque con la
//! referencia dice «bajo demanda», porque ningún gancho la carga. Las salidas afectadas de
//! `consola_node.json` se editaron a propósito; NO se regeneran.

use std::io::Write;
use std::path::{Path, PathBuf};

use super::Entorno;
use crate::almacen::diferencial::estado::Estado;
use crate::almacen::diferencial::jugador::{fijar_reloj, reloj_del_arnes};
use crate::almacen::pruebas_comunes::{construir, leer_referencia, Carpeta};
use crate::almacen::{Almacen, ModoAlmacen, Opciones};
use crate::colores::Paleta;
use crate::herramientas::FuenteDeDocumento;
use crate::json::Valor;
use crate::recall::FuenteDeConsulta;

/// La forma común de una orden de consola con entorno (las de `consola::*`).
pub(crate) type OrdenDeConsola = fn(&[String], &Entorno<'_>, &mut dyn Write, &mut dyn Write) -> i32;

/// Ejecuta `orden` con `args` en un entorno de prueba: sin color, reloj fijo del arnés, zona UTC+2,
/// sin demonio y con la ruta por defecto de la instalación PROHIBIDA (la prueba pasa `--db`).
/// Devuelve código, stdout y stderr.
pub(crate) fn correr(
    orden: OrdenDeConsola,
    args: &[String],
    reloj: i64,
    documentos: &dyn FuenteDeDocumento,
    consultas: &dyn FuenteDeConsulta,
) -> (i32, String, String) {
    con_entorno_de_prueba(reloj, documentos, consultas, |entorno, out, err| {
        orden(args, entorno, out, err)
    })
}

/// Como [`correr`] para una orden cuya firma no es la común (la que recibe algo más que el
/// entorno): `orden` arma su llamada con el entorno de prueba y los flujos.
pub(crate) fn con_entorno_de_prueba(
    reloj: i64,
    documentos: &dyn FuenteDeDocumento,
    consultas: &dyn FuenteDeConsulta,
    orden: impl FnOnce(&Entorno<'_>, &mut dyn Write, &mut dyn Write) -> i32,
) -> (i32, String, String) {
    let vacia = crate::config::Config::desde_pares::<[(&str, &str); 0], &str, &str>([]);
    con_config_de_prueba(&vacia, reloj, documentos, consultas, orden)
}

/// Como [`con_entorno_de_prueba`] con la configuración que pida la prueba (el directorio
/// personal de las órdenes que leen el `~/.claude`, por ejemplo).
pub(crate) fn con_config_de_prueba(
    config: &crate::config::Config,
    reloj: i64,
    documentos: &dyn FuenteDeDocumento,
    consultas: &dyn FuenteDeConsulta,
    orden: impl FnOnce(&Entorno<'_>, &mut dyn Write, &mut dyn Write) -> i32,
) -> (i32, String, String) {
    montar(config, &|| None, reloj, documentos, consultas, orden)
}

/// Como [`con_config_de_prueba`] para las órdenes que escriben en la instalación (anclajes,
/// `.env`, modelo): su carpeta de datos es `<raiz>/data` de una raíz temporal de la prueba, así
/// que ninguna toca la instalación real.
pub(crate) fn con_raiz_de_prueba(
    config: &crate::config::Config,
    raiz: &Path,
    reloj: i64,
    documentos: &dyn FuenteDeDocumento,
    consultas: &dyn FuenteDeConsulta,
    orden: impl FnOnce(&Entorno<'_>, &mut dyn Write, &mut dyn Write) -> i32,
) -> (i32, String, String) {
    let datos = crate::rutas::datos_de(raiz);
    montar(
        config,
        &|| Some(datos.clone()),
        reloj,
        documentos,
        consultas,
        orden,
    )
}

/// El entorno de prueba común: lo único que varía entre las variantes públicas es la carpeta de
/// datos.
fn montar(
    config: &crate::config::Config,
    dir_datos: &dyn Fn() -> Option<PathBuf>,
    reloj: i64,
    documentos: &dyn FuenteDeDocumento,
    consultas: &dyn FuenteDeConsulta,
    orden: impl FnOnce(&Entorno<'_>, &mut dyn Write, &mut dyn Write) -> i32,
) -> (i32, String, String) {
    fijar_reloj(reloj);
    let por_defecto = || Err::<PathBuf, String>("ruta por defecto".to_owned());
    let vivo = |_: &Path| false;
    let entorno = Entorno {
        config,
        paleta: Paleta::SIN_COLOR,
        ruta_por_defecto: &por_defecto,
        demonio_vivo: &vivo,
        dir_datos,
        reloj: reloj_del_arnes,
        zona: crate::compat_js::ZonaHoraria::Fija { minutos: 120 },
        umbrales_organicos: &|| None,
        documentos,
        consultas,
        ttl_handoff_ms: 14.0 * 86_400_000.0,
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let c = orden(&entorno, &mut out, &mut err);
    (
        c,
        String::from_utf8(out).expect("stdout en UTF-8"),
        String::from_utf8(err).expect("stderr en UTF-8"),
    )
}

/// El estado de las tablas de la base de `ruta`, leída en solo lectura.
pub(crate) fn estado_de(ruta: &Path) -> Estado {
    let mut o = Opciones::nuevas(ruta);
    o.modo = ModoAlmacen::SoloLectura;
    let (a, _) = Almacen::abrir(o).expect("la base abre");
    Estado::de_almacen(&a).expect("el estado se lee")
}

/// Estado de `ruta` tras un reindexado, con la divergencia de las fechas del reindexado igualada
/// si es la única en `memories` (`almacen::diferencial::emulacion`): las memorias reindexadas son
/// las `hechas` primeras del orden del reindexado (el orden no cambia al reindexar: la fila no se
/// toca) y `reloj` es la hora de la orden.
pub(crate) fn estado_tras_reindexar(
    ruta: &Path,
    node: &Estado,
    hechas: usize,
    reloj: i64,
) -> Estado {
    let mut o = Opciones::nuevas(ruta);
    o.modo = ModoAlmacen::SoloLectura;
    let (mut a, _) = Almacen::abrir(o).expect("la base abre");
    let mut rust = Estado::de_almacen(&a).expect("el estado se lee");
    let reindexadas: Vec<_> = super::reindexar::memorias_a_reindexar(&mut a)
        .expect("las memorias a reindexar se leen")
        .into_iter()
        .take(hechas)
        .map(|(id, _, _)| id)
        .collect();
    drop(a);
    let c = crate::almacen::pruebas_comunes::abrir(ruta);
    crate::almacen::diferencial::emulacion::igualar_fechas_del_reindexado(
        node,
        &mut rust,
        &c,
        &reindexadas,
        reloj,
    )
    .expect("la emulación corre");
    rust
}

/// Memorias reembebidas según la ÚLTIMA línea de progreso de la salida (`… N/T` tras el último
/// retorno de carro, el formato de las dos órdenes que reindexan); 0 si no hubo progreso.
pub(crate) fn reindexadas_en(salida: &str) -> usize {
    let Some((_, linea)) = salida.rsplit_once('\r') else {
        return 0;
    };
    let antes = linea.split_once('/').map_or("", |(a, _)| a);
    let digitos: String = antes
        .chars()
        .rev()
        .take_while(char::is_ascii_digit)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    digitos.parse().unwrap_or(0)
}

/// Un caso de Node.
pub(crate) struct Caso {
    pub nombre: String,
    pub base: Option<String>,
    pub genoma: String,
    pub args: Vec<String>,
    pub reloj: i64,
    pub codigo: i32,
    pub stdout: String,
    pub stderr: String,
    pub estado: Option<Valor>,
    /// Ficheros que el caso necesita en disco: (ruta relativa, contenido, mtime en ms).
    pub archivos: Vec<(String, String, i64)>,
    /// Anclajes sintéticos del embebedor (JSON), si el caso los lleva.
    pub anclajes: Option<String>,
    /// Variables de entorno del script de Node (clave, valor).
    pub env: Vec<(String, String)>,
    /// Lo que Node vio: carpeta del caso, directorio de trabajo y carpeta de transcripts de ese
    /// directorio. Las órdenes que imprimen rutas o nombres de workspace los reproducen para que
    /// la salida coincida byte a byte.
    pub rutas: Rutas,
    /// Diario del pulso antes de la ejecución, si el caso partía de uno.
    pub diario_previo: Option<String>,
    /// Diario del pulso tras la ejecución de Node (`None`: no existía).
    pub diario: Option<String>,
    /// Ficheros de la RAÍZ de la instalación que el caso tenía antes de ejecutar (ruta, contenido).
    pub raiz_previa: Vec<(String, String)>,
    /// Ficheros de la raíz que el caso pidió capturar tras ejecutar (ruta, contenido; `None`: no
    /// existían).
    pub raiz_tras: Vec<(String, Option<String>)>,
    /// Copias `<base>.bak-*` que Node dejó junto a la base (con `@@base` por la ruta), en orden.
    pub copias: Vec<String>,
    /// Nombre bajo el que el caso congela la base como corpus de `evaluar`
    /// (`tests/fixtures/<nombre>`), si lo hace.
    pub corpus_congelado: Option<String>,
    /// Ficheros que `tests/fixtures/` tenía tras la ejecución de Node: (nombre, contenido). Las
    /// bases (`.db`) constan solo por el nombre (contenido `None`).
    pub fixtures_tras: Vec<(String, Option<String>)>,
}

/// Rutas de un caso. El oráculo no guarda ninguna ruta de la máquina que lo generó (ver
/// `marcadores`): solo el nombre de la carpeta de trabajo, RELATIVO a la carpeta del caso.
#[derive(Default, Clone)]
pub(crate) struct Rutas {
    pub cwd: String,
}

/// El fichero de referencia entero.
pub(crate) struct Banco(Valor);

impl Banco {
    /// Lee `consola_node.json` (si falta, el pánico dice cómo regenerarlo).
    pub(crate) fn cargar() -> Banco {
        Banco(leer_referencia("consola_node.json"))
    }

    /// Los casos de una orden (`orden` es la clave de `casos_consola.mjs`).
    pub(crate) fn casos(&self, orden: &str) -> Vec<Caso> {
        let texto = |c: &Valor, k: &str| {
            c.campo(k)
                .and_then(Valor::como_texto)
                .unwrap_or("")
                .to_owned()
        };
        let ficheros = self.0.campo("ficheros");
        let casos = self
            .0
            .campo("casos")
            .and_then(Valor::como_lista)
            .unwrap_or(&[]);
        let v: Vec<Caso> = casos
            .iter()
            .filter(|c| c.campo("orden").and_then(Valor::como_texto) == Some(orden))
            .map(|c| Caso {
                nombre: texto(c, "nombre"),
                base: c
                    .campo("base")
                    .and_then(Valor::como_texto)
                    .map(str::to_owned),
                genoma: texto(c, "genoma"),
                args: c
                    .campo("args")
                    .and_then(Valor::como_lista)
                    .unwrap_or(&[])
                    .iter()
                    .filter_map(|a| a.como_texto().map(str::to_owned))
                    .collect(),
                reloj: c.campo("reloj").and_then(Valor::como_numero).unwrap_or(0.0) as i64,
                codigo: c
                    .campo("codigo")
                    .and_then(Valor::como_numero)
                    .unwrap_or(-1.0) as i32,
                stdout: texto(c, "stdout"),
                stderr: texto(c, "stderr"),
                estado: c.campo("estado").filter(|e| !e.es_nulo()).cloned(),
                anclajes: c
                    .campo("anclajes")
                    .filter(|a| !a.es_nulo())
                    .and_then(|a| crate::json::escribir(a).ok()),
                env: c
                    .campo("env")
                    .and_then(Valor::como_objeto)
                    .map(|o| {
                        o.iter()
                            .map(|(k, v)| (k.to_owned(), v.como_texto().unwrap_or("").to_owned()))
                            .collect()
                    })
                    .unwrap_or_default(),
                rutas: Rutas {
                    cwd: c
                        .campo("rutas")
                        .and_then(|r| r.campo("cwd"))
                        .and_then(Valor::como_texto)
                        .unwrap_or("")
                        .to_owned(),
                },
                diario_previo: c
                    .campo("diario_previo")
                    .and_then(Valor::como_texto)
                    .map(str::to_owned),
                diario: c
                    .campo("diario")
                    .and_then(Valor::como_texto)
                    .map(str::to_owned),
                raiz_previa: c
                    .campo("raiz_previa")
                    .and_then(Valor::como_lista)
                    .unwrap_or(&[])
                    .iter()
                    .map(|f| (texto(f, "ruta"), texto(f, "contenido")))
                    .collect(),
                raiz_tras: c
                    .campo("raiz_tras")
                    .and_then(Valor::como_objeto)
                    .map(|o| {
                        o.iter()
                            .map(|(k, v)| (k.to_owned(), v.como_texto().map(str::to_owned)))
                            .collect()
                    })
                    .unwrap_or_default(),
                copias: c
                    .campo("copias")
                    .and_then(Valor::como_lista)
                    .unwrap_or(&[])
                    .iter()
                    .filter_map(|a| a.como_texto().map(str::to_owned))
                    .collect(),
                corpus_congelado: c
                    .campo("corpus_congelado")
                    .and_then(Valor::como_texto)
                    .map(str::to_owned),
                fixtures_tras: c
                    .campo("fixtures_tras")
                    .and_then(Valor::como_lista)
                    .unwrap_or(&[])
                    .iter()
                    .map(|f| {
                        let contenido = f
                            .campo("ref")
                            .and_then(Valor::como_texto)
                            .and_then(|r| ficheros.and_then(|t| t.campo(r)))
                            .and_then(Valor::como_texto)
                            .map(str::to_owned);
                        (texto(f, "nombre"), contenido)
                    })
                    .collect(),
                archivos: c
                    .campo("archivos")
                    .and_then(Valor::como_lista)
                    .unwrap_or(&[])
                    .iter()
                    .map(|f| {
                        let contenido = match f.campo("ref").and_then(Valor::como_texto) {
                            Some(r) => ficheros
                                .and_then(|t| t.campo(r))
                                .and_then(Valor::como_texto)
                                .unwrap_or("")
                                .to_owned(),
                            None => texto(f, "contenido"),
                        };
                        (
                            texto(f, "ruta"),
                            contenido,
                            f.campo("mtime").and_then(Valor::como_numero).unwrap_or(0.0) as i64,
                        )
                    })
                    .collect(),
            })
            .collect();
        assert!(
            !v.is_empty(),
            "no hay casos de la orden «{orden}» en consola_node.json"
        );
        v
    }

    /// El genoma sintético `nombre` (texto JSON listo para escribir en `recursos/adn.json`).
    pub(crate) fn genoma(&self, nombre: &str) -> String {
        let g = self
            .0
            .campo("genomas")
            .and_then(|g| g.campo(nombre))
            .expect("genoma desconocido");
        crate::json::escribir(g).expect("genoma serializable")
    }

    /// Monta la base `nombre` en una carpeta temporal y devuelve (carpeta, ruta). La carpeta
    /// borra todo al soltarse. La base queda MIGRADA al esquema de Rust.
    pub(crate) fn montar_base(&self, nombre: &str) -> (Carpeta, PathBuf) {
        let (carpeta, ruta) = self.montar_base_sin_migrar(nombre);
        let mut o = Opciones::nuevas(&ruta);
        o.modo = ModoAlmacen::Demonio;
        drop(Almacen::abrir(o).expect("la base de Node migra"));
        (carpeta, ruta)
    }

    /// Como [`Banco::montar_base`] pero SIN migrar: la base tal como la dejó Node (esquema y perfil
    /// de entonces). Es lo que necesita una prueba de que una orden no migra antes de copiar.
    pub(crate) fn montar_base_sin_migrar(&self, nombre: &str) -> (Carpeta, PathBuf) {
        let base = self
            .0
            .campo("bases")
            .and_then(|b| b.campo(nombre))
            .expect("base desconocida");
        let carpeta = Carpeta::nueva();
        drop(construir(&carpeta, base));
        let ruta = carpeta.fichero("t.db");
        (carpeta, ruta)
    }
}

/// Compara el texto de Rust con el de Node y, si difieren, falla señalando la PRIMERA línea que
/// no coincide (un `assert_eq!` de textos largos es ilegible).
pub(crate) fn igual(etiqueta: &str, rust: &str, node: &str) {
    if rust == node {
        return;
    }
    let (a, b): (Vec<&str>, Vec<&str>) = (rust.split('\n').collect(), node.split('\n').collect());
    let n = a
        .iter()
        .zip(&b)
        .position(|(x, y)| x != y)
        .unwrap_or(a.len().min(b.len()));
    panic!(
        "{etiqueta}: difiere en la línea {}\n  rust: {:?}\n  node: {:?}",
        n + 1,
        a.get(n),
        b.get(n)
    );
}

/// Raíz de instalación temporal de un caso: carpeta con `data/` y los ficheros que el caso tenía
/// en la raíz antes de ejecutar (`.env`, GGUF de mentira...). Las órdenes que escriben en la
/// instalación (anclajes, `.env`, modelo) la usan con [`con_raiz_de_prueba`].
pub(crate) fn montar_raiz(c: &Caso) -> Carpeta {
    let raiz = Carpeta::nueva();
    std::fs::create_dir_all(raiz.fichero("data")).expect("data/ se crea");
    for (ruta, contenido) in &c.raiz_previa {
        let destino = raiz.fichero(ruta);
        if let Some(padre) = destino.parent() {
            std::fs::create_dir_all(padre).expect("la carpeta del fichero previo se crea");
        }
        std::fs::write(&destino, contenido).expect("el fichero previo se escribe");
    }
    raiz
}
