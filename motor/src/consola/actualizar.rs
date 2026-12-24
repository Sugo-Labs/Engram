//! `engram actualizar`: comprobar si hay versión nueva (`--comprobar`) e instalarla, volver a la
//! anterior (`--volver`) o recuperar un corte (`--recuperar`).
//!
//! Cáscara fina: la comprobación es [`crate::actualizador::comprobar_del_proceso`] y todo lo demás
//! es el flujo ([`crate::actualizador::flujo`]), dueño del orden. Aquí solo se entiende la línea
//! de órdenes, se pregunta (una vez, solo con terminal y sin `--yes`) y se pinta el desenlace.
//!
//! `--comprobar [--silencioso] [--json]` (códigos de la especificación, 3.4):
//! - 0 al día · 1 hay una versión nueva · 5 no se pudo comprobar.
//! - `--silencioso`: sin texto y SIEMPRE 0 (para guiones que solo refrescan la caché). No apaga
//!   `--json`: quien pide el JSON lo quiere.
//! - `--json`: una línea, `{"estado":"al_dia"|"hay_nueva"|"no_se_pudo"|"en_curso",
//!   "instalada":"X.Y.Z"}` más `"nueva"` o `"motivo"`. Lo lee la extensión de VS Code.
//!
//! Sin `--comprobar` (instalar, `--version X.Y.Z`, `--volver [--confirmar-restauracion]`,
//! `--recuperar`; con `--yes` y `--json`): el progreso, un hito por línea, y el desenlace. Códigos:
//! 0 hecho o al día · 1 falló y se volvió a la versión anterior · 2 hace falta intervenir a mano
//! (con la orden exacta) · 3 no se tocó nada. Con `--json` el progreso va a la salida de errores
//! y la estándar lleva solo una línea final `{"desenlace":...,"codigo":N,"instalada":"X.Y.Z",...}`.
//!
//! `--diario [--json]`: ¿puede el demonio abrir la base ahora? Solo pregunta al dueño de la regla
//! ([`Consulta`], del diario del actualizador) y lo pinta; no toma el cerrojo, no escribe nada y
//! sale siempre con 0 (negarse a abrir es un dato, no un fallo de esta orden). JSON:
//! `{"abre":bool,"fase":"…","aviso":"…"|null}`; lo lee la extensión de VS Code.
//!
//! `--extension [--destino <carpeta>] [--version X.Y.Z] [--json]`: baja la VSIX de la extensión de
//! VS Code de la release del motor (por defecto, la del propio ejecutable; `--version` pide otra) y
//! la deja verificada en `--destino` (por defecto `<raíz>/data/extension/`). Cáscara fina: bajar y
//! verificar es de [`crate::actualizador::extension`] (el mismo canal y la misma verificación que
//! el ejecutable). No toma el cerrojo ni toca la caché de comprobación. Códigos: 0 descargada ·
//! 3 no hay VSIX que bajar (release sin ella para esta plataforma o inexistente) · 5 no se pudo
//! (red, firma, huella, longitud). Con `--json`, una línea en la salida estándar:
//! `{"estado":"descargada","version":"X.Y.Z","ruta":"<abs>","sha256":"<64 hex>","bytes":N}`,
//! `{"estado":"sin_tocar","motivo":"…"}` o `{"estado":"no_se_pudo","motivo":"…"}`. Lo lee la
//! extensión de VS Code.
//!
//! Código 4 en todos los modos: error de uso.
//!
//! Puerta pública: [`ejecutar`] (todo inyectado por [`Mundo`], para las pruebas) y
//! [`ejecutar_proceso`].

use crate::actualizador::diario::{Consulta, Lectura};
use crate::actualizador::extension::{self, DesenlaceExtension};
use crate::actualizador::flujo::{self, Desenlace, Hito, Instalacion, Modo};
use crate::actualizador::{comprobar_del_proceso, Resultado, Version};
use crate::argumentos::{Gramatica, Leidos, Opcion};
use crate::carpeta_privada::Esfuerzo;
use crate::consola::instalacion::config_de_consola_del_proceso;
use crate::consola::respuesta::{interpretar, Respuesta};
use crate::instalador::orden_en_path::orden_de_este_ejecutable;
use crate::json::{escribir, objeto, Objeto, Valor};
use crate::rutas::Rutas;
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

/// Código de «hay una versión nueva».
const HAY_NUEVA: i32 = 1;
/// Código de «no se pudo comprobar».
const NO_SE_PUDO: i32 = 5;
/// Código de error de uso.
const USO: i32 = 4;

/// Argumentos ya analizados.
#[derive(Debug, Default, PartialEq, Eq)]
struct Argumentos {
    comprobar: bool,
    silencioso: bool,
    json: bool,
    version: Option<Version>,
    volver: bool,
    confirmar_restauracion: bool,
    recuperar: bool,
    diario: bool,
    extension: bool,
    destino: Option<PathBuf>,
    si: bool,
}

