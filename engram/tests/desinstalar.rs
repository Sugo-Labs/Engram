#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! `engram desinstalar` como PROCESO sobre el banco de juguete del instalador (`instalador::banco`):
//! `HOME`, workspace, temporal y raíz propios, entorno construido desde vacío, un `claude` de
//! mentira en el PATH y ninguna tubería ni entrada de arranque reales (toda prueba pasa
//! `--sin-arranque`: la parte del servicio del sistema se prueba con dobles en el propio motor).
//!
//! Criterio central: una máquina con ficheros del usuario que ya tenían contenido propio, tras
//! `instalar --apply` y `desinstalar --apply`, deja esos ficheros IGUALES byte a byte (salvo las
//! copias de respaldo) y los datos intactos. Además: la simulación no toca nada (hash del árbol),
//! la segunda pasada no encuentra nada, un JSON ilegible no se toca y no impide lo demás, solo se
//! quita lo de ESTA instalación, la carpeta del motor y `--borrar-datos`.

#[path = "../../motor/tests/comun/mod.rs"]
mod comun;
mod instalador;

use engram_motor::json::{escribir_sangrado, leer};
use instalador::banco::{Arbol, Banco, Hoja, Quien, Resultado, NOMBRES_SIMPLES};
use instalador::estado::{Estado, ExeBin};
use std::path::Path;

fn exe() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_engram"))
}

/// El JSON como lo deja el instalador (sangría de 2, salto final): los estados de partida están en
/// ese formato porque el instalador normaliza el JSON que reescribe, y la desinstalación solo puede
/// devolver el fichero a como estaba si estaba así.
fn canon(json: &str) -> String {
    format!("{}\n", escribir_sangrado(&leer(json).unwrap()).unwrap())
}

