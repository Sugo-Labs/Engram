//! Estado de sesión y eventos virtuales (`Sessions.js`).
//!
//! Cada `(client_id, ide_session_id)` es una fila de `sessions`; de ella se derivan los tres
//! eventos virtuales (`BOOT`, `FIRST_MSG`, `REST`) y la marca `ref_day` que sustituye al
//! cerrojo de ADN-referencia por día. El estado vive en SQLite porque es lo único compartido
//! entre procesos de cliente efímeros.
//!
//! La clave de sesión es `sha1(client_id · 0x1f · ide_session_id)` ([`clave_de_sesion`]): fuente
//! única, porque `toque`, `fijar_modelo` y la reparación la calculan y una divergencia mínima
//! entre ellas crearía filas «nuevas» para sesiones que ya existen (justo el defecto que la
//! reparación viene a limpiar). `client_surface` NO entra en la clave: es metadato de la misma
//! sesión, y meterla la partiría en dos filas.
//!
//! Atomicidad: Node envuelve `touch`, `setModel` y la reparación en transacciones `IMMEDIATE`
//! frente a carreras entre ventanas; el almacén escribe SIEMPRE en una `IMMEDIATE` (DA-7), así
//! que estas funciones reciben la [`Transaccion`] y no abren otra.
//!
//! Puerta pública: [`clave_de_sesion`], [`tocar`], [`fijar_modelo`], [`buscar`],
//! [`turnos_de`], [`podar`], [`desglose_por_cliente`], [`reparar_clientes_mal_etiquetados`] y los
//! tipos de entrada y salida.

use super::modelo::definir_fila;
use super::poda::corte_de_poda;
use super::sqlite::NumeroJs;
use super::transaccion::{Lectura, Transaccion};
use crate::cifra::{hex_codificar, sha1};
use crate::compat_js::{comparar_locale, iso_desde_ms, recortar_js};
use crate::error::ErrorAlmacen;
use crate::hooks::antigravity::ID_CLIENTE as ANTIGRAVITY;
use crate::json::{objeto, Objeto, Valor as Json};

/// Milisegundos de un día, para los plazos de poda (`24 * 60 * 60 * 1000`).
const DIA_MS: f64 = 86_400_000.0;
/// Antigüedad por defecto de la poda (`Sessions.pruneOld`, `Sessions.js:431`).
const EDAD_MAXIMA_POR_DEFECTO: f64 = 30.0;

/// Las columnas de `sessions` en el orden de [`Sesion`]. Lectura por nombre y explícita, nunca
/// `SELECT *`: el orden de columnas de una base depende de su historia (especificación §1.1).
macro_rules! columnas_sesion {
    () => {
        "id, session_key, client_id, ide_session_id, model, provider, state, boot_source, turn_count, boot_at, first_msg_at, ref_day, last_eval_at, last_seen_at, created_at, client_surface"
    };
}

/// `Sessions.touch`: la fila de la sesión (`Sessions.js:79`, `SELECT *`).
const POR_CLAVE: &str = concat!(
    "SELECT ",
    columnas_sesion!(),
    " FROM sessions WHERE session_key = ?1"
);
/// `Sessions.touch`, alta de la sesión (`Sessions.js:80`).
const INSERTAR: &str = "INSERT INTO sessions (session_key, client_id, ide_session_id, model, provider, state, boot_source, turn_count, boot_at, first_msg_at, ref_day, client_surface, last_seen_at, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13)";
/// `Sessions.touch`, transición de una sesión existente (`Sessions.js:87`).
const ACTUALIZAR: &str = "UPDATE sessions SET state = ?1, boot_source = ?2, turn_count = ?3, boot_at = ?4, first_msg_at = ?5, ref_day = ?6, model = ?7, provider = ?8, client_surface = ?9, last_seen_at = ?10 WHERE session_key = ?11";
/// `Sessions.setModel` (`Sessions.js:176`, `:179`, `:185`): upsert hecho a mano.
const MODELO_ACTUAL: &str = "SELECT id, model FROM sessions WHERE session_key = ?1";
const INSERTAR_POR_MODELO: &str = "INSERT INTO sessions (session_key, client_id, ide_session_id, model, provider, state, turn_count, last_seen_at, created_at) VALUES (?1, ?2, ?3, ?4, ?5, 'new', 0, ?6, ?6)";
const ACTUALIZAR_MODELO: &str = "UPDATE sessions SET model = ?1, provider = COALESCE(?2, provider), last_seen_at = ?3 WHERE session_key = ?4";
/// `Sessions.breakdownByClient` (`Sessions.js:318`).
const DESGLOSE: &str = "SELECT client_id, client_surface AS surface, COUNT(*) AS n FROM sessions GROUP BY client_id, client_surface";
/// `Sessions.lookup` (`Sessions.js:373`).
const BUSCAR: &str =
    "SELECT id, model, state, boot_source, turn_count FROM sessions WHERE session_key = ?1";
