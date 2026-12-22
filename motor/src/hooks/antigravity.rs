//! Hook `PostToolUse` de Antigravity: deja el toque en un buzón.
//!
//! El `PostToolUse` de Antigravity solo admite `{}` como respuesta, así que no puede
//! inyectar contexto. En su lugar el hook decide el toque con los mismos taps que
//! Claude Code y lo DEPOSITA en un buzón efímero, de donde lo recoge el siguiente
//! `PreInvocation` (que sí puede inyectar). La salida es SIEMPRE `{}` + salto de línea. Por el mismo
//! camino va la nota tras un commit ([`super::pendientes`]): llega dentro del mismo turno.
//!
//! Es además el DUEÑO de las reglas del payload de Antigravity (conversación, modelo, workspace,
//! superficie, transcript, semilla en reglas) y de la forma de sus respuestas de inyección: las usan
//! las cáscaras de los hooks y los eventos del demonio, y un segundo dueño haría que la misma
//! conversación acabase con dos claves distintas.
//!
//! Puerta pública: [`ejecutar`], [`ID_CLIENTE`], [`CONVERSACION_DESCONOCIDA`], [`herramienta_equivalente`],
//! [`conversacion_del_payload`], [`ruta_buzon_toques`], [`derivar_superficie`],
//! [`modelo_del_payload`], [`workspace_del_payload`], [`transcript_del_payload`],
//! [`semilla_en_reglas`], [`la_abre_un_programa`], [`paso_sistema`], [`paso_efimero`], [`respuesta_con_pasos`].

use super::cerrojo::{depositar_en_buzon, ruta_cerrojo};
use super::genoma::{ruta_genoma, Genoma};
use super::orden_git::mensaje_de_commit;
use super::pendientes::tras_commit;
use super::rele::tope_bajo_el_host;
use super::taps::{decidir, Destinatario};
use super::{entrada_vacia, Contexto, Resultado};
use crate::bloque_semilla::fichero_tiene_bloque_semilla;
use crate::compat_js::{a_cadena_js, a_minusculas, es_verdadero_js, recortar_js};
use crate::config::Config;
use crate::instalador::hooks_antigravity::timeout_antigravity;
use crate::json::{leer, objeto, Valor};
use crate::pendientes::avisos::CommitGuardado;
use crate::rutas::directorio_personal;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Identificador del cliente en los perfiles y en la clave de los cerrojos.
pub const ID_CLIENTE: &str = "antigravity";

/// Conversación de un evento que no dice cuál es. No identifica a ninguna: la comparten todas.
pub const CONVERSACION_DESCONOCIDA: &str = "default";

/// Nombre de herramienta de Antigravity (en minúsculas) y su equivalente de Claude Code.
/// Los matchers del genoma están escritos en el vocabulario de Claude Code, y el tap
/// solo debe dispararse en las herramientas de LECTURA o búsqueda.
const EQUIVALENTES: &[(&str, &str)] = &[
    ("view_file", "Read"),
    ("read_file", "Read"),
    ("view_file_outline", "Read"),
    ("view_code_item", "Read"),
    ("view_content_chunk", "Read"),
    ("grep_search", "Grep"),
    ("code_search", "Grep"),
    ("find_by_name", "Glob"),
    ("find", "Glob"),
    ("read_url_content", "WebFetch"),
    ("search_web", "WebSearch"),
];

/// Su herramienta de consola, en minúsculas. No tiene equivalente a propósito: no es de lectura.
const CONSOLA: &str = "run_command";

/// Nombre equivalente en Claude Code de una herramienta de Antigravity, o `None`.
///
/// Insensible a mayúsculas y a espacios de los bordes: el host deriva el nombre del
/// tipo de paso, y un cambio de capitalización no debe apagar el tap en silencio.
pub fn herramienta_equivalente(nombre: &str) -> Option<&'static str> {
    let clave = a_minusculas(recortar_js(nombre));
    EQUIVALENTES
        .iter()
        .find(|(k, _)| *k == clave)
        .map(|(_, v)| *v)
}

/// Id de la conversación: `conversationId` si es texto con algo tras `trim` (y se usa YA
/// RECORTADO: en Node `a && a.trim() || b` devuelve el recortado, aunque la especificación
/// de hooks diga lo contrario), si no `ANTIGRAVITY_TRAJECTORY_ID` si no está vacío, si no
/// `default`. La paridad con Node lo demostró: un id con espacios daba dos buzones distintos.
///
/// El entorno es la red de seguridad de un host que invoque el hook sin carga útil. Todos
/// los adaptadores deben derivarlo IGUAL: si uno cayera a otro valor, la misma conversación
/// acabaría en dos buzones distintos.
pub fn conversacion_del_payload(evento: &Valor, config: &Config) -> String {
    if let Some(id) = evento
        .campo("conversationId")
        .and_then(Valor::como_texto)
        .map(recortar_js)
        .filter(|t| !t.is_empty())
    {
        return id.to_string();
    }
    match config.texto("ANTIGRAVITY_TRAJECTORY_ID") {
        Some(t) if !t.is_empty() => t.to_string(),
        _ => CONVERSACION_DESCONOCIDA.to_string(),
    }
}

