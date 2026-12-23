#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Los pendientes de punta a punta: el ejecutable `engram hook …` como lo lanza cada cliente, la
//! tubería y el demonio como proceso, sobre una base en disco con pendientes ANTIGUOS (sin fila de
//! estado ni carpeta de origen). Es donde se cruzan los nombres de los campos que viajan entre el
//! proceso del hook y el demonio.
//!
//! La nota tras un commit necesita el modelo de verdad (`ENGRAM_PRUEBAS_GGUF`): sin él se omite solo
//! con la renuncia de siempre.

mod demonio_proceso;

use demonio_proceso::comun::cruda::{json, Cruda};
use demonio_proceso::comun::sin_modelos::omitir_si_falta;
use demonio_proceso::comun::{dir_temporal, raiz_repo};
use demonio_proceso::{entorno_aislado, orden, Proceso};
use engram_motor::almacen::pendientes::{insertar_pendiente, NuevaPendiente};
use engram_motor::almacen::{Almacen, Opciones};
use engram_motor::json::{escribir, Valor};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const MODELO: &str = "ENGRAM_PRUEBAS_GGUF";
const SESION: &str = "11111111-1111-4111-8111-111111111111";
const PIE: &str = "Arreglar el pie de página de la web en la vista móvil";
const CAJAS: &str = "Llamar al proveedor de las cajas de cartón";
const FOTO: &str = "Cambiar la foto de la portada";

struct Escena {
    p: Proceso,
    web: PathBuf,
    extra: Vec<(String, String)>,
    ids: Vec<i64>,
}

fn texto(t: &str) -> String {
    escribir(&Valor::Texto(t.into())).unwrap()
}

/// Lo que un hook le dice a Claude Code por su contexto o por su motivo de no cerrar.
fn dicho(salida: &str) -> String {
    if salida.trim().is_empty() {
        return String::new();
    }
    let v = json(salida);
    v.campo("reason")
        .or_else(|| {
            v.campo("hookSpecificOutput")
                .and_then(|h| h.campo("additionalContext"))
        })
        .and_then(Valor::como_texto)
        .unwrap_or_default()
        .to_string()
}

impl Escena {
    /// Un demonio cuya base ya tenía los `titulos` apuntados en el proyecto «web».
    fn montar(nombre: &str, titulos: &[&str], extra: &[(&str, &str)]) -> Escena {
        let dir = dir_temporal(nombre);
        let bd = dir.join("memorias.db");
        let web = dir.join("web");
        std::fs::create_dir_all(&web).unwrap();
        let mut ids = Vec::new();
        {
            let (mut a, _): (Almacen, _) = Almacen::abrir(Opciones::nuevas(&bd)).unwrap();
            for (i, titulo) in titulos.iter().enumerate() {
                let mut vector = vec![0.0_f32; 1024];
                vector[i] = 1.0;
                let n = NuevaPendiente {
                    trigger: titulo,
                    cue_kind: "event",
                    project_scope: Some("web"),
                    vector: &vector,
                    ..NuevaPendiente::default()
                };
                let hecho = a.escribir(|t| insertar_pendiente(t, &n)).unwrap();
                ids.push(hecho.id.valor());
            }
        }
        let hijo = orden(&dir, &bd, extra).spawn().unwrap();
        let mut p = Proceso::adoptar(Some(hijo), dir, bd);
        p.esperar_listo();
        Escena {
            p,
            web,
            extra: extra
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect(),
            ids,
        }
    }

    fn hook_con(&self, nombre: &str, entrada: &str, entorno: &[(&str, &str)]) -> String {
        let mut extra: Vec<(&str, &str)> = self
            .extra
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        extra.extend_from_slice(entorno);
        let mut hijo = Command::new(env!("CARGO_BIN_EXE_engram"))
            .args(["hook", nombre])
            .env_clear()
            .envs(entorno_aislado(&self.p.dir, &self.p.bd, &extra))
            .current_dir(raiz_repo())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        hijo.stdin
            .take()
            .unwrap()
            .write_all(entrada.as_bytes())
            .unwrap();
        let salida = hijo.wait_with_output().unwrap();
        assert_eq!(salida.status.code(), Some(0));
        String::from_utf8(salida.stdout).unwrap()
    }

    /// Un evento de Claude Code: sus campos comunes y `campos`.
    fn hook(&self, nombre: &str, campos: &str) -> String {
        self.hook_en(nombre, campos, "cli")
    }

