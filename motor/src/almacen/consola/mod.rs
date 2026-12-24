//! `engram almacen <suborden>`: orden de mantenimiento del almacén (especificación §7.3 y plan §11,
//! paso 9). Cáscara fina sobre la puerta [`Almacen`]: aquí solo se analizan los argumentos, se
//! decide en qué modo se abre, se llama a la puerta y se presenta el resultado
//! (`presentar`); ni SQL ni lógica de almacén.
//!
//! Subórdenes, modo de apertura y qué pasa con el demonio vivo:
//!
//! - `estado`: solo lectura. Informa también de si hay un demonio con la base abierta.
//! - `verificar`: solo lectura. Integridad de SQLite y FTS5, claves ajenas, vectores sueltos e
//!   índice igual a las tablas. Con el demonio vivo es seguro (SQLite en WAL deja leer a la vez).
//! - `copia <destino>`: solo lectura sobre la base (la copia en caliente de SQLite es coherente y
//!   no bloquea al demonio). Nunca pisa un destino que exista.
//! - `migrar`: mantenimiento. Copia previa en `pre-5.0.0/`, migración y compactación. SE NIEGA si
//!   hay un demonio vivo: la migración retira las `vec0` y un demonio de Node que las siga usando
//!   se quedaría sin tablas (especificación §2.4, paso 0). Idempotente.
//! - `reparar [--dry-run]`: retira vectores sueltos y repara el corpus (vectores ausentes,
//!   `content_hash` legacy, sesiones mal etiquetadas y grafo, lo de `bin/repair.js`). Con
//!   `--dry-run` solo diagnostica y no cambia nada. Mantenimiento, con el demonio vivo permitido
//!   (SQLite serializa la escritura y el demonio recarga su índice al notar el cambio). No migra
//!   nunca: sobre un esquema sin migrar se niega. Ver `reparar.rs`.
//! - `proyectos`: lista los nombres de proyecto y, con `--aplicar`, los une o separa. Ver
//!   `proyectos.rs`.
//!
//! Opciones comunes: `--db <ruta>` (por defecto `MCP_MEMORY_DB` o `data/memories.db` de la
//! instalación) y `--json` (salida de máquina; el texto humano y el JSON nunca se mezclan).
//!
//! Códigos de salida (los de `engram servicio`): 0 hecho, 1 falló la operación (también una
//! verificación con fallos duros, un fichero que no existe o ajeno y un demonio que impide migrar),
//! 2 error de uso.
//!
//! Por qué ninguna suborden crea el fichero: un `--db` mal escrito crearía una base vacía nueva y
//! daría por buena la orden; las subórdenes exigen que exista. Y las que escriben comprueban el
//! fichero en solo lectura ANTES de abrirlo para escribir (ver `Almacen::abrir`, DA-10).
//!
//! [`ejecutar_con`] recibe todo lo que toca el mundo (ruta por defecto, sonda del demonio, paleta y
//! flujos) para probarse sin tocar la instalación; [`ejecutar_proceso`] lo cablea con lo real.
//!
//! Puerta pública: [`ejecutar_proceso`], [`ejecutar_con`], [`Entorno`].

mod cosecha;
mod estadisticas;
mod grafo;
mod presentar;
mod proyectos;
mod reflexionar;
pub(crate) mod reindexar;
mod reparar;
mod topics;

#[cfg(test)]
pub(crate) mod banco;
#[cfg(test)]
pub(crate) mod marcadores;
#[cfg(test)]
mod pruebas;
#[cfg(test)]
mod pruebas_cosecha;
#[cfg(test)]
mod pruebas_estadisticas;
#[cfg(test)]
mod pruebas_grafo;
#[cfg(test)]
mod pruebas_proyectos;
#[cfg(test)]
mod pruebas_reflexionar;
#[cfg(test)]
mod pruebas_reindexar;
#[cfg(test)]
mod pruebas_reparar;
#[cfg(test)]
mod pruebas_topics;

use std::io::Write;
use std::path::{Path, PathBuf};