/// `Sessions.pruneOld` (`Sessions.js:432`).
const PODAR: &str = "DELETE FROM sessions WHERE last_seen_at < ?1";
/// `Sessions.repairMislabeledClients`: candidatas, con las tres condiciones a la vez
/// (`Sessions.js:231`).
const CANDIDATAS: &str = concat!(
    "SELECT ",
    columnas_sesion!(),
    " FROM sessions WHERE client_id = ?1 AND boot_source = 'synthetic' AND client_surface IS NULL ORDER BY id"
);
/// Hermana preferida (`Sessions.js:245`): primero un cliente nombrado (no `unknown`), luego un
/// arranque REAL (no sintético) y, a igualdad, la más antigua. Orden total y determinista: dos
/// ejecuciones eligen la misma.
const HERMANA: &str = concat!(
    "SELECT ",
    columnas_sesion!(),
    " FROM sessions WHERE ide_session_id = ?1 AND id <> ?2 AND client_id <> ?3 ORDER BY (client_id = 'unknown') ASC, (boot_source IS NULL OR boot_source = 'synthetic') ASC, id ASC LIMIT 1"
);
/// ¿Hubo Antigravity LEGÍTIMA ese día? (`Sessions.js:256`): arranque o superficie declarados. El
/// día se toma del `created_at` en UTC, la misma convención que `ref_day`.
const ANTIGRAVITY_REAL_EL_DIA: &str = "SELECT 1 FROM sessions WHERE client_id = ?1 AND (boot_source IS NULL OR boot_source <> 'synthetic' OR client_surface IS NOT NULL) AND date(created_at / 1000, 'unixepoch') = ?2 LIMIT 1";
/// Fusión en la hermana (`Sessions.js:263`). `NULLIF` devuelve el NULL de origen cuando NINGUNA de
/// las dos filas tenía evaluación: un 0 ahí sería una fecha falsa (1970) en vez de «nunca».
const FUSIONAR: &str = "UPDATE sessions SET turn_count = turn_count + ?1, last_seen_at = MAX(last_seen_at, ?2), last_eval_at = NULLIF(MAX(COALESCE(last_eval_at, 0), COALESCE(?3, 0)), 0), model = COALESCE(model, ?4), provider = COALESCE(provider, ?5), client_surface = COALESCE(client_surface, ?6) WHERE id = ?7";
const BORRAR: &str = "DELETE FROM sessions WHERE id = ?1";
const REETIQUETAR: &str = "UPDATE sessions SET client_id = ?1, session_key = ?2 WHERE id = ?3";

definir_fila! {
    /// Una fila completa de `sessions`.
    Sesion {
        id: i64 = "id",
        session_key: String = "session_key",
        client_id: String = "client_id",
        ide_session_id: String = "ide_session_id",
        model: Option<String> = "model",
        provider: Option<String> = "provider",
        state: String = "state",
        boot_source: Option<String> = "boot_source",
        turn_count: i64 = "turn_count",
        boot_at: Option<i64> = "boot_at",
        first_msg_at: Option<i64> = "first_msg_at",
        ref_day: Option<String> = "ref_day",
        last_eval_at: Option<i64> = "last_eval_at",
        last_seen_at: i64 = "last_seen_at",
        created_at: i64 = "created_at",
        client_surface: Option<String> = "client_surface",
    }
}

