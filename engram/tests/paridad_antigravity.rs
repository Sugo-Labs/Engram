#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! DIFERENCIAL de las cáscaras de Antigravity, de VS Code y del arranque de Claude Code: lo que dio
//! cada hook REAL de Node (`bin/hook-antigravity-*.js`, `bin/hook-vscode.js`,
//! `bin/hook-session-start.js`, en su modo directo) frente a la cáscara de Rust hablando con un
//! demonio de Rust REAL sobre su base, su `HOME` y su carpeta temporal propios (nada toca la
//! instalación ni la base del usuario).
//!
//! Se compara, paso a paso, la salida estándar (con lo variable por naturaleza normalizado) y el
//! código de salida, y al final del escenario las filas de `sessions` (solo columnas deterministas).
//!
//! Oráculo CONGELADO (D-369: en la 5.0 Node sale del repositorio): por escenario, la salida
//! normalizada y el código de cada paso de Node y su volcado de `sessions`, grabados en la última
//! pasada en vivo (2026-12-10, Node 24) en `engram/tests/datos/paridad_antigravity_node.json`; desde
//! entonces se mantiene a mano revisando el diff. Una excepción anotada en su `origen`: el paso 2 de
//! `vscode-turno` se fijó a `{}` (lo que dice D-185 y esta prueba ya exigía) porque Node imprimía
//! por stdout el indicador de progreso de `node-llama-cpp` según el estado de su instalación, que era
//! la causa de que esta prueba fuera intermitente.
//!
//! DIFERENCIA DELIBERADA CON NODE desde la 5.1.0 (fase 3 de las capas, spec apartado 7.5): los textos que mandan al modelo a `get_preferences` (punteros de arranque y de subagentes, preámbulo y cabecera del espejo, y el reflejo adn-021 del ADN) hablan ahora de capas y de `set_preference` con repaso; ya no nombran `delete_preference`. El oráculo se editó a propósito sustituyendo solo esos textos; regenerarlo desde Node perdería el cambio, así que NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE desde la 5.2.0 (reparto del bloque de arranque): entre los reflejos y el puntero hay UN solo separador (Node emitía dos) y un arranque `resume` no repite los reflejos, que la conversación reanudada ya lleva. El oráculo se editó a propósito en las salidas de `session-start` y `vscode` afectadas (el separador doble de cada arranque y los reflejos de los pasos `resume`); regenerarlo desde Node perdería el cambio, así que NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE desde la 5.2.0 (cierre de Antigravity): el `Stop` de este host no bloquea nunca y no pide continuar (Node devolvía `{"decision":"continue",...}` con el recordatorio de mantenimiento cuando creía que había materia). El oráculo se editó a propósito en el escenario `stop` (la salida del paso 2, que pasó de la decisión a `{}`); regenerarlo desde Node perdería el cambio, así que NO se regenera.
//!
//! Lo que diverge A PROPÓSITO está catalogado (D-184 en adelante) y se declara
//! aquí como divergencia esperada del escenario: la prueba falla si aparece una distinta o si una
//! catalogada desaparece (el catálogo no puede envejecer en silencio).
//!
//! Se SERIALIZA: cada escenario arranca su demonio.
//!
//! DIFERENCIA DELIBERADA CON NODE (genoma 1.29): el genoma suma el reflejo adn-039 y las referencias adn-024, adn-025, adn-026 y adn-040. El bloque de reflejos se editó a propósito en el oráculo; NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE (genoma 1.30): el genoma suma el reflejo adn-041 y adn-038 se acorta. El oráculo se editó a propósito en esos textos; NO se regenera.

mod demonio_proceso;

use demonio_proceso::comun::congelado;
use demonio_proceso::comun::serie;
use demonio_proceso::comun::{dir_temporal, raiz_repo, LimpiezaAlPasar};
use demonio_proceso::{entorno_aislado, Proceso};
use engram_motor::almacen::sqlite::{self, Conexion, ModoApertura, Sincronizacion};
use engram_motor::json::{escribir, Objeto, Valor};
use std::path::PathBuf;
use std::process::Command;

/// Oráculo congelado de los hooks de Node (`engram/tests/datos/`).
const ORACULO: &str = "paridad_antigravity_node.json";