    fn hook_en(&self, nombre: &str, campos: &str, superficie: &str) -> String {
        let entrada = format!(
            r#"{{"session_id":"{SESION}","cwd":{},{campos}}}"#,
            texto(&self.web.to_string_lossy())
        );
        self.hook_con(nombre, &entrada, &[("CLAUDE_CODE_ENTRYPOINT", superficie)])
    }

    fn mensaje(&self, prompt: &str) -> String {
        self.hook("user-prompt", &format!(r#""prompt":{}"#, texto(prompt)))
    }

    /// Acaba un turno en el que el asistente dijo `prosa` tras usar las `herramientas` (bloques JSON).
    fn acabar(&self, prosa: &str, herramientas: &[&str]) -> String {
        self.acabar_en("cli", prosa, herramientas)
    }

    fn acabar_en(&self, superficie: &str, prosa: &str, herramientas: &[&str]) -> String {
        let bloques: Vec<String> = herramientas
            .iter()
            .map(|h| (*h).to_string())
            .chain([format!(r#"{{"type":"text","text":{}}}"#, texto(prosa))])
            .collect();
        let transcript = self.p.dir.join("t.jsonl");
        let turno = format!(
            "{{\"type\":\"user\",\"timestamp\":\"2090-01-01T00:00:00.000Z\",\"message\":{{\"role\":\"user\",\"content\":\"hazlo\"}}}}\n{{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":[{}]}}}}\n",
            bloques.join(",")
        );
        // Se añade, como hace el cliente: la evaluación distingue los turnos por su número.
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&transcript)
            .and_then(|mut f| f.write_all(turno.as_bytes()))
            .unwrap();
        let ruta = texto(&transcript.to_string_lossy());
        dicho(&self.hook_en(
            "stop",
            &format!(r#""transcript_path":{ruta},"stop_hook_active":false"#),
            superficie,
        ))
    }

    fn pending(&self, c: &mut Cruda, args: &str) -> (String, bool) {
        self.herramienta(c, "pending", args)
    }

    fn herramienta(&self, c: &mut Cruda, nombre: &str, args: &str) -> (String, bool) {
        let r = c.llamar(
            1.0,
            "tool.call",
            json(&format!(
                r#"{{"name":"{nombre}","args":{args},"session_id":"S1","client_scope":"web","client_cwd":{}}}"#,
                texto(&self.web.to_string_lossy())
            )),
        );
        let r = r.campo("result").unwrap_or_else(|| panic!("{r:?}"));
        let dicho = r.campo("content").and_then(Valor::como_lista).unwrap()[0]
            .campo("text")
            .and_then(Valor::como_texto)
            .unwrap()
            .to_string();
        (dicho, r.campo("isError") == Some(&Valor::Booleano(true)))
    }
}

fn editar() -> &'static str {
    r#"{"type":"tool_use","id":"u1","name":"Edit","input":{"file_path":"a.css"}}"#
}

