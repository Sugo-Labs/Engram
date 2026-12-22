//! El arranque de una sesión (`SessionStartHandler` de Node): anota la interacción en la tabla de
//! sesiones, deriva su evento virtual (`BOOT`, `FIRST_MSG`, `REST`) e inyecta el bloque de
//! arranque SOLO en la primera materialización de la sesión (o tras compactar): reflejos del ADN,
//! puntero a las preferencias, aviso de carpeta abierta, pendientes del proyecto, handoff de la sesión
//! anterior y demás avisos.
//!
//! Decisiones que se conservan de Node, con su porqué:
//! - El bloque cabe bajo el tope por evento del cliente (9 800 unidades UTF-16 de un tope de
//!   10 000): pasarse no da error, TRUNCA, y unas preferencias truncadas se pierden. Por eso las
//!   preferencias y el ADN de referencia no se empujan (un puntero dice dónde cargarlos) y las
//!   pendientes se recortan a menos ítems antes de dejar fuera un ítem partido.
//! - El orden es el de la urgencia de lo que sigue: el aviso de carpeta abierta a otras cuentas
//!   llega siempre, así que va delante y lo demás se reparte lo que quede; después, lo que el agente
//!   debe retomar (pendientes y handoff), ANTES de los demás avisos, porque los reflejos ocupan casi
//!   todo el tope y lo último en llegar es lo que no cabe. Una sección que no cabe entera no calla:
//!   deja una línea índice que dice que existe y cómo leerla, porque callar hacía concluir «no hay
//!   nada pendiente».
//! - Con `resume` la conversación reanudada ya lleva los reflejos del arranque original: se omiten
//!   (el puntero, las pendientes y el handoff sí, porque el estado pudo cambiar entre sesiones).
//! - El ámbito de las pendientes y del handoff sale del `cwd` del `payload` y MANDA sobre el del
//!   proceso: el demonio corre en la carpeta de instalación y estamparía el estado de OTRO proyecto.
//!   Se resuelve UNA vez para que las dos secciones coincidan por construcción.
//! - `compact` fuerza el re-arranque: al compactar se pierde la ventana y los taps-puntero quedan
//!   huérfanos. Es también la razón de no cablear `PostCompact`, que duplicaría este bloque en el
//!   sitio donde menos espacio sobra.
//! - Las preferencias se reconcilian con su espejo en cada BOOT (cura el deriva que las mutaciones
//!   no cubren), desde cualquier cliente.
//! - Cada sección accesoria va aislada: un fallo se anota y el arranque sigue.
//!
//! Sin `client_id` declarado el cliente es `unknown`: deducirlo del entorno del demonio partiría la
//! telemetría en dos filas por ventana.
//!
//! Puerta pública: [`arrancar`], [`Arranque`], [`Origen`], [`ResultadoArranque`].

use super::avisos::{aviso_de_carpeta_abierta, avisos_de_arranque};
use super::EntornoEvento;
use crate::adn::compositor::{render_bloque, Seleccion};
use crate::adn::Adn;
use crate::almacen::pendientes::handoff::{esta_vivo, leer_handoff, listar_handoffs_vivos};
use crate::almacen::pendientes::listar_pendientes;
use crate::almacen::preferencias::leer_conjunto;
use crate::almacen::sesiones::{tocar, Toque};
use crate::compat_js::{cortar_utf16, longitud_utf16, recortar_js};
use crate::espejo_preferencias::{regenerar_de_base, Espejo};
use crate::formato::agenda::{
    linea_de_otros_traspasos, otros_ambitos, render_handoff, render_pendientes,
    LINEA_DE_TRASPASO_QUE_NO_CABE,
};
use crate::formato::preferencias::render_base_e_indice;
use crate::herramientas::contexto::Base;
use crate::tuberia::{ambito_del_proceso, ContextoRutas, Plataforma};

/// Tope de salida por evento del cliente con su margen (`BOOT_OUTPUT_CAP`).
pub(super) const TOPE_DE_SALIDA: usize = 9800;
/// Pendientes que caben con el presupuesto pleno (`BOOT_BUDGET`).
const PRESUPUESTO_DE_PENDIENTES: usize = 6;
/// Proyectos que se nombran en las líneas de otros proyectos, de pendientes y de handoff
/// (`BOOT_INDEX_HEAD`).
const PROYECTOS_NOMBRADOS: usize = 3;
/// Separador entre secciones de los bloques de arranque.
/// La línea en blanco previa es obligatoria: pegado a un párrafo, Markdown lee `---` como
/// subrayado de encabezado. Ninguna sección termina en salto de línea.
pub(super) const SEPARADOR: &str = "\n\n---\n\n";