/// Un paso del escenario: el hook, su entrada estándar y variables de entorno extra.
struct Paso {
    hook: &'static str,
    stdin: String,
    extra: Vec<(&'static str, String)>,
}

fn paso(hook: &'static str, stdin: &str) -> Paso {
    Paso {
        hook,
        stdin: stdin.to_string(),
        extra: Vec::new(),
    }
}

/// El lado de Rust: el demonio en marcha sobre su carpeta y su base, y un hogar propio.
struct Lado {
    dir: PathBuf,
    bd: PathBuf,
    _demonio: Proceso,
    /// Carpetas propias del lado (hogar del demonio y de los pasos): se borran al pasar y se
    /// conservan al fallar. Va la ÚLTIMA para soltarse después del demonio: en Windows un fichero
    /// abierto no se borra.
    _limpieza: Vec<LimpiezaAlPasar>,
}

impl Lado {
    fn nuevo(nombre: &str) -> Self {
        // `HOME`/`USERPROFILE` propios: la semilla del fichero de reglas se busca bajo el hogar y el
        // del usuario real podría traer una.
        let hogar = dir_temporal(&format!("{nombre}-hogar"));
        let h = hogar.to_string_lossy().into_owned();
        let p = Proceso::arrancar_con(nombre, &[("HOME", &h), ("USERPROFILE", &h)]);
        let mut lado = Self {
            dir: p.dir.clone(),
            bd: p.bd.clone(),
            _demonio: p,
            _limpieza: vec![LimpiezaAlPasar(hogar)],
        };
        // `hogar()` es una carpeta hermana de `dir` que los pasos crean por su cuenta (no la que se
        // pasa como `HOME` al demonio): también es del lado y hay que recogerla.
        lado._limpieza
            .push(LimpiezaAlPasar(PathBuf::from(lado.hogar())));
        lado
    }

    fn hogar(&self) -> String {
        self.dir
            .with_file_name(format!(
                "{}-hogar",
                self.dir.file_name().unwrap().to_string_lossy()
            ))
            .to_string_lossy()
            .into_owned()
    }

    /// Ejecuta un paso y devuelve (stdout, código).
    fn correr(&self, p: &Paso) -> (String, i32) {
        let tmp = self.dir.join("tmp");
        std::fs::create_dir_all(&tmp).unwrap();
        let hogar = self.hogar();
        std::fs::create_dir_all(&hogar).unwrap();
        let t = tmp.to_string_lossy().into_owned();
        let mut extra: Vec<(&str, String)> = vec![
            ("HOME", hogar.clone()),
            ("USERPROFILE", hogar),
            ("TEMP", t.clone()),
            ("TMP", t),
            ("ENGRAM_HOOK_LOG", "0".into()),
            // «Declina» el aviso de telemetría: su presencia depende del estado de cada máquina
            // (carpeta del buzón, fecha de la última pregunta) y no es parte del contrato del hook.
            ("ENGRAM_TELEMETRY_AUTOPUSH", "0".into()),
        ];
        extra.extend(p.extra.iter().map(|(k, v)| (*k, v.clone())));
        let extra_ref: Vec<(&str, &str)> = extra.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let mut orden = Command::new(env!("CARGO_BIN_EXE_engram"));
        orden
            .arg("hook")
            .arg(p.hook)
            .env_clear()
            .envs(entorno_aislado(&self.dir, &self.bd, &extra_ref))
            .current_dir(raiz_repo());
        let salida = demonio_proceso::comun::proceso::ejecutar_con_plazo(
            &mut orden,
            Some(p.stdin.as_bytes()),
            demonio_proceso::comun::proceso::PLAZO_ORDEN,
        );
        (
            String::from_utf8_lossy(&salida.stdout).into_owned(),
            salida.status.code().unwrap_or(-1),
        )
    }