definir_fila! {
    /// El estado de una sesión sin tocarla (`lookup`).
    SesionBuscada {
        id: i64 = "id",
        model: Option<String> = "model",
        state: String = "state",
        boot_source: Option<String> = "boot_source",
        turn_count: i64 = "turn_count",
    }
}

/// Clave única de una sesión: `sha1(client_id · 0x1f · ide_session_id)` en hexadecimal
/// (`Sessions.sessionKey`). El separador `0x1f` evita que `("ab", "c")` y `("a", "bc")` choquen.
pub fn clave_de_sesion(client_id: &str, ide_session_id: &str) -> String {
    let mut datos = Vec::with_capacity(client_id.len() + 1 + ide_session_id.len());
    datos.extend_from_slice(client_id.as_bytes());
    datos.push(0x1f);
    datos.extend_from_slice(ide_session_id.as_bytes());
    hex_codificar(&sha1(&datos))
}

/// Un texto con `trim` de JavaScript, o `None` si queda vacío (`(x && String(x).trim()) || ...`).
fn recortado(v: Option<&str>) -> Option<&str> {
    v.map(recortar_js).filter(|t| !t.is_empty())
}

/// El día UTC (`YYYY-MM-DD`) de una marca (`new Date(now).toISOString().slice(0, 10)`).
fn dia_de(ms: i64) -> String {
    iso_desde_ms(ms).chars().take(10).collect()
}

/// Cliente, sesión y clave normalizados, con los mismos valores de reserva que Node para un
/// cliente o una ventana desconocidos (`unknown` y `fallback-<cliente>-<día>`).
fn identidad(
    client_id: Option<&str>,
    ide_session_id: Option<&str>,
    ahora: i64,
) -> (String, String, String) {
    let cliente = recortado(client_id).unwrap_or("unknown").to_owned();
    let sesion = recortado(ide_session_id)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("fallback-{cliente}-{}", dia_de(ahora)));
    let clave = clave_de_sesion(&cliente, &sesion);
    (cliente, sesion, clave)
}

/// Qué interacción registra [`tocar`] (`opts` de `Sessions.touch`).
#[derive(Debug, Clone, Copy, Default)]
pub struct Toque<'a> {
    /// Cliente que toca (parte de la clave de sesión).
    pub client_id: Option<&'a str>,
    /// Sesión del IDE (parte de la clave de sesión).
    pub ide_session_id: Option<&'a str>,
    /// `session_start` registra un arranque; cualquier otro valor (o ninguno: `prompt`), un turno.
    pub kind: Option<&'a str>,
    /// Modelo declarado.
    pub model: Option<&'a str>,
    /// Proveedor declarado.
    pub provider: Option<&'a str>,
    /// Cómo se supo del arranque (`synthetic` si nadie lo declaró).
    pub boot_source: Option<&'a str>,
    /// Superficie del cliente; no entra en la clave de sesión.
    pub client_surface: Option<&'a str>,
}

/// Lo que devolvía `touch`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultadoToque {
    /// Identificador de la fila de sesión.
    pub session_id: i64,
    /// Clave estable de la sesión (hash de cliente e id del IDE).
    pub session_key: String,
    /// `BOOT`, `FIRST_MSG` o `REST`.
    pub virtual_event: &'static str,
    /// Estado de la sesión tras el toque.
    pub state: String,
    /// Turnos contados.
    pub turn_count: i64,
    /// Primer turno del día para esta sesión: hay que inyectar el ADN de referencia.
    pub inject_reference: bool,
    /// El primer mensaje llegó sin arranque previo: el arranque se da por hecho.
    pub also_boot: bool,
}

impl ResultadoToque {
    /// La forma JSON de Node.
    pub fn a_json(&self) -> Json {
        objeto([
            ("session_id", Json::Numero(self.session_id as f64)),
            ("session_key", Json::Texto(self.session_key.clone())),
            ("virtual_event", Json::Texto(self.virtual_event.to_owned())),
            ("state", Json::Texto(self.state.clone())),
            ("turn_count", Json::Numero(self.turn_count as f64)),
            ("inject_reference", Json::Booleano(self.inject_reference)),
            ("also_boot", Json::Booleano(self.also_boot)),
        ])
    }
}