const PUNTERO_PULL: &str = "## 📂 Preferencias y ADN de referencia — cárgalos por tool (sin cap)\n\nNO se inyectan aquí: el bloque del hook tiene un tope de tamaño en el cliente y se\ntruncaría (se perderían). Cárgalos TÚ con las tools del MCP `engram` (no están capadas):\n- `get_preferences()` → la capa base de tus preferencias y el índice de las capas por tema. **Hazlo al arrancar.** Cada capa por tema se pide por su nombre con `get_preferences(capa: \"<nombre>\")` cuando vayas a trabajar en ese tema.\n- `get_adn()` → el genoma de referencia completo, cuando lo necesites.";

const PUNTERO_ESPEJO: &str = "## 📂 Preferencias y ADN de referencia\n\n- 🎯 Tus preferencias del usuario YA están en tu contexto (bloque «Preferencias del\n  usuario», importado vía CLAUDE.md): NO llames a `get_preferences` para cargarlas\n  (solo para pedir una capa por tema con `get_preferences(capa: \"<nombre>\")`, para auditar o para\n  guardar un cambio con `set_preference`, que exige repasar antes todas las capas).\n- 📖 `get_adn(kind:'reference')` → el genoma de referencia, bajo demanda (NO al arrancar).";

const PUNTERO_EN_LINEA: &str = "## 📂 Preferencias y ADN de referencia\n\n- 🎯 Tus preferencias del usuario van COMPLETAS al final de este bloque (carril PUSH\n  sin cap): NO llames a `get_preferences` para cargarlas (solo para pedir una capa por\n  tema con `get_preferences(capa: \"<nombre>\")`, para auditar o para guardar un cambio con\n  `set_preference`, que exige repasar antes todas las capas).\n- 📖 `get_adn(kind:'reference')` → el genoma de referencia, bajo demanda (NO al arrancar).";

/// Qué interacción registra el arranque.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origen {
    /// El evento `SessionStart` del cliente.
    InicioDeSesion,
    /// Un turno (`UserPromptSubmit` y gemelos).
    Turno,
}

impl Origen {
    /// El `kind` de la tabla de sesiones.
    fn como_texto(self) -> &'static str {
        match self {
            Origen::InicioDeSesion => "session_start",
            Origen::Turno => "prompt",
        }
    }
}

/// Parámetros del arranque (el `payload` de `handle` de Node).
#[derive(Debug, Clone)]
pub struct Arranque<'a> {
    /// Id de ventana del IDE (la clave de la sesión junto con el cliente).
    pub session_id: String,
    /// Origen del evento.
    pub origen: Origen,
    /// Cliente declarado por el adaptador.
    pub client_id: Option<&'a str>,
    /// Superficie dentro del cliente.
    pub client_surface: Option<&'a str>,
    /// `startup|resume|clear|compact|fork`; solo en `InicioDeSesion`.
    pub boot_source: Option<&'a str>,
    /// Raíz del workspace según el cliente.
    pub cwd: Option<&'a str>,
    /// Modelo que declara el adaptador (ya normalizado): se anota en la sesión al crearla y sale
    /// en la cabecera de depuración. `None` conserva el que hubiera.
    pub modelo: Option<&'a str>,
    /// Carril PUSH sin tope (Antigravity): las preferencias viajan completas al final.
    pub prefs_inline: bool,
    /// ¿Lleva los reflejos del ADN? Un adaptador lo apaga solo si el cliente ya los carga por su
    /// fichero de reglas.
    pub incluir_reflejos: bool,
}

impl<'a> Arranque<'a> {
    /// El arranque de un turno de Claude Code: valores por defecto de Node.
    pub fn de_turno(session_id: String) -> Self {
        Self {
            session_id,
            origen: Origen::Turno,
            client_id: None,
            client_surface: None,
            boot_source: None,
            cwd: None,
            modelo: None,
            prefs_inline: false,
            incluir_reflejos: true,
        }
    }
}

/// Lo que devolvía `handle`: `{success, text, virtual_event}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultadoArranque {
    /// ¿Salió bien? Un fallo del almacén o del ADN lo deja en `false` (y queda en el registro).
    pub exito: bool,
    /// El bloque a inyectar (vacío en un turno `REST`).
    pub texto: String,
    /// El evento virtual de la sesión (`BOOT`, `FIRST_MSG` o `REST`).
    pub evento: Option<&'static str>,
}

/// Longitud como `String.length`: unidades UTF-16.
fn largo(t: &str) -> usize {
    longitud_utf16(t)
}