/// Declaración de la orden: de aquí salen la lectura de argumentos, las combinaciones prohibidas
/// y la ayuda (única fuente: ya no hay un resumen aparte que se quede atrás). El uso erróneo sale
/// con 4 porque el 2 es «hace falta intervenir a mano» y lo consume la extensión de VS Code.
pub static GRAMATICA: Gramatica = Gramatica::nueva(
    "actualizar",
    "instala la última versión publicada, vuelve a la anterior o comprueba si hay una nueva",
)
.con_detalle(
    "Modos (cada uno excluye a los demás; sin ninguno instala la última versión mayor que la instalada):
  engram actualizar [--version X.Y.Z] [--yes] [--json]
  engram actualizar --volver [--confirmar-restauracion] [--yes] [--json]
  engram actualizar --recuperar [--yes] [--json]
  engram actualizar --comprobar [--silencioso] [--json]
  engram actualizar --diario [--json]
  engram actualizar --extension [--destino <carpeta>] [--version X.Y.Z] [--json]",
)
.con_opciones(&[
    Opcion::valor("version", "X.Y.Z", "Instala esa versión (mayor que la instalada)."),
    Opcion::bandera("volver", "Vuelve a la versión anterior conservada."),
    Opcion::bandera(
        "confirmar-restauracion",
        "Con --volver: acepta restaurar la copia de la base y perder lo escrito desde que se hizo, si volver lo exige.",
    ),
    Opcion::bandera("recuperar", "Solo deja en orden una actualización cortada."),
    Opcion::YES.ocultos(&["si"]),
    Opcion::bandera("json", "Desenlace en una línea JSON."),
    Opcion::bandera("comprobar", "Solo dice si hay una versión nueva (no instala)."),
    Opcion::bandera("silencioso", "Con --comprobar: sin texto y con código 0 siempre."),
    Opcion::bandera(
        "diario",
        "Dice si el demonio puede abrir la base (no toca nada; código 0).",
    ),
    Opcion::bandera(
        "extension",
        "Baja y verifica la VSIX de la extensión de VS Code de la versión del motor (o de --version); no toca la instalación.",
    ),
    Opcion::valor(
        "destino",
        "carpeta",
        "Con --extension: dónde dejarla (por defecto <raíz>/data/extension).",
    ),
])
.con_excluyentes(&[
    &["comprobar", "volver", "recuperar", "diario", "extension"],
    &["comprobar", "version"],
    &["volver", "version"],
    &["recuperar", "version"],
    &["diario", "version"],
    &["yes", "comprobar"],
    &["yes", "diario"],
    &["yes", "extension"],
])
.con_requiere(&[
    ("destino", &["extension"]),
    ("silencioso", &["comprobar"]),
    ("confirmar-restauracion", &["volver"]),
])
.con_codigo_de_uso(USO)
.con_pie(
    "Códigos: 0 hecho o al día · 1 falló y se volvió a la anterior · 2 hace falta intervenir a mano ·
3 no se tocó nada · 4 uso. Con --comprobar: 0 al día · 1 hay nueva · 5 no se pudo comprobar.
Con --extension: 0 descargada · 3 no hay VSIX que bajar · 5 no se pudo.",
);

/// Lo que la orden entiende ya leído; falla con el motivo si un valor no es una versión.
fn argumentos(l: &Leidos) -> Result<Argumentos, String> {
    let version = match l.valor("version") {
        None => None,
        Some(texto) => Some(
            Version::leer(texto)
                .map_err(|e| format!("--version «{texto}» no es una versión: {e}"))?,
        ),
    };
    Ok(Argumentos {
        comprobar: l.hay("comprobar"),
        silencioso: l.hay("silencioso"),
        json: l.hay("json"),
        version,
        volver: l.hay("volver"),
        confirmar_restauracion: l.hay("confirmar-restauracion"),
        recuperar: l.hay("recuperar"),
        diario: l.hay("diario"),
        extension: l.hay("extension"),
        destino: l.valor("destino").map(PathBuf::from),
        si: l.hay("yes"),
    })
}

/// El veredicto de `--comprobar` como JSON de una línea.
fn a_json(resultado: &Resultado, instalada: Version) -> String {
    let instalada = ("instalada", Valor::Texto(instalada.to_string()));
    let valor = match resultado {
        Resultado::AlDia => objeto([("estado", Valor::Texto("al_dia".into())), instalada]),
        Resultado::HayNueva(v) => objeto([
            ("estado", Valor::Texto("hay_nueva".into())),
            instalada,
            ("nueva", Valor::Texto(v.to_string())),
        ]),
        Resultado::NoSePudo(m) => objeto([
            ("estado", Valor::Texto("no_se_pudo".into())),
            instalada,
            ("motivo", Valor::Texto(m.clone())),
        ]),
        Resultado::EnCurso => objeto([("estado", Valor::Texto("en_curso".into())), instalada]),
    };
    // Un objeto de cadenas no puede superar la profundidad del escritor.
    escribir(&valor).unwrap_or_else(|_| "{}".to_string())
}

/// El flujo tal como lo ve la orden: recibe el modo, el aviso de cada hito y la pregunta de
/// confirmación, y devuelve el desenlace.
pub type Flujo<'a> =
    &'a mut dyn FnMut(Modo, &mut dyn FnMut(Hito), &mut dyn FnMut(&str) -> bool) -> Desenlace;

/// Lo que la orden necesita de fuera. En producción lo arma [`ejecutar_proceso`]; las pruebas
/// inyectan la comprobación, el flujo y la entrada.
pub struct Mundo<'a> {
    /// Versión del ejecutable en marcha (la que se muestra y contra la que se compara).
    pub instalada: Version,
    /// La comprobación de `--comprobar`.
    pub comprobar: &'a dyn Fn() -> Resultado,
    /// La consulta de `--diario` (una lectura del diario por llamada).
    pub diario: &'a dyn Fn() -> Consulta,
    /// La descarga de la VSIX de `--extension`: recibe la versión pedida (`--version`) y la carpeta
    /// pedida (`--destino`); lo que falte lo decide quien la arma (versión del ejecutable,
    /// carpeta de la instalación).
    pub extension: &'a dyn Fn(Option<Version>, Option<&Path>) -> DesenlaceExtension,
    /// El flujo de los demás modos.
    pub flujo: Flujo<'a>,
    /// De dónde se lee la respuesta a la pregunta.
    pub entrada: &'a mut dyn BufRead,
    /// ¿La entrada es un terminal? Sin terminal no se pregunta (y se sigue).
    pub terminal: bool,
    /// Cómo se teclea `engram <resto>` en este equipo (`instalador::orden_en_path`).
    pub orden: &'a dyn Fn(&str) -> String,
}

/// Ejecuta la orden. Escribe en `out`/`err` y devuelve el código de salida.
pub fn ejecutar(
    args: &[String],
    mundo: Mundo<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let a = match GRAMATICA.leer(args, out, err) {
        Ok(l) => match argumentos(&l) {
            Ok(a) => a,
            Err(m) => return GRAMATICA.rechazar(err, &m),
        },
        Err(codigo) => return codigo,
    };
    if a.comprobar {
        return comprobar(&a, &mundo, out, err);
    }
    if a.diario {
        return diario(&a, mundo.diario, out);
    }
    if a.extension {
        return extension(&a, mundo.extension, out, err);
    }
    let modo = if a.volver {
        Modo::Volver {
            confirmada: a.confirmar_restauracion,
        }
    } else if a.recuperar {
        Modo::Recuperar
    } else {
        Modo::Actualizar(a.version)
    };
    let preguntar_de_verdad = !a.si && mundo.terminal;
    let entrada = mundo.entrada;
    let desenlace = {
        // Con `--json` la salida estándar es solo para el JSON: el progreso va a la de errores.
        let progreso: &mut dyn Write = if a.json { &mut *err } else { &mut *out };
        let mut aviso = |h: Hito| {
            let _ = writeln!(progreso, "· {}", h.texto());
        };
        let mut preguntar = |pregunta: &str| {
            if !preguntar_de_verdad {
                return true;
            }
            preguntar_si(pregunta, entrada)
        };
        (mundo.flujo)(modo, &mut aviso, &mut preguntar)
    };
    if a.json {
        let _ = writeln!(out, "{}", desenlace_json(&desenlace, mundo.instalada));
    } else {
        pintar(&desenlace, out, err);
    }
    desenlace.codigo()
}