/// Registra una interacción y deriva el evento virtual (`Sessions.touch`).
///
/// Sesión nueva: un arranque la deja `booted` con 0 turnos; cualquier otra cosa la deja `active`
/// con el primer turno ya contado y el arranque por hecho (`boot_source = synthetic` si nadie lo
/// declaró). Sesión existente: un arranque la reactiva (el resume y el clear de Claude Code lo
/// necesitan) y un turno avanza `new` -> `active`, `booted` -> `active` o suma uno (`REST`).
/// La superficie solo se PISA cuando el evento la trae: los turnos que no la conocen (un runner
/// servido por IPC) no deben borrar la que fijó el arranque.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la escritura en SQLite.
pub fn tocar(
    t: &mut Transaccion<'_>,
    p: &Toque<'_>,
    ahora: i64,
) -> Result<ResultadoToque, ErrorAlmacen> {
    let (cliente, sesion, clave) = identidad(p.client_id, p.ide_session_id, ahora);
    let dia = dia_de(ahora);
    let es_arranque = p.kind == Some("session_start");
    let c = t.conexion();
    let marca = NumeroJs::from(ahora);

    let Some(fila) = c.preparar(POR_CLAVE)?.una(&[&clave], Sesion::de_fila)? else {
        // ── Sesión NUEVA ──
        let (estado, evento, turnos, boot_at, primer_msg, tambien_arranque, origen) = if es_arranque
        {
            ("booted", "BOOT", 0, Some(ahora), None, false, p.boot_source)
        } else {
            let origen = p
                .boot_source
                .filter(|s| !s.is_empty())
                .unwrap_or("synthetic");
            (
                "active",
                "FIRST_MSG",
                1,
                Some(ahora),
                Some(ahora),
                true,
                Some(origen),
            )
        };
        c.preparar(INSERTAR)?.ejecutar(&[
            &clave,
            &cliente,
            &sesion,
            &p.model,
            &p.provider,
            &estado,
            &origen,
            &NumeroJs::from(turnos),
            &boot_at.map(NumeroJs::from),
            &primer_msg.map(NumeroJs::from),
            &dia,
            &p.client_surface,
            &marca,
        ])?;
        return Ok(ResultadoToque {
            session_id: c.ultimo_id(),
            session_key: clave,
            virtual_event: evento,
            state: estado.to_owned(),
            turn_count: turnos,
            inject_reference: true,
            also_boot: tambien_arranque,
        });
    };

    // ── Sesión EXISTENTE: transición ──
    let mut estado = fila.state.clone();
    let mut turnos = fila.turn_count;
    let mut boot_at = fila.boot_at;
    let mut primer_msg = fila.first_msg_at;
    let mut origen = fila.boot_source.clone();
    let mut tambien_arranque = false;
    let evento = if es_arranque {
        if estado == "new" {
            estado = "booted".to_owned();
            boot_at = Some(ahora);
        }
        if let Some(o) = p.boot_source.filter(|s| !s.is_empty()) {
            origen = Some(o.to_owned());
        }
        "BOOT"
    } else if estado == "new" {
        estado = "active".to_owned();
        tambien_arranque = true;
        boot_at = boot_at.or(Some(ahora));
        primer_msg = Some(ahora);
        turnos = 1;
        if origen.as_deref().is_none_or(str::is_empty) {
            origen = Some("synthetic".to_owned());
        }
        "FIRST_MSG"
    } else if estado == "booted" {
        estado = "active".to_owned();
        primer_msg = Some(ahora);
        turnos = 1;
        "FIRST_MSG"
    } else {
        turnos += 1;
        "REST"
    };
    // `ref_day !== dateKey`: una fila sin `ref_day` también cuenta como día nuevo.
    let inject_reference = fila.ref_day.as_deref() != Some(dia.as_str());
    let modelo = p.model.map(str::to_owned).or(fila.model);
    let proveedor = p.provider.map(str::to_owned).or(fila.provider);
    let superficie = p.client_surface.map(str::to_owned).or(fila.client_surface);
    c.preparar(ACTUALIZAR)?.ejecutar(&[
        &estado,
        &origen,
        &NumeroJs::from(turnos),
        &boot_at.map(NumeroJs::from),
        &primer_msg.map(NumeroJs::from),
        &dia,
        &modelo,
        &proveedor,
        &superficie,
        &marca,
        &clave,
    ])?;
    Ok(ResultadoToque {
        session_id: fila.id,
        session_key: clave,
        virtual_event: evento,
        state: estado,
        turn_count: turnos,
        inject_reference,
        also_boot: tambien_arranque,
    })
}

