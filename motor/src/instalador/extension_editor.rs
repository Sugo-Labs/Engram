//! Poner y quitar la extensión de VS Code de SUGO Engram en los editores: dueño ÚNICO de ese paso.
//!
//! La extensión es parte de Engram (su centro de control: estado y parte de la aplicación), no un
//! extra: el instalador la deja siempre en cada editor en uso, sustituye una más antigua por la de
//! la versión del ejecutable y NUNCA retrocede una más nueva. Un editor está «en uso» si existe su
//! carpeta `extensions` ([`super::editores`]); uno que no se maneja con orden de consola (el
//! servidor remoto de VS Code) se mira igual, aunque desde aquí no se le pueda poner ni quitar nada.
//!
//! Regla por editor ([`Estado`]):
//! - Ausente, anterior (5.x vieja) u obsoleta (4.x): se intenta poner la del ejecutable (el
//!   `--install-extension --force` ya sustituye a la vieja).
//! - Obsoleta y la nueva NO se puede poner (sin VSIX o la orden falla; no si se rechaza la VSIX
//!   que dio el usuario, que no lanza ningún editor): se DESINSTALA igualmente,
//!   porque la de la 4.x es dañina (puede volver a arrancar la 4.x y deshacer el relevo). Si aun así
//!   sobrevive (sin orden de consola, o la desinstalación falla) es un paso FALLIDO de quien llama.
//! - Ausente o anterior que no se pueden poner: aviso, nada dañino queda.
//! - Al día o posterior: no se toca.
//!
//! Con una VSIX del usuario (`--vsix`) se lee antes su versión ([`super::lector_vsix`]): una
//! ilegible o de la 4.x no se instala en ningún editor (ni se lanza ninguno), y en un editor cuya
//! extensión es más nueva que la VSIX tampoco, salvo `--permitir-retroceso` ([`VsixDada`]).
//!
//! Tras actuar se relee el estado: solo cuenta lo que queda de verdad.
//!
//! La descarga verificada es de [`crate::actualizador::extension`] (lo mismo que
//! `engram actualizar --extension`) y el lanzamiento de la orden, de
//! [`super::version_claude::lanzar_programa`]; ambos entran por [`MundoEditores`] para probar sin
//! red ni procesos. Solo se descarga si algún editor la necesita Y se puede lanzar su orden.
//!
//! Puerta pública: [`MundoEditores`], [`Resumen`], [`VsixDada`], [`planificar`], [`aplicar`],
//! [`aplicar_paso`], [`avisos_de_salud`], [`planificar_retirada`], [`aplicar_retirada`].

use super::accion::{Accion, Efecto, Tipo};
use super::consola::Nivel;
use super::contexto::Contexto;
use super::editores::{editores_en_uso, localizar_orden, Editor};
use super::entorno::Entorno;
use super::error::ErrorInstalador;
use super::estado_extension::{
    esta_instalada, estado_de, situacion_en, Estado, Situacion, ID_EXTENSION, PRIMERA_COMPATIBLE,
};
use super::lector_vsix::version_de_vsix;
use super::orden_en_path::{orden as como_se_teclea, orden_del_proceso};
use super::version_claude::lanzar_programa;
use crate::actualizador::extension::{bajar_del_proceso, DesenlaceExtension};
use crate::actualizador::Version;
use crate::config::Config;
use crate::rutas::Rutas;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Tope de una orden de editor: instalar una VSIX descomprime y registra, más lento que preguntar.
const TOPE_ORDEN: Duration = Duration::from_secs(120);

/// Remedio que acompaña a cada aviso, dicho igual en el instalador, el diagnóstico y la orden.
/// `orden` es cómo se teclea `engram <resto>` en este equipo.
fn remedio(orden: &dyn Fn(&str) -> String) -> String {
    format!(
        "`{}` (sin conexión, `{}`) o «Extensiones → Instalar desde VSIX…» en el editor",
        orden("instalar-extension"),
        orden("instalar-extension --vsix <fichero>")
    )
}

/// Descarga de la VSIX verificada (versión, carpeta de descargas).
pub type Descarga = Box<dyn Fn(Version, &Path) -> DesenlaceExtension>;
/// Lanzamiento de una orden de editor (programa, argumentos): `true` si terminó con código 0.
pub type Lanzamiento = Box<dyn Fn(&Path, &[&str]) -> bool>;

/// El mundo exterior de este paso, inyectable como el resto del [`Entorno`].
pub struct MundoEditores {
    /// Baja la VSIX de la versión pedida a la carpeta dada.
    pub descargar: Descarga,
    /// Lanza la orden de un editor.
    pub lanzar: Lanzamiento,
}

impl MundoEditores {
    /// El de producción: descarga firmada de la release y procesos reales.
    pub fn real() -> Self {
        Self {
            descargar: Box::new(|version, carpeta| {
                bajar_del_proceso(&Config::desde_proceso(), version, carpeta)
            }),
            lanzar: Box::new(|programa, args| lanzar_programa(programa, args, TOPE_ORDEN)),
        }
    }

    /// El de las pruebas que no son de este paso: sin red y sin procesos (nada se descarga ni se
    /// lanza jamás por descuido).
    #[cfg(test)]
    pub fn de_prueba() -> Self {
        Self {
            descargar: Box::new(|_, _| DesenlaceExtension::SinTocar("sin red en pruebas".into())),
            lanzar: Box::new(|_, _| false),
        }
    }
}

/// Resultado de [`aplicar`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Resumen {
    /// Editores CON orden de consola que se quedaron sin la extensión al día tras intentarlo (la
    /// orden falla, no hay VSIX, la VSIX se rechaza): un fallo.
    pub fallidos: usize,
    /// Mensajes de las extensiones obsoletas (4.x) que SOBREVIVEN: son un paso fallido.
    pub obsoletas_vivas: Vec<String>,
    /// ¿Se instaló o desinstaló algo? Entonces el editor debe recargarse.
    pub cambiado: bool,
}

impl Resumen {
    /// ¿Falló el paso? Lo decide aquí, para que la orden no lo recalcule.
    ///
    /// Falla un editor CON orden que se quedó sin ella, o una extensión de la 4.x que sobrevive
    /// (también en un editor sin orden: puede deshacer el traslado). Que falte la orden de consola
    /// es solo aviso: repetir no lo arreglaría y ya se dijo el camino manual (causa raíz: la orden
    /// salía con 1 por eso).
    pub fn ha_fallado(&self) -> bool {
        self.fallidos > 0 || !self.obsoletas_vivas.is_empty()
    }
}

/// La VSIX que da el usuario (`engram instalar-extension --vsix <fichero>`).
#[derive(Debug, Clone, Copy)]
pub struct VsixDada<'a> {
    /// El fichero.
    pub ruta: &'a Path,
    /// `--permitir-retroceso`: se instala aunque sea más vieja que la que ya tiene un editor. Nunca
    /// deja pasar una anterior a [`PRIMERA_COMPATIBLE`].
    pub permitir_retroceso: bool,
}

/// Un editor en uso y la situación de su extensión.
struct Revision {
    editor: Editor,
    situacion: Situacion,
}

/// Versión del propio ejecutable; `None` si no es `X.Y.Z` (no se puede decidir nada).
fn propia(entorno: &Entorno) -> Option<Version> {
    Version::leer(&entorno.version).ok()
}

/// Editores en uso bajo `home` con la situación de su extensión.
fn revisar(home: &str, propia: Version) -> Vec<Revision> {
    editores_en_uso(home)
        .into_iter()
        .filter_map(|editor| {
            let situacion = situacion_en(&editor.extensiones(home), propia);
            // Solo se omite en `Ausente`: si queda una extensión previa (5.x vieja o 4.x dañina),
            // sigue revisándose para actualizarla o desinstalarla.
            if editor.sustituido_en(home) && situacion.estado == Estado::Ausente {
                return None;
            }
            Some(Revision { editor, situacion })
        })
        .collect()
}

/// Nombre con el que se cita un editor (su orden de consola).
fn nombre(editor: &Editor) -> &'static str {
    editor.orden.unwrap_or(editor.carpeta)
}

/// Carpeta de descargas de la VSIX de esta instalación.
fn carpeta_de_descargas(raiz: impl AsRef<Path>) -> PathBuf {
    Rutas::desde_raiz(raiz.as_ref()).carpeta_de_extension()
}