/// Superficie de Antigravity que deduce el directorio del transcript o de los artefactos: el
/// primer segmento de ruta `antigravity` o `antigravity-<algo>` (sin distinguir caja) manda.
/// `antigravity-cli` es `cli`, `antigravity` es `app` y `antigravity-ide` es `ide`; una superficie
/// NO catalogada se devuelve en minúsculas en vez de descartarse (cuando el IDE saque otra
/// preferimos registrar su nombre real a perder el dato por una lista blanca que envejece sola).
/// `None` si ninguna de las dos rutas aporta señal.
pub fn derivar_superficie(evento: &Valor) -> Option<String> {
    for campo in ["transcriptPath", "artifactDirectoryPath"] {
        let Some(Valor::Texto(ruta)) = evento.campo(campo) else {
            continue;
        };
        if recortar_js(ruta).is_empty() {
            continue;
        }
        for segmento in ruta.split(['/', '\\']).filter(|s| !s.is_empty()) {
            if !es_segmento_de_superficie(segmento) {
                continue;
            }
            let clave = a_minusculas(segmento);
            return Some(match clave.as_str() {
                "antigravity-cli" => "cli".to_string(),
                "antigravity" => "app".to_string(),
                "antigravity-ide" => "ide".to_string(),
                _ => clave,
            });
        }
    }
    None
}

/// `/^antigravity(?:-[a-z0-9]+)?$/i`.
fn es_segmento_de_superficie(segmento: &str) -> bool {
    const BASE: &str = "antigravity";
    let Some(cabeza) = segmento.get(..BASE.len()) else {
        return false;
    };
    if !cabeza.eq_ignore_ascii_case(BASE) {
        return false;
    }
    match segmento[BASE.len()..].strip_prefix('-') {
        None => segmento.len() == BASE.len(),
        Some(resto) => !resto.is_empty() && resto.bytes().all(|b| b.is_ascii_alphanumeric()),
    }
}

/// Modelo del selector, NORMALIZADO (recortado y en minúsculas), o `None` si no viene: el del
/// payload (`modelName`, cualquier valor verdadero por su cadena) o, si falta, `entorno`
/// (`ANTIGRAVITY_MODEL_NAME`, que lo resuelve quien conoce el entorno del host). `None` y no cadena
/// vacía: `Sessions.touch` solo conserva el modelo previo ante un nulo y una cadena vacía BORRARÍA
/// el modelo bueno ya registrado.
pub fn modelo_del_payload(evento: &Valor, entorno: Option<&str>) -> Option<String> {
    let crudo = match evento.campo("modelName").filter(|v| es_verdadero_js(v)) {
        Some(v) => a_cadena_js(v),
        None => entorno.unwrap_or_default().to_string(),
    };
    let nombre = a_minusculas(recortar_js(&crudo));
    (!nombre.is_empty()).then_some(nombre)
}

/// Raíz del WORKSPACE que afirma el host: la primera de `workspacePaths` que sea texto con algo
/// tras recortar (devuelta TAL CUAL) o, por cortesía, `cwd`. El contrato no manda `cwd` y el del
/// proceso del hook es la carpeta de `hooks.json`: caer a él scopearía pendientes y handoff a un
/// proyecto fantasma.
pub fn workspace_del_payload(evento: &Valor) -> Option<String> {
    if let Some(lista) = evento.campo("workspacePaths").and_then(Valor::como_lista) {
        let primero = lista.iter().find_map(|p| match p {
            Valor::Texto(t) if !recortar_js(t).is_empty() => Some(t.clone()),
            _ => None,
        });
        if primero.is_some() {
            return primero;
        }
    }
    match evento.campo("cwd") {
        Some(Valor::Texto(t)) if !recortar_js(t).is_empty() => Some(t.clone()),
        _ => None,
    }
}

/// Ruta del transcript que manda el host (cualquier texto, aunque sea vacío); un valor que no es
/// texto se descarta porque el consumidor lo usaría tal cual como ruta de fichero.
pub fn transcript_del_payload(evento: &Valor) -> Option<&str> {
    evento.campo("transcriptPath").and_then(Valor::como_texto)
}

/// Bytes del principio del transcript en los que sale quién abrió la conversación.
const COMIENZO_DEL_TRANSCRIPT: u64 = 512;
/// Origen del primer paso de una conversación que abre otro agente. Con las comillas sin escapar no
/// puede venir del texto de un mensaje.
const ABIERTA_POR_UN_PROGRAMA: &str = "\"source\":\"SYSTEM_SDK\"";