/// Lo que devolvía `setModel`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultadoModelo {
    /// `true` si la sesión existía y se actualizó.
    pub updated: bool,
    /// `true` si no existía y se creó.
    pub created: bool,
    /// Modelo que queda guardado.
    pub model: Option<String>,
}

impl ResultadoModelo {
    /// La forma JSON de Node.
    pub fn a_json(&self) -> Json {
        objeto([
            ("updated", Json::Booleano(self.updated)),
            ("created", Json::Booleano(self.created)),
            ("model", self.model.clone().map_or(Json::Nulo, Json::Texto)),
        ])
    }
}

/// Fija el MODELO de una sesión sin tocar su máquina de estados (`Sessions.setModel`).
///
/// Por qué no se reutiliza [`tocar`]: `tocar` deriva un evento virtual y avanza el contador de
/// turnos, y un cambio de modelo no es un turno del usuario (inflaría `turn_count` y podría
/// disparar un `BOOT` falso). Por qué es upsert y no un `UPDATE`: el cliente emite el cambio
/// también al REANUDAR una sesión, y puede llegar antes de que ninguna interacción cree la fila;
/// con un `UPDATE` puro se perdería justo el caso que más falta hacía (198 de 204 sesiones con
/// `model` NULL en el corpus que lo destapó). La fila nueva nace `new`, el estado inicial de
/// siempre, así que el `tocar` posterior deriva `BOOT`/`FIRST_MSG` con normalidad. Un modelo vacío
/// no se toca: un evento sin dato no debe BORRAR un dato bueno.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la escritura en SQLite.
pub fn fijar_modelo(
    t: &mut Transaccion<'_>,
    client_id: Option<&str>,
    ide_session_id: Option<&str>,
    modelo: Option<&str>,
    proveedor: Option<&str>,
    ahora: i64,
) -> Result<ResultadoModelo, ErrorAlmacen> {
    let (cliente, sesion, clave) = identidad(client_id, ide_session_id, ahora);
    let Some(nuevo) = recortado(modelo) else {
        return Ok(ResultadoModelo {
            updated: false,
            created: false,
            model: None,
        });
    };
    let c = t.conexion();
    let marca = NumeroJs::from(ahora);
    let actual = c.preparar(MODELO_ACTUAL)?.una(&[&clave], |f| {
        f.opcional(1, |f, i| f.texto(i).map(str::to_owned))
    })?;
    match actual {
        None => {
            c.preparar(INSERTAR_POR_MODELO)?
                .ejecutar(&[&clave, &cliente, &sesion, &nuevo, &proveedor, &marca])?;
            Ok(ResultadoModelo {
                updated: true,
                created: true,
                model: Some(nuevo.to_owned()),
            })
        }
        Some(anterior) => {
            c.preparar(ACTUALIZAR_MODELO)?
                .ejecutar(&[&nuevo, &proveedor, &marca, &clave])?;
            Ok(ResultadoModelo {
                updated: anterior.as_deref() != Some(nuevo),
                created: false,
                model: Some(nuevo.to_owned()),
            })
        }
    }
}

/// Estado de una sesión SIN tocarla (`Sessions.lookup`), o `None` si no existe.
///
/// Por qué no se pregunta con [`tocar`]: con `session_start` devuelve `BOOT` siempre que la fila
/// exista y la marcaría como sembrada sin haber entregado nada (causa raíz del arranque doble por
/// turno, mesa de paridad del 31-10-2026, fila B1). El cliente se normaliza sin `trim`
/// (`String(rawClient || 'unknown')`) y una sesión vacía o ausente no existe.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn buscar(
    l: &Lectura<'_>,
    client_id: Option<&str>,
    ide_session_id: Option<&str>,
) -> Result<Option<SesionBuscada>, ErrorAlmacen> {
    let Some(sesion) = ide_session_id.filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let cliente = client_id.filter(|c| !c.is_empty()).unwrap_or("unknown");
    let clave = clave_de_sesion(cliente, sesion);
    Ok(l.conexion()
        .preparar(BUSCAR)?
        .una(&[&clave], SesionBuscada::de_fila)?)
}