/// Lo del usuario: su directorio personal y su workspace, sin copias de respaldo.
fn del_usuario(a: &Arbol) -> Arbol {
    a.iter()
        .filter(|(k, _)| (k.starts_with("home/") || k.starts_with("ws/")) && !k.contains(".bak-"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// Dice qué ficheros del usuario difieren (vacío = iguales).
fn diferencias(antes: &Arbol, despues: &Arbol) -> Vec<String> {
    let mut v = Vec::new();
    for (k, a) in antes {
        match despues.get(k) {
            None => v.push(format!("falta {k}")),
            Some(d) if d != a => {
                v.push(format!("cambió {k}:\n--- antes\n{a:?}\n--- después\n{d:?}"))
            }
            Some(_) => {}
        }
    }
    for k in despues.keys().filter(|k| !antes.contains_key(*k)) {
        v.push(format!("sobra {k}"));
    }
    v
}

fn con_args(e: &Estado, args: &[&str]) -> Estado {
    e.clone().con_args(args)
}

fn salida(r: &Resultado) -> String {
    format!(
        "código {}\n--- stdout\n{}\n--- stderr\n{}",
        r.codigo, r.stdout, r.stderr
    )
}

/// Comprueba que NINGUNA ruta impresa en el plan cuelga de fuera del banco (el aislamiento: la
/// simulación no puede enseñar el directorio personal real de nadie).
fn comprobar_aislamiento(b: &Banco, r: &Resultado) {
    let rutas = b.afirmar_confinada(&r.stdout);
    assert!(rutas > 3, "la simulación no enseñó rutas:\n{}", salida(r));
}

/// Máquina de un usuario con contenido propio en todo lo que el instalador toca.
fn estado_completo() -> Estado {
    Estado::nuevo("completo")
        .con_args(&["--apply", "--agents-md"])
        .con_dir("home/.gemini")
        .con_texto(
            "home/.claude/settings.json",
            &canon(
                r#"{"model":"opus","env":{"FOO":"1"},
                "hooks":{
                  "Notification":[{"hooks":[{"type":"command","command":"node \"/opt/otra/bin/hook-otro.js\"","timeout":7}]}],
                  "Stop":[{"hooks":[{"type":"command","command":"node \"/mis-scripts/notify.js\"","timeout":7}]}],
                  "PreToolUse":[{"matcher":"Write|Edit","hooks":[{"type":"command","command":"/usr/local/bin/guardia","timeout":3}]}]},
                "permissions":{"allow":["Bash(ls)"],"deny":["Bash(rm)"]},
                "statusLine":{"type":"command","command":"node \"/mi/linea.js\""},
                "claveRara":{"x":[1,2,3]}}"#,
            ),
        )
        .con_texto("home/.claude/CLAUDE.md", "# Mis reglas\n\nSiempre en español.\n")
        .con_texto(
            "ws/.claude/settings.local.json",
            &canon(r#"{"permissions":{"allow":["Bash(git status)"]}}"#),
        )
        .con_texto("ws/AGENTS.md", "# Proyecto\n\nNormas del repositorio.\n")
        .con_texto(
            "ws/.mcp.json",
            &canon(r#"{"mcpServers":{"otro":{"command":"otro","args":["x"],"env":{"K":"v"}}}}"#),
        )
        .con_texto("home/.gemini/GEMINI.md", "Mis reglas para Gemini.\n")
        .con_texto(
            "home/.gemini/config/hooks.json",
            &canon(r#"{"otro-plugin":{"Stop":[{"type":"command","command":"otro-plugin stop","timeout":5}]}}"#),
        )
        .con_texto("ws/.claude/skills/uno/SKILL.md", "# uno\n")
        .con_texto("home/.claude/skills/mio/SKILL.md", "# mío\n")
}

/// El mismo usuario pero con los ficheros mínimos: nada de `hooks`, sin `CLAUDE.md` propio... Lo
/// que el instalador CREA debe desaparecer entero (ni un `{}` suelto).
fn estado_minimo() -> Estado {
    Estado::nuevo("minimo")
        .con_args(&["--apply"])
        .con_dir("home/.claude")
        .con_texto(
            "home/.claude/settings.json",
            &canon(r#"{"model":"sonnet"}"#),
        )
}

#[test]
fn ida_y_vuelta_deja_los_ficheros_del_usuario_iguales_byte_a_byte() {
    let b = Banco::solo_rust("des-ida-vuelta", &NOMBRES_SIMPLES, exe());
    for e in [estado_completo(), estado_minimo()] {
        b.preparar(&e);
        let inicial = b.arbol();
        let r = b.ejecutar(Quien::Rust, &e);
        assert_eq!(r.codigo, 0, "{}: {}", e.nombre, salida(&r));
        let instalado = b.arbol();
        assert!(
            !diferencias(&del_usuario(&inicial), &del_usuario(&instalado)).is_empty(),
            "{}: la instalación no cambió nada: la prueba no prueba",
            e.nombre
        );
        assert!(
            matches!(instalado.get("home/.claude/settings.json"), Some(Hoja::Texto(t)) if t.contains(" hook stop")),
            "{}: la instalación no cableó los hooks",
            e.nombre
        );

        // Simulación: enseña el plan, no escribe nada (el árbol entero queda idéntico).
        let sim = b.ejecutar(Quien::Desinstalar, &con_args(&e, &["--sin-arranque"]));
        assert_eq!(sim.codigo, 0, "{}: {}", e.nombre, salida(&sim));
        assert!(sim.stdout.contains("[simulación"), "{}", salida(&sim));
        assert!(sim.stdout.contains("--apply"), "{}", salida(&sim));
        assert_eq!(b.arbol(), instalado, "la simulación escribió algo");

        comprobar_aislamiento(&b, &sim);

        // Aplicar.
        let r = b.ejecutar(
            Quien::Desinstalar,
            &con_args(&e, &["--apply", "--sin-arranque"]),
        );
        assert_eq!(r.codigo, 0, "{}: {}", e.nombre, salida(&r));
        let dif = diferencias(&del_usuario(&inicial), &del_usuario(&b.arbol()));
        assert!(
            dif.is_empty(),
            "{}: {}\n{}",
            e.nombre,
            dif.join("\n"),
            salida(&r)
        );
        // El enlace de skills, si lo hubo, se fue y el skill real del usuario sigue ahí.
        // Solo el estado completo trae skills propios; el mínimo no tiene nada que comprobar aquí
        // (antes un `|| nombre == "minimo"` dejaba la mitad de las vueltas sin aserción).
        if e.nombre == "completo" {
            assert!(b.fisica("ws/.claude/skills/uno/SKILL.md").is_file());
            assert!(b.fisica("home/.claude/skills/mio/SKILL.md").is_file());
        }

        // Segunda pasada: no encuentra nada y sale con 0 diciéndolo.
        let antes = b.arbol();
        let r2 = b.ejecutar(
            Quien::Desinstalar,
            &con_args(&e, &["--apply", "--sin-arranque"]),
        );
        assert_eq!(r2.codigo, 0, "{}: {}", e.nombre, salida(&r2));
        assert!(r2.stdout.contains("No queda nada"), "{}", salida(&r2));
        assert_eq!(b.arbol(), antes, "la segunda pasada escribió algo");
    }
}

/// Una máquina con el ejecutable ya instalado y SIN pasar por el instalador: lo que se pone en
/// ella lo escribe el caso.
fn con_exe(nombre: &str, args: &[&str]) -> Estado {
    Estado::nuevo(nombre)
        .con_args(args)
        .con_exe_bin(ExeBin::Igual)
}

/// Un JSON de Claude Code con nuestros hooks y los de otros.
const AJUSTES_CON_NUESTROS: &str = r#"{
  "model": "opus",
  "hooks": {
    "Stop": [
      { "hooks": [ { "type": "command", "command": "node \"/mis-scripts/notify.js\"", "timeout": 7 } ] },
      { "hooks": [ { "type": "command", "command": "\"{EXE_J}\" hook stop", "timeout": 10 } ] },
      { "hooks": [ { "type": "command", "command": "\"/otra/instalacion/bin/engram\" hook stop", "timeout": 10 } ] }
    ],
    "SessionStart": [
      { "hooks": [ { "type": "command", "command": "\"{EXE_J}\" hook session-start", "timeout": 30 } ] }
    ]
  },
  "statusLine": { "type": "command", "command": "\"{EXE_J}\" statusline" },
  "claveRara": { "x": [1, 2, 3] }
}"#;

#[test]
fn solo_se_quita_lo_de_esta_instalacion_y_el_formato_del_fichero_se_conserva() {
    let b = Banco::solo_rust("des-formato", &NOMBRES_SIMPLES, exe());
    // El formato de un editor de Windows: marca de orden de bytes y CRLF.
    let con_formato = |json: &str| format!("\u{feff}{}", canon(json).replace('\n', "\r\n"));
    let e = con_exe("formato", &["--apply", "--sin-arranque"]).con_texto(
        "home/.claude/settings.json",
        &con_formato(AJUSTES_CON_NUESTROS),
    );
    b.preparar(&e);
    let r = b.ejecutar(Quien::Desinstalar, &e);
    assert_eq!(r.codigo, 0, "{}", salida(&r));
    // Con la marca y el CRLF de antes, sin nuestros hooks ni nuestra línea de estado; el hook de la
    // OTRA instalación, el de notify, las claves del usuario y su orden, intactos.
    let esperado = con_formato(
        r#"{
          "model": "opus",
          "hooks": { "Stop": [
            { "hooks": [ { "type": "command", "command": "node \"/mis-scripts/notify.js\"", "timeout": 7 } ] },
            { "hooks": [ { "type": "command", "command": "\"/otra/instalacion/bin/engram\" hook stop", "timeout": 10 } ] }
          ] },
          "claveRara": { "x": [1, 2, 3] }
        }"#,
    );
    assert_eq!(
        b.arbol().get("home/.claude/settings.json"),
        Some(&Hoja::Texto(esperado))
    );
    // Y la copia previa del fichero tal como estaba.
    let copia = std::fs::read_dir(b.fisica("home/.claude"))
        .unwrap()
        .flatten()
        .find(|f| {
            f.file_name()
                .to_string_lossy()
                .contains("settings.json.bak-")
        })
        .expect("falta la copia de respaldo");
    assert_eq!(
        std::fs::read_to_string(copia.path()).unwrap(),
        b.expandir(&con_formato(AJUSTES_CON_NUESTROS))
    );
}

#[test]
fn un_json_ilegible_no_se_toca_y_no_impide_lo_demas() {
    let b = Banco::solo_rust("des-ilegible", &NOMBRES_SIMPLES, exe());
    let roto = "// comentario: esto no es JSON\n{ \"hooks\": { \"Stop\": [ { \"hooks\": [ { \"type\": \"command\", \"command\": \"\\\"{EXE_J}\\\" hook stop\" } ] } ] } }\n";
    let bloque = "<!-- SUGO-ENGRAM:START -->\nx\n<!-- SUGO-ENGRAM:END -->\n";
    let e = con_exe("ilegible", &["--apply", "--sin-arranque"])
        .con_texto("home/.claude/settings.json", roto)
        .con_texto("ws/AGENTS.md", &format!("mi texto\n\n{bloque}"))
        .con_texto(
            "ws/.mcp.json",
            &canon(r#"{"mcpServers":{"otro":{"command":"otro"},"engram":{"command":"{EXE_J}","args":["mcp"],"env":{}}}}"#),
        );
    b.preparar(&e);
    let antes = b.arbol();
    let r = b.ejecutar(Quien::Desinstalar, &e);
    assert_eq!(r.codigo, 1, "{}", salida(&r));
    assert!(
        r.stdout.contains("no se puede leer (JSON ilegible"),
        "se avisa en el plan: {}",
        salida(&r)
    );
    assert!(r.stdout.contains("settings.json"), "{}", salida(&r));
    let despues = b.arbol();
    // El ilegible, intacto y sin copia; lo demás, hecho.
    assert_eq!(
        despues.get("home/.claude/settings.json"),
        antes.get("home/.claude/settings.json")
    );
    assert_eq!(
        despues.get("ws/AGENTS.md"),
        Some(&Hoja::Texto("mi texto\n".to_string()))
    );
    assert_eq!(
        despues.get("ws/.mcp.json"),
        Some(&Hoja::Texto(canon(
            r#"{"mcpServers":{"otro":{"command":"otro"}}}"#
        )))
    );
    assert!(!despues.keys().any(|k| k.contains("settings.json.bak-")));
}

#[test]
fn con_opcion_desconocida_o_ayuda_no_se_toca_nada() {
    let b = Banco::solo_rust("des-opciones", &NOMBRES_SIMPLES, exe());
    let e = con_exe("opciones", &["--apply"]).con_texto(
        "home/.claude/settings.json",
        &AJUSTES_CON_NUESTROS.replace('\n', "\r\n"),
    );
    b.preparar(&e);
    let antes = b.arbol();
    for (args, codigo) in [
        (vec!["--apply", "--sin-arranque", "--no-existe"], 2),
        (vec!["--apply", "--borra-datos"], 2),
        (vec!["--help", "--apply"], 0),
        (vec!["-h"], 0),
    ] {
        let r = b.ejecutar(Quien::Desinstalar, &con_args(&e, &args));
        assert_eq!(r.codigo, codigo, "{args:?}: {}", salida(&r));
        assert_eq!(b.arbol(), antes, "{args:?} tocó algo");
        if codigo == 0 {
            assert!(r.stdout.contains("engram desinstalar"), "{}", salida(&r));
        } else {
            assert!(r.stderr.contains("opción desconocida"), "{}", salida(&r));
        }
    }
}

/// `claude` de mentira que apunta cada orden que recibe en `claude.log` (junto al banco).
fn claude_que_apunta(b: &Banco) -> std::path::PathBuf {
    let shim = b.base.join("shim");
    let log = b.base.join("claude.log");
    let _ = std::fs::remove_file(&log);
    if cfg!(windows) {
        std::fs::write(
            shim.join("claude.cmd"),
            format!("@echo off\r\necho %* >> \"{}\"\r\n", log.display()),
        )
        .unwrap();
    } else {
        let p = shim.join("claude");
        std::fs::write(
            &p,
            format!("#!/bin/sh\necho \"$@\" >> '{}'\n", log.display()),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    log
}

#[test]
fn el_registro_de_usuario_se_retira_con_la_orden_oficial_y_nunca_editando_claude_json() {
    let b = Banco::solo_rust("des-claude-json", &NOMBRES_SIMPLES, exe());
    // Estado que dejaría `claude mcp add --scope user`: el programa y los argumentos de ESTA raíz.
    let propio = canon(
        r#"{"numStartups":7,"mcpServers":{"engram":{"type":"stdio","command":"{EXE_J}","args":["mcp"],"env":{}},"otro":{"command":"otro"}}}"#,
    );
    let e = con_exe("claude-json", &["--apply", "--sin-arranque"])
        .con_texto("home/.claude.json", &propio);
    b.preparar(&e);
    let log = claude_que_apunta(&b);
    let r = b.ejecutar(Quien::Desinstalar, &e);
    assert_eq!(r.codigo, 0, "{}", salida(&r));
    let llamadas = std::fs::read_to_string(&log).unwrap_or_default();
    assert!(
        llamadas.contains("mcp remove engram --scope user"),
        "se debía lanzar la orden oficial: {llamadas:?}\n{}",
        salida(&r)
    );
    assert_eq!(
        b.arbol().get("home/.claude.json"),
        Some(&Hoja::Texto(b.expandir(&propio))),
        "~/.claude.json es de Claude Code: no se edita a mano"
    );

    // Con el registro de OTRA instalación: no se toca, se enseña como «revisar a mano».
    let ajeno = canon(
        r#"{"mcpServers":{"engram":{"command":"/otra/instalacion/bin/engram","args":["mcp"]}}}"#,
    );
    let e2 = con_exe("claude-json-ajeno", &["--apply", "--sin-arranque"])
        .con_texto("home/.claude.json", &ajeno);
    b.preparar(&e2);
    let log = claude_que_apunta(&b);
    let r = b.ejecutar(Quien::Desinstalar, &e2);
    assert_eq!(r.codigo, 0, "{}", salida(&r));
    assert!(r.stdout.contains("REVISAR A MANO"), "{}", salida(&r));
    assert!(std::fs::read_to_string(&log).unwrap_or_default().is_empty());

    // Sin `claude` en el PATH no hay forma limpia: falla con la orden exacta para el usuario.
    b.preparar(&e);
    let r = b.ejecutar(Quien::Desinstalar, &e);
    assert_eq!(r.codigo, 1, "{}", salida(&r));
    assert!(
        r.stdout.contains("claude mcp remove engram --scope user"),
        "{}",
        salida(&r)
    );
}

/// Banco de una instalación sin repositorio: tras instalar se quita el `package.json` que el banco
/// copia (con él la raíz es un clon de desarrollo y no se borra nada), de modo que la raíz se
/// reconoce solo por su marcador, como una instalación real; y se le ponen datos de usuario.
fn banco_de_instalacion(nombre: &str, e: &Estado) -> Banco {
    let b = Banco::solo_rust(nombre, &NOMBRES_SIMPLES, exe());
    b.preparar(e);
    let r = b.ejecutar(Quien::Rust, e);
    assert_eq!(r.codigo, 0, "{}", salida(&r));
    std::fs::remove_file(b.raiz.join("package.json")).unwrap();
    let datos = b.raiz.join("data");
    std::fs::create_dir_all(datos.join("models")).unwrap();
    std::fs::write(datos.join("memories.db"), b"corpus del usuario").unwrap();
    std::fs::write(datos.join("hive-identity.json"), b"{\"id\":\"n1\"}").unwrap();
    std::fs::write(
        datos.join("models").join("Qwen3-Embedding-0.6B-Q8_0.gguf"),
        b"GGUF",
    )
    .unwrap();
    b
}

#[test]
fn la_carpeta_del_motor_se_borra_y_los_datos_y_el_env_se_quedan() {
    let e = estado_minimo();
    let b = banco_de_instalacion("des-motor", &e);
    let env = std::fs::read(b.raiz.join(".env")).unwrap();
    let datos = b.raiz.join("data");

    // La simulación enseña la carpeta del motor y no toca nada.
    let antes = comun::proceso::huella_arbol(&b.raiz);
    let sim = b.ejecutar(Quien::Desinstalar, &con_args(&e, &["--sin-arranque"]));
    assert_eq!(sim.codigo, 0, "{}", salida(&sim));
    assert!(sim.stdout.contains("Carpeta del motor"), "{}", salida(&sim));
    assert_eq!(
        comun::proceso::huella_arbol(&b.raiz),
        antes,
        "la simulación borró algo"
    );

    let r = b.ejecutar(
        Quien::Desinstalar,
        &con_args(&e, &["--apply", "--sin-arranque"]),
    );
    assert_eq!(r.codigo, 0, "{}", salida(&r));
    assert!(
        !b.raiz.join("recursos").exists(),
        "el genoma de serie se borra con el motor"
    );
    assert!(
        !datos.join("models").exists(),
        "los modelos se borran con el motor"
    );
    // Los datos y el `.env` del usuario, intactos, y el mensaje dice dónde están.
    assert_eq!(
        std::fs::read(datos.join("memories.db")).unwrap(),
        b"corpus del usuario"
    );
    assert_eq!(
        std::fs::read(datos.join("hive-identity.json")).unwrap(),
        b"{\"id\":\"n1\"}"
    );
    assert!(datos.join("engram-raiz.json").is_file());
    assert_eq!(std::fs::read(b.raiz.join(".env")).unwrap(), env);
    assert!(r.stdout.contains("CONSERVADO"), "{}", salida(&r));
    assert!(
        r.stdout.contains(&datos.to_string_lossy().to_string()),
        "{}",
        salida(&r)
    );
    // Un ejecutable en marcha no puede borrarse a sí mismo en Windows: ahí queda `bin/` y se dice;
    // en el resto de sistemas no queda nada.
    if cfg!(windows) {
        assert!(b.exe_instalado().exists());
        assert!(
            r.stdout.contains("Queda por borrar a mano"),
            "{}",
            salida(&r)
        );
    } else {
        assert!(!b.raiz.join("bin").exists(), "{}", salida(&r));
        assert!(
            !r.stdout.contains("Queda por borrar a mano"),
            "{}",
            salida(&r)
        );
    }
}

#[test]
fn borrar_datos_solo_con_la_opcion_expresa_y_solo_aplicando() {
    let e = estado_minimo();
    let b = banco_de_instalacion("des-borrar-datos", &e);
    let datos = b.raiz.join("data");

    // Sin --apply, ni con la opción se borra nada, pero el plan lo rotula bien visible.
    let antes = comun::proceso::huella_arbol(&b.raiz);
    let sim = b.ejecutar(
        Quien::Desinstalar,
        &con_args(&e, &["--borrar-datos", "--sin-arranque"]),
    );
    assert_eq!(sim.codigo, 0, "{}", salida(&sim));
    assert!(sim.stdout.contains("BORRAR LOS DATOS"), "{}", salida(&sim));
    assert!(sim.stdout.contains("SE BORRARÍAN"), "{}", salida(&sim));
    assert_eq!(
        comun::proceso::huella_arbol(&b.raiz),
        antes,
        "la simulación borró algo"
    );

    let r = b.ejecutar(
        Quien::Desinstalar,
        &con_args(
            &e,
            &[
                "--apply",
                "--borrar-datos",
                "--confirmo-borrar-datos",
                "--sin-arranque",
            ],
        ),
    );
    assert_eq!(r.codigo, 0, "{}", salida(&r));
    assert!(r.stdout.contains("SE BORRARÁN"), "{}", salida(&r));
    assert!(!datos.exists(), "los datos debían borrarse: {}", salida(&r));
    assert!(!b.raiz.join(".env").exists());
    assert!(!r.stdout.contains("CONSERVADO"), "{}", salida(&r));
}

#[test]
fn en_un_clon_de_desarrollo_no_se_borra_ni_el_motor_ni_los_datos() {
    let e = estado_minimo();
    let b = Banco::solo_rust("des-clon", &NOMBRES_SIMPLES, exe());
    b.preparar(&e);
    assert_eq!(b.ejecutar(Quien::Rust, &e).codigo, 0);
    std::fs::write(b.raiz.join("data").join("memories.db"), b"corpus").unwrap();
    let r = b.ejecutar(
        Quien::Desinstalar,
        &con_args(
            &e,
            &[
                "--apply",
                "--borrar-datos",
                "--confirmo-borrar-datos",
                "--sin-arranque",
            ],
        ),
    );
    assert_eq!(r.codigo, 0, "{}", salida(&r));
    assert!(
        r.stdout.contains("ignorada: es un clon de desarrollo"),
        "{}",
        salida(&r)
    );
    assert_eq!(
        std::fs::read(b.raiz.join("data").join("memories.db")).unwrap(),
        b"corpus"
    );
    assert!(b.raiz.join("bin").is_dir() && b.raiz.join(".env").is_file());
    assert!(b.raiz.join("recursos").is_dir(), "{}", salida(&r));
}

#[test]
fn un_espejo_de_otro_corpus_o_ajeno_no_se_borra_y_se_enseña() {
    let b = Banco::solo_rust("des-espejo", &NOMBRES_SIMPLES, exe());
    let cabecera = "<!-- Generado por SUGO Engram — NO editar a mano: se regenera al cambiar las\n     preferencias (set_preference / delete_preference) y se reconcilia en cada\n     arranque. Fuente de verdad: el corpus (memories type=preference).\n";
    for (nombre, texto) in [
        (
            "otro-corpus",
            format!("{cabecera}     Corpus: abc123 -->\n\nPreferencias\n"),
        ),
        (
            "sin-dueno",
            format!(
                "{} -->

Preferencias
",
                cabecera.trim_end()
            ),
        ),
        ("ajeno", "# Mis preferencias, escritas a mano\n".to_string()),
    ] {
        let e = con_exe(nombre, &["--apply", "--sin-arranque"])
            .con_texto("home/.claude/engram-preferences.md", &texto);
        b.preparar(&e);
        let r = b.ejecutar(Quien::Desinstalar, &e);
        assert_eq!(r.codigo, 0, "{nombre}: {}", salida(&r));
        assert!(
            r.stdout.contains("REVISAR A MANO"),
            "{nombre}: {}",
            salida(&r)
        );
        assert_eq!(
            b.arbol().get("home/.claude/engram-preferences.md"),
            Some(&Hoja::Texto(texto)),
            "{nombre}: el espejo que no es de esta instalación no se borra"
        );
    }
}

/// Causa raíz: una carpeta donde se instaló y que Claude Code no registró quedaba con su
/// `.mcp.json`, su `.claude/CLAUDE.md` y el bloque de su `AGENTS.md` si la desinstalación se
/// lanzaba desde otra carpeta. Con el registro propio de la instalación queda como estaba, byte a
/// byte, y el registro desaparece (los datos, no).
#[test]
fn una_carpeta_instalada_se_limpia_aunque_se_desinstale_desde_otra() {
    let b = Banco::solo_rust("des-otra-carpeta", &NOMBRES_SIMPLES, exe());
    let e = Estado::nuevo("otra-carpeta")
        .con_args(&["--apply", "--agents-md"])
        .con_dir("home/.claude")
        .con_dir("home/otra")
        .con_texto("ws/AGENTS.md", "# Proyecto\n\nNormas del repositorio.\n")
        .con_texto(
            "ws/.mcp.json",
            &canon(r#"{"mcpServers":{"otro":{"command":"otro","args":["x"]}}}"#),
        );
    b.preparar(&e);
    let inicial = b.arbol();
    let r = b.ejecutar(Quien::Rust, &e);
    assert_eq!(r.codigo, 0, "{}", salida(&r));
    assert!(
        matches!(b.arbol().get("ws/.claude/CLAUDE.md"), Some(Hoja::Texto(_))),
        "la instalación no escribió en el workspace: la prueba no prueba"
    );
    let registro = b.fisica("raiz/data/carpetas-cableadas.json");
    assert!(registro.is_file(), "la instalación no apuntó el workspace");

    // La orden se lanza desde OTRA carpeta: `ws` no es su carpeta de trabajo y Claude Code no la
    // conoce (el `claude` de mentira no registra proyectos).
    let desde_otra = con_args(&e, &["--apply", "--sin-arranque"]).con_cwd("home/otra");
    let r = b.ejecutar(Quien::Desinstalar, &desde_otra);
    assert_eq!(r.codigo, 0, "{}", salida(&r));
    let del_ws = |a: &Arbol| -> Arbol {
        del_usuario(a)
            .into_iter()
            .filter(|(k, _)| k.starts_with("ws/"))
            .collect()
    };
    let dif = diferencias(&del_ws(&inicial), &del_ws(&b.arbol()));
    assert!(dif.is_empty(), "{}\n{}", dif.join("\n"), salida(&r));
    assert!(!registro.exists(), "el registro debe borrarse al terminar");
    assert!(
        b.fisica("raiz/data").is_dir(),
        "los datos no se borran sin --borrar-datos"
    );
}

/// `--borrar-datos --apply` sin terminal (aquí la entrada es nula) y sin la bandera de confirmación
/// no hace NADA: ni borra datos ni descablea, sale con 2 y dice cuál es la bandera.
#[test]
fn borrar_datos_sin_terminal_y_sin_confirmacion_no_toca_nada() {
    let e = estado_minimo();
    let b = banco_de_instalacion("des-borrar-sin-confirmar", &e);
    let antes = b.arbol();
    let datos = b.raiz.join("data");
    let r = b.ejecutar(
        Quien::Desinstalar,
        &con_args(&e, &["--apply", "--borrar-datos", "--sin-arranque"]),
    );
    assert_eq!(r.codigo, 2, "{}", salida(&r));
    assert!(
        r.stdout.contains("--confirmo-borrar-datos")
            || r.stderr.contains("--confirmo-borrar-datos"),
        "{}",
        salida(&r)
    );
    assert!(datos.is_dir(), "{}", salida(&r));
    assert_eq!(b.arbol(), antes, "se tocó algo sin confirmación");
}