use super::{Almacen, ModoAlmacen, Opciones};
use crate::argumentos::{Gramatica, Leidos, Opcion};
use crate::colores::Paleta;
use crate::config::Config;
use crate::error::{ErrorAlmacen, ErrorTuberia};
use crate::instalador::orden_en_path::orden_de_la_raiz;
use crate::modelos::Proveedores;
use crate::rutas::Rutas;
use crate::tuberia::{Cliente, Opciones as OpcionesTuberia, TipoCliente};
use presentar::linea_json;

/// Lo que la orden toma del mundo exterior; las pruebas lo sustituyen por dobles.
pub struct Entorno<'a> {
    /// Configuración del proceso, leída UNA vez: quien necesite una variable de más la pide aquí
    /// en vez de volver a leer el entorno.
    pub config: &'a Config,
    /// Paleta de la salida humana.
    pub paleta: Paleta,
    /// Ruta de la base cuando no se da `--db`. Solo se llama si hace falta: así una prueba que
    /// pasa `--db` demuestra que la ruta por defecto (la de la instalación) no se toca.
    pub ruta_por_defecto: &'a dyn Fn() -> Result<PathBuf, String>,
    /// ¿Hay un demonio con esta base abierta?
    pub demonio_vivo: &'a dyn Fn(&Path) -> bool,
    /// Carpeta de datos de la instalación (`<raíz>/data`, donde viven los anclajes del embebedor),
    /// o `None` si no se localiza la raíz. La usan las subórdenes que derivan umbrales y [`Entorno::orden`].
    pub dir_datos: &'a dyn Fn() -> Option<PathBuf>,
    /// Reloj (`Date.now()`): marca las escrituras y mide las duraciones que se imprimen. Es un
    /// puntero a función porque `Opciones::reloj` lo es.
    pub reloj: fn() -> i64,
    /// Zona con la que se pintan las fechas (la del sistema en el producto, fija en las pruebas).
    pub zona: crate::compat_js::ZonaHoraria,
    /// Umbrales orgánicos del backend activo, si están habilitados (`ENGRAM_ORGANIC_THRESHOLDS`)
    /// y hay anclajes; `None` deja los umbrales de siempre.
    pub umbrales_organicos: &'a dyn Fn() -> Option<crate::recall::Umbrales>,
    /// Quien embebe un texto como documento. Lo usa `cosecha --aplicar` para el vector de las
    /// pendientes nuevas; el resto de órdenes no lo toca.
    pub documentos: &'a dyn crate::herramientas::FuenteDeDocumento,
    /// Quien embebe la consulta (`buscar`). Es el mismo embebedor que `documentos`: el vector de una
    /// consulta y el de un documento deben salir del mismo modelo o sus coseno no significan nada.
    pub consultas: &'a dyn crate::recall::FuenteDeConsulta,
    /// Plazo del handoff en ms (`ENGRAM_HANDOFF_TTL_DAYS`): la frontera fresco/rancio de `cosecha`.
    pub ttl_handoff_ms: f64,
}

/// Subórdenes que comparten el análisis y la presentación de este módulo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Suborden {
    Estado,
    Verificar,
    Copia,
    Migrar,
    Reparar,
}

/// Subórdenes comunes: nombre y qué suborden son. Su declaración está justo debajo; la prueba
/// `todas_las_subordenes_tienen_dueno` ata las dos tablas a [`GRAMATICA`].
const COMUNES: [(&str, Suborden); 5] = [
    ("estado", Suborden::Estado),
    ("verificar", Suborden::Verificar),
    ("copia", Suborden::Copia),
    ("migrar", Suborden::Migrar),
    ("reparar", Suborden::Reparar),
];