    /// Filas de `sessions` (JSON de las columnas deterministas), en la forma en que las volcaba Node
    /// (`JSON.stringify` de las filas de `better-sqlite3`): los instantes (`*_at`) y los ids
    /// autoincrementales varían con el reloj de cada ejecución y no son parte del contrato.
    fn sesiones(&self) -> String {
        let c =
            Conexion::abrir(&self.bd, ModoApertura::SoloLectura, Sincronizacion::Normal).unwrap();
        let mut consulta = c
            .preparar(
                "SELECT client_id, ide_session_id, client_surface, model, state, boot_source, turn_count \
                 FROM sessions ORDER BY client_id, ide_session_id",
            )
            .unwrap();
        let filas = consulta
            .filas(&[], |f| {
                let mut o = Objeto::new();
                for i in 0..f.columnas() {
                    let valor = match f.valor(i)? {
                        sqlite::Valor::Nulo | sqlite::Valor::Bytes(_) => Valor::Nulo,
                        sqlite::Valor::Entero(n) => Valor::Numero(n as f64),
                        sqlite::Valor::Real(n) => Valor::Numero(n),
                        sqlite::Valor::Texto(t) => Valor::Texto(t),
                    };
                    o.insertar(f.nombre(i)?, valor);
                }
                Ok(Valor::Objeto(o))
            })
            .unwrap();
        escribir(&Valor::Lista(filas)).unwrap()
    }
}

/// Lo variable por naturaleza de una salida: instantes y fechas.
fn normalizar(texto: &str) -> String {
    // Fechas y horas ISO o con barras; se sustituyen byte a byte sin dependencias de terceros.
    let b: Vec<char> = texto.chars().collect();
    let mut fuera = String::new();
    let mut i = 0;
    while i < b.len() {
        let es_d = |j: usize| b.get(j).is_some_and(char::is_ascii_digit);
        if es_d(i) && es_d(i + 1) && es_d(i + 2) && es_d(i + 3) && b.get(i + 4) == Some(&'-') {
            // AAAA-MM-DD[...]
            let mut j = i + 4;
            while b
                .get(j)
                .is_some_and(|c| c.is_ascii_digit() || "-:.TZ ".contains(*c))
                && (b.get(j) != Some(&' ') || es_d(j + 1))
            {
                j += 1;
            }
            fuera.push_str("<FECHA>");
            i = j;
        } else if es_d(i) && es_d(i + 1) && b.get(i + 2) == Some(&':') && es_d(i + 3) && es_d(i + 4)
        {
            fuera.push_str("<HORA>");
            i += 5;
        } else {
            fuera.push(b[i]);
            i += 1;
        }
    }
    fuera
}

/// Entorno del primer punto en que `a` se aparta de `b` (las salidas de arranque miden miles de
/// caracteres y volcarlas enteras esconde la diferencia).
fn ventana(a: &str, b: &str) -> String {
    let al: Vec<char> = a.chars().collect();
    let bl: Vec<char> = b.chars().collect();
    let i = al.iter().zip(&bl).take_while(|(x, y)| x == y).count();
    let desde = i.saturating_sub(40);
    let hasta = (i + 120).min(al.len());
    format!(
        "(len {}, difiere en {i}) …{}…",
        al.len(),
        al[desde..hasta].iter().collect::<String>()
    )
}

/// Corre el escenario en Rust y devuelve sus diferencias con lo congelado de Node (vacío =
/// idénticos). Lo congelado guarda la salida de Node YA normalizada.
fn comparar(nombre: &str, pasos: &[Paso]) -> Vec<String> {
    let _g = serie();
    let node = congelado::escenario(ORACULO, nombre);
    let pasos_node = node.campo("pasos").and_then(Valor::como_lista).unwrap();
    assert_eq!(
        pasos_node.len(),
        pasos.len(),
        "«{nombre}»: los pasos no son los congelados"
    );
    let rust = Lado::nuevo(&format!("agy-r-{nombre}"));
    let mut diffs = Vec::new();
    for (i, (p, n)) in pasos.iter().zip(pasos_node).enumerate() {
        let nn = n.campo("stdout").and_then(Valor::como_texto).unwrap();
        let cn = n.campo("codigo").and_then(Valor::como_numero).unwrap() as i32;
        let (sr, cr) = rust.correr(p);
        let nr = normalizar(&sr);
        if nn != nr || cn != cr {
            diffs.push(format!(
                "paso {} ({}): salida/código\n  node [{cn}]: {}\n  rust [{cr}]: {}",
                i + 1,
                p.hook,
                ventana(nn, &nr),
                ventana(&nr, nn)
            ));
        }
    }
    let tn = node.campo("sesiones").and_then(Valor::como_texto).unwrap();
    let tr = rust.sesiones();
    if tn != tr {
        diffs.push(format!("sessions\n  node: {tn}\n  rust: {tr}"));
    }
    diffs
}

fn sin_diferencias(nombre: &str, pasos: &[Paso]) {
    let d = comparar(nombre, pasos);
    assert!(d.is_empty(), "«{nombre}»:\n{}", d.join("\n"));
}

#[test]
fn antigravity_session_siembra_una_vez_por_conversacion() {
    sin_diferencias(
        "session",
        &[
            paso(
                "antigravity-session",
                r#"{"conversationId":"c1","workspacePaths":["/proy/uno"],"modelName":"Gemini-Pro"}"#,
            ),
            paso("antigravity-session", r#"{"conversationId":"c1"}"#),
            paso("antigravity-session", "no es json"),
            paso("antigravity-session", ""),
        ],
    );
}

#[test]
fn antigravity_pre_siembra_resiembra_y_anota_el_modelo() {
    sin_diferencias(
        "pre",
        &[
            paso(
                "antigravity-pre",
                r#"{"conversationId":"c2","invocationNum":0,"initialNumSteps":8,"modelName":"Gemini-A","workspacePaths":["/proy/dos"]}"#,
            ),
            paso(
                "antigravity-pre",
                r#"{"conversationId":"c2","invocationNum":0,"initialNumSteps":9,"modelName":"Gemini-B"}"#,
            ),
            paso(
                "antigravity-pre",
                r#"{"conversationId":"c2","invocationNum":0,"initialNumSteps":3,"modelName":"Gemini-B"}"#,
            ),
            paso(
                "antigravity-pre",
                r#"{"conversationId":"c2","invocationNum":2}"#,
            ),
            paso("antigravity-pre", ""),
        ],
    );
}

#[test]
fn antigravity_stop_cierra_siempre_libre() {
    sin_diferencias(
        "stop",
        &[
            paso(
                "antigravity-stop",
                r#"{"conversationId":"c3","terminationReason":"max_invocations"}"#,
            ),
            // Razón normal sin sesión: Node pedía evaluar; Rust cierra libre.
            paso(
                "antigravity-stop",
                r#"{"conversationId":"c3","terminationReason":"EXECUTOR_TERMINATION_REASON_NO_TOOL_CALL"}"#,
            ),
            // Segunda vez seguida.
            paso(
                "antigravity-stop",
                r#"{"conversationId":"c3","terminationReason":"no_tool_call"}"#,
            ),
            // Sesión sembrada sin turnos.
            paso(
                "antigravity-session",
                r#"{"conversationId":"c4","modelName":"m"}"#,
            ),
            paso(
                "antigravity-stop",
                r#"{"conversationId":"c4","terminationReason":"no_tool_call"}"#,
            ),
            paso("antigravity-stop", ""),
        ],
    );
}

/// `session-start` de Claude Code: sin esta prueba su cáscara solo tenía el diferencial del evento
/// del demonio y pruebas unitarias; esta fija el contrato de la cáscara (`source` por defecto,
/// forma `hookSpecificOutput.additionalContext`, entradas vacías o ilegibles) contra el guion real,
/// que es lo que hay que demostrar antes de cablear `engram hook session-start` en el instalador.
#[test]
fn session_start_arranque_y_entradas_raras() {
    sin_diferencias(
        "sstart",
        &[
            paso(
                "session-start",
                r#"{"session_id":"s1","source":"startup","cwd":"/proy/uno"}"#,
            ),
            // Sin `source`: toma `startup`.
            paso("session-start", r#"{"session_id":"s2"}"#),
            paso("session-start", r#"{"session_id":"s2","source":"resume"}"#),
            paso("session-start", "no es json"),
            paso("session-start", ""),
        ],
    );
}

#[test]
fn vscode_arranque_y_eventos_ajenos() {
    sin_diferencias(
        "vscode",
        &[
            paso(
                "vscode",
                r#"{"hookEventName":"SessionStart","sessionId":"v1","source":"startup"}"#,
            ),
            paso(
                "vscode",
                r#"{"hookEventName":"SessionStart","sessionId":"v1","source":"resume"}"#,
            ),
            paso(
                "vscode",
                r#"{"hookEventName":"PreToolUse","sessionId":"v1"}"#,
            ),
            paso("vscode", "no es json"),
            paso("vscode", ""),
        ],
    );
}

/// D-185 y D-186 (divergencia por decisión): VS Code usa el evento `user-prompt` del demonio en vez
/// del `UserPromptSubmitHandler` heredado. Efecto observable en un turno largo SIN modelos de
/// embeddings (el banco no los tiene): Node no inyecta nada y no cuenta el turno; Rust inyecta el
/// bloque base del turno (reloj y recordatorio de recall) y registra el turno en la sesión. La
/// prueba fija las DOS diferencias exactas: si desaparece una (alguien porta el handler) o aparece
/// otra, falla y el catálogo de divergencias se revisa.
#[test]
fn vscode_turno_diverge_por_decision() {
    let d = comparar(
        "vscode-turno",
        &[
            paso(
                "vscode",
                r#"{"hookEventName":"SessionStart","sessionId":"v2","source":"startup"}"#,
            ),
            paso(
                "vscode",
                r#"{"hookEventName":"UserPromptSubmit","sessionId":"v2","prompt":"¿cómo se decidió la arquitectura del almacén?"}"#,
            ),
        ],
    );
    assert_eq!(d.len(), 2, "divergencias: {d:#?}");
    assert!(d[0].starts_with("paso 2 (vscode)"), "{}", d[0]);
    assert!(d[0].contains("node [0]: (len 2, "), "{}", d[0]);
    assert!(d[0].contains("UserPromptSubmit"), "{}", d[0]);
    assert!(d[1].starts_with("sessions"), "{}", d[1]);
    assert!(
        d[1].contains(r#""state":"booted","boot_source":"startup","turn_count":0"#)
            && d[1].contains(r#""state":"active","boot_source":"startup","turn_count":1"#),
        "{}",
        d[1]
    );
}