/// Ámbito del arranque: el `cwd` del payload manda; sin él, el del proceso. El resto de la
/// precedencia (`ENGRAM_PROJECT_SCOPE`, guarda del directorio personal) es del dueño del ámbito.
fn ambito_de_arranque<B: Base>(e: &EntornoEvento<'_, B>, cwd: Option<&str>) -> Option<String> {
    match cwd.filter(|c| !c.is_empty()) {
        Some(c) => ambito_del_proceso(e.config, &ContextoRutas::nuevo(Plataforma::actual(), c)),
        None => ambito_del_proceso(e.config, &ContextoRutas::del_proceso()),
    }
}

/// El arranque entero. Nunca lanza: un fallo se anota y devuelve `exito: false`.
pub fn arrancar<B: Base>(e: &EntornoEvento<'_, B>, a: &Arranque<'_>) -> ResultadoArranque {
    match intentar(e, a) {
        Ok(r) => r,
        Err(m) => {
            e.avisar(format!("[SessionStartHandler] error: {m}"));
            ResultadoArranque {
                exito: false,
                texto: String::new(),
                evento: None,
            }
        }
    }
}

fn intentar<B: Base>(
    e: &EntornoEvento<'_, B>,
    a: &Arranque<'_>,
) -> Result<ResultadoArranque, String> {
    let ambito = ambito_de_arranque(e, a.cwd);
    let cliente = a
        .client_id
        .map(recortar_js)
        .filter(|c| !c.is_empty())
        .unwrap_or("unknown");
    let superficie = a.client_surface.map(recortar_js).filter(|c| !c.is_empty());
    let toque = Toque {
        client_id: Some(cliente),
        ide_session_id: Some(&a.session_id),
        kind: Some(a.origen.como_texto()),
        boot_source: a.boot_source,
        client_surface: superficie,
        model: a.modelo,
        ..Toque::default()
    };
    let ev = e
        .base
        .con(|x| x.escribir(|t| tocar(t, &toque, e.ahora)))
        .map_err(|x| x.mensaje_cliente())?;

    // Tras compactar se pierde la ventana: se fuerza el re-arranque aunque la sesión ya exista.
    let forzar = a.boot_source == Some("compact");
    let mut texto = String::new();
    let hay_arranque = ev.virtual_event == "BOOT" || ev.also_boot || forzar;
    if hay_arranque {
        texto = bloque_de_arranque(e, a, cliente, ambito.as_deref())?;
    }

    // Diagnóstico de conexión por sesión (opt-in): cabecera visible al inyectar el ADN.
    if !texto.is_empty() && e.config.booleano("ENGRAM_DEBUG_CONNECTION", false) {
        let mut inyectado = Vec::new();
        if ev.inject_reference {
            inyectado.push("referencia");
        }
        if hay_arranque_virtual(&ev) {
            inyectado.push(if lleva_reflejos(a) {
                "reflejos+prefs"
            } else {
                "prefs"
            });
        }
        let inj = if inyectado.is_empty() {
            "nada".to_string()
        } else {
            inyectado.join("+")
        };
        let version = Adn::de_raiz(e.raiz)
            .map(|x| x.version.to_string())
            .map_err(|x| x.to_string())?;
        texto = format!(
            "🔌 SLE v{version} · sesión {} · {cliente} · modelo {} · evento {} · turno {} · ADN: {inj} · corpus: PULL\n\n{texto}",
            cortar_utf16(&a.session_id, 0, 8),
            a.modelo.filter(|m| !m.is_empty()).unwrap_or("?"),
            ev.virtual_event,
            ev.turn_count
        );
    }
    Ok(ResultadoArranque {
        exito: true,
        texto,
        evento: Some(ev.virtual_event),
    })
}

/// ¿Lleva el bloque los reflejos del ADN? Un adaptador puede apagarlos (su cliente ya los carga por
/// su fichero de reglas) y una sesión reanudada ya los tiene en la conversación.
fn lleva_reflejos(a: &Arranque<'_>) -> bool {
    a.incluir_reflejos && a.boot_source != Some("resume")
}

/// `ev.virtual_event === 'BOOT' || ev.also_boot` (sin el re-arranque forzado: la cabecera de
/// diagnóstico de Node usa solo el evento de la sesión).
fn hay_arranque_virtual(ev: &crate::almacen::sesiones::ResultadoToque) -> bool {
    ev.virtual_event == "BOOT" || ev.also_boot
}