/// Turnos contados de una sesión (prompts con recall servidos desde su arranque), o `None` si no
/// existe (`Sessions.turnCount`). El `BOOT` no cuenta como turno.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn turnos_de(
    l: &Lectura<'_>,
    client_id: Option<&str>,
    ide_session_id: Option<&str>,
) -> Result<Option<i64>, ErrorAlmacen> {
    Ok(buscar(l, client_id, ide_session_id)?.map(|s| s.turn_count))
}

/// Purga las sesiones inactivas (`Sessions.pruneOld`): red de seguridad, porque no hay un
/// `SessionEnd` fiable. Devuelve las filas borradas. `edad_maxima_dias` por defecto, 30.
///
/// # Errors
///
/// [`ErrorAlmacen::Regla`] si la edad es negativa, `NaN` o infinita (ver `corte_de_poda`); los de
/// SQLite.
pub fn podar(
    t: &mut Transaccion<'_>,
    edad_maxima_dias: Option<f64>,
    ahora: i64,
) -> Result<u64, ErrorAlmacen> {
    let corte = match edad_maxima_dias {
        Some(dias) => corte_de_poda(ahora, dias * DIA_MS)?,
        None => corte_de_inactividad(ahora)?,
    };
    Ok(t.conexion()
        .preparar(PODAR)?
        .ejecutar(&[&NumeroJs(corte)])?)
}

/// Instante (ms) anterior al cual una sesión inactiva se purga: `ahora` menos la antigüedad por
/// defecto de la poda. Único dueño de «qué es antiguo»: el cierre del demonio la aplica también a
/// las marcas de los hooks (que dejan las sesiones que nunca se cerraron), para que ambas purgas
/// coincidan en vez de tener cada una su plazo.
///
/// # Errors
///
/// Los de `corte_de_poda` (no ocurre con la constante actual).
pub fn corte_de_inactividad(ahora: i64) -> Result<f64, ErrorAlmacen> {
    corte_de_poda(ahora, EDAD_MAXIMA_POR_DEFECTO * DIA_MS)
}

/// Sesiones de un cliente, con el reparto por superficie.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesgloseCliente {
    /// Identificador del cliente.
    pub client_id: String,
    /// Sesiones de ese cliente.
    pub sessions: i64,
    /// Sesiones sin superficie declarada: los clientes de superficie única (Claude Code, Cursor)
    /// no informan la columna. Se devuelven APARTE en vez de inventarles una, para que `sessions`
    /// siempre cuadre con la suma de las partes.
    pub undeclared: i64,
    /// Por sesiones descendente y, en empate, por nombre.
    pub surfaces: Vec<(String, i64)>,
}

impl DesgloseCliente {
    /// La forma JSON de Node.
    pub fn a_json(&self) -> Json {
        let superficies = self
            .surfaces
            .iter()
            .map(|(s, n)| {
                objeto([
                    ("surface", Json::Texto(s.clone())),
                    ("sessions", Json::Numero(*n as f64)),
                ])
            })
            .collect();
        let mut o = Objeto::new();
        o.insertar("client_id", Json::Texto(self.client_id.clone()));
        o.insertar("sessions", Json::Numero(self.sessions as f64));
        o.insertar("undeclared", Json::Numero(self.undeclared as f64));
        o.insertar("surfaces", Json::Lista(superficies));
        Json::Objeto(o)
    }
}