/// `--diario`: lo que dice el dueño de la guarda, sin repetir su tabla de fases ni su aviso.
/// Siempre 0: que la base no se pueda abrir es la respuesta, no un fallo de la consulta.
fn diario(a: &Argumentos, consulta: &dyn Fn() -> Consulta, out: &mut dyn Write) -> i32 {
    let c = consulta();
    let aviso = c.apertura.aviso();
    if a.json {
        let valor = objeto([
            ("abre", Valor::Booleano(aviso.is_none())),
            ("fase", Valor::Texto(c.fase.to_string())),
            ("aviso", aviso.map_or(Valor::Nulo, Valor::Texto)),
        ]);
        // Un objeto de cadenas no puede superar la profundidad del escritor.
        let _ = writeln!(
            out,
            "{}",
            escribir(&valor).unwrap_or_else(|_| "{}".to_string())
        );
    } else {
        match aviso {
            None => {
                let _ = writeln!(out, "El demonio puede abrir la base (fase «{}»).", c.fase);
            }
            Some(texto) => {
                let _ = writeln!(out, "El demonio NO abrirá la base: {texto}");
            }
        }
    }
    0
}

/// `--extension`: el desenlace de la descarga, en texto o en una línea JSON, y su código.
fn extension(
    a: &Argumentos,
    bajar: &dyn Fn(Option<Version>, Option<&Path>) -> DesenlaceExtension,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let d = bajar(a.version, a.destino.as_deref());
    if a.json {
        let _ = writeln!(out, "{}", extension_json(&d));
    } else {
        match &d {
            DesenlaceExtension::Descargada(b) => {
                let _ = writeln!(
                    out,
                    "Extensión v{} descargada y verificada: {}",
                    b.version,
                    b.ruta.display()
                );
            }
            DesenlaceExtension::SinTocar(m) => {
                let _ = writeln!(err, "No hay extensión que bajar: {m}");
            }
            DesenlaceExtension::NoSePudo(m) => {
                let _ = writeln!(err, "No se pudo bajar la extensión: {m}");
            }
        }
    }
    d.codigo()
}

/// El desenlace de `--extension` como JSON de una línea (el contrato que lee la extensión).
fn extension_json(d: &DesenlaceExtension) -> String {
    let texto = |t: &str| Valor::Texto(t.to_string());
    let valor = match d {
        DesenlaceExtension::Descargada(b) => objeto([
            ("estado", texto("descargada")),
            ("version", texto(&b.version.to_string())),
            ("ruta", texto(&b.ruta.to_string_lossy())),
            ("sha256", texto(&b.sha256.to_string())),
            ("bytes", Valor::Numero(b.bytes as f64)),
        ]),
        DesenlaceExtension::SinTocar(m) => {
            objeto([("estado", texto("sin_tocar")), ("motivo", texto(m))])
        }
        DesenlaceExtension::NoSePudo(m) => {
            objeto([("estado", texto("no_se_pudo")), ("motivo", texto(m))])
        }
    };
    escribir(&valor).unwrap_or_else(|_| "{}".to_string())
}

/// `--comprobar`: veredicto y código.
fn comprobar(a: &Argumentos, mundo: &Mundo<'_>, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let instalada = mundo.instalada;
    let resultado = (mundo.comprobar)();
    if a.json {
        let _ = writeln!(out, "{}", a_json(&resultado, instalada));
    } else if !a.silencioso {
        match &resultado {
            Resultado::AlDia => {
                let _ = writeln!(out, "Engram está al día (v{instalada}).");
            }
            Resultado::HayNueva(v) => {
                let _ = writeln!(
                    out,
                    "Hay una versión nueva: v{v} (instalada: v{instalada}). Actualiza con `{}`.",
                    (mundo.orden)("actualizar")
                );
            }
            Resultado::NoSePudo(m) => {
                let _ = writeln!(err, "No se pudo comprobar la versión: {m}");
            }
            Resultado::EnCurso => {
                let _ = writeln!(err, "Ya hay una comprobación en curso.");
            }
        }
    }
    if a.silencioso {
        return 0;
    }
    match resultado {
        Resultado::AlDia => 0,
        Resultado::HayNueva(_) => HAY_NUEVA,
        Resultado::NoSePudo(_) | Resultado::EnCurso => NO_SE_PUDO,
    }
}

/// Una pregunta de sí o no por la consola de errores (la estándar puede ir a un fichero): solo
/// «s», «si», «sí», «y» o «yes» siguen; lo demás, incluida una entrada cerrada, es no.
fn preguntar_si(pregunta: &str, entrada: &mut dyn BufRead) -> bool {
    let mut consola = std::io::stderr();
    let _ = write!(consola, "{pregunta} [s/N] ");
    let _ = consola.flush();
    let mut linea = String::new();
    if entrada.read_line(&mut linea).is_err() {
        return false;
    }
    interpretar(&linea) == Respuesta::Si
}

/// Aviso de reinicio del cliente MCP: obligatorio si cambia el protocolo.
fn aviso_reinicio(proto_cambia: bool) -> &'static str {
    if proto_cambia {
        "IMPRESCINDIBLE: reinicia tu cliente MCP (Claude Code, VS Code...): la versión nueva habla \
         otro protocolo con el demonio."
    } else {
        "Reinicia tu cliente MCP (Claude Code, VS Code...) para que use la versión nueva."
    }
}

/// Avisos que no deshacen nada, uno por línea.
fn pintar_avisos(avisos: &[String], err: &mut dyn Write) {
    for a in avisos {
        let _ = writeln!(err, "Aviso: {a}");
    }
}