/// Suborden con sus propias opciones: recibe lo ya leído y hace ella sola la resolución de la base
/// y la presentación (ver `grafo.rs` y hermanas).
type Propia = fn(&Leidos, &Entorno<'_>, &mut dyn Write, &mut dyn Write) -> i32;

/// Subórdenes propias: nombre y función.
const PROPIAS: [(&str, Propia); 7] = [
    ("cosecha", cosecha::ejecutar),
    ("reflexionar", reflexionar::ejecutar),
    ("estadisticas", estadisticas::ejecutar),
    ("grafo", grafo::ejecutar),
    ("reindexar", reindexar::ejecutar),
    ("topics", topics::ejecutar),
    ("proyectos", proyectos::ejecutar),
];

static ESTADO: Gramatica = Gramatica::nueva(
    "almacen estado",
    "Esquema, tamaños, memorias, vectores y demonio (solo lectura).",
);
static VERIFICAR: Gramatica = Gramatica::nueva(
    "almacen verificar",
    "Integridad, FTS5, claves, vectores e índice (solo lectura).",
);
static COPIA: Gramatica = Gramatica::nueva(
    "almacen copia",
    "Copia coherente y verificada; nunca pisa un destino.",
)
.con_posicionales(
    "destino",
    1,
    Some(1),
    "Fichero de la copia (no puede existir).",
);
static MIGRAR: Gramatica = Gramatica::nueva(
    "almacen migrar",
    "Lleva el fichero al último esquema con copia previa (demonio parado).",
);
static REPARAR: Gramatica = Gramatica::nueva(
    "almacen reparar",
    "Retira vectores sueltos y repara el corpus; --dry-run solo diagnostica.",
)
.con_opciones(&[Opcion::DRY_RUN.ocultos(&["simular"])]);

/// Declaración de `engram almacen`: las opciones comunes valen en toda suborden y cada una declara
/// las suyas. De aquí salen la lectura de argumentos y la ayuda.
pub static GRAMATICA: Gramatica =
    Gramatica::nueva("almacen", "mantenimiento del almacén de memorias")
        .con_opciones(&[Opcion::DB, Opcion::JSON])
        .con_subordenes(&[
            &ESTADO,
            &VERIFICAR,
            &COPIA,
            &MIGRAR,
            &REPARAR,
            &cosecha::GRAMATICA,
            &reflexionar::GRAMATICA,
            &estadisticas::GRAMATICA,
            &grafo::GRAMATICA,
            &reindexar::GRAMATICA,
            &topics::GRAMATICA,
            &proyectos::GRAMATICA,
        ]);

/// Argumentos ya analizados de las subórdenes comunes.
struct Argumentos {
    suborden: Suborden,
    db: Option<PathBuf>,
    json: bool,
    simular: bool,
    destino: Option<PathBuf>,
}

/// Lo leído de una suborden común; `None` si la suborden no es de las comunes (es propia).
fn argumentos(l: &Leidos) -> Option<Argumentos> {
    let nombre = l.suborden()?;
    let (_, suborden) = COMUNES.iter().find(|(n, _)| *n == nombre)?;
    Some(Argumentos {
        suborden: *suborden,
        db: l.valor("db").map(PathBuf::from),
        json: l.hay("json"),
        simular: l.hay("dry-run"),
        destino: l.posicionales().first().map(PathBuf::from),
    })
}

/// Abre el almacén en un modo con el reloj y la configuración dados: ÚNICO sitio por el que las
/// órdenes de consola abren la base, para que todas apliquen igual el perfil del embebedor
/// (`ENGRAM_QWEN_GGUF`) y su severidad (`ENGRAM_EMBEDDER_STRICT`). Una orden de mantenimiento es de
/// corta vida: el almacén se suelta al acabar y SQLite consolida el WAL al cerrar.
///
/// Si la apertura migró el corpus, deja por stderr la línea de [`InformeApertura::aviso_de_migracion`]
/// (el mismo texto que el registro del demonio).
///
/// Si el perfil sellado en el corpus no es el activo, deja el aviso de Node por stderr
/// (`console.error` en `openDatabase`): quien abre aquí no tiene su propio `err` y el aviso debe
/// salir una vez por apertura, no por cada orden que decida imprimirlo. Con `STRICT` la apertura
/// falla con ese mismo texto.
///
/// # Errors
/// Los de [`Almacen::abrir`], incluido [`ErrorAlmacen::PerfilIncompatible`] con `STRICT`.
pub(crate) fn abrir_con(
    ruta: &Path,
    modo: ModoAlmacen,
    reloj: fn() -> i64,
    config: &Config,
) -> Result<(Almacen, super::InformeApertura), ErrorAlmacen> {
    abrir_avisando(ruta, modo, reloj, config, true)
}

/// Cuerpo de [`abrir_con`]. `anunciar_migracion` es falso para `engram almacen migrar` (esa orden
/// ya cuenta la migración entera por stdout y repetirla por stderr sería ruido) y para las copias
/// temporales (ver [`abrir_en_sin_anuncio`]); el aviso de perfil sí sale siempre (nadie más lo da).
fn abrir_avisando(
    ruta: &Path,
    modo: ModoAlmacen,
    reloj: fn() -> i64,
    config: &Config,
    anunciar_migracion: bool,
) -> Result<(Almacen, super::InformeApertura), ErrorAlmacen> {
    let mut o = Opciones::nuevas(ruta).segun_config(config);
    o.modo = modo;
    o.reloj = reloj;
    let abierto = Almacen::abrir(o)?;
    if anunciar_migracion {
        if let Some(aviso) = abierto.1.aviso_de_migracion() {
            eprintln!("{aviso}");
        }
    }
    if let Some(aviso) = abierto.1.aviso_de_perfil() {
        eprintln!("{aviso}");
    }
    Ok(abierto)
}

/// Abre con el reloj del sistema y la `config` que ya tiene quien llama: para las órdenes de solo
/// lectura de otros módulos (`adn`, `coste`) que no llevan un [`Entorno`] de esta orden. La recibe
/// en vez de releer el entorno del proceso para que haya una sola lectura del entorno por orden.
///
/// # Errors
/// Los de [`abrir_con`].
pub(crate) fn abrir(
    ruta: &Path,
    modo: ModoAlmacen,
    config: &Config,
) -> Result<(Almacen, super::InformeApertura), ErrorAlmacen> {
    abrir_con(ruta, modo, crate::compat_js::ahora_ms, config)
}

/// [`abrir_con`] con el reloj y la configuración del entorno: lo que el almacén escribe
/// (`last_computed`, marcas de uso) lleva la hora de quien lanza la orden, no la del sistema (así
/// una prueba la fija).
///
/// # Errors
/// Los de [`abrir_con`].
pub(crate) fn abrir_en(
    ruta: &Path,
    modo: ModoAlmacen,
    entorno: &Entorno<'_>,
) -> Result<(Almacen, super::InformeApertura), ErrorAlmacen> {
    abrir_con(ruta, modo, entorno.reloj, entorno.config)
}

/// [`abrir_en`] sin la línea de anuncio de migración, para la orden que ya la informa por stdout
/// y para las que abren una copia temporal (`evaluar`, `metamorficas`), cuya migración no es la de
/// la base del usuario.
///
/// # Errors
/// Los de [`abrir_con`].
pub(crate) fn abrir_en_sin_anuncio(
    ruta: &Path,
    modo: ModoAlmacen,
    entorno: &Entorno<'_>,
) -> Result<(Almacen, super::InformeApertura), ErrorAlmacen> {
    abrir_avisando(ruta, modo, entorno.reloj, entorno.config, false)
}

/// Ejecuta `engram almacen` con `args` (lo que sigue a `almacen`) y devuelve el código de salida.
///
/// Lo que va por `out` es stdout (ayuda, informes, JSON) y lo que va por `err` es stderr (errores).
pub fn ejecutar_con(
    args: &[String],
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let p = &entorno.paleta;
    let l = match GRAMATICA.leer(args, out, err) {
        Ok(l) => l,
        Err(codigo) => return codigo,
    };
    let nombre = l.suborden().unwrap_or_default();
    if let Some((_, propia)) = PROPIAS.iter().find(|(n, _)| *n == nombre) {
        return propia(&l, entorno, out, err);
    }
    let Some(a) = argumentos(&l) else {
        return GRAMATICA.rechazar(err, &format!("suborden sin implementar «{nombre}»"));
    };
    let ruta = match resolver_ruta(a.db.as_deref(), entorno, err) {
        Ok(r) => r,
        Err(codigo) => return codigo,
    };
    match ejecutar_suborden(&a, &ruta, entorno, out, err) {
        Ok(codigo) => codigo,
        Err(e) => {
            let _ = writeln!(err, "{}✗ almacén falló:{} {e}", p.red, p.reset);
            1
        }
    }
}

/// Resuelve la base de una suborden (`--db` o la de la instalación) y comprueba que existe: un
/// `--db` mal escrito crearía una base vacía nueva y daría por buena la orden. `Err` es el código
/// de salida, con el mensaje ya impreso en `err`. Común a TODAS las subórdenes.
///
/// # Errors
/// Devuelve el código de salida (1) si no se puede resolver la ruta por defecto o la base no existe;
/// el mensaje ya está en `err`.
pub(crate) fn resolver_ruta(
    db: Option<&Path>,
    entorno: &Entorno<'_>,
    err: &mut dyn Write,
) -> Result<PathBuf, i32> {
    let p = &entorno.paleta;
    let ruta = match db
        .map(Path::to_path_buf)
        .map_or_else(|| (entorno.ruta_por_defecto)(), Ok)
    {
        Ok(r) => r,
        Err(m) => {
            let _ = writeln!(
                err,
                "{}✗{} no se pudo resolver la base: {m}",
                p.red, p.reset
            );
            return Err(1);
        }
    };
    if !ruta.is_file() {
        let _ = writeln!(
            err,
            "{}✗{} no existe la base {}",
            p.red,
            p.reset,
            ruta.display()
        );
        return Err(1);
    }
    Ok(ruta)
}

/// Imprime lo que toca (JSON o texto, nunca los dos).
fn emitir(
    a: &Argumentos,
    out: &mut dyn Write,
    json: impl FnOnce() -> String,
    texto: impl FnOnce() -> String,
) {
    let _ = if a.json {
        writeln!(out, "{}", json())
    } else {
        write!(out, "{}", texto())
    };
}

fn ejecutar_suborden(
    a: &Argumentos,
    ruta: &Path,
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<i32, ErrorAlmacen> {
    let p = &entorno.paleta;
    match a.suborden {
        Suborden::Estado => {
            let (mut almacen, _) = abrir_en(ruta, ModoAlmacen::SoloLectura, entorno)?;
            let salud = almacen.salud()?;
            let vivo = (entorno.demonio_vivo)(ruta);
            emitir(
                a,
                out,
                || linea_json(&presentar::estado_json(&salud, vivo)),
                || presentar::estado_texto(&salud, vivo, p, &entorno.orden("almacen migrar")),
            );
            Ok(0)
        }
        Suborden::Verificar => {
            let (mut almacen, _) = abrir_en(ruta, ModoAlmacen::SoloLectura, entorno)?;
            let informe = almacen.verificar()?;
            emitir(
                a,
                out,
                || linea_json(&presentar::verificacion_json(&informe)),
                || presentar::verificacion_texto(&informe, p, &entorno.orden("preparar")),
            );
            Ok(i32::from(!informe.es_correcto()))
        }
        Suborden::Copia => {
            let destino = a.destino.as_deref().unwrap_or(Path::new(""));
            let (mut almacen, _) = abrir_en(ruta, ModoAlmacen::SoloLectura, entorno)?;
            let informe = almacen.copia(destino)?;
            emitir(
                a,
                out,
                || linea_json(&presentar::copia_json(&informe)),
                || presentar::copia_texto(&informe, p),
            );
            Ok(0)
        }
        Suborden::Migrar => {
            if (entorno.demonio_vivo)(ruta) {
                let _ = writeln!(
                    err,
                    "{}✗{} hay un demonio con esta base abierta: páralo (`{}`) y repite; migrar retira tablas que un demonio de Node seguiría usando",
                    p.red,
                    p.reset,
                    entorno.orden("servicio stop")
                );
                return Ok(1);
            }
            let (_, apertura) = abrir_en_sin_anuncio(ruta, ModoAlmacen::Mantenimiento, entorno)?;
            let Some(esquema) = apertura.esquema else {
                // Inalcanzable: en mantenimiento la apertura siempre prepara el esquema.
                return Ok(1);
            };
            emitir(
                a,
                out,
                || linea_json(&presentar::migracion_json(&esquema)),
                || presentar::migracion_texto(&esquema, p),
            );
            Ok(0)
        }
        Suborden::Reparar => reparar::ejecutar(a, ruta, entorno, out, err),
    }
}

/// Sonda real del demonio: conecta como cliente de consola SIN arrancarlo. Solo «no hay demonio»
/// cuenta como parado: cualquier otra respuesta (rechazo del saludo, token ajeno, protocolo
/// distinto) significa que algo escucha, y ante la duda la orden que migra prefiere negarse.
fn sondear_demonio(ruta: &Path, config: &Config) -> bool {
    let mut o = OpcionesTuberia::nuevas(ruta, TipoCliente::Cli);
    o.arrancar_demonio = false;
    o.config = config.clone();
    match Cliente::conectar(o) {
        Ok(c) => {
            c.cerrar();
            true
        }
        Err(ErrorTuberia::SinDaemon(_)) => false,
        Err(_) => true,
    }
}

impl Entorno<'_> {
    /// Cómo se teclea `engram <resto>` para la instalación de [`Entorno::dir_datos`]
    /// (`instalador::orden_en_path`); sin raíz, el nombre a secas.
    pub fn orden(&self, resto: &str) -> String {
        orden_de_la_raiz((self.dir_datos)().as_deref().and_then(Path::parent), resto)
    }
}

/// Cablea el entorno REAL del proceso y lo presta a `orden` con stdout y stderr. Es el único sitio
/// que sabe construir el entorno de producción: todas las órdenes de consola con base (`almacen`,
/// `buscar`, `importar`, `verificar`...) lo piden aquí en vez de montar el suyo.
///
/// Los modelos se cargan en ESTE proceso, perezosamente y por el dueño compartido con el demonio
/// ([`crate::modelos::Proveedores`]): una orden que no embebe (la mayoría) no paga ni un byte.
pub fn con_entorno_de_proceso(
    orden: impl FnOnce(&Entorno<'_>, &mut dyn Write, &mut dyn Write) -> i32,
) -> i32 {
    con_entorno_y_modelos_de_proceso(|entorno, _, out, err| orden(entorno, out, err))
}

/// Como [`con_entorno_de_proceso`] y además presta los [`Proveedores`] completos: para las órdenes
/// que, además de embeber, usan otro modelo (`evaluar` mide también con el reranker). Un solo
/// cableado para ambas: el entorno no se monta dos veces.
pub fn con_entorno_y_modelos_de_proceso(
    orden: impl FnOnce(&Entorno<'_>, &Proveedores, &mut dyn Write, &mut dyn Write) -> i32,
) -> i32 {
    let config = crate::consola::instalacion::config_de_consola_del_proceso();
    let por_defecto = || Rutas::base_de_la_instalacion(&config).map_err(|e| e.to_string());
    let modelos = Proveedores::de_consola(&config);
    let entorno = Entorno {
        config: &config,
        paleta: Paleta::del_proceso(&config),
        ruta_por_defecto: &por_defecto,
        demonio_vivo: &|ruta| sondear_demonio(ruta, &config),
        dir_datos: &|| Rutas::detectar().ok().map(|r| r.datos()),
        reloj: crate::compat_js::ahora_ms,
        zona: crate::compat_js::ZonaHoraria::Sistema,
        umbrales_organicos: &|| {
            let dir = Rutas::detectar().ok()?.datos();
            crate::recall::anclajes::umbrales_organicos(&config, &dir)
        },
        documentos: &*modelos.embebedor,
        consultas: &*modelos.embebedor,
        ttl_handoff_ms: crate::herramientas::entorno::ttl_handoff_ms(&config),
    };
    orden(
        &entorno,
        &modelos,
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    )
}

/// Punto de entrada de `engram almacen`: devuelve el código de salida.
pub fn ejecutar_proceso(args: &[String]) -> i32 {
    con_entorno_de_proceso(|entorno, out, err| ejecutar_con(args, entorno, out, err))
}