/// Desglose de sesiones POR CLIENTE y, dentro de cada uno, por SUPERFICIE (`cli`, `app`, `ide`),
/// para `stats` (`Sessions.breakdownByClient`). Vive aquí y no en `estadisticas` porque esta
/// tabla tiene su dueño (`estadisticas` lo es del corpus): mezclarlas rompería la frontera de
/// cada espacio acotado. Orden total y determinista (clientes por sesiones y luego por nombre).
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn desglose_por_cliente(l: &Lectura<'_>) -> Result<Vec<DesgloseCliente>, ErrorAlmacen> {
    let filas = l.conexion().preparar(DESGLOSE)?.filas(&[], |f| {
        Ok((
            f.texto(0)?.to_owned(),
            f.opcional(1, |f, i| f.texto(i).map(str::to_owned))?,
            f.entero(2)?,
        ))
    })?;
    // Un solo `SELECT` y el plegado aquí: agrupar dos veces en SQL costaría una consulta extra por
    // un agregado que cabe en decenas de filas.
    let mut clientes: Vec<DesgloseCliente> = Vec::new();
    for (cliente, superficie, n) in filas {
        let pos = match clientes.iter().position(|c| c.client_id == cliente) {
            Some(p) => p,
            None => {
                clientes.push(DesgloseCliente {
                    client_id: cliente,
                    sessions: 0,
                    undeclared: 0,
                    surfaces: Vec::new(),
                });
                clientes.len() - 1
            }
        };
        let c = &mut clientes[pos];
        c.sessions += n;
        // Una superficie en blanco no es una superficie real: como etiqueta saldría vacía.
        match superficie.filter(|s| !recortar_js(s).is_empty()) {
            Some(s) => c.surfaces.push((s, n)),
            None => c.undeclared += n,
        }
    }
    for c in &mut clientes {
        c.surfaces
            .sort_by(|a, b| b.1.cmp(&a.1).then_with(|| comparar_locale(&a.0, &b.0)));
    }
    clientes.sort_by(|a, b| {
        b.sessions
            .cmp(&a.sessions)
            .then_with(|| comparar_locale(&a.client_id, &b.client_id))
    });
    Ok(clientes)
}

/// Lo que devolvía `repairMislabeledClients`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InformeReparacion {
    /// Sesiones sintéticas fundidas en su hermana real.
    pub merged: u64,
    /// Sesiones a las que se corrigió la etiqueta de cliente.
    pub relabeled: u64,
    /// Sintéticas sin hermana que se DEJAN por haber Antigravity real ese día.
    pub ambiguous: u64,
    /// Resumen legible de lo hecho.
    pub detail: String,
}

impl InformeReparacion {
    /// La forma JSON de Node.
    pub fn a_json(&self) -> Json {
        objeto([
            ("merged", Json::Numero(self.merged as f64)),
            ("relabeled", Json::Numero(self.relabeled as f64)),
            ("ambiguous", Json::Numero(self.ambiguous as f64)),
            ("detail", Json::Texto(self.detail.clone())),
        ])
    }
}

/// Fusiona `origen` en `destino` y borra `origen`: turnos sumados, `last_seen_at` y
/// `last_eval_at` al máximo, y `model`, `provider` y `client_surface` solo si el destino los
/// tiene a NULL (un dato bueno jamás se pisa). Ninguna otra tabla referencia `sessions.id`, así
/// que el borrado no deja huérfanos.
fn fusionar(t: &Transaccion<'_>, origen: &Sesion, destino: &Sesion) -> Result<(), ErrorAlmacen> {
    let c = t.conexion();
    c.preparar(FUSIONAR)?.ejecutar(&[
        &NumeroJs::from(origen.turn_count),
        &NumeroJs::from(origen.last_seen_at),
        &origen.last_eval_at.map(NumeroJs::from),
        &origen.model,
        &origen.provider,
        &origen.client_surface,
        &NumeroJs::from(destino.id),
    ])?;
    c.preparar(BORRAR)?
        .ejecutar(&[&NumeroJs::from(origen.id)])?;
    Ok(())
}