/// Lo que se hará con un editor (el texto del plan).
fn frase_de_plan(r: &Revision, propia: Version) -> String {
    let editor = nombre(&r.editor);
    if r.editor.orden.is_none() {
        return match r.situacion.estado {
            Estado::Obsoleta(v) => format!(
                "Extensión en {editor}: la extensión {v} es de la 4.x y desde aquí no se puede quitar (no tiene orden de consola); el paso fallará con la instrucción para quitarla a mano"
            ),
            _ => format!(
                "Extensión en {editor}: no tiene orden de consola; se avisará de cómo poner la {propia}"
            ),
        };
    }
    match r.situacion.estado {
        Estado::Obsoleta(v) => format!(
            "Extensión en {editor}: se sustituirá la extensión {v} por la {propia} (si no se puede descargar la nueva, la antigua se desinstalará)"
        ),
        Estado::Anterior(v) => {
            format!("Extensión en {editor}: se sustituirá la extensión {v} por la {propia}")
        }
        _ => format!("Extensión en {editor}: instalar {propia} (no estaba instalada)"),
    }
}

/// Planifica el paso: `None` si ningún editor en uso necesita la extensión. NO descarga ni lanza
/// nada: solo mira el disco.
pub fn planificar(entorno: &Entorno) -> Option<Accion> {
    let propia = propia(entorno)?;
    let frases: Vec<String> = revisar(&entorno.home, propia)
        .iter()
        .filter(|r| r.situacion.estado.necesita_instalar())
        .map(|r| frase_de_plan(r, propia))
        .collect();
    if frases.is_empty() {
        return None;
    }
    Some(Accion {
        titulo: "Extensión de VS Code de SUGO Engram".to_string(),
        ruta: carpeta_de_descargas(&entorno.raiz)
            .to_string_lossy()
            .into_owned(),
        tipo: Tipo::Extension,
        descripcion: format!("{} (VSIX verificada de la release)", frases.join("; ")),
        efecto: Efecto::Extension,
    })
}

/// Aviso por editor, con el remedio general ([`remedio`]).
fn avisar(cx: &mut Contexto, editor: &Editor, causa: &str) {
    let entorno = cx.entorno;
    let general = remedio(&|resto| como_se_teclea(entorno, resto));
    avisar_con(cx, editor, causa, &general);
}

/// Aviso por editor con el `remedio` dado.
fn avisar_con(cx: &mut Contexto, editor: &Editor, causa: &str, remedio: &str) {
    cx.consola.log(
        Nivel::Aviso,
        &format!(
            "Extensión en {}: {causa}. Para ponerla: {remedio}.",
            nombre(editor)
        ),
    );
}

/// Remedio de un editor SIN orden de consola utilizable. Repetir `engram instalar-extension` volvería
/// a fallar igual (no hay orden con la que instalar), así que solo se cuenta el camino manual del
/// propio editor, con el fichero a la vista: el `--vsix` dado o, si no, la carpeta donde
/// `engram actualizar --extension` deja la VSIX verificada. Dueño del texto para `aplicar` y para
/// [`avisos_de_salud`]; `actualizar` es cómo se teclea esa orden en este equipo.
fn remedio_sin_orden(vsix: Option<&Path>, carpeta_de_descargas: &Path, actualizar: &str) -> String {
    match vsix {
        Some(f) => format!(
            "en ese editor, «Extensiones → Instalar desde VSIX…» con el fichero {}",
            f.display()
        ),
        None => format!(
            "en ese editor, «Extensiones → Instalar desde VSIX…» con la VSIX de {} (la deja ahí `{actualizar}`)",
            carpeta_de_descargas.display()
        ),
    }
}

/// Mensaje de una extensión obsoleta que no se pudo quitar: qué editor y carpeta, el porqué en una
/// línea y el remedio manual.
fn mensaje_obsoleta_viva(
    editor: &Editor,
    version: Version,
    carpeta: Option<&Path>,
    instalar: &str,
) -> String {
    let donde = carpeta.map_or_else(String::new, |c| format!(" en {}", c.display()));
    format!(
        "Extensión en {}: la extensión {version} de la 4.x sigue instalada{donde} y puede volver a arrancar la 4.x y deshacer el traslado. Quítala a mano (en el editor: Extensiones → SUGO Engram → Desinstalar) y después ejecuta `{instalar}`.",
        nombre(editor)
    )
}

/// Anota una extensión obsoleta que no se pudo tratar (sin orden de consola).
fn anotar_si_sigue_obsoleta(resumen: &mut Resumen, r: &Revision, entorno: &Entorno) {
    if let Estado::Obsoleta(v) = r.situacion.estado {
        resumen.obsoletas_vivas.push(mensaje_obsoleta_viva(
            &r.editor,
            v,
            r.situacion.carpeta.as_deref(),
            &como_se_teclea(entorno, "instalar-extension"),
        ));
    }
}

/// Pone la extensión en cada editor en uso que la necesite, y quita la obsoleta que no se pueda
/// sustituir. `vsix` es el fichero dado por el usuario (entonces no se descarga nada). No devuelve
/// error: lo que no sale se dice como aviso y se cuenta en el [`Resumen`].
pub fn aplicar(cx: &mut Contexto, vsix: Option<VsixDada<'_>>) -> Resumen {
    let entorno = cx.entorno;
    let mut resumen = Resumen::default();
    let Some(propia) = propia(entorno) else {
        cx.consola.log(
            Nivel::Aviso,
            "Extensión de VS Code: la versión de este ejecutable no se entiende; no se toca ninguna.",
        );
        return resumen;
    };
    let revisiones = revisar(&entorno.home, propia);
    if revisiones.is_empty() {
        cx.consola.log(
            Nivel::Info,
            "No hay ningún editor de la familia VS Code en uso: no hay extensión que instalar.",
        );
        return resumen;
    }
    let (pendientes, al_dia): (Vec<_>, Vec<_>) = revisiones
        .into_iter()
        .partition(|r| r.situacion.estado.necesita_instalar());
    for r in &al_dia {
        let estado = match r.situacion.estado {
            Estado::Posterior(v) => format!("ya tiene la {v} (más nueva; no se toca)"),
            _ => "ya está al día".to_string(),
        };
        cx.consola.log(
            Nivel::Info,
            &format!("Extensión en {}: {estado}.", nombre(&r.editor)),
        );
    }
    // Solo se busca la orden de los que la necesitan; sin orden no se puede hacer nada por ellos
    // (ni siquiera quitar una obsoleta).
    let mut con_orden = Vec::new();
    for r in pendientes {
        match localizar_orden(entorno, &r.editor) {
            Some(orden) => con_orden.push((r, orden)),
            None => {
                // Uno que no se maneja con orden (el servidor remoto de VS Code) recibe el mismo
                // trato que uno cuya orden no aparece; solo cambia cómo se dice.
                let causa = if r.editor.orden.is_none() {
                    "no tiene orden de consola (sus extensiones las pone el editor que se conecta a este equipo)"
                } else {
                    "no se encuentra su orden de consola"
                };
                let remedio = remedio_sin_orden(
                    vsix.map(|d| d.ruta),
                    &carpeta_de_descargas(&entorno.raiz),
                    &como_se_teclea(entorno, "actualizar --extension"),
                );
                avisar_con(cx, &r.editor, causa, &remedio);
                anotar_si_sigue_obsoleta(&mut resumen, &r, entorno);
            }
        }
    }
    if con_orden.is_empty() {
        return resumen;
    }
    let fichero = match conseguir_vsix(cx, vsix.map(|d| d.ruta), propia) {
        Ok(f) => Ok(f),
        Err(SinVsix::NoHay(causa)) => Err(causa),
        // Una VSIX del usuario rechazada no lanza ningún editor, ni para quitar una obsoleta: el
        // usuario pidió instalar ESA y no se hace nada que no haya pedido.
        Err(SinVsix::Rechazada(causa)) => {
            let general = remedio(&|resto| como_se_teclea(entorno, resto));
            cx.consola.log(
                Nivel::Aviso,
                &format!("Extensión de VS Code: {causa}. Para ponerla: {general}."),
            );
            for (r, _) in &con_orden {
                resumen.fallidos += 1;
                anotar_si_sigue_obsoleta(&mut resumen, r, entorno);
            }
            return resumen;
        }
    };
    let permitir_retroceso = vsix.is_some_and(|d| d.permitir_retroceso);
    for (r, orden) in con_orden {
        let hecho = match &fichero {
            Ok(f) => match retroceso(&r, f.version) {
                Some(instalada) if !permitir_retroceso => {
                    avisar_retroceso(cx, &r.editor, f.version, instalada);
                    false
                }
                _ => instalar_en(cx, &r, &orden, &f.ruta, propia, &mut resumen),
            },
            Err(causa) => {
                avisar(cx, &r.editor, causa);
                false
            }
        };
        if hecho {
            continue;
        }
        resumen.fallidos += 1;
        // La de la 4.x es dañina: si no se puede sustituir, se quita. Se relee antes porque una
        // instalación a medias pudo cambiar lo que hay.
        let ahora = situacion_en(&r.editor.extensiones(&cx.entorno.home), propia);
        if matches!(ahora.estado, Estado::Obsoleta(_)) {
            desinstalar_obsoleta(cx, &r.editor, &orden, propia, &mut resumen);
        }
    }
    if resumen.cambiado {
        cx.consola.log(
            Nivel::Info,
            "Recarga la ventana del editor (o reinícialo): hasta entonces sigue cargada la extensión anterior.",
        );
    }
    resumen
}