/// ¿Abrió esta conversación otro agente (es un subagente) y no una persona? El evento no lo dice; el
/// primer paso de su transcript, sí. Sin transcript legible se supone que hay alguien.
pub fn la_abre_un_programa(evento: &Valor) -> bool {
    let Some(ruta) = transcript_del_payload(evento).filter(|r| !r.is_empty()) else {
        return false;
    };
    let mut comienzo = Vec::new();
    std::fs::File::open(ruta)
        .and_then(|f| f.take(COMIENZO_DEL_TRANSCRIPT).read_to_end(&mut comienzo))
        .is_ok()
        && String::from_utf8_lossy(&comienzo).contains(ABIERTA_POR_UN_PROGRAMA)
}

/// La orden de consola de un evento de herramienta.
fn orden_de(evento: &Valor) -> Option<&str> {
    let llamada = evento.campo("toolCall")?;
    let nombre = llamada.campo("name")?.como_texto()?;
    if a_minusculas(recortar_js(nombre)) != CONSOLA {
        return None;
    }
    llamada.campo("args")?.campo("CommandLine")?.como_texto()
}

/// Deja en el buzón la nota si la orden acaba de guardar un commit. El evento no trae la salida de la
/// orden: solo se sabe que falló si lo dice `error`.
fn dejar_nota_tras_commit(ctx: &mut Contexto, evento: &Valor) {
    let mensaje = orden_de(evento)
        .and_then(mensaje_de_commit)
        .filter(|m| !m.is_empty());
    let Some(mensaje) = mensaje else {
        return;
    };
    ctx.cargar_env();
    let conversacion = conversacion_del_payload(evento, &ctx.config);
    let nota = tras_commit(
        ctx,
        ID_CLIENTE,
        Some(&Valor::Texto(conversacion.clone())),
        workspace_del_payload(evento).as_deref(),
        &CommitGuardado {
            mensaje,
            en_subagente: la_abre_un_programa(evento),
        },
        tope_bajo_el_host(timeout_antigravity("PostToolUse")),
    );
    if let Some(nota) = nota {
        depositar_en_buzon(
            &ruta_buzon_toques(&conversacion, &ctx.carpeta_de_cerrojos()),
            &nota,
        );
    }
}

/// ¿El fichero de reglas que Antigravity carga solo trae ya la semilla de Engram (y con ella los
/// reflejos)? Se miran `~/.gemini/GEMINI.md` y el `AGENTS.md` de la raíz del workspace. Gobierna
/// `incluir_reflejos` del arranque: con semilla empujarlos los duplicaría en toda la conversación;
/// sin ella el empuje es la única vía.
pub fn semilla_en_reglas(evento: &Valor, config: &Config) -> bool {
    if let Some(casa) = directorio_personal(config) {
        let global = Path::new(&casa).join(".gemini").join("GEMINI.md");
        if fichero_tiene_bloque_semilla(Some(&global)) {
            return true;
        }
    }
    workspace_del_payload(evento)
        .is_some_and(|w| fichero_tiene_bloque_semilla(Some(&Path::new(&w).join("AGENTS.md"))))
}

/// Paso `systemMessage` del contrato (PERSISTE en la trayectoria). La forma anidada la exige el
/// host: con texto plano lo ignora en silencio. Sin texto (o solo espacios) no hay paso.
pub fn paso_sistema(texto: &str) -> Option<Valor> {
    (!recortar_js(texto).is_empty()).then(|| {
        objeto([(
            "systemMessage",
            objeto([("systemMessage", Valor::Texto(texto.to_string()))]),
        )])
    })
}

/// Paso `ephemeralMessage` del contrato (se DESCARTA al acabar el turno).
pub fn paso_efimero(texto: &str) -> Option<Valor> {
    (!recortar_js(texto).is_empty())
        .then(|| objeto([("ephemeralMessage", Valor::Texto(texto.to_string()))]))
}

/// Respuesta de inyección a partir de pasos (los ausentes se descartan); sin pasos, `{}`: el host
/// espera siempre un JSON y uno vacío es «nada que inyectar». Con el salto final del emisor único.
pub fn respuesta_con_pasos(pasos: Vec<Option<Valor>>) -> Resultado {
    let validos: Vec<Valor> = pasos.into_iter().flatten().collect();
    if validos.is_empty() {
        return Resultado::vacio().con_salto();
    }
    Resultado::json(&objeto([("injectSteps", Valor::Lista(validos))])).con_salto()
}

/// Ruta del buzón de toques de una conversación (misma forma opaca que los cerrojos).
pub fn ruta_buzon_toques(conversacion: &str, dir: &Path) -> PathBuf {
    ruta_cerrojo(
        &format!("antigravity-toques:{conversacion}"),
        "engram-agy-toque",
        dir,
    )
}