/// REPARACIÓN idempotente de las sesiones que el demonio etiquetó mal antes de que el
/// `client_id` lo DECLARARA el adaptador del hook (`Sessions.repairMislabeledClients`, 4.15.0).
///
/// Causa raíz del destrozo: el demonio adivinaba el cliente por su propio entorno, así que los
/// runners de Claude Code servidos por IPC se registraban como `antigravity`. Como la clave es
/// `(client_id, ide_session_id)`, la MISMA ventana acababa en DOS filas, la real y una hermana
/// sintética nacida de un turno sin arranque, con los turnos repartidos entre ambas: la
/// telemetría mentía en las dos direcciones.
///
/// Una fila está mal etiquetada si cumple las tres condiciones a la vez: `client_id` es el valor
/// que el demonio ponía al adivinar, `boot_source = 'synthetic'` (nunca hubo arranque declarado) y
/// `client_surface IS NULL` (el adaptador REAL declara superficie siempre que el payload trae
/// rutas, así que su ausencia distingue las adivinadas de las legítimas: la guarda que hace el
/// paso seguro HACIA ADELANTE).
///
/// Con hermana (misma `ide_session_id`, otro cliente) se FUSIONA en ella y la sintética se borra.
/// Sin hermana se reetiqueta a `unknown` (con la clave recalculada) SOLO si ese día no hubo
/// ninguna sesión legítima de Antigravity; si la hubo, se deja, porque entonces la atribución es
/// dudosa y `unknown` sería otra mentira. Si la clave `unknown` ya existe, el `UPDATE` violaría
/// el `UNIQUE`: se fusiona en ella, que además es lo correcto.
///
/// Idempotente (las reetiquetadas dejan de ser candidatas y las fusionadas desaparecen: correrla
/// dos veces no suma turnos dos veces, requisito de `repair`, que el usuario lanza a ciegas) y
/// todo o nada (una reparación a medias dejaría turnos sumados sin borrar su origen). Con
/// `simulacro` solo diagnostica: no escribe ni borra nada.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura o la escritura en SQLite; la reparación es todo o nada.
pub fn reparar_clientes_mal_etiquetados(
    t: &mut Transaccion<'_>,
    simulacro: bool,
) -> Result<InformeReparacion, ErrorAlmacen> {
    let c = t.conexion();
    let candidatas = c
        .preparar(CANDIDATAS)?
        .filas(&[&ANTIGRAVITY], Sesion::de_fila)?;
    if candidatas.is_empty() {
        return Ok(InformeReparacion {
            merged: 0,
            relabeled: 0,
            ambiguous: 0,
            detail: "sesiones: nada mal etiquetado".to_owned(),
        });
    }
    let (mut fusionadas, mut reetiquetadas, mut ambiguas) = (0, 0, 0);
    for cand in &candidatas {
        let hermana = c.preparar(HERMANA)?.una(
            &[&cand.ide_session_id, &NumeroJs::from(cand.id), &ANTIGRAVITY],
            Sesion::de_fila,
        )?;
        if let Some(h) = hermana {
            if !simulacro {
                fusionar(t, cand, &h)?;
            }
            fusionadas += 1;
            continue;
        }
        let dia = dia_de(cand.created_at);
        let real = c
            .preparar(ANTIGRAVITY_REAL_EL_DIA)?
            .una(&[&ANTIGRAVITY, &dia], |f| f.entero(0))?;
        if real.is_some() {
            ambiguas += 1;
            continue;
        }
        // La clave DEPENDE del `client_id`, así que hay que recalcularla.
        let nueva = clave_de_sesion("unknown", &cand.ide_session_id);
        let ocupada = c.preparar(POR_CLAVE)?.una(&[&nueva], Sesion::de_fila)?;
        if let Some(o) = ocupada.filter(|o| o.id != cand.id) {
            if !simulacro {
                fusionar(t, cand, &o)?;
            }
            fusionadas += 1;
            continue;
        }
        if !simulacro {
            c.preparar(REETIQUETAR)?
                .ejecutar(&[&"unknown", &nueva, &NumeroJs::from(cand.id)])?;
        }
        reetiquetadas += 1;
    }
    let (verbo, verbo2) = if simulacro {
        ("se fusionarían", "se reetiquetarían a unknown")
    } else {
        ("fusionadas", "reetiquetadas a unknown")
    };
    let mut detalle = format!(
        "sesiones mal etiquetadas: {fusionadas} {verbo} en su hermana · {reetiquetadas} {verbo2}"
    );
    if ambiguas > 0 {
        detalle.push_str(&format!(
            " · {ambiguas} sin hermana con Antigravity real ese día (se dejan)"
        ));
    }
    Ok(InformeReparacion {
        merged: fusionadas,
        relabeled: reetiquetadas,
        ambiguous: ambiguas,
        detail: detalle,
    })
}