#[test]
fn del_primer_mensaje_al_cierre_por_los_hooks_de_claude_code() {
    // Sin el límite de frecuencia de la evaluación: aquí se mira qué lleva cada cierre.
    let sin_espera = [("ENGRAM_STOP_HOOK_INTERVAL_SECS", "0")];
    let e = Escena::montar("pend-ciclo", &[PIE, CAJAS, FOTO], &sin_espera);
    let (pie, cajas) = (e.ids[0], e.ids[1]);
    let arranque = e.hook("session-start", r#""source":"startup""#);
    assert!(
        !arranque.contains(PIE),
        "ya no van en el arranque: {arranque}"
    );

    // Una sesión lanzada por un programa no los dice ni gasta la vez.
    let campos = r#""prompt":"Revisa el catálogo de la web""#;
    let de_programa = e.hook_en("user-prompt", campos, "sdk-cli");
    assert!(!de_programa.contains('📋'), "{de_programa}");

    let primero = e.mensaje("hola");
    assert!(
        primero.contains("Pendientes de web (3 de 3)")
            && primero.contains(&format!("#{pie} · {PIE}"))
            && primero.contains(&format!("#{cajas} · {CAJAS}")),
        "{primero}"
    );
    assert!(!e.mensaje("mira el catálogo de la web").contains('📋'));

    // No los dice: se le piden una vez.
    let falta = e.acabar("Hola, ¿qué hacemos?", &[]);
    assert!(falta.starts_with("📋 Falta decirle"), "{falta}");
    assert!(!e.acabar("Hola otra vez.", &[]).contains('📋'));

    // Los nombra en un turno con trabajo: se le pregunta, solo por ese, y no a una sesión de programa.
    let listo = format!("He dejado listo el #{pie}.");
    assert_eq!(e.acabar_en("sdk-cli", &listo, &[editar()]), "");
    let pregunta = e.acabar(&listo, &[editar()]);
    assert!(
        pregunta.starts_with("📋 Puede que")
            && pregunta.contains(&format!("#{pie} · "))
            && !pregunta.contains(&format!("#{cajas} · ")),
        "{pregunta}"
    );
    // El mismo no se vuelve a preguntar: la evaluación de siempre, con la línea de paso.
    let recall =
        r#"{"type":"tool_use","id":"r1","name":"mcp__engram__recall","input":{"query":"x"}}"#;
    let evaluacion = e.acabar(&format!("Repasado el #{pie}."), &[recall, editar()]);
    assert!(!evaluacion.contains("Puede que lo hecho"), "{evaluacion}");
    assert!(
        evaluacion.contains("Si has cumplido algo de la lista de pendientes"),
        "{evaluacion}"
    );
    let sin_obra = e.acabar("Lo he consultado.", &[recall]);
    assert!(
        !sin_obra.is_empty() && !sin_obra.contains("lista de pendientes"),
        "{sin_obra}"
    );

    let mut c = e.p.sesion();
    let (t, error) = e.pending(&mut c, &format!(r#"{{"op":"done","id":{pie}}}"#));
    assert!(error && t.contains("falta `proof`"), "{t}");
    let hecho = format!(r#"{{"op":"done","id":{pie},"proof":"commit 1a2b3c4"}}"#);
    let (t, error) = e.pending(&mut c, &hecho);
    assert!(!error, "{t}");
    e.hook("session-start", r#""source":"clear""#);
    let tras = e.mensaje("hola");
    assert!(tras.contains("(2 de 2)") && !tras.contains(PIE), "{tras}");

    let manana = engram_motor::compat_js::ahora_ms() + 86_400_000;
    let posponer = format!(r#"{{"op":"snooze","id":{cajas},"until":{manana}}}"#);
    let (t, error) = e.pending(&mut c, &posponer);
    assert!(!error, "{t}");
    e.hook("session-start", r#""source":"clear""#);
    let tras = e.mensaje("hola");
    assert!(
        tras.contains(&format!("(1 de 2)\n#{} · {FOTO}", e.ids[2]))
            && tras.contains(&format!("#{cajas} · {CAJAS} · pospuesto")),
        "{tras}"
    );
}

/// Los agentes propios de VS Code mandan la carpeta: con ella salen los pendientes de su proyecto.
#[test]
fn los_agentes_de_vs_code_reciben_los_del_proyecto() {
    let e = Escena::montar("pend-vscode", &[PIE], &[]);
    let entrada = format!(
        r#"{{"hookEventName":"UserPromptSubmit","sessionId":"{SESION}","cwd":{},"prompt":"hola"}}"#,
        texto(&e.web.to_string_lossy())
    );
    let primero = dicho(&e.hook_con("vscode", &entrada, &[]));
    assert!(
        primero.contains(&format!(
            "Pendientes de web (1 de 1){}#{} · {PIE}",
            '\n', e.ids[0]
        )),
        "{primero}"
    );
}

/// Un traspaso de tamaño máximo no cabe en el arranque: se anuncia y llega entero con el mensaje.
#[test]
fn el_traspaso_que_no_cabe_en_el_arranque_llega_con_el_primer_mensaje() {
    let e = Escena::montar("pend-traspaso", &[PIE], &[]);
    let (resumen, detalle) = ("r".repeat(150), "d".repeat(1_500));
    let mut c = e.p.sesion();
    let set = format!(r#"{{"op":"set","resumen":"{resumen}","detalle":"{detalle}"}}"#);
    let (t, error) = e.herramienta(&mut c, "handoff", &set);
    assert!(!error, "{t}");

    let arranque = dicho(&e.hook("session-start", r#""source":"startup""#));
    assert!(
        arranque.contains(&format!(
            "🔄 Traspaso de la sesión anterior: «{resumen}» · entero con el próximo mensaje del usuario"
        )) && !arranque.contains(&detalle),
        "{arranque}"
    );
    assert!(arranque.encode_utf16().count() <= 9_800);

    let primero = e.mensaje("Vamos a mirar el catálogo de productos");
    let traspaso = primero.find(&detalle);
    assert!(
        traspaso.is_some() && traspaso < primero.find("Pendientes de web"),
        "{primero}"
    );
    assert!(primero.encode_utf16().count() <= 9_800);
    assert!(!e.mensaje("sigue con el catálogo").contains(&detalle));
}

/// Antigravity: el arranque no tiene tope, así que lo lleva entero en el mensaje que se queda en la
/// conversación y el bloque del turno no lo repite.
#[test]
fn antigravity_recibe_el_traspaso_entero_en_el_arranque_y_una_sola_vez() {
    let e = Escena::montar("pend-agy-traspaso", &[], &[]);
    let detalle = "d".repeat(1_500);
    let mut c = e.p.sesion();
    let set = format!(r#"{{"op":"set","resumen":"Migrar el espejo","detalle":"{detalle}"}}"#);
    let (t, error) = e.herramienta(&mut c, "handoff", &set);
    assert!(!error, "{t}");
    let entrada = format!(
        r#"{{"conversationId":"c-traspaso","workspacePaths":[{}],"lastUserInput":"Mira el catálogo de productos"}}"#,
        texto(&e.web.to_string_lossy())
    );
    let arranque = e.hook_con("antigravity-session", &entrada, &[]);
    assert!(
        arranque.contains("systemMessage") && arranque.matches(&detalle).count() == 1,
        "{arranque}"
    );
    for _ in 0..2 {
        let turno = e.hook_con("antigravity-pre", &entrada, &[]);
        assert!(
            turno.contains("ephemeralMessage") && !turno.contains(&detalle),
            "{turno}"
        );
    }
    // Sin `SessionStart` lo siembra el primer turno, en el mensaje que se queda.
    let otra = entrada.replace("c-traspaso", "c-sin-inicio");
    let pasos = json(&e.hook_con("antigravity-pre", &otra, &[]));
    let pasos = pasos
        .campo("injectSteps")
        .and_then(Valor::como_lista)
        .unwrap();
    let lo_lleva = |p: &Valor| escribir(p).unwrap().contains(&detalle);
    assert!(pasos[0].campo("systemMessage").is_some());
    assert_eq!(
        pasos.iter().map(lo_lleva).collect::<Vec<_>>(),
        [true, false]
    );
}

/// Antigravity: el primer mensaje llega por su gancho, y no a un subagente suyo.
#[test]
fn antigravity_los_dice_a_una_persona_y_no_a_un_subagente() {
    let e = Escena::montar("pend-agy", &[PIE], &[]);
    let invocar = |conversacion: &str, origen: &str| {
        let t = e.p.dir.join(format!("{conversacion}.jsonl"));
        let paso = format!(
            "{{\"step_index\":0,\"source\":\"{origen}\",\"type\":\"USER_INPUT\",\"content\":\"hola\"}}\n"
        );
        std::fs::write(&t, paso).unwrap();
        let entrada = format!(
            r#"{{"conversationId":"{conversacion}","invocationNum":0,"workspacePaths":[{}],"transcriptPath":{},"lastUserInput":"hola"}}"#,
            texto(&e.web.to_string_lossy()),
            texto(&t.to_string_lossy())
        );
        e.hook_con("antigravity-pre", &entrada, &[])
    };
    let peon = invocar("c-peon", "SYSTEM_SDK");
    assert!(!peon.contains(PIE), "{peon}");
    let persona = invocar("c-persona", "USER_EXPLICIT");
    let otra = invocar("c-persona", "USER_EXPLICIT");
    assert!(
        persona.contains(PIE) || otra.contains(PIE),
        "{persona}\n---\n{otra}"
    );
}

/// Los campos de un commit por Bash en Claude Code.
fn campos_de_commit(herramienta: &str, orden: &str, extra: &str) -> String {
    format!(
        r#""hook_event_name":"PostToolUse","tool_name":"{herramienta}","tool_input":{{"command":{}}},"tool_response":{{"stdout":"","stderr":"","interrupted":false}}{extra}"#,
        texto(orden)
    )
}

#[test]
fn la_nota_tras_un_commit_por_cada_cliente() {
    if omitir_si_falta("la_nota_tras_un_commit_por_cada_cliente", &[MODELO]) {
        return;
    }
    let modelo = std::env::var(MODELO).unwrap();
    let e = Escena::montar(
        "pend-commit",
        &[],
        &[("ENGRAM_QWEN_GGUF", &modelo), ("ENGRAM_WARMUP", "1")],
    );
    let mut c = e.p.sesion();
    for titulo in [PIE, CAJAS] {
        let alta = format!(
            r#"{{"op":"add","action":{},"project_scope":"web"}}"#,
            texto(titulo)
        );
        let (t, error) = e.pending(&mut c, &alta);
        assert!(!error, "{t}");
    }
    let mensaje = "Arregla el pie de página de la web en la vista móvil";
    let en_bash = format!("git add pie.css && git commit -m \"{mensaje}\"");
    let inicio = Instant::now();
    let nota = dicho(&e.hook("posttooluse", &campos_de_commit("Bash", &en_bash, "")));
    eprintln!("NOTA TRAS UN COMMIT ({:?}):\n{nota}", inicio.elapsed());
    assert!(nota.contains(PIE) && !nota.contains(CAJAS), "{nota}");
    // Enseguida no se repite, ni en el commit ni al acabar ese turno.
    let otra = e.hook("posttooluse", &campos_de_commit("Bash", &en_bash, ""));
    assert_eq!(dicho(&otra), "");

    let en_otra_sesion = |id: &str, campos: &str| {
        let entrada = format!(
            r#"{{"session_id":"{id}","cwd":{},{campos}}}"#,
            texto(&e.web.to_string_lossy())
        );
        dicho(&e.hook_con("posttooluse", &entrada, &[]))
    };
    let en_powershell = format!("git commit -m @'\n{mensaje}\n'@");
    let nota = en_otra_sesion("s-ps", &campos_de_commit("PowerShell", &en_powershell, ""));
    assert!(nota.contains(PIE), "{nota}");
    let de_peon = campos_de_commit("Bash", &en_bash, r#","agent_id":"a1""#);
    let nota = en_otra_sesion("s-peon", &de_peon);
    assert!(nota.contains("di en tu informe"), "{nota}");
    assert_eq!(
        en_otra_sesion("s-ls", &campos_de_commit("Bash", "git status", "")),
        ""
    );

    // Antigravity: la deja en su buzón y la recoge la invocación siguiente del mismo turno.
    let base = format!(
        r#""conversationId":"c1","workspacePaths":[{}]"#,
        texto(&e.web.to_string_lossy())
    );
    let herramienta = format!(
        r#"{{{base},"toolCall":{{"id":"t1","name":"run_command","args":{{"CommandLine":{}}}}}}}"#,
        texto(&en_powershell)
    );
    let salida = e.hook_con("antigravity-tool", &herramienta, &[]);
    assert_eq!(salida.trim(), "{}");
    let siguiente = e.hook_con(
        "antigravity-pre",
        &format!(r#"{{{base},"invocationNum":1}}"#),
        &[],
    );
    assert!(
        siguiente.contains("Acabas de guardar un commit") && siguiente.contains(PIE),
        "{siguiente}"
    );

    // Reabrir vuelve a embeber: también necesita el modelo.
    for op in [
        r#""op":"done","proof":"commit 1a2b3c4""#,
        r#""op":"reopen""#,
    ] {
        let (t, error) = e.pending(&mut c, &format!(r#"{{{op},"id":1}}"#));
        assert!(!error, "{t}");
    }
    let primero = e.mensaje("hola");
    assert!(primero.contains(&format!("#1 · {PIE}")), "{primero}");
}

/// Cada orden de consola lanza el hook: sin commit no puede costar más que arrancar el proceso.
#[test]
fn una_orden_que_no_es_un_commit_calla_y_apenas_cuesta() {
    let e = Escena::montar("pend-coste", &[PIE], &[]);
    let campos = campos_de_commit("Bash", "ls -la", "");
    let mut tiempos: Vec<Duration> = (0..50)
        .map(|_| {
            let inicio = Instant::now();
            assert_eq!(dicho(&e.hook("posttooluse", &campos)), "");
            inicio.elapsed()
        })
        .collect();
    tiempos.sort();
    eprintln!(
        "COSTE POR ORDEN DE CONSOLA: mediana {:?}, peor {:?}",
        tiempos[25], tiempos[49]
    );
    assert!(
        tiempos[25] < Duration::from_millis(1_000),
        "{:?}",
        tiempos[25]
    );
}