/// Desinstala la extensión obsoleta de un editor y relee: si sigue obsoleta, queda anotada como
/// viva; si desaparece, queda ausente (con su aviso).
fn desinstalar_obsoleta(
    cx: &mut Contexto,
    editor: &Editor,
    orden: &Path,
    propia: Version,
    resumen: &mut Resumen,
) {
    if (cx.entorno.editores.lanzar)(orden, &["--uninstall-extension", ID_EXTENSION]) {
        resumen.cambiado = true;
    }
    let ahora = situacion_en(&editor.extensiones(&cx.entorno.home), propia);
    match ahora.estado {
        Estado::Obsoleta(v) => resumen.obsoletas_vivas.push(mensaje_obsoleta_viva(
            editor,
            v,
            ahora.carpeta.as_deref(),
            &como_se_teclea(cx.entorno, "instalar-extension"),
        )),
        _ => cx.consola.log(
            Nivel::Aviso,
            &format!(
                "Extensión en {}: la extensión de la 4.x se ha desinstalado porque no se pudo poner la nueva (puede volver a arrancar la 4.x).",
                nombre(editor)
            ),
        ),
    }
}

/// La VSIX que se va a instalar y la versión que trae dentro.
struct Vsix {
    ruta: PathBuf,
    version: Version,
}

/// Por qué no hay VSIX que instalar.
enum SinVsix {
    /// No se pudo conseguir (descarga imposible o fichero ausente): la obsoleta se quita igualmente.
    NoHay(String),
    /// La VSIX del usuario se rechaza (versión ilegible o anterior a la primera compatible): no se
    /// lanza ningún editor.
    Rechazada(String),
}

/// La VSIX a instalar: la que dio el usuario o la descarga verificada.
///
/// La del usuario se abre ANTES de lanzar ningún editor para saber qué versión trae (causa raíz:
/// se instalaba con `--force` sin mirarla, y una de la 4.x sustituía a la 5.x y después se
/// retiraba por obsoleta, dejando el editor sin extensión). Invariante: una VSIX cuya versión no se
/// lee o que es [`Estado::Obsoleta`] no se instala nunca, con o sin `--permitir-retroceso`. La
/// descargada trae la versión del manifiesto firmado, que es la propia.
fn conseguir_vsix(cx: &Contexto, vsix: Option<&Path>, propia: Version) -> Result<Vsix, SinVsix> {
    if let Some(f) = vsix {
        if !f.is_file() {
            return Err(SinVsix::NoHay(format!(
                "el fichero {} no existe",
                f.display()
            )));
        }
        let version = version_de_vsix(f).map_err(|e| {
            SinVsix::Rechazada(format!("{e}; no se instala (fichero: {})", f.display()))
        })?;
        if let Estado::Obsoleta(v) = estado_de(version, propia) {
            return Err(SinVsix::Rechazada(format!(
                "la VSIX {} trae la {v}, anterior a la {PRIMERA_COMPATIBLE} (es de la 4.x: no funciona con este motor y puede volver a arrancar la 4.x); no se instala",
                f.display()
            )));
        }
        return Ok(Vsix {
            ruta: f.to_path_buf(),
            version,
        });
    }
    let carpeta = carpeta_de_descargas(&cx.entorno.raiz);
    match (cx.entorno.editores.descargar)(propia, &carpeta) {
        DesenlaceExtension::Descargada(d) => Ok(Vsix {
            ruta: d.ruta,
            version: d.version,
        }),
        // Tono sereno: antes de publicarse una versión, no tener VSIX es lo normal.
        DesenlaceExtension::SinTocar(m) => Err(SinVsix::NoHay(format!(
            "no hay VSIX de la {propia} que bajar ({m})"
        ))),
        DesenlaceExtension::NoSePudo(m) => {
            Err(SinVsix::NoHay(format!("no se pudo bajar la VSIX ({m})")))
        }
    }
}

/// La versión que ya tiene el editor si instalar `vsix` la retrocedería; `None` si no.
fn retroceso(r: &Revision, vsix: Version) -> Option<Version> {
    match r.situacion.estado {
        Estado::Obsoleta(v) | Estado::Anterior(v) | Estado::Posterior(v) if vsix < v => Some(v),
        _ => None,
    }
}

/// Aviso de un editor al que la VSIX retrocedería: no se toca, y se dice cómo forzarlo.
fn avisar_retroceso(cx: &mut Contexto, editor: &Editor, vsix: Version, instalada: Version) {
    avisar_con(
        cx,
        editor,
        &format!("la VSIX trae la {vsix}, más vieja que la {instalada} que ya tiene; no se instala para no retrocederla"),
        &format!("una VSIX igual o más nueva, o repite con `--permitir-retroceso` si de verdad quieres volver a la {vsix}"),
    );
}

/// Instala `vsix` en un editor y comprueba que la extensión quedó al día. `true` si lo logró.
fn instalar_en(
    cx: &mut Contexto,
    r: &Revision,
    orden: &Path,
    vsix: &Path,
    propia: Version,
    resumen: &mut Resumen,
) -> bool {
    let ruta = vsix.to_string_lossy();
    if !(cx.entorno.editores.lanzar)(orden, &["--install-extension", &ruta, "--force"]) {
        avisar(cx, &r.editor, "la orden del editor devolvió un error");
        return false;
    }
    resumen.cambiado = true;
    let ahora = situacion_en(&r.editor.extensiones(&cx.entorno.home), propia);
    if ahora.estado == Estado::AlDia {
        let cambio = match r.situacion.estado {
            Estado::Obsoleta(v) | Estado::Anterior(v) => format!("sustituye a la {v}"),
            _ => "antes no estaba".to_string(),
        };
        cx.consola.log(
            Nivel::Exito,
            &format!(
                "Extensión en {}: instalada la {propia} ({cambio}).",
                nombre(&r.editor)
            ),
        );
        true
    } else {
        avisar(
            cx,
            &r.editor,
            &format!(
                "la orden terminó bien pero la extensión no quedó en la {propia} (¿la VSIX es de otra versión?)"
            ),
        );
        false
    }
}

/// El paso tal como lo aplica el plan del instalador: igual que [`aplicar`] sin `--vsix`, y una
/// obsoleta que sobrevive lo convierte en un paso fallido (el único caso que cambia el código de
/// salida: una extensión de la 4.x viva puede deshacer el relevo).
///
/// # Errors
///
/// [`ErrorInstalador::Externo`] con el mensaje de cada extensión obsoleta que sigue instalada.
pub fn aplicar_paso(cx: &mut Contexto) -> Result<(), ErrorInstalador> {
    let resumen = aplicar(cx, None);
    if resumen.obsoletas_vivas.is_empty() {
        Ok(())
    } else {
        Err(ErrorInstalador::Externo(resumen.obsoletas_vivas.join(" ")))
    }
}

/// Avisos de salud: uno por editor en uso con la extensión ausente, anterior u obsoleta, como
/// `(id, etiqueta, detalle)`. Es el dueño de los textos: la salud solo los muestra. `raiz` es la de
/// la instalación (allí deja la VSIX `engram actualizar --extension`).
pub fn avisos_de_salud(home: &str, raiz: &Path, propia: Version) -> Vec<(String, String, String)> {
    let descargas = carpeta_de_descargas(raiz);
    let orden = |resto: &str| orden_del_proceso(raiz, resto);
    revisar(home, propia)
        .into_iter()
        .filter(|r| r.situacion.estado.necesita_instalar())
        .map(|r| {
            let editor = nombre(&r.editor);
            let donde = r
                .situacion
                .carpeta
                .as_ref()
                .map_or_else(String::new, |c| format!(" ({})", c.display()));
            // Un editor sin orden de consola recibe el mismo remedio que en `aplicar`: repetir
            // `engram instalar-extension` volvería a fallar igual (causa raíz del consejo circular).
            let remedio = if r.editor.orden.is_none() {
                remedio_sin_orden(None, &descargas, &orden("actualizar --extension"))
            } else {
                format!("con {}", remedio(&orden))
            };
            let detalle = match r.situacion.estado {
                Estado::Obsoleta(v) => format!(
                    "la extensión {v}{donde} es de la 4.x: no funciona con la 5.0 y puede volver a arrancar la 4.x y deshacer el traslado; cámbiala por la {propia} {remedio}"
                ),
                Estado::Anterior(v) => format!(
                    "la extensión {v}{donde} es más vieja que el motor ({propia}); ponla al día {remedio}"
                ),
                _ => format!(
                    "el editor no tiene la extensión de SUGO Engram; instálala {remedio}"
                ),
            };
            (
                format!("extension_{editor}"),
                format!("Extensión de VS Code de SUGO Engram ({editor})"),
                detalle,
            )
        })
        .collect()
}