/// El desenlace en texto.
fn pintar(d: &Desenlace, out: &mut dyn Write, err: &mut dyn Write) {
    match d {
        Desenlace::Actualizada {
            anterior,
            nueva,
            proto_cambia,
            avisos,
        } => {
            let _ = writeln!(out, "Engram actualizado de v{anterior} a v{nueva}.");
            pintar_avisos(avisos, err);
            let _ = writeln!(out, "{}", aviso_reinicio(*proto_cambia));
        }
        Desenlace::AlDia(v) => {
            let _ = writeln!(out, "Engram está al día (v{v}).");
        }
        Desenlace::Recuperada => {
            let _ = writeln!(out, "La instalación está en orden.");
        }
        Desenlace::RecuperadaSinDiario { diario } => {
            let _ = writeln!(
                out,
                "El diario del actualizador no se podía leer: se ha apartado, sin borrarlo, en {}.",
                diario.display()
            );
            let _ = writeln!(out, "La instalación está en orden (en reposo).");
        }
        Desenlace::VueltaManual { desde, a, avisos } => {
            let _ = writeln!(out, "Engram ha vuelto de v{desde} a v{a}.");
            pintar_avisos(avisos, err);
            let _ = writeln!(out, "{}", aviso_reinicio(false));
        }
        Desenlace::SinTocar(m) => {
            let _ = writeln!(err, "No se ha tocado nada: {m}");
        }
        Desenlace::Vuelta { motivo, avisos } => {
            let _ = writeln!(
                err,
                "La actualización falló y Engram ha vuelto a la versión anterior: {motivo}"
            );
            pintar_avisos(avisos, err);
        }
        Desenlace::Manual { motivo, orden } => {
            let _ = writeln!(err, "Hace falta intervenir: {motivo}");
            let _ = writeln!(err, "Ejecuta: {orden}");
        }
        Desenlace::Cortada => {
            let _ = writeln!(err, "El flujo se cortó a mitad (prueba).");
        }
    }
}

/// El desenlace como JSON de una línea. `instalada` es la versión del proceso, solo el respaldo
/// de los desenlaces que no declaran cuál quedó.
fn desenlace_json(d: &Desenlace, instalada: Version) -> String {
    let texto = |t: &str| Valor::Texto(t.to_string());
    let lista = |avisos: &[String]| Valor::Lista(avisos.iter().map(|a| texto(a)).collect());
    let nombre = match d {
        Desenlace::Actualizada { .. } => "actualizada",
        Desenlace::AlDia(_) => "al_dia",
        Desenlace::Recuperada | Desenlace::RecuperadaSinDiario { .. } => "recuperada",
        Desenlace::VueltaManual { .. } => "vuelta_manual",
        Desenlace::SinTocar(_) => "sin_tocar",
        Desenlace::Vuelta { .. } => "vuelta",
        Desenlace::Manual { .. } => "manual",
        Desenlace::Cortada => "cortada",
    };
    let mut o = Objeto::new();
    o.insertar("desenlace", texto(nombre));
    o.insertar("codigo", Valor::Numero(f64::from(d.codigo())));
    // La del desenlace si la declara; si no, la del proceso (ver `Desenlace::version_instalada`).
    let quedo = d.version_instalada().unwrap_or(instalada);
    o.insertar("instalada", texto(&quedo.to_string()));
    match d {
        Desenlace::Actualizada {
            anterior,
            nueva,
            proto_cambia,
            avisos,
        } => {
            o.insertar("anterior", texto(&anterior.to_string()));
            o.insertar("nueva", texto(&nueva.to_string()));
            o.insertar("proto_cambia", Valor::Booleano(*proto_cambia));
            o.insertar("avisos", lista(avisos));
        }
        Desenlace::VueltaManual { desde, a, avisos } => {
            o.insertar("anterior", texto(&desde.to_string()));
            o.insertar("nueva", texto(&a.to_string()));
            o.insertar("avisos", lista(avisos));
        }
        Desenlace::SinTocar(m) => o.insertar("motivo", texto(m)),
        Desenlace::Vuelta { motivo, avisos } => {
            o.insertar("motivo", texto(motivo));
            o.insertar("avisos", lista(avisos));
        }
        Desenlace::Manual { motivo, orden } => {
            o.insertar("motivo", texto(motivo));
            o.insertar("orden", texto(orden));
        }
        Desenlace::RecuperadaSinDiario { diario } => {
            o.insertar("diario_apartado", texto(&diario.display().to_string()));
        }
        Desenlace::AlDia(_) | Desenlace::Recuperada | Desenlace::Cortada => {}
    }
    escribir(&Valor::Objeto(o)).unwrap_or_else(|_| "{}".to_string())
}