/// El bloque de la primera materialización: reflejos (salvo al reanudar), puntero, aviso de carpeta
/// abierta, pendientes, handoff, los avisos que quepan y, en el carril sin tope, las preferencias.
fn bloque_de_arranque<B: Base>(
    e: &EntornoEvento<'_, B>,
    a: &Arranque<'_>,
    cliente: &str,
    ambito: Option<&str>,
) -> Result<String, String> {
    let conjunto = e
        .base
        .con(|x| x.leer(leer_conjunto))
        .map_err(|x| x.mensaje_cliente())?;

    // Reconciliación del espejo: write-if-changed en cada BOOT. Solo cuenta como «espejo activo»
    // el que quedó escrito y operativo.
    let mut espejo_activo = false;
    if let Some(espejo) = Espejo::desde_config(e.config).filter(Espejo::activo) {
        if let Some(linea) = regenerar_de_base(e.config, e.ruta_bd, &conjunto) {
            e.avisar(linea);
        }
        espejo_activo = espejo.ruta().exists();
    }

    let adn = Adn::de_raiz(e.raiz).map_err(|x| x.to_string())?;
    // El render de los reflejos ya termina en su propio `---`: solo falta la línea en blanco.
    let mut texto = if lleva_reflejos(a) {
        format!("{}\n", render_bloque(&adn, Seleccion::Reflejos))
    } else {
        String::new()
    };
    texto.push_str(if a.prefs_inline {
        PUNTERO_EN_LINEA
    } else if espejo_activo && cliente == "claude-code" {
        PUNTERO_ESPEJO
    } else {
        PUNTERO_PULL
    });

    if let Some(aviso) = aviso_de_carpeta_abierta(e) {
        texto.push_str(SEPARADOR);
        texto.push_str(&aviso);
    }
    match seccion_de_pendientes(e, ambito, &texto) {
        Ok(Some(trozo)) => texto.push_str(&trozo),
        Ok(None) => {}
        Err(m) => e.avisar(format!(
            "[SessionStartHandler] warn: bloque de pendientes omitido: {m}"
        )),
    }
    match seccion_de_handoff(e, ambito, &texto) {
        Ok(Some(trozo)) => texto.push_str(&trozo),
        Ok(None) => {}
        Err(m) => e.avisar(format!(
            "[SessionStartHandler] warn: bloque de handoff omitido: {m}"
        )),
    }
    // Estos avisos son lo último que se pierde sin daño: cada uno entra solo si cabe y el que no cabe
    // se omite ENTERO (partido, el modelo leería media frase como si fuera una orden completa).
    for aviso in avisos_de_arranque(e) {
        let trozo = format!("{SEPARADOR}{aviso}");
        if largo(&texto) + largo(&trozo) <= TOPE_DE_SALIDA {
            texto.push_str(&trozo);
        }
    }
    // Las preferencias en línea van AL FINAL: los presupuestos de arriba se miden sobre la parte
    // sujeta a tope, y los clientes con tope nunca activan este carril.
    if a.prefs_inline {
        texto.push_str(SEPARADOR);
        texto.push_str(&render_base_e_indice(&conjunto));
    }
    Ok(texto)
}

/// El bloque de pendientes (`Pending.bootBlock` con el presupuesto que se reduce hasta que cabe; si
/// ni una cabe, una línea con cuántas hay) o, si el ámbito no tiene ninguna, UNA línea que avisa de
/// las vivas en otros proyectos: sin ella el
/// arranque callaba en un workspace que agrupa proyectos y el agente concluía «no hay nada
/// pendiente» con decenas vivas una carpeta más abajo. Su texto es estable entre arranques sin
/// cambios en el corpus (caché de prompt).
fn seccion_de_pendientes<B: Base>(
    e: &EntornoEvento<'_, B>,
    ambito: Option<&str>,
    previo: &str,
) -> Result<Option<String>, String> {
    let ahora = e.ahora;
    let (propias, todas) = e
        .base
        .con(|x| {
            x.leer(|l| {
                let propias = listar_pendientes(l, ambito, ahora)?;
                let todas = if propias.is_empty() {
                    listar_pendientes(l, None, ahora)?
                } else {
                    Vec::new()
                };
                Ok((propias, todas))
            })
        })
        .map_err(|x| x.mensaje_cliente())?;
    let cabecera = format!("{SEPARADOR}## 📋 Pendientes (memoria prospectiva)\n\n");
    let sobrio = |n: usize| -> Option<String> {
        if propias.is_empty() {
            return None;
        }
        let mostradas = &propias[..n.min(propias.len())];
        let mut bloque = render_pendientes(mostradas, ahora, e.herramientas.zona);
        if propias.len() > mostradas.len() {
            bloque.push_str(&format!(
                "\n*(+{} pendientes más — `pending list`)*",
                propias.len() - mostradas.len()
            ));
        }
        Some(bloque)
    };
    let mut presupuesto = PRESUPUESTO_DE_PENDIENTES;
    let mut bloque = sobrio(presupuesto);
    while let Some(b) = &bloque {
        if presupuesto > 1 && largo(previo) + largo(&cabecera) + largo(b) > TOPE_DE_SALIDA {
            presupuesto -= 1;
            bloque = sobrio(presupuesto);
        } else {
            break;
        }
    }
    Ok(match bloque {
        Some(b) if largo(previo) + largo(&cabecera) + largo(&b) <= TOPE_DE_SALIDA => {
            Some(format!("{cabecera}{b}"))
        }
        // Ni una pendiente cabe: la línea índice evita que el agente concluya que no hay ninguna.
        Some(_) => linea_si_cabe(previo, &linea_de_propias(propias.len())),
        None => {
            linea_de_otros_proyectos(&todas, ambito).and_then(|linea| linea_si_cabe(previo, &linea))
        }
    })
}