/// ¿Falló la herramienta? El contrato solo dice que `error` «está presente si falló»: se
/// acepta cualquier valor verdadero (texto o, por si un host lo cambia, un objeto) y se
/// ignora la cadena vacía o de solo espacios, que protojson puede dejar en un campo
/// presente sin contenido.
fn hubo_error(evento: &Valor) -> bool {
    match evento.campo("error") {
        None => false,
        Some(Valor::Texto(t)) => !recortar_js(t).is_empty(),
        Some(otro) => es_verdadero_js(otro),
    }
}

/// Lógica del hook. Emite `{}\n` en todas las ramas, código 0.
///
/// No usa el esqueleto común porque su contrato difiere: la entrada vacía o que no es
/// JSON NO sale antes, sigue con un evento vacío (y acaba en el camino rápido), y la
/// salida lleva salto de línea final.
pub fn ejecutar(ctx: &mut Contexto, crudo: &str) -> Resultado {
    let salida = Resultado::vacio().con_salto();
    let evento = if entrada_vacia(crudo) {
        Valor::Nulo
    } else {
        leer(crudo).unwrap_or(Valor::Nulo)
    };

    let nombre = evento
        .campo("toolCall")
        .and_then(|t| t.campo("name"))
        .and_then(Valor::como_texto)
        .unwrap_or("");
    let equivalente = herramienta_equivalente(nombre);
    let fallo = hubo_error(&evento);

    // Camino rápido: ni fallo ni lectura, así que no hay tap posible en esta herramienta. No carga ni
    // el `.env` ni el genoma, salvo que acabe de guardar un commit: es la inmensa mayoría de las
    // llamadas.
    if !fallo && equivalente.is_none() {
        dejar_nota_tras_commit(ctx, &evento);
        return salida;
    }

    // El `.env` va antes del manejador: su interruptor y la ventana de re-arme se leen del entorno.
    ctx.cargar_env();
    let genoma = match Genoma::cargar(&ruta_genoma(ctx.rutas.raiz())) {
        Ok(g) => g,
        Err(e) => return salida.con_aviso(&format!("[antigravity-tool hook] error: {e}")),
    };
    let conversacion = conversacion_del_payload(&evento, &ctx.config);
    // Un fallo manda sobre la lectura, como en Claude Code: allí una herramienta que falla
    // dispara PostToolUseFailure y NO PostToolUse.
    let tipo = if fallo {
        "PostToolUseFailure"
    } else {
        "PostToolUse"
    };
    let texto = decidir(
        ctx,
        &genoma,
        tipo,
        Destinatario {
            sesion: &conversacion,
            agente: None,
        },
        equivalente.unwrap_or(nombre),
        ID_CLIENTE,
    );
    depositar_en_buzon(
        &ruta_buzon_toques(&conversacion, &ctx.carpeta_de_cerrojos()),
        &texto,
    );
    salida
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn tabla_de_equivalencias() {
        assert_eq!(herramienta_equivalente("View_File"), Some("Read"));
        assert_eq!(herramienta_equivalente("  grep_search "), Some("Grep"));
        assert_eq!(herramienta_equivalente("search_web"), Some("WebSearch"));
        assert_eq!(herramienta_equivalente("run_command"), None);
        assert_eq!(herramienta_equivalente(""), None);
        // Claves heredadas del prototipo de JS no cuentan.
        assert_eq!(herramienta_equivalente("constructor"), None);
    }

    #[test]
    fn id_de_conversacion() {
        let cfg = Config::desde_pares([("ANTIGRAVITY_TRAJECTORY_ID", "T")]);
        let v = |j: &str| leer(j).unwrap();
        assert_eq!(
            conversacion_del_payload(&v(r#"{"conversationId":" C "}"#), &cfg),
            "C"
        );
        assert_eq!(
            conversacion_del_payload(&v(r#"{"conversationId":"  "}"#), &cfg),
            "T"
        );
        assert_eq!(conversacion_del_payload(&v("null"), &cfg), "T");
        assert_eq!(
            conversacion_del_payload(&v("{}"), &Config::default()),
            "default"
        );
    }

    #[test]
    fn deteccion_de_error() {
        let v = |j: &str| hubo_error(&leer(j).unwrap());
        assert!(v(r#"{"error":"boom"}"#));
        assert!(v(r#"{"error":{}}"#));
        assert!(v(r#"{"error":[]}"#));
        assert!(!v(r#"{"error":"  "}"#));
        assert!(!v(r#"{"error":0}"#));
        assert!(!v(r#"{"error":null}"#));
        assert!(!v("{}"));
        assert!(!v("null"));
    }
}