/// Punto de entrada del ejecutable: la instalación del proceso (de dónde está el ejecutable), la
/// comprobación real y el flujo con los puertos del proceso.
pub fn ejecutar_proceso(args: &[String]) -> i32 {
    // La versión que se muestra es la del ejecutable, la misma contra la que se compara.
    // `del_ejecutable` solo falla si el `Cargo.toml` declarase una versión que no es `X.Y.Z`, y una
    // prueba del repositorio lo impide: el 0.0.0 es inalcanzable en un binario construido aquí y,
    // de darse, haría que cualquier release cuente como más nueva (lo seguro: ofrecer actualizar,
    // nunca ocultar una).
    let instalada = Version::del_ejecutable().unwrap_or(Version::nueva(0, 0, 0));
    let config = config_de_consola_del_proceso();
    let rutas = Rutas::detectar();
    let comprobar = || match &rutas {
        Ok(r) => comprobar_del_proceso(&config, &r.cache_de_actualizacion()),
        Err(e) => Resultado::NoSePudo(e.to_string()),
    };
    // Sin instalación detectable no hay carpeta de datos ni diario que consultar: nada que negar.
    let consulta_diario = || match &rutas {
        Ok(r) => Consulta::en(&r.datos()),
        Err(_) => Consulta::de_lectura(&Lectura::Ausente),
    };
    // Versión por defecto: la del ejecutable en marcha (la extensión debe quedar igual que el
    // motor). Carpeta por defecto: la de descargas de la instalación; sin instalación detectable
    // hace falta `--destino`.
    let extension = |version: Option<Version>, destino: Option<&Path>| {
        let carpeta = match (destino, &rutas) {
            (Some(d), _) => d.to_path_buf(),
            (None, Ok(r)) => r.carpeta_de_extension(),
            (None, Err(e)) => {
                return DesenlaceExtension::SinTocar(format!(
                    "sin --destino hace falta una instalación de Engram: {e}"
                ))
            }
        };
        extension::bajar_del_proceso(&config, version.unwrap_or(instalada), &carpeta)
    };
    let mut flujo =
        |modo: Modo, aviso: &mut dyn FnMut(Hito), preguntar: &mut dyn FnMut(&str) -> bool| {
            match Instalacion::del_proceso(&config) {
                Ok(inst) => {
                    // Antes de descargar o ejecutar nada en ella. Por la salida de errores: la
                    // estándar puede ser el JSON.
                    let permisos = inst.ambito_privado().asegurar(Esfuerzo::Completo);
                    if let Some(motivo) = permisos.negativa() {
                        return Desenlace::SinTocar(motivo);
                    }
                    for linea in permisos.lineas() {
                        eprintln!("{linea}");
                    }
                    let mut puertos =
                        flujo::proceso::PuertosDelProceso::nuevos(&inst, &config, aviso, preguntar);
                    flujo::ejecutar(&inst, modo, &mut puertos)
                }
                Err(motivo) => Desenlace::SinTocar(motivo),
            }
        };
    let stdin = std::io::stdin();
    let terminal = stdin.is_terminal();
    let mut entrada = stdin.lock();
    ejecutar(
        args,
        Mundo {
            instalada,
            comprobar: &comprobar,
            diario: &consulta_diario,
            extension: &extension,
            flujo: &mut flujo,
            entrada: &mut entrada,
            terminal,
            orden: &orden_de_este_ejecutable,
        },
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    )
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::actualizador::pruebas_canal::{
        canal_en, llavero, opciones, release, servir, Temporal,
    };
    use crate::actualizador::{comprobar_con, Exclusion};
    use crate::config::Config;
    use crate::consola::instalacion::{config_de_consola, Instalacion as InstalacionDeConsola};

    fn v(t: &str) -> Version {
        Version::leer(t).unwrap()
    }

    /// Causa raíz: `actualizar` leía solo el entorno del proceso y no veía el interruptor de la
    /// comprobación puesto en el `.env` de la instalación (que sí respeta el demonio).
    #[test]
    fn el_env_de_la_instalacion_desactiva_la_comprobacion() {
        let raiz =
            std::env::temp_dir().join(format!("engram-actualizar-env-{}", std::process::id()));
        std::fs::create_dir_all(&raiz).unwrap();
        std::fs::write(
            raiz.join(".env"),
            format!("{}=1\n", crate::actualizador::comprobar::INTERRUPTOR),
        )
        .unwrap();
        let config = config_de_consola(
            Config::desde_proceso(),
            Some(&InstalacionDeConsola::de_raiz(&raiz)),
            &mut std::io::stderr(),
        );
        std::fs::remove_dir_all(&raiz).unwrap();
        assert!(crate::actualizador::comprobar::desactivada(&config));
    }

    /// Lo que pasó en una ejecución: código, salidas, modos con los que se llamó al flujo y
    /// consultas de `--comprobar`.
    struct Hecho {
        codigo: i32,
        out: String,
        err: String,
        modos: Vec<Modo>,
        consultas: usize,
        /// Con qué versión y destino se pidió la VSIX, una entrada por petición.
        extensiones: Vec<(Option<Version>, Option<PathBuf>)>,
    }

    /// Ejecuta la orden con la comprobación `r` y un flujo que pregunta una vez (si responde no,
    /// devuelve «sin tocar») y luego da `d`.
    fn correr(args: &[&str], r: Resultado, d: Desenlace, entrada: &str, terminal: bool) -> Hecho {
        correr_con_diario(args, r, d, entrada, terminal, Lectura::Ausente)
    }

    /// Como [`correr`], con `lectura` como lo que hay en el diario.
    fn correr_con_diario(
        args: &[&str],
        r: Resultado,
        d: Desenlace,
        entrada: &str,
        terminal: bool,
        lectura: Lectura,
    ) -> Hecho {
        correr_completo(
            args,
            r,
            d,
            entrada,
            terminal,
            lectura,
            DesenlaceExtension::SinTocar("no se esperaba pedir la VSIX".into()),
        )
    }

    /// Ejecuta `--extension` con `e` como lo que da la descarga.
    fn correr_extension(args: &[&str], e: DesenlaceExtension) -> Hecho {
        correr_completo(
            args,
            Resultado::AlDia,
            Desenlace::Recuperada,
            "",
            false,
            Lectura::Ausente,
            e,
        )
    }

    /// La base de todas: cada colaborador inyectado, y registrados los modos del flujo, las
    /// consultas y las peticiones de VSIX.
    fn correr_completo(
        args: &[&str],
        r: Resultado,
        d: Desenlace,
        entrada: &str,
        terminal: bool,
        lectura: Lectura,
        e: DesenlaceExtension,
    ) -> Hecho {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let consultas = std::cell::Cell::new(0);
        let comprobar = || {
            consultas.set(consultas.get() + 1);
            r.clone()
        };
        let mut modos = Vec::new();
        let mut flujo =
            |modo: Modo, aviso: &mut dyn FnMut(Hito), preguntar: &mut dyn FnMut(&str) -> bool| {
                modos.push(modo);
                aviso(Hito::Consultado);
                if !preguntar("¿Seguir?") {
                    return Desenlace::SinTocar("cancelado por el usuario".into());
                }
                d.clone()
            };
        let consulta = || Consulta::de_lectura(&lectura);
        let peticiones = std::cell::RefCell::new(Vec::new());
        let extension = |version: Option<Version>, destino: Option<&Path>| {
            peticiones
                .borrow_mut()
                .push((version, destino.map(Path::to_path_buf)));
            e.clone()
        };
        let mut entrada = entrada.as_bytes();
        let codigo = ejecutar(
            &args,
            Mundo {
                instalada: v("5.0.0"),
                comprobar: &comprobar,
                diario: &consulta,
                extension: &extension,
                flujo: &mut flujo,
                entrada: &mut entrada,
                terminal,
                orden: &|resto| format!("<engram> {resto}"),
            },
            &mut out,
            &mut err,
        );
        Hecho {
            codigo,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
            modos,
            consultas: consultas.get(),
            extensiones: peticiones.into_inner(),
        }
    }

    fn lanzar(args: &[&str], r: Resultado) -> (i32, String, String) {
        let h = correr(args, r, Desenlace::Recuperada, "", false);
        (h.codigo, h.out, h.err)
    }

    #[test]
    fn texto_y_codigos_de_los_tres_desenlaces() {
        let (c, o, e) = lanzar(&["--comprobar"], Resultado::AlDia);
        assert_eq!(
            (c, o.as_str(), e.as_str()),
            (0, "Engram está al día (v5.0.0).\n", "")
        );
        let (c, o, e) = lanzar(&["--comprobar"], Resultado::HayNueva(v("5.1.0")));
        assert_eq!(c, 1);
        assert!(
            o.contains("v5.1.0")
                && o.contains("instalada: v5.0.0")
                && o.contains("`<engram> actualizar`"),
            "{o}"
        );
        assert!(e.is_empty());
        let (c, o, e) = lanzar(&["--comprobar"], Resultado::NoSePudo("sin red".into()));
        assert_eq!(c, 5);
        assert!(o.is_empty());
        assert!(e.contains("sin red"), "{e}");
    }

    #[test]
    fn json_lleva_el_estado_y_los_codigos_no_cambian() {
        let (c, o, _) = lanzar(&["--comprobar", "--json"], Resultado::HayNueva(v("5.1.0")));
        assert_eq!(c, 1);
        assert_eq!(
            o,
            "{\"estado\":\"hay_nueva\",\"instalada\":\"5.0.0\",\"nueva\":\"5.1.0\"}\n"
        );
        let (c, o, _) = lanzar(
            &["--json", "--comprobar"],
            Resultado::NoSePudo("x \"y\"".into()),
        );
        assert_eq!(c, 5);
        assert_eq!(
            o,
            "{\"estado\":\"no_se_pudo\",\"instalada\":\"5.0.0\",\"motivo\":\"x \\\"y\\\"\"}\n"
        );
        let (c, o, _) = lanzar(&["--comprobar", "--json"], Resultado::AlDia);
        assert_eq!(c, 0);
        assert_eq!(o, "{\"estado\":\"al_dia\",\"instalada\":\"5.0.0\"}\n");
    }

    #[test]
    fn silencioso_calla_y_sale_siempre_con_cero_pero_no_apaga_el_json() {
        for r in [
            Resultado::AlDia,
            Resultado::HayNueva(v("9.0.0")),
            Resultado::NoSePudo("m".into()),
        ] {
            let (c, o, e) = lanzar(&["--comprobar", "--silencioso"], r.clone());
            assert_eq!((c, o.as_str(), e.as_str()), (0, "", ""), "{r:?}");
            let (c, o, _) = lanzar(&["--comprobar", "--silencioso", "--json"], r);
            assert_eq!(c, 0);
            assert!(o.starts_with("{\"estado\":"), "{o}");
        }
    }

    /// Sin `--comprobar` se lanza el flujo (y no la comprobación) con el modo de los argumentos.
    #[test]
    fn sin_comprobar_lanza_el_flujo_con_su_modo() {
        let casos: [(&[&str], Modo); 5] = [
            (&[], Modo::Actualizar(None)),
            (&["--version", "5.2.0"], Modo::Actualizar(Some(v("5.2.0")))),
            (&["--volver"], Modo::Volver { confirmada: false }),
            (
                &["--volver", "--confirmar-restauracion", "--yes"],
                Modo::Volver { confirmada: true },
            ),
            (&["--recuperar", "--json"], Modo::Recuperar),
        ];
        for (args, modo) in casos {
            let h = correr(args, Resultado::AlDia, Desenlace::Recuperada, "", false);
            assert_eq!(h.modos, [modo], "{args:?}");
            assert_eq!(h.consultas, 0, "{args:?}");
            assert_eq!(h.codigo, 0, "{args:?}");
        }
    }

    /// Combinaciones sin sentido: error de uso y ni flujo ni comprobación.
    #[test]
    fn combinaciones_invalidas_son_error_de_uso() {
        for args in [
            &["--volver", "--recuperar"][..],
            &["--comprobar", "--volver"],
            &["--version", "5.1.0", "--recuperar"],
            &["--silencioso"],
            &["--comprobar", "--yes"],
            &["--confirmar-restauracion"],
            &["--version"],
            &["--version", "cinco"],
        ] {
            let h = correr(args, Resultado::AlDia, Desenlace::Recuperada, "", false);
            assert_eq!(h.codigo, 4, "{args:?}");
            assert!(h.modos.is_empty() && h.consultas == 0, "{args:?}");
            assert!(h.err.starts_with("engram actualizar: "), "{}", h.err);
        }
    }

    /// Cada desenlace con su código y su texto: el reinicio del cliente tras actualizar o volver,
    /// la orden manual con el 2.
    #[test]
    fn desenlaces_del_flujo_codigos_y_texto() {
        let actualizada = Desenlace::Actualizada {
            anterior: v("5.0.0"),
            nueva: v("5.1.0"),
            proto_cambia: true,
            avisos: vec!["ejecuta `engram instalar --apply`".into()],
        };
        let h = correr(&[], Resultado::AlDia, actualizada, "", false);
        assert_eq!(h.codigo, 0);
        assert!(h.out.contains("de v5.0.0 a v5.1.0"), "{}", h.out);
        assert!(h.out.contains("IMPRESCINDIBLE: reinicia"), "{}", h.out);
        assert!(
            h.out.contains(Hito::Consultado.texto()),
            "progreso: {}",
            h.out
        );
        assert!(h.err.contains("Aviso: ejecuta"), "{}", h.err);

        let vuelta = Desenlace::Vuelta {
            motivo: "no arranca".into(),
            avisos: vec![],
        };
        let h = correr(&[], Resultado::AlDia, vuelta, "", false);
        assert_eq!(h.codigo, 1);
        assert!(h
            .err
            .contains("ha vuelto a la versión anterior: no arranca"));

        let manual = Desenlace::Manual {
            motivo: "sin copia".into(),
            orden: "\"x\" actualizar --recuperar".into(),
        };
        let h = correr(&[], Resultado::AlDia, manual, "", false);
        assert_eq!(h.codigo, 2);
        assert!(
            h.err.contains("Ejecuta: \"x\" actualizar --recuperar"),
            "{}",
            h.err
        );

        let h = correr(
            &[],
            Resultado::AlDia,
            Desenlace::SinTocar("red".into()),
            "",
            false,
        );
        assert_eq!(h.codigo, 3);
        assert!(h.err.contains("No se ha tocado nada: red"));
    }

    /// Con `--json`, la salida estándar es UNA línea JSON y el progreso va a la de errores.
    #[test]
    fn json_del_flujo_en_una_linea() {
        let d = Desenlace::Manual {
            motivo: "m".into(),
            orden: "o".into(),
        };
        let h = correr(&["--json"], Resultado::AlDia, d, "", false);
        assert_eq!(h.codigo, 2);
        assert_eq!(
            h.out,
            "{\"desenlace\":\"manual\",\"codigo\":2,\"instalada\":\"5.0.0\",\"motivo\":\"m\",\"orden\":\"o\"}\n"
        );
        assert!(h.err.contains(Hito::Consultado.texto()));
    }

    /// H17: tras actualizar o volver, `instalada` es la versión que queda, no la del proceso que
    /// ejecuta (5.0.0 en el arnés); los desenlaces que no la declaran conservan la del proceso.
    #[test]
    fn el_json_dice_la_version_que_quedo_instalada() {
        let actualizada = Desenlace::Actualizada {
            anterior: v("5.0.0"),
            nueva: v("5.1.0"),
            proto_cambia: false,
            avisos: vec![],
        };
        let h = correr(
            &["--yes", "--json"],
            Resultado::AlDia,
            actualizada,
            "",
            false,
        );
        assert!(h.out.contains("\"instalada\":\"5.1.0\""), "{}", h.out);
        let vuelta = Desenlace::VueltaManual {
            desde: v("5.0.0"),
            a: v("4.9.0"),
            avisos: vec![],
        };
        let h = correr(
            &["--volver", "--yes", "--json"],
            Resultado::AlDia,
            vuelta,
            "",
            false,
        );
        assert!(h.out.contains("\"instalada\":\"4.9.0\""), "{}", h.out);
        let sin_tocar = Desenlace::SinTocar("red".into());
        let h = correr(&["--yes", "--json"], Resultado::AlDia, sin_tocar, "", false);
        assert!(h.out.contains("\"instalada\":\"5.0.0\""), "{}", h.out);
    }

    /// Recuperar apartando un diario ilegible: se dice dónde quedó (texto y JSON) y sale con 0.
    #[test]
    fn recuperada_sin_diario_dice_donde_quedo_el_apartado() {
        let d = Desenlace::RecuperadaSinDiario {
            diario: PathBuf::from("d/actualizador.json.ilegible-x"),
        };
        let h = correr(
            &["--recuperar", "--json"],
            Resultado::AlDia,
            d.clone(),
            "",
            false,
        );
        assert_eq!(h.codigo, 0);
        assert_eq!(
            h.out,
            "{\"desenlace\":\"recuperada\",\"codigo\":0,\"instalada\":\"5.0.0\",\"diario_apartado\":\"d/actualizador.json.ilegible-x\"}
"
        );
        let h = correr(&["--recuperar"], Resultado::AlDia, d, "", false);
        assert!(h.out.contains("actualizador.json.ilegible-x"), "{}", h.out);
        assert!(h.out.contains("sin borrarlo"), "{}", h.out);
    }

    /// Solo se pregunta con terminal y sin `--yes`; un «no» (o la entrada cerrada) cancela.
    #[test]
    fn la_pregunta_solo_con_terminal_y_sin_si() {
        let correr_con = |args: &[&str], entrada: &str, terminal: bool| {
            correr(
                args,
                Resultado::AlDia,
                Desenlace::Recuperada,
                entrada,
                terminal,
            )
            .codigo
        };
        assert_eq!(correr_con(&[], "n\n", true), 3);
        assert_eq!(correr_con(&[], "", true), 3);
        assert_eq!(correr_con(&[], "sí\n", true), 0);
        assert_eq!(correr_con(&["--yes"], "n\n", true), 0);
        assert_eq!(correr_con(&[], "n\n", false), 0);
    }

    #[test]
    fn un_argumento_desconocido_es_error_de_uso() {
        let (c, _, e) = lanzar(&["--comprobar", "--instalar"], Resultado::AlDia);
        assert_eq!(c, 4);
        assert!(e.contains("--instalar"), "{e}");
    }

    /// La cadena entera con una release firmada de verdad (llavero de prueba y servidor local): la
    /// orden, la comprobación, el canal y la caché dan los códigos 0 y 1 y el JSON de la extensión.
    /// El producto aún no puede hacerlo (su llavero está vacío), de ahí que esto sea la única
    /// cobertura de los desenlaces «al día» y «hay nueva» de punta a punta.
    #[test]
    fn de_extremo_a_extremo_con_una_release_firmada() {
        for (publicada, esperado_codigo, esperado_estado) in
            [("5.1.0", 1, "hay_nueva"), ("5.0.0", 0, "al_dia")]
        {
            let t = Temporal::nueva("consola-e2e");
            let ruta = t.0.join("data").join("update-check.json");
            let (p, h) = servir(&release(publicada, 64), 2);
            let canal = canal_en(p);
            let exclusion = Exclusion::nueva();
            let r = comprobar_con(
                &exclusion,
                &canal,
                &llavero(1),
                &opciones(),
                &ruta,
                v("5.0.0"),
                1_796_551_200_000,
            );
            let (c, o, _) = lanzar(&["--comprobar", "--json"], r);
            h.join().unwrap();
            assert_eq!(c, esperado_codigo, "{o}");
            assert!(
                o.contains(&format!("\"estado\":\"{esperado_estado}\"")),
                "{o}"
            );
            let guardada = crate::actualizador::cache::leer(&ruta).unwrap();
            assert_eq!(guardada.ultima, Some(v(publicada)));
        }
    }

    #[test]
    fn diario_dice_si_abre_por_cada_fase_sin_tocar_nada() {
        use crate::actualizador::diario::guarda::pruebas::{lectura_en, tabla};
        use crate::actualizador::diario::Apertura;
        for (fase, abre) in tabla() {
            let nombre = fase.nombre();
            let h = correr_con_diario(
                &["--diario", "--json"],
                Resultado::AlDia,
                Desenlace::Recuperada,
                "",
                false,
                lectura_en(fase),
            );
            // Siempre 0, sin flujo ni comprobación: solo se pregunta al diario.
            assert_eq!(h.codigo, 0, "fase {nombre}");
            assert!(h.modos.is_empty() && h.consultas == 0, "fase {nombre}");
            // El aviso es el mismo texto que acata el demonio (un solo dueño).
            let aviso = Apertura::de_fase(&fase).aviso();
            assert_eq!(aviso.is_none(), abre, "fase {nombre}");
            let esperado = objeto([
                ("abre", Valor::Booleano(abre)),
                ("fase", Valor::Texto(nombre.to_string())),
                ("aviso", aviso.map_or(Valor::Nulo, Valor::Texto)),
            ]);
            assert_eq!(
                h.out,
                format!(
                    "{}
",
                    escribir(&esperado).unwrap()
                ),
                "fase {nombre}"
            );
        }
    }

    #[test]
    fn diario_ausente_ilegible_y_texto_plano() {
        let h = correr(
            &["--diario", "--json"],
            Resultado::AlDia,
            Desenlace::Recuperada,
            "",
            false,
        );
        assert_eq!(
            h.out,
            "{\"abre\":true,\"fase\":\"reposo\",\"aviso\":null}
"
        );
        let ilegible = crate::actualizador::diario::Diario::leer(b"no es un diario").unwrap_err();
        let h = correr_con_diario(
            &["--diario", "--json"],
            Resultado::AlDia,
            Desenlace::Recuperada,
            "",
            false,
            Lectura::Ilegible(ilegible),
        );
        assert_eq!(h.codigo, 0);
        assert!(
            h.out.contains("\"abre\":false")
                && h.out.contains("\"fase\":\"ilegible\"")
                && h.out.contains("--recuperar"),
            "{}",
            h.out
        );
        let h = correr(
            &["--diario"],
            Resultado::AlDia,
            Desenlace::Recuperada,
            "",
            false,
        );
        assert!(
            h.out.starts_with("El demonio puede abrir la base"),
            "{}",
            h.out
        );
    }

    #[test]
    fn diario_no_se_combina_con_otros_modos() {
        for otro in [
            &["--diario", "--comprobar"][..],
            &["--diario", "--recuperar"],
            &["--diario", "--volver"],
            &["--diario", "--yes"],
        ] {
            let h = correr(otro, Resultado::AlDia, Desenlace::Recuperada, "", false);
            assert_eq!(h.codigo, 4, "{otro:?}");
        }
    }

    fn bajada() -> DesenlaceExtension {
        DesenlaceExtension::Descargada(extension::Descargada {
            version: v("5.1.0"),
            ruta: PathBuf::from("/abs/sugo-engram-win32-x64-5.1.0.vsix"),
            sha256: crate::cifra::Huella::de_contenido(b"vsix"),
            bytes: 1234,
        })
    }

    /// Contrato exacto de `--extension --json`: una línea por desenlace, con los códigos 0, 3 y 5.
    #[test]
    fn extension_json_es_una_linea_por_desenlace_con_su_codigo() {
        let h = correr_extension(&["--extension", "--json"], bajada());
        assert_eq!(h.codigo, 0);
        assert_eq!(
            h.out,
            format!(
                "{{\"estado\":\"descargada\",\"version\":\"5.1.0\",\"ruta\":\"/abs/sugo-engram-win32-x64-5.1.0.vsix\",\"sha256\":\"{}\",\"bytes\":1234}}\n",
                crate::cifra::Huella::de_contenido(b"vsix")
            )
        );
        assert!(h.err.is_empty());
        let h = correr_extension(
            &["--json", "--extension"],
            DesenlaceExtension::SinTocar("sin VSIX".into()),
        );
        assert_eq!(h.codigo, 3);
        assert_eq!(
            h.out,
            "{\"estado\":\"sin_tocar\",\"motivo\":\"sin VSIX\"}\n"
        );
        let h = correr_extension(
            &["--extension", "--json"],
            DesenlaceExtension::NoSePudo("firma \"x\"".into()),
        );
        assert_eq!(h.codigo, 5);
        assert_eq!(
            h.out,
            "{\"estado\":\"no_se_pudo\",\"motivo\":\"firma \\\"x\\\"\"}\n"
        );
        // La orden no usa el flujo, ni la comprobación, ni el diario.
        assert!(h.modos.is_empty() && h.consultas == 0);
    }

    #[test]
    fn extension_en_texto_y_con_sus_argumentos() {
        let h = correr_extension(&["--extension"], bajada());
        assert_eq!(h.codigo, 0);
        assert!(
            h.out.contains("v5.1.0") && h.out.contains("sugo-engram-win32-x64-5.1.0.vsix"),
            "{}",
            h.out
        );
        let h = correr_extension(&["--extension"], DesenlaceExtension::NoSePudo("red".into()));
        assert_eq!(h.codigo, 5);
        assert!(h.out.is_empty() && h.err.contains("red"), "{}", h.err);
        let h = correr_extension(
            &["--extension"],
            DesenlaceExtension::SinTocar("nada".into()),
        );
        assert_eq!(h.codigo, 3);
        // `--version` y `--destino` llegan a la descarga tal cual; sin ellos, `None` (el que la
        // arma pone la versión del ejecutable y la carpeta de la instalación).
        let h = correr_extension(
            &[
                "--extension",
                "--version",
                "5.2.0",
                "--destino",
                "/tmp/vsix",
            ],
            bajada(),
        );
        assert_eq!(
            h.extensiones,
            [(Some(v("5.2.0")), Some(PathBuf::from("/tmp/vsix")))]
        );
        let h = correr_extension(&["--extension"], bajada());
        assert_eq!(h.extensiones, [(None, None)]);
    }

    /// `--extension` es un modo propio: no se combina, `--destino` y `--yes` no valen fuera de lo
    /// suyo, y `--version` sigue siendo el modo de instalar si no va con `--extension`.
    #[test]
    fn extension_no_se_combina_y_destino_es_solo_suyo() {
        for mal in [
            &["--extension", "--comprobar"][..],
            &["--extension", "--volver"],
            &["--extension", "--recuperar"],
            &["--extension", "--diario"],
            &["--extension", "--yes"],
            &["--extension", "--silencioso"],
            &["--extension", "--confirmar-restauracion"],
            &["--destino", "/tmp/x"],
            &["--destino", "/tmp/x", "--version", "5.1.0"],
            &["--extension", "--destino"],
        ] {
            let h = correr_extension(mal, bajada());
            assert_eq!(h.codigo, 4, "{mal:?}");
            assert!(h.extensiones.is_empty() && h.modos.is_empty(), "{mal:?}");
        }
        // `--version` solo, como siempre, lanza el flujo de instalar.
        let h = correr(
            &["--version", "5.2.0"],
            Resultado::AlDia,
            Desenlace::Recuperada,
            "",
            false,
        );
        assert_eq!(h.modos, [Modo::Actualizar(Some(v("5.2.0")))]);
        assert!(h.extensiones.is_empty());
    }
}