/// `linea` precedida del separador, o `None` si no cabe bajo el tope detrás de `previo`.
fn linea_si_cabe(previo: &str, linea: &str) -> Option<String> {
    (largo(previo) + largo(SEPARADOR) + largo(linea) <= TOPE_DE_SALIDA)
        .then(|| format!("{SEPARADOR}{linea}"))
}

/// La línea índice de las pendientes del proyecto cuando ninguna cabe en el bloque.
fn linea_de_propias(total: usize) -> String {
    format!(
        "📋 {total} pendiente{} en este proyecto → `pending list`",
        if total == 1 { "" } else { "s" }
    )
}

/// `Pending.bootIndexLine`: cuántas pendientes vivas hay en otros proyectos y cuáles son los
/// primeros. `None` si no hay ninguna.
fn linea_de_otros_proyectos(
    todas: &[crate::almacen::modelo::Pendiente],
    ambito: Option<&str>,
) -> Option<String> {
    let grupos = otros_ambitos(todas, ambito);
    if grupos.is_empty() {
        return None;
    }
    let total: usize = grupos.iter().map(|g| g.cuenta).sum();
    let cabeza = grupos
        .iter()
        .take(PROYECTOS_NOMBRADOS)
        .map(|g| format!("{} ({})", g.ambito, g.cuenta))
        .collect::<Vec<_>>()
        .join(", ");
    let resto = if grupos.len() > PROYECTOS_NOMBRADOS {
        let n = grupos.len() - PROYECTOS_NOMBRADOS;
        format!(" y {n} proyecto{} más", if n == 1 { "" } else { "s" })
    } else {
        String::new()
    };
    Some(format!(
        "📋 Sin pendientes en este proyecto · {total} viva{} en otros: {cabeza}{resto} → `pending list` con `project_scope`",
        if total == 1 { "" } else { "s" }
    ))
}

/// El handoff vigente del proyecto, entero o nada: es un bloque pequeño y no se recorta a medias.
/// Si existe pero no cabe, una línea índice; si el proyecto no tiene y otros ámbitos sí, una línea
/// con ellos (el ámbito del cliente puede no ser el que guardó el estado). El plazo de vida es el
/// del dueño del handoff.
fn seccion_de_handoff<B: Base>(
    e: &EntornoEvento<'_, B>,
    ambito: Option<&str>,
    previo: &str,
) -> Result<Option<String>, String> {
    let (ahora, ttl) = (e.ahora, e.herramientas.ttl_handoff_ms);
    let (propio, vivos) = e
        .base
        .con(|x| {
            x.leer(|l| {
                let propio =
                    leer_handoff(l, ambito)?.filter(|h| esta_vivo(h.updated_at, ahora, ttl));
                let vivos = if propio.is_none() {
                    listar_handoffs_vivos(l, ahora, ttl)?
                } else {
                    Vec::new()
                };
                Ok((propio, vivos))
            })
        })
        .map_err(|x| x.mensaje_cliente())?;
    let Some(h) = propio else {
        return Ok(linea_de_otros_traspasos(&vivos, PROYECTOS_NOMBRADOS)
            .and_then(|linea| linea_si_cabe(previo, &linea)));
    };
    let cabecera = format!("{SEPARADOR}## 🔄 Handoff de la sesión anterior\n\n");
    let bloque = render_handoff(&h);
    Ok(
        if largo(previo) + largo(&cabecera) + largo(&bloque) <= TOPE_DE_SALIDA {
            Some(format!("{cabecera}{bloque}"))
        } else {
            linea_si_cabe(previo, LINEA_DE_TRASPASO_QUE_NO_CABE)
        },
    )
}