/// Los editores en uso de los que la desinstalación quita la extensión: los que se manejan con una
/// orden de consola (un editor sin ella no puede quitar nada desde aquí). Dueño único para el plan
/// y su aplicación.
fn editores_para_retirar(home: &str) -> Vec<Editor> {
    editores_en_uso(home)
        .into_iter()
        .filter(|e| e.orden.is_some())
        .collect()
}

/// Planifica la retirada: `None` si ningún editor en uso la tiene.
pub fn planificar_retirada(entorno: &Entorno) -> Option<Accion> {
    let editores: Vec<&str> = editores_para_retirar(&entorno.home)
        .iter()
        .filter(|e| esta_instalada(&e.extensiones(&entorno.home)))
        .map(nombre)
        .collect();
    if editores.is_empty() {
        return None;
    }
    Some(Accion {
        titulo: "Extensión de VS Code de SUGO Engram".to_string(),
        ruta: entorno.home.clone(),
        tipo: Tipo::Retirar,
        descripcion: format!(
            "quitar la extensión de {} con la orden del editor (un fallo no detiene la desinstalación)",
            editores.join(", ")
        ),
        efecto: Efecto::RetirarExtension,
    })
}

/// Quita la extensión (cualquier versión) de cada editor en uso que la tenga. Nunca falla: lo que
/// no sale se dice como aviso.
pub fn aplicar_retirada(cx: &mut Contexto) {
    let entorno = cx.entorno;
    for editor in editores_para_retirar(&entorno.home) {
        if !esta_instalada(&editor.extensiones(&entorno.home)) {
            continue;
        }
        let quitada = localizar_orden(entorno, &editor).is_some_and(|orden| {
            (entorno.editores.lanzar)(&orden, &["--uninstall-extension", ID_EXTENSION])
        });
        if quitada {
            cx.consola.log(
                Nivel::Exito,
                &format!("Extensión en {}: quitada.", nombre(&editor)),
            );
        } else {
            cx.consola.log(
                Nivel::Aviso,
                &format!(
                    "Extensión en {}: no se pudo quitar con la orden del editor; quítala desde «Extensiones» en el editor.",
                    nombre(&editor)
                ),
            );
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::actualizador::extension::Descargada;
    use crate::instalador::consola::Consola;
    use crate::instalador::editores::{extensiones_de, EDITORES};
    use crate::instalador::lector_vsix::fabrica::vsix_de_version;
    use crate::tuberia::Plataforma;
    use std::cell::RefCell;
    use std::rc::Rc;

    type Notas = Rc<RefCell<Vec<String>>>;

    /// Perfil falso: `home` con los editores y extensiones dados, y un `PATH` con una orden de
    /// mentira por cada editor de `con_orden`. Nada real.
    struct Banco {
        base: PathBuf,
    }

    impl Banco {
        fn nuevo(nombre: &str, carpetas: &[&str], con_orden: &[&str]) -> Self {
            let base =
                std::env::temp_dir().join(format!("engram-exted-{nombre}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&base);
            std::fs::create_dir_all(base.join("bin")).unwrap();
            for c in carpetas {
                std::fs::create_dir_all(base.join("home").join(c)).unwrap();
            }
            for o in con_orden {
                let f = if cfg!(windows) {
                    format!("{o}.cmd")
                } else {
                    (*o).to_string()
                };
                std::fs::write(base.join("bin").join(f), b"x").unwrap();
            }
            Self { base }
        }

        fn home(&self) -> PathBuf {
            self.base.join("home")
        }

        fn entorno(&self, mundo: MundoEditores) -> Entorno {
            Entorno {
                home: self.home().to_string_lossy().into_owned(),
                cwd: String::new(),
                cwd_origen: String::new(),
                raiz: self.base.join("raiz").to_string_lossy().into_owned(),
                variables: [(
                    "PATH".to_string(),
                    self.base.join("bin").to_string_lossy().into_owned(),
                )]
                .into(),
                editores: mundo,
                version: "5.0.0".into(),
                ..Entorno::de_prueba()
            }
        }
    }

    impl Drop for Banco {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.base);
        }
    }

    /// Qué hace el editor de mentira al `--install-extension` y al `--uninstall-extension`.
    #[derive(Clone, Copy)]
    struct Comportamiento {
        /// Carpeta que crea al instalar.
        crea: Option<&'static str>,
        /// ¿Obedece la orden de instalar?
        instala_ok: bool,
        /// ¿Obedece la de desinstalar? Si sí, borra las extensiones de Engram.
        quita_ok: bool,
    }

    const OBEDIENTE: Comportamiento = Comportamiento {
        crea: Some("sugo-labs.sugo-engram-5.0.0-win32-x64"),
        instala_ok: true,
        quita_ok: true,
    };

    /// Mundo que anota lo que se le pide y simula al editor y a la descarga.
    fn mundo(
        notas: &Notas,
        home: &Path,
        ed: Comportamiento,
        descarga: fn(Version) -> DesenlaceExtension,
    ) -> MundoEditores {
        let (n1, n2) = (Rc::clone(notas), Rc::clone(notas));
        let home = home.to_string_lossy().into_owned();
        MundoEditores {
            descargar: Box::new(move |v, _| {
                n1.borrow_mut().push(format!("descargar {v}"));
                descarga(v)
            }),
            lanzar: Box::new(move |orden, args| {
                let nombre = orden.file_stem().unwrap().to_string_lossy().into_owned();
                n2.borrow_mut().push(format!("{nombre} {}", args.join(" ")));
                let editor = EDITORES
                    .iter()
                    .find(|e| e.orden == Some(nombre.as_str()))
                    .unwrap();
                let dir = editor.extensiones(&home);
                if args[0] == "--install-extension" {
                    if !ed.instala_ok {
                        return false;
                    }
                    if let Some(c) = ed.crea {
                        std::fs::create_dir_all(dir.join(c)).unwrap();
                    }
                    true
                } else {
                    if ed.quita_ok {
                        for e in extensiones_de(&dir, "sugo-labs.sugo-engram-") {
                            std::fs::remove_dir_all(e.carpeta).unwrap();
                        }
                    }
                    ed.quita_ok
                }
            }),
        }
    }

    fn descargada(v: Version) -> DesenlaceExtension {
        DesenlaceExtension::Descargada(Descargada {
            version: v,
            ruta: std::env::temp_dir().join("engram-exted-falsa.vsix"),
            sha256: crate::cifra::Huella::desde_bytes([0; 32]),
            bytes: 0,
        })
    }

    fn sin_red(_: Version) -> DesenlaceExtension {
        DesenlaceExtension::NoSePudo("sin conexión".into())
    }

    fn correr(e: &Entorno, vsix: Option<&Path>) -> (Resumen, String) {
        correr_con(
            e,
            vsix.map(|ruta| VsixDada {
                ruta,
                permitir_retroceso: false,
            }),
        )
    }

    fn correr_con(e: &Entorno, vsix: Option<VsixDada<'_>>) -> (Resumen, String) {
        let (mut consola, mem) = Consola::en_memoria();
        let r = aplicar(
            &mut Contexto {
                entorno: e,
                consola: &mut consola,
            },
            vsix,
        );
        (r, mem.texto())
    }

    /// Escribe en el banco una VSIX válida cuyo `package.json` declara `version`.
    fn vsix_de(b: &Banco, version: &str) -> PathBuf {
        let f = b.base.join(format!("sugo-engram-{version}.vsix"));
        std::fs::write(&f, vsix_de_version(version)).unwrap();
        f
    }

    /// ¿Se lanzó alguna orden de editor (instalar o desinstalar)?
    fn se_lanzo_algo(notas: &Notas) -> bool {
        notas.borrow().iter().any(|n| !n.starts_with("descargar"))
    }

    const NUEVA: &str = "sugo-labs.sugo-engram-5.0.0-win32-x64";
    const VIEJA: &str = ".vscode/extensions/sugo-labs.sugo-engram-0.9.1";

    fn entorno_con(
        b: &Banco,
        notas: &Notas,
        ed: Comportamiento,
        d: fn(Version) -> DesenlaceExtension,
    ) -> Entorno {
        b.entorno(mundo(notas, &b.home(), ed, d))
    }

    /// «Antigravity IDE» guarda sus extensiones en `.antigravity-ide` y su orden no está en el PATH
    /// de Windows: vive en `%LOCALAPPDATA%\Programs\Antigravity IDE\bin`. El instalador debe
    /// encontrarla ahí y usarla (la plataforma se simula para probarlo también desde Linux).
    #[test]
    fn antigravity_ide_se_encuentra_en_su_ubicacion_fija_y_se_le_instala() {
        let b = Banco::nuevo("agy-ide", &[".antigravity-ide/extensions"], &[]);
        let local = b.base.join("local");
        let bin = local.join("Programs").join("Antigravity IDE").join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("antigravity-ide.cmd"), b"x").unwrap();
        let notas = Notas::default();
        let mut e = entorno_con(&b, &notas, OBEDIENTE, descargada);
        e.plataforma = Plataforma::Windows;
        e.variables.insert(
            "LOCALAPPDATA".to_string(),
            local.to_string_lossy().into_owned(),
        );
        let (r, texto) = correr(&e, None);
        assert_eq!((r.fallidos, r.cambiado), (0, true), "{texto}");
        assert!(
            notas
                .borrow()
                .iter()
                .any(|n| n.starts_with("antigravity-ide --install-extension ")),
            "{:?} {texto}",
            notas.borrow()
        );
    }

    /// 7: la carpeta del servidor remoto de VS Code (sin orden de consola) también se mira. Con una
    /// extensión de la 4.x es un paso fallido con la instrucción manual y la salud la avisa; con una
    /// 5.x más vieja, solo aviso. Nada se descarga ni se lanza por ella, y la desinstalación sigue
    /// sin tocarla.
    #[test]
    fn el_servidor_remoto_sin_orden_tambien_se_mira() {
        let b = Banco::nuevo(
            "remoto",
            &[".vscode-server/extensions/sugo-labs.sugo-engram-0.9.1"],
            &[],
        );
        let notas = Notas::default();
        let e = entorno_con(&b, &notas, OBEDIENTE, descargada);
        let plan = planificar(&e).unwrap();
        assert!(
            plan.descripcion
                .contains("Extensión en .vscode-server: la extensión 0.9.1 es de la 4.x"),
            "{}",
            plan.descripcion
        );
        let (mut consola, mem) = Consola::en_memoria();
        let r = aplicar_paso(&mut Contexto {
            entorno: &e,
            consola: &mut consola,
        });
        let texto = mem.texto();
        assert!(
            matches!(&r, Err(ErrorInstalador::Externo(m)) if m.contains(".vscode-server") && m.contains("Quítala a mano")),
            "{r:?} {texto}"
        );
        assert!(texto.contains("no tiene orden de consola"), "{texto}");
        assert!(notas.borrow().is_empty(), "{:?}", notas.borrow());
        let salud = avisos_de_salud(&e.home, Path::new(&e.raiz), Version::nueva(5, 0, 0));
        assert!(
            salud.len() == 1 && salud[0].2.contains("es de la 4.x"),
            "{salud:?}"
        );
        assert!(planificar_retirada(&e).is_none());

        let anterior = Banco::nuevo(
            "remoto-anterior",
            &[".vscode-server/extensions/sugo-labs.sugo-engram-5.0.0"],
            &[],
        );
        let e = anterior.entorno(mundo(&notas, &anterior.home(), OBEDIENTE, descargada));
        let (mut consola, _) = Consola::en_memoria();
        let mut e2 = e;
        e2.version = "5.1.0".into();
        let r = aplicar_paso(&mut Contexto {
            entorno: &e2,
            consola: &mut consola,
        });
        assert!(r.is_ok(), "{r:?}");
        assert_eq!(
            avisos_de_salud(&e2.home, Path::new(&e2.raiz), Version::nueva(5, 1, 0)).len(),
            1
        );
    }

    #[test]
    fn sin_editores_en_uso_solo_una_linea_y_nada_se_descarga() {
        let b = Banco::nuevo("ninguno", &[], &["code"]);
        let notas = Notas::default();
        let e = entorno_con(&b, &notas, OBEDIENTE, descargada);
        assert!(planificar(&e).is_none());
        let (r, texto) = correr(&e, None);
        assert_eq!(r, Resumen::default());
        assert!(texto.contains("No hay ningún editor"), "{texto}");
        assert!(notas.borrow().is_empty());
    }

    /// Editor sin extensión: descarga una vez e instala con los argumentos exactos; el plan lo
    /// anuncia sin tocar nada; y pide recargar el editor.
    #[test]
    fn editor_sin_extension_descarga_e_instala() {
        let b = Banco::nuevo("ausente", &[".vscode/extensions"], &["code"]);
        let notas = Notas::default();
        let e = entorno_con(&b, &notas, OBEDIENTE, descargada);
        let a = planificar(&e).unwrap();
        assert!(
            a.descripcion
                .contains("Extensión en code: instalar 5.0.0 (no estaba instalada)"),
            "{}",
            a.descripcion
        );
        assert!(notas.borrow().is_empty(), "planificar no descarga ni lanza");
        let (r, texto) = correr(&e, None);
        assert_eq!((r.fallidos, r.cambiado), (0, true), "{texto}");
        let n = notas.borrow().clone();
        assert_eq!(n[0], "descargar 5.0.0");
        assert!(
            n[1].starts_with("code --install-extension ") && n[1].ends_with(" --force"),
            "{n:?}"
        );
        assert!(
            texto.contains("instalada la 5.0.0") && texto.contains("Recarga la ventana"),
            "{texto}"
        );
        assert!(planificar(&e).is_none(), "ya al día");
    }

    /// Obsoleta y todo va bien: UNA instalación, ninguna desinstalación.
    #[test]
    fn obsoleta_con_todo_bien_se_sustituye_sin_desinstalar() {
        let b = Banco::nuevo("obsoleta-ok", &[VIEJA], &["code"]);
        let notas = Notas::default();
        let e = entorno_con(&b, &notas, OBEDIENTE, descargada);
        let a = planificar(&e).unwrap();
        assert!(
            a.descripcion
                .contains("se sustituirá la extensión 0.9.1 por la 5.0.0"),
            "{}",
            a.descripcion
        );
        assert!(
            a.descripcion.contains("la antigua se desinstalará"),
            "{}",
            a.descripcion
        );
        let (r, _) = correr(&e, None);
        assert_eq!(r.fallidos, 0);
        assert!(r.obsoletas_vivas.is_empty());
        let n = notas.borrow().clone();
        assert_eq!(
            n.iter()
                .filter(|x| x.contains("--install-extension"))
                .count(),
            1,
            "{n:?}"
        );
        assert!(
            n.iter().all(|x| !x.contains("--uninstall-extension")),
            "{n:?}"
        );
    }

    /// Obsoleta y la descarga falla: se desinstala igualmente; queda ausente, con aviso y SIN paso
    /// fallido.
    #[test]
    fn obsoleta_sin_descarga_se_desinstala_y_queda_ausente() {
        let b = Banco::nuevo("obsoleta-sin-red", &[VIEJA], &["code"]);
        let notas = Notas::default();
        let e = entorno_con(&b, &notas, OBEDIENTE, sin_red);
        let (r, texto) = correr(&e, None);
        assert!(r.obsoletas_vivas.is_empty(), "{texto}");
        assert_eq!(r.fallidos, 1);
        assert!(notas
            .borrow()
            .iter()
            .any(|x| x == "code --uninstall-extension sugo-labs.sugo-engram"));
        assert!(texto.contains("se ha desinstalado"), "{texto}");
    }

    /// Obsoleta sin orden de consola: no se puede ni quitar → paso fallido con el mensaje completo.
    #[test]
    fn obsoleta_sin_orden_es_un_paso_fallido() {
        let b = Banco::nuevo("obsoleta-sin-orden", &[VIEJA], &[]);
        let notas = Notas::default();
        let e = entorno_con(&b, &notas, OBEDIENTE, descargada);
        let (r, _) = correr(&e, None);
        assert_eq!(r.obsoletas_vivas.len(), 1);
        let m = &r.obsoletas_vivas[0];
        assert!(
            m.contains("0.9.1")
                && m.contains("sugo-engram-0.9.1")
                && m.contains("arrancar la 4.x")
                && m.contains("Desinstalar")
                && m.contains(&como_se_teclea(&e, "instalar-extension")),
            "{m}"
        );
        let mut consola = Consola::en_memoria().0;
        let err = aplicar_paso(&mut Contexto {
            entorno: &e,
            consola: &mut consola,
        });
        assert!(matches!(err, Err(ErrorInstalador::Externo(_))));
        assert!(notas.borrow().is_empty());
    }

    /// Obsoleta y el paso devuelve éxito cuando la desinstalación lo resuelve.
    #[test]
    fn el_paso_es_ok_si_la_obsoleta_se_quito() {
        let b = Banco::nuevo("paso-ok", &[VIEJA], &["code"]);
        let notas = Notas::default();
        let e = entorno_con(&b, &notas, OBEDIENTE, sin_red);
        let mut consola = Consola::en_memoria().0;
        assert!(aplicar_paso(&mut Contexto {
            entorno: &e,
            consola: &mut consola
        })
        .is_ok());
    }

    /// Obsoleta, la orden de instalar falla y la de desinstalar también: sobrevive → fallido.
    #[test]
    fn obsoleta_que_no_se_deja_quitar_es_un_paso_fallido() {
        let b = Banco::nuevo("obsoleta-viva", &[VIEJA], &["code"]);
        let notas = Notas::default();
        let ed = Comportamiento {
            instala_ok: false,
            quita_ok: false,
            ..OBEDIENTE
        };
        let e = entorno_con(&b, &notas, ed, descargada);
        let (r, _) = correr(&e, None);
        assert_eq!(r.obsoletas_vivas.len(), 1);
    }

    /// Anterior 5.x y la descarga falla: aviso, NO se desinstala, sin paso fallido.
    #[test]
    fn anterior_5x_sin_descarga_avisa_y_no_se_desinstala() {
        let b = Banco::nuevo(
            "anterior",
            &[".vscode/extensions/sugo-labs.sugo-engram-5.0.0"],
            &["code"],
        );
        let notas = Notas::default();
        let mut e = entorno_con(&b, &notas, OBEDIENTE, sin_red);
        // La propia es 5.0.1 para que la 5.0.0 sea «anterior».
        e.version = "5.0.1".into();
        let (r, texto) = correr(&e, None);
        assert_eq!((r.fallidos, r.obsoletas_vivas.len()), (1, 0), "{texto}");
        assert!(notas
            .borrow()
            .iter()
            .all(|x| !x.contains("--uninstall-extension")));
        let instalar = como_se_teclea(&e, "instalar-extension");
        assert!(texto.contains(&format!("`{instalar}`")), "{texto}");
    }

    #[test]
    fn al_dia_o_posterior_no_se_tocan() {
        for (nombre, carpeta) in [
            ("aldia", NUEVA),
            ("posterior", "sugo-labs.sugo-engram-5.1.0"),
        ] {
            let b = Banco::nuevo(
                nombre,
                &[&format!(".vscode/extensions/{carpeta}")],
                &["code"],
            );
            let notas = Notas::default();
            let e = entorno_con(&b, &notas, OBEDIENTE, descargada);
            assert!(planificar(&e).is_none());
            let (r, texto) = correr(&e, None);
            assert_eq!(r, Resumen::default(), "{nombre}: {texto}");
            assert!(notas.borrow().is_empty());
        }
    }

    #[test]
    fn descarga_imposible_es_un_aviso_por_editor_con_el_remedio() {
        let b = Banco::nuevo(
            "sin-red",
            &[".vscode/extensions", ".cursor/extensions"],
            &["code", "cursor"],
        );
        let notas = Notas::default();
        let e = entorno_con(&b, &notas, OBEDIENTE, sin_red);
        let (r, texto) = correr(&e, None);
        assert_eq!(r.fallidos, 2);
        assert_eq!(texto.matches("Para ponerla").count(), 2, "{texto}");
        assert_eq!(notas.borrow().len(), 1, "se intentó bajar una sola vez");
    }

    #[test]
    fn orden_no_localizable_avisa_y_no_descarga() {
        let b = Banco::nuevo("sin-orden", &[".vscode/extensions"], &[]);
        let notas = Notas::default();
        let e = entorno_con(&b, &notas, OBEDIENTE, descargada);
        let (r, texto) = correr(&e, None);
        assert_eq!((r.fallidos, r.obsoletas_vivas.len()), (0, 0));
        assert!(
            texto.contains("no se encuentra su orden de consola"),
            "{texto}"
        );
        assert!(notas.borrow().is_empty(), "sin orden no se baja nada");
    }

    /// Causa raíz: `engram instalar-extension` salía con 1 en cuanto un editor no tenía orden de
    /// consola, aunque la orden ya no pudiera hacer nada más ahí y explicara el camino manual. Que
    /// falte la orden es aviso; falla solo un editor CON orden que se queda sin ella, o una de la
    /// 4.x que sobrevive.
    #[test]
    fn la_falta_de_orden_es_aviso_y_no_fallo() {
        // Uno con orden que queda bien y el servidor remoto, sin orden: aviso.
        let b = Banco::nuevo(
            "aviso-mixto",
            &[".vscode/extensions", ".vscode-server/extensions"],
            &["code"],
        );
        let notas = Notas::default();
        let e = entorno_con(&b, &notas, OBEDIENTE, descargada);
        let (r, texto) = correr(&e, None);
        assert_eq!(r.fallidos, 0, "{texto}");
        assert!(texto.contains("no tiene orden de consola"), "{texto}");
        assert!(!r.ha_fallado(), "{texto}");

        // Ninguno donde instalar de verdad: aviso.
        let b = Banco::nuevo("aviso-todos", &[".vscode-server/extensions"], &[]);
        let e = entorno_con(&b, &notas, OBEDIENTE, descargada);
        let (r, texto) = correr(&e, None);
        assert_eq!(r.fallidos, 0, "{texto}");
        assert!(texto.contains("no tiene orden de consola"), "{texto}");
        assert!(!r.ha_fallado(), "{texto}");

        // Uno con orden que falla, junto a uno sin orden: fallo.
        let b = Banco::nuevo(
            "fallo-mixto",
            &[".vscode/extensions", ".vscode-server/extensions"],
            &["code"],
        );
        let e = entorno_con(&b, &notas, OBEDIENTE, sin_red);
        let (r, texto) = correr(&e, None);
        assert_eq!(r.fallidos, 1, "{texto}");
        assert!(texto.contains("no tiene orden de consola"), "{texto}");
        assert!(r.ha_fallado(), "{texto}");

        // Una de la 4.x que sobrevive en el editor sin orden: fallo (puede deshacer el traslado).
        let b = Banco::nuevo(
            "fallo-obsoleta",
            &[".vscode-server/extensions/sugo-labs.sugo-engram-0.9.1"],
            &[],
        );
        let e = entorno_con(&b, &notas, OBEDIENTE, descargada);
        let (r, texto) = correr(&e, None);
        assert_eq!((r.fallidos, r.obsoletas_vivas.len()), (0, 1), "{texto}");
        assert!(r.ha_fallado(), "{texto}");
    }

    /// Causa raíz: el aviso de un editor SIN orden de consola aconsejaba repetir
    /// `engram instalar-extension`, que volvería a fallar igual. Solo sirve el camino manual, con el
    /// fichero a la vista: el `--vsix` dado o, si no, la carpeta donde se deja la VSIX descargada.
    #[test]
    fn el_editor_sin_orden_solo_recibe_el_camino_de_instalar_desde_vsix() {
        let b = Banco::nuevo("sin-orden-vsix", &[".vscode/extensions"], &[]);
        let notas = Notas::default();
        let e = entorno_con(&b, &notas, OBEDIENTE, descargada);
        let vsix = b.base.join("a-mano.vsix");
        std::fs::write(&vsix, b"x").unwrap();
        let (_, texto) = correr(&e, Some(&vsix));
        assert!(texto.contains("Instalar desde VSIX…"), "{texto}");
        assert!(texto.contains(&*vsix.to_string_lossy()), "{texto}");
        assert!(!texto.contains(" instalar-extension"), "{texto}");
        let (_, texto) = correr(&e, None);
        let carpeta = carpeta_de_descargas(&e.raiz);
        assert!(texto.contains(&*carpeta.to_string_lossy()), "{texto}");
        assert!(!texto.contains(" instalar-extension"), "{texto}");
    }

    #[test]
    fn orden_que_falla_avisa() {
        let b = Banco::nuevo("falla", &[".vscode/extensions"], &["code"]);
        let notas = Notas::default();
        let ed = Comportamiento {
            instala_ok: false,
            ..OBEDIENTE
        };
        let e = entorno_con(&b, &notas, ed, descargada);
        let (r, texto) = correr(&e, None);
        assert_eq!(r.fallidos, 1);
        assert!(
            texto.contains("la orden del editor devolvió un error"),
            "{texto}"
        );
    }

    /// Con `--vsix` no se descarga.
    #[test]
    fn con_vsix_propia_no_se_descarga() {
        let b = Banco::nuevo("vsix", &[".vscode/extensions"], &["code"]);
        let notas = Notas::default();
        let e = entorno_con(&b, &notas, OBEDIENTE, descargada);
        let fichero = vsix_de(&b, "5.0.0");
        let (r, texto) = correr(&e, Some(&fichero));
        assert_eq!(r.fallidos, 0, "{texto}");
        assert!(
            notas.borrow().iter().all(|n| !n.starts_with("descargar")),
            "{:?}",
            notas.borrow()
        );
    }

    /// Causa raíz: `--vsix` instalaba con `--force` sin mirar la versión del fichero. Una VSIX de la
    /// 4.x (anterior a la primera compatible) se rechaza sin lanzar el editor, ni siquiera para
    /// quitar la obsoleta que haya, y `--permitir-retroceso` no la deja pasar.
    #[test]
    fn vsix_de_la_4x_se_rechaza_sin_lanzar_el_editor() {
        for permitir_retroceso in [false, true] {
            let b = Banco::nuevo(
                "vsix-4x",
                &[VIEJA, ".cursor/extensions"],
                &["code", "cursor"],
            );
            let notas = Notas::default();
            let e = entorno_con(&b, &notas, OBEDIENTE, descargada);
            let ruta = vsix_de(&b, "0.9.1");
            let (r, texto) = correr_con(
                &e,
                Some(VsixDada {
                    ruta: &ruta,
                    permitir_retroceso,
                }),
            );
            assert!(!se_lanzo_algo(&notas), "{:?} {texto}", notas.borrow());
            assert!(
                texto.contains("trae la 0.9.1") && texto.contains("no se instala"),
                "{texto}"
            );
            assert_eq!(r.fallidos, 2, "{texto}");
            assert_eq!(r.obsoletas_vivas.len(), 1, "{texto}");
        }
    }

    /// Una VSIX cuya versión no se puede leer no se instala, y se dice por qué.
    #[test]
    fn vsix_ilegible_no_se_instala() {
        let b = Banco::nuevo("vsix-ilegible", &[".vscode/extensions"], &["code"]);
        let notas = Notas::default();
        let e = entorno_con(&b, &notas, OBEDIENTE, descargada);
        let ruta = b.base.join("rota.vsix");
        std::fs::write(&ruta, b"x").unwrap();
        let (r, texto) = correr(&e, Some(&ruta));
        assert!(!se_lanzo_algo(&notas), "{:?} {texto}", notas.borrow());
        assert!(
            texto.contains("no se puede leer la versión de esta VSIX"),
            "{texto}"
        );
        assert_eq!(r.fallidos, 1);
    }

    /// Causa raíz: una VSIX más vieja que la que ya tiene un editor la retrocedía. Ahora ese editor
    /// no se toca (con el consejo de `--permitir-retroceso`) y otro editor al que no retrocede sí
    /// la recibe; con `--permitir-retroceso`, se instala en los dos.
    #[test]
    fn vsix_mas_vieja_que_la_instalada_no_retrocede_sin_permiso() {
        let carpetas = [
            ".vscode/extensions/sugo-labs.sugo-engram-5.0.2",
            ".cursor/extensions/sugo-labs.sugo-engram-5.0.0",
        ];
        let ed = Comportamiento {
            crea: Some("sugo-labs.sugo-engram-5.0.1"),
            ..OBEDIENTE
        };
        let b = Banco::nuevo("retroceso", &carpetas, &["code", "cursor"]);
        let notas = Notas::default();
        let mut e = entorno_con(&b, &notas, ed, descargada);
        e.version = "5.1.0".into();
        let ruta = vsix_de(&b, "5.0.1");
        let (_, texto) = correr(&e, Some(&ruta));
        let n = notas.borrow().clone();
        assert!(n.iter().all(|x| !x.starts_with("code ")), "{n:?} {texto}");
        assert!(
            n.iter()
                .any(|x| x.starts_with("cursor --install-extension")),
            "{n:?} {texto}"
        );
        assert!(
            texto.contains("más vieja que la 5.0.2") && texto.contains("--permitir-retroceso"),
            "{texto}"
        );

        let b = Banco::nuevo("retroceso-permitido", &carpetas, &["code", "cursor"]);
        let notas = Notas::default();
        let mut e = entorno_con(&b, &notas, ed, descargada);
        e.version = "5.1.0".into();
        let ruta = vsix_de(&b, "5.0.1");
        let (_, texto) = correr_con(
            &e,
            Some(VsixDada {
                ruta: &ruta,
                permitir_retroceso: true,
            }),
        );
        let n = notas.borrow().clone();
        assert!(
            n.iter().any(|x| x.starts_with("code --install-extension")),
            "{n:?} {texto}"
        );
    }

    /// Igual a la instalada o más nueva: se instala como siempre.
    #[test]
    fn vsix_igual_o_mas_nueva_se_instala() {
        let ed = Comportamiento {
            crea: Some("sugo-labs.sugo-engram-5.1.0"),
            ..OBEDIENTE
        };
        for (nombre, version) in [("vsix-igual", "5.0.2"), ("vsix-nueva", "5.1.0")] {
            let b = Banco::nuevo(
                nombre,
                &[".vscode/extensions/sugo-labs.sugo-engram-5.0.2"],
                &["code"],
            );
            let notas = Notas::default();
            let mut e = entorno_con(&b, &notas, ed, descargada);
            e.version = "5.1.0".into();
            let ruta = vsix_de(&b, version);
            let (_, texto) = correr(&e, Some(&ruta));
            assert!(
                notas
                    .borrow()
                    .iter()
                    .any(|x| x.starts_with("code --install-extension")),
                "{nombre}: {:?} {texto}",
                notas.borrow()
            );
        }
    }

    /// La orden termina bien pero el estado no queda al día (VSIX de otra versión): aviso.
    #[test]
    fn instalado_pero_sin_quedar_al_dia_es_un_aviso() {
        let b = Banco::nuevo("otra-version", &[".vscode/extensions"], &["code"]);
        let notas = Notas::default();
        let ed = Comportamiento {
            crea: Some("sugo-labs.sugo-engram-5.0.0-x"),
            ..OBEDIENTE
        };
        let mut e = entorno_con(&b, &notas, ed, descargada);
        e.version = "5.0.1".into();
        let (r, texto) = correr(&e, None);
        assert_eq!(r.fallidos, 1);
        assert!(texto.contains("no quedó en la 5.0.1"), "{texto}");
    }

    #[test]
    fn dos_editores_con_estados_distintos() {
        let b = Banco::nuevo(
            "dos",
            &[
                ".vscode/extensions/sugo-labs.sugo-engram-5.0.0",
                ".cursor/extensions/sugo-labs.sugo-engram-0.9.1",
            ],
            &["code", "cursor"],
        );
        let notas = Notas::default();
        let e = entorno_con(&b, &notas, OBEDIENTE, descargada);
        let (r, _) = correr(&e, None);
        assert_eq!(r.fallidos, 0);
        let n = notas.borrow().clone();
        assert!(
            n.iter()
                .any(|x| x.starts_with("cursor --install-extension")),
            "{n:?}"
        );
        assert!(n.iter().all(|x| !x.starts_with("code ")), "{n:?}");
    }

    #[test]
    fn los_avisos_de_salud_distinguen_los_tres_casos() {
        let b = Banco::nuevo(
            "salud",
            &[
                ".vscode/extensions/sugo-labs.sugo-engram-0.9.1",
                ".cursor/extensions",
                ".windsurf/extensions/sugo-labs.sugo-engram-5.0.0",
            ],
            &[],
        );
        let h = b.home().to_string_lossy().into_owned();
        let avisos = avisos_de_salud(&h, &b.base, Version::nueva(5, 0, 1));
        assert_eq!(avisos.len(), 3);
        assert!(
            avisos[0].2.contains("es de la 4.x") && avisos[0].2.contains("deshacer el traslado"),
            "{avisos:?}"
        );
        assert!(avisos[1].2.contains("no tiene la extensión"), "{avisos:?}");
        assert!(avisos[2].2.contains("más vieja que el motor"), "{avisos:?}");
        assert_eq!(
            avisos_de_salud(&h, &b.base, Version::nueva(5, 0, 0)).len(),
            2
        );
    }

    /// Causa raíz (gemelo del aviso de `aplicar`): la salud aconsejaba repetir
    /// `engram instalar-extension` también para un editor SIN orden de consola, donde volvería a
    /// fallar igual. Para ese editor solo se da el camino manual con la carpeta de la VSIX; el que
    /// tiene orden sigue recibiendo el remedio general.
    #[test]
    fn la_salud_de_un_editor_sin_orden_solo_da_el_camino_manual() {
        let b = Banco::nuevo(
            "salud-sin-orden",
            &[
                ".vscode-server/extensions",
                ".cursor/extensions/sugo-labs.sugo-engram-5.0.0",
            ],
            &[],
        );
        let h = b.home().to_string_lossy().into_owned();
        let raiz = b.base.join("raiz");
        let avisos = avisos_de_salud(&h, &raiz, Version::nueva(5, 0, 1));
        let detalle = |id: &str| {
            avisos
                .iter()
                .find(|a| a.0 == id)
                .map(|a| a.2.clone())
                .unwrap()
        };
        let remoto = detalle("extension_.vscode-server");
        let carpeta = carpeta_de_descargas(&raiz);
        assert!(!remoto.contains(" instalar-extension"), "{remoto}");
        assert!(
            remoto.contains("Instalar desde VSIX…") && remoto.contains(&*carpeta.to_string_lossy()),
            "{remoto}"
        );
        let general = remedio(&|resto| orden_del_proceso(&raiz, resto));
        assert!(detalle("extension_cursor").contains(&general), "{avisos:?}");
    }

    /// Desinstalar solo llama donde la hay (cualquier versión) y avisa si no puede.
    #[test]
    fn desinstalar_solo_donde_esta() {
        let b = Banco::nuevo(
            "quitar",
            &[
                ".vscode/extensions/sugo-labs.sugo-engram-0.9.1",
                ".cursor/extensions",
                ".windsurf/extensions/sugo-labs.sugo-engram-5.0.0",
            ],
            &["code", "cursor"],
        );
        let notas = Notas::default();
        let e = entorno_con(&b, &notas, OBEDIENTE, descargada);
        assert!(planificar_retirada(&e)
            .unwrap()
            .descripcion
            .contains("code, windsurf"));
        let (mut consola, mem) = Consola::en_memoria();
        aplicar_retirada(&mut Contexto {
            entorno: &e,
            consola: &mut consola,
        });
        assert_eq!(
            notas.borrow().clone(),
            ["code --uninstall-extension sugo-labs.sugo-engram"]
        );
        assert!(
            mem.texto()
                .contains("Extensión en windsurf: no se pudo quitar"),
            "{}",
            mem.texto()
        );
    }

    /// Carpeta sustituida (`.antigravity`) sin extensión de Engram y sucesor (`.antigravity-ide`)
    /// al día: ni salud, ni plan, ni aplicar emiten aviso o acción sobre `antigravity`.
    #[test]
    fn carpeta_sustituida_sin_engram_se_ignora_cuando_sucesor_esta_al_dia() {
        let b = Banco::nuevo(
            "agy-sustituida-vacia",
            &[
                ".antigravity/extensions/otra.cosa-1.0.0",
                ".antigravity-ide/extensions/sugo-labs.sugo-engram-5.0.0-win32-x64",
            ],
            &["antigravity", "antigravity-ide"],
        );
        let notas = Notas::default();
        let e = entorno_con(&b, &notas, OBEDIENTE, descargada);
        let salud = avisos_de_salud(&e.home, Path::new(&e.raiz), Version::nueva(5, 0, 0));
        assert!(salud.is_empty(), "{salud:?}");
        assert!(planificar(&e).is_none());
        let (r, texto) = correr(&e, None);
        assert_eq!(r, Resumen::default(), "{texto}");
        assert!(
            !texto.contains("Extensión en antigravity:"),
            "no debe emitir aviso ni estado sobre antigravity: {texto}"
        );
        assert!(notas.borrow().is_empty(), "{:?}", notas.borrow());
    }

    /// Carpeta sustituida (`.antigravity`) con extensión de Engram (4.x obsoleta o 5.x anterior) y
    /// sucesor al día: `.antigravity` SÍ sigue reportándose en salud, plan y aplicar.
    #[test]
    fn carpeta_sustituida_con_engram_previo_sigue_revisandose() {
        for (nombre, ext_vieja, propia, ext_ide) in [
            (
                "agy-sustituida-obsoleta",
                ".antigravity/extensions/sugo-labs.sugo-engram-0.9.1",
                "5.0.0",
                ".antigravity-ide/extensions/sugo-labs.sugo-engram-5.0.0-win32-x64",
            ),
            (
                "agy-sustituida-anterior",
                ".antigravity/extensions/sugo-labs.sugo-engram-5.0.0",
                "5.1.0",
                ".antigravity-ide/extensions/sugo-labs.sugo-engram-5.1.0-win32-x64",
            ),
        ] {
            let b = Banco::nuevo(nombre, &[ext_vieja, ext_ide], &["antigravity"]);
            let notas = Notas::default();
            let mut e = entorno_con(&b, &notas, OBEDIENTE, sin_red);
            e.version = propia.into();
            let v_propia = Version::leer(propia).unwrap();

            let salud = avisos_de_salud(&e.home, Path::new(&e.raiz), v_propia);
            assert_eq!(salud.len(), 1, "{nombre}: {salud:?}");
            assert_eq!(salud[0].0, "extension_antigravity", "{nombre}");

            let plan = planificar(&e).expect(nombre);
            assert!(
                plan.descripcion.contains("Extensión en antigravity:"),
                "{nombre}: {}",
                plan.descripcion
            );

            let (r, texto) = correr(&e, None);
            assert_eq!(r.fallidos, 1, "{nombre}: {texto}");
            assert!(
                texto.contains("Extensión en antigravity:"),
                "{nombre}: {texto}"
            );
        }
    }

    /// Sin el sucesor (`.antigravity-ide/extensions`), `.antigravity` sin Engram sigue tratándose
    /// como editor en uso normal.
    #[test]
    fn carpeta_antigravity_sin_sucesor_sigue_en_uso_normal() {
        let b = Banco::nuevo(
            "agy-sin-sucesor",
            &[".antigravity/extensions"],
            &["antigravity"],
        );
        let notas = Notas::default();
        let e = entorno_con(&b, &notas, OBEDIENTE, descargada);

        let salud = avisos_de_salud(&e.home, Path::new(&e.raiz), Version::nueva(5, 0, 0));
        assert_eq!(salud.len(), 1, "{salud:?}");
        assert_eq!(salud[0].0, "extension_antigravity");

        let plan = planificar(&e).unwrap();
        assert!(
            plan.descripcion
                .contains("Extensión en antigravity: instalar 5.0.0"),
            "{}",
            plan.descripcion
        );

        let (r, texto) = correr(&e, None);
        assert_eq!((r.fallidos, r.cambiado), (0, true), "{texto}");
        assert!(
            notas
                .borrow()
                .iter()
                .any(|n| n.starts_with("antigravity --install-extension ")),
            "{:?}",
            notas.borrow()
        );
    }
}

#[cfg(test)]
mod pruebas_reales {
    use super::*;
    use crate::instalador::editores::EDITORES;

    /// Lanzamiento REAL de `code` contra una caja aislada: valida el entrecomillado de `cmd` con una
    /// VSIX en una ruta con espacios y acentos. Se salta sola sin las dos variables de entorno:
    /// `ENGRAM_PRUEBAS_VSCODE_CAJA` (carpeta de la caja; debe llamarse `caja-vscode` o dentro de una) y
    /// `ENGRAM_PRUEBAS_VSCODE_VSIX` (la VSIX de la versión de este ejecutable). TODA orden lleva
    /// `--extensions-dir` y `--user-data-dir` de la caja delante: jamás toca el perfil real.
    #[test]
    #[ignore = "necesita un VS Code real"]
    fn instala_y_desinstala_de_verdad_en_una_caja() {
        let (Some(caja), Some(vsix)) = (
            std::env::var_os("ENGRAM_PRUEBAS_VSCODE_CAJA"),
            std::env::var_os("ENGRAM_PRUEBAS_VSCODE_VSIX"),
        ) else {
            return;
        };
        let (caja, vsix) = (PathBuf::from(caja), PathBuf::from(vsix));
        assert!(
            caja.to_string_lossy().contains("caja-vscode"),
            "la caja debe estar en una carpeta caja-vscode: {}",
            caja.display()
        );
        let (ext, ud) = (caja.join("ext"), caja.join("ud"));
        std::fs::create_dir_all(&ext).unwrap();
        std::fs::create_dir_all(&ud).unwrap();
        let entorno = Entorno {
            home: caja.join("home").to_string_lossy().into_owned(),
            cwd: String::new(),
            cwd_origen: String::new(),
            raiz: String::new(),
            variables: std::env::vars().collect(),
            editores: MundoEditores::real(),
            version: "5.0.0".into(),
            ..Entorno::de_prueba()
        };
        let orden = localizar_orden(&entorno, &EDITORES[0]).expect("code no localizable");
        let (e, u) = (ext.to_string_lossy(), ud.to_string_lossy());
        let con_caja = |resto: &[&str]| -> bool {
            let mut args = vec!["--extensions-dir", &e, "--user-data-dir", &u];
            args.extend_from_slice(resto);
            (entorno.editores.lanzar)(&orden, &args)
        };
        let v = vsix.to_string_lossy();
        let propia = Version::nueva(5, 0, 0);
        assert!(
            con_caja(&["--install-extension", &v, "--force"]),
            "instalar"
        );
        assert_eq!(situacion_en(&ext, propia).estado, Estado::AlDia);
        assert!(
            con_caja(&["--uninstall-extension", ID_EXTENSION]),
            "desinstalar"
        );
        assert_eq!(situacion_en(&ext, propia).estado, Estado::Ausente);
    }
}
