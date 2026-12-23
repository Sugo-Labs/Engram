//! `engram preparar-vscode` (porte de `bin/setup-vscode.js`): registra el servidor MCP en el
//! `.vscode/settings.json` de la RAÍZ DE LA INSTALACIÓN (no de un workspace), bajo
//! `claude.mcp.servers.engram`.
//!
//! Dueños: la forma del servidor (`<raíz>/bin/engram[.exe] mcp`) es de
//! [`super::ordenes_propias::servidor_mcp`]; el JSON, de [`crate::json`]; la escritura atómica, de
//! [`crate::escritura_atomica`]; la raíz, de [`crate::rutas`]. Aquí solo se ordena la secuencia de
//! Node con sus textos.
//!
//! Divergencias con Node (D-252): un `settings.json` que no se puede interpretar (comentarios, comas
//! finales, truncado, raíz que no es un objeto, no UTF-8) NO se regenera desde `{}` (Node lo hacía
//! sin copia y perdía los ajustes del usuario): se sale con error y código 1 y el fichero queda
//! intacto, como en el instalador (D-62). Un fichero vacío o de solo espacios sí parte de `{}`
//! (nada que perder, con el mismo aviso que Node). La escritura es atómica.
//!
//! Divergencia con Node (D-717, M8-09, decisión de diseño): una entrada `engram` que no es de Engram
//! (ni forma 4.x `node …/src/server.js` ni 5.0 `…/bin/engram mcp`) NO se sobrescribe: se avisa y el
//! fichero queda intacto. La regla es de [`super::mcp::registrar_en_servidores`], la del `.mcp.json`.
//!
//! La desinstalación ([`planificar_retirada`], [`aplicar_retirada`]) quita esa entrada con la misma
//! regla que el `.mcp.json` ([`super::mcp`]). La instalación solo pone al día una entrada nuestra
//! que ya esté y lleve variables retiradas ([`planificar_limpieza`], [`aplicar_limpieza`]).
//!
//! Puerta pública: [`ejecutar`], [`ejecutar_proceso`], [`planificar_limpieza`],
//! [`aplicar_limpieza`], [`planificar_retirada`], [`aplicar_retirada`].

use super::accion::{Accion, Efecto, Tipo};
use super::consola::{Consola, Nivel};
use super::contexto::Contexto;
use super::entorno::Entorno;
use super::env_heredado::lleva_raiz;
use super::error::ErrorInstalador;
use super::estilo_ruta::unir;
use super::mcp::{aplicar_retirada_en, planificar_retirada_en, registrar_en_servidores, Registro};
use super::ordenes_propias::{reconocer_servidor_mcp, servidor_mcp, CLAVE_SERVIDOR_MCP};
use super::respaldo::{escribir_json_con_formato, examinar_json, Examen, Formato};
use crate::argumentos::Gramatica;
use crate::json::{Objeto, Valor};
use crate::rutas::Rutas;
use crate::tuberia::Plataforma;
use std::path::Path;

/// Clave del nombre anterior del producto: se retira si quedó de una configuración previa.
const CLAVE_ANTIGUA: &str = "miura-recall";
/// Clave de los servidores MCP en los ajustes de VS Code.
pub(super) const CLAVE_SERVIDORES: &str = "claude.mcp.servers";

const BANNER: &str = "
╔═══════════════════════════════════════════════════════════════╗
║  Setup MCP — SUGO Engram en VS Code + Claude Code          ║
╚═══════════════════════════════════════════════════════════════╝
";

/// Texto de «pasos siguientes»; `{RAIZ}` es la raíz de la instalación.
const PASOS: &str = "
╔═══════════════════════════════════════════════════════════════╗
║  PASOS SIGUIENTES                                            ║
╚═══════════════════════════════════════════════════════════════╝

1️⃣  REINICIA VS Code
    - Cierra completamente
    - Reabre la carpeta: {RAIZ}

2️⃣  VERIFICA la conexión
    En el chat de Claude Code, escribe:
    /recall query=\"test\"

    Debería devolver memorias de SUGO Engram

3️⃣  FUNCIONARÁ EN:
    ✅ VS Code vanilla + Claude Code extension
    ✅ VS Code + antigravity plugin

    (Mismo workspace, misma configuración)

4️⃣  ARRANCA el servidor (opcional, si necesitas debug)
    bin/engram mcp   (habla por entrada/salida estándar)

╔═══════════════════════════════════════════════════════════════╗
📁 Archivo creado: .vscode/settings.json
🔌 MCP: engram configurado
🎯 Listo para usar
╚═══════════════════════════════════════════════════════════════╝
";

/// Lee los ajustes existentes como objeto y el formato con que están escritos. `None`: no existe o
/// está vacío (se parte de `{}` y se avisa). La lectura (BOM, UTF-8 estricto, raíz
/// objeto) es de [`examinar_json`], dueño de esa tolerancia en el instalador.
fn leer_ajustes(
    consola: &mut Consola,
    ruta: &str,
) -> Result<Option<(Objeto, Formato)>, ErrorInstalador> {
    match examinar_json(ruta)? {
        Examen::Ausente => Ok(None),
        Examen::Vacio => {
            // Causa raíz (M8-16): Node decía «corrupto» ante un fichero solo vacío y alarmaba sin
            // motivo; no está corrupto (un JSON corrupto es error y no se toca).
            consola.linea("⚠️  settings.json vacío: se crea de nuevo.");
            Ok(None)
        }
        Examen::Objeto(o, formato) => {
            consola.linea("✅ Configuración existente cargada");
            Ok(Some((o, formato)))
        }
    }
}

/// Registra el servidor en los ajustes (idempotente) y retira la clave antigua.
///
/// La regla «¿es nuestra la entrada `engram`?» es de [`registrar_en_servidores`], la misma del
/// `.mcp.json` (M8-09, D-717). Causa raíz: Node y el porte inicial sobrescribían una entrada
/// `engram` ajena de los ajustes del usuario. Ahora una ajena queda intacta ([`Registro::Ajeno`]) y
/// las nuestras, en forma 4.x (`node …/src/server.js`) o 5.0, se actualizan: actualizar no deja a
/// nadie sin Engram en VS Code. Divergencia adoptada con Node por decisión de diseño (protege la
/// configuración del usuario); el diferencial `vscode-con-ajustes-ajenos` la tolera solo en ese
/// caso. El `env` sigue la regla de ese dueño: Node escribía `ENGRAM_ROOT`, que aquí se retira.
fn fijar_servidor(
    ajustes: &mut Objeto,
    entorno: &Entorno,
    ruta: &str,
) -> Result<Registro, ErrorInstalador> {
    let mut servidores = match ajustes.obtener(CLAVE_SERVIDORES) {
        Some(Valor::Objeto(o)) => o.clone(),
        None | Some(Valor::Nulo) => Objeto::new(),
        Some(_) => {
            return Err(ErrorInstalador::Estructura {
                ruta: ruta.to_string(),
                detalle: format!("«{CLAVE_SERVIDORES}» no es un objeto"),
            })
        }
    };
    let (command, args) = servidor_mcp(entorno.plataforma, &entorno.bin());
    let registro = registrar_en_servidores(&mut servidores, command, args);
    // Con una entrada ajena no se toca NADA (ni la clave antigua): el fichero es del usuario y el
    // llamante ni lo reescribe.
    if !matches!(registro, Registro::Ajeno(_)) {
        servidores.eliminar(CLAVE_ANTIGUA);
        ajustes.insertar(CLAVE_SERVIDORES, Valor::Objeto(servidores));
    }
    Ok(registro)
}

/// Aviso cuando la entrada `engram` de los ajustes no es de Engram: qué pasa y cómo resolverlo sin
/// que el instalador toque lo del usuario.
fn aviso_entrada_ajena(comando: &str) -> String {
    format!(
        "⚠️  En los ajustes de VS Code ya hay una entrada \"{CLAVE_SERVIDOR_MCP}\" que no es de SUGO Engram ({comando}): no se toca. Si quieres usar la de Engram, renombra o borra esa entrada y vuelve a ejecutar `engram preparar-vscode`."
    )
}

/// Ruta del `settings.json` de VS Code de la raíz de la instalación.
fn ruta_de_ajustes(entorno: &Entorno) -> String {
    ajustes_en(entorno.plataforma, &entorno.raiz)
}

/// Ruta del `settings.json` de VS Code de la carpeta `carpeta` (raíz de instalación o proyecto):
/// único dueño del nombre, también para quien busca el rastro de una instalación de Node.
pub(super) fn ajustes_en(plataforma: Plataforma, carpeta: &str) -> String {
    unir(plataforma, &[carpeta, ".vscode", "settings.json"])
}

/// Variable de VS Code que vale la carpeta del proyecto abierto.
const VARIABLE_CARPETA: &str = "${workspaceFolder}";

/// Resuelve `${workspaceFolder}` en un texto leído de los ajustes de VS Code de `carpeta`: DUEÑO
/// ÚNICO de la regla «en los ajustes de un proyecto, esa variable es la carpeta de ese proyecto».
/// Solo esa variable: es la que escribe la 4.x y la única que el inventario necesita entender.
///
/// Causa raíz: el repositorio de la 4.x trae seguido por git unos ajustes que arrancan su propio
/// servidor con `${workspaceFolder}/src/server.js`; sin traducirla, la raíz leída era el literal de
/// la variable, no coincidía con la 4.x trasladada y la propia carpeta de la 4.x salía como «otra
/// instalación» (aviso falso permanente para cualquiera que la clonara). Un separador final de
/// `carpeta` se recorta para no duplicarlo con el que ya lleva el texto tras la variable. No vale
/// para el `.mcp.json` (Claude Code no expande la variable) ni para los ajustes de usuario (no
/// tienen una carpeta única): quien llama solo la aplica a los de un proyecto.
pub(super) fn con_carpeta_de_trabajo(texto: &str, carpeta: &str) -> String {
    let limpia = carpeta.trim_end_matches(['/', '\\']);
    let carpeta = if limpia.is_empty() { carpeta } else { limpia };
    texto.replace(VARIABLE_CARPETA, carpeta)
}

/// ¿Lleva la entrada `engram` de estos ajustes variables que ya no se escriben, y es nuestra?
fn pide_limpieza(ajustes: &Objeto) -> bool {
    ajustes
        .obtener(CLAVE_SERVIDORES)
        .and_then(|s| s.campo(CLAVE_SERVIDOR_MCP))
        .filter(|e| reconocer_servidor_mcp(e).is_some())
        .and_then(|e| e.campo("env"))
        .and_then(Valor::como_objeto)
        .is_some_and(lleva_raiz)
}

/// Planifica, al instalar o actualizar, la puesta al día de nuestra entrada en los ajustes de VS
/// Code de la raíz. `None` si no hay nada que limpiar (también si el fichero no se puede leer: no
/// es nuestro y no se toca).
pub fn planificar_limpieza(entorno: &Entorno) -> Option<Accion> {
    let ruta = ruta_de_ajustes(entorno);
    match examinar_json(&ruta) {
        Ok(Examen::Objeto(ajustes, _)) if pide_limpieza(&ajustes) => Some(Accion {
            titulo: "Servidor MCP de VS Code (<raíz>/.vscode/settings.json)".to_string(),
            tipo: Tipo::Fusionar,
            descripcion: "quitar de la entrada «engram» la variable ENGRAM_ROOT, que no se usa (el resto del fichero se conserva)".to_string(),
            efecto: Efecto::LimpiarVscode { ruta: ruta.clone() },
            ruta,
        }),
        _ => None,
    }
}

/// Aplica [`planificar_limpieza`]. No escribe si ya no hay nada que limpiar.
///
/// # Errors
///
/// [`ErrorInstalador`] si falla la copia previa o la escritura, o si la sección de servidores no es
/// un objeto.
pub fn aplicar_limpieza(cx: &mut Contexto, ruta: &str) -> Result<(), ErrorInstalador> {
    let Ok(Examen::Objeto(mut ajustes, formato)) = examinar_json(ruta) else {
        return Ok(());
    };
    if !pide_limpieza(&ajustes) {
        return Ok(());
    }
    fijar_servidor(&mut ajustes, cx.entorno, ruta)?;
    escribir_json_con_formato(
        cx.entorno,
        ruta,
        &Valor::Objeto(ajustes),
        formato.para_instalar(),
    )?;
    cx.consola.log(
        Nivel::Info,
        &format!("Servidor MCP de {ruta} puesto al día (sin ENGRAM_ROOT)."),
    );
    Ok(())
}

/// Planifica la retirada de nuestro servidor de los ajustes de VS Code de la raíz (inverso de
/// [`ejecutar`]): solo la entrada de esta instalación; el resto de los ajustes no se toca.
pub fn planificar_retirada(entorno: &Entorno) -> Vec<Accion> {
    let ruta = ruta_de_ajustes(entorno);
    planificar_retirada_en(
        entorno,
        "Servidor MCP de VS Code (<raíz>/.vscode/settings.json)",
        &ruta,
        CLAVE_SERVIDORES,
        Efecto::RetirarVscode { ruta: ruta.clone() },
    )
}

/// Aplica la retirada de nuestro servidor de los ajustes de VS Code.
///
/// # Errors
///
/// [`ErrorInstalador`] si el fichero existe y no es UTF-8, no es JSON válido o su raíz no es un
/// objeto (no se escribe nada), o si falla la escritura.
pub fn aplicar_retirada(cx: &mut Contexto, ruta: &str) -> Result<(), ErrorInstalador> {
    aplicar_retirada_en(cx, ruta, CLAVE_SERVIDORES)
}

/// Ejecuta la orden sobre `entorno` (la raíz de la instalación es `entorno.raiz`).
///
/// # Errors
/// El fallo de lectura, de interpretación o de escritura de los ajustes; el fichero no se toca.
pub fn ejecutar(entorno: &Entorno, consola: &mut Consola) -> Result<(), ErrorInstalador> {
    consola.linea(BANNER);
    let dir = entorno.unir(&[&entorno.raiz, ".vscode"]);
    let ruta = ruta_de_ajustes(entorno);
    if !Path::new(&dir).exists() {
        std::fs::create_dir_all(&dir).map_err(|e| ErrorInstalador::io(&dir, e))?;
        consola.linea(&format!("✅ Creado directorio: {dir}"));
    }
    let previo = leer_ajustes(consola, &ruta)?;
    let formato = previo.as_ref().map_or(Formato::nuevo(), |(_, f)| *f);
    let mut ajustes = previo.map(|(o, _)| o).unwrap_or_default();
    if let Registro::Ajeno(comando) = fijar_servidor(&mut ajustes, entorno, &ruta)? {
        consola.linea(&aviso_entrada_ajena(&comando));
        return Ok(());
    }
    // Por la copia previa y el formato del fichero (BOM, finales de línea) del mecanismo de
    // respaldo: son los ajustes del usuario y reescribirlos en seco los dejaba sin red.
    let valor = Valor::Objeto(ajustes);
    escribir_json_con_formato(entorno, &ruta, &valor, formato.con_salto_final())?;
    consola.linea(&format!("✅ Configurado: {ruta}"));
    consola.linea(&PASOS.replace("{RAIZ}", &entorno.raiz));
    Ok(())
}

/// Declaración de la orden: de aquí salen la lectura de argumentos y la ayuda. Escribe en ajustes
/// del usuario, así que no admite nada más: antes `--help` o `--dry-run` configuraban igual.
pub static GRAMATICA: Gramatica = Gramatica::nueva(
    "preparar-vscode",
    "registra el servidor MCP en .vscode/settings.json de la instalación",
)
.con_detalle(
    "Registra el servidor MCP en <raíz>/.vscode/settings.json (con copia previa del fichero). No admite opciones.",
);

/// Punto de entrada del ejecutable: el entorno real y la salida estándar. Código de salida 0, 1
/// con `❌ Error: <causa>` por la salida de error, o 2 ante una opción desconocida (sin escribir).
pub fn ejecutar_proceso(args: &[String]) -> i32 {
    if let Err(codigo) = GRAMATICA.leer_en_proceso(args) {
        return codigo;
    }
    let entorno = Rutas::detectar().map_err(|e| e.to_string()).and_then(|r| {
        Entorno::del_proceso(
            r.raiz().to_string_lossy().into_owned(),
            super::version_claude::ejecutor_claude_real(),
        )
        .map_err(|e| e.to_string())
    });
    let resultado =
        entorno.and_then(|e| ejecutar(&e, &mut Consola::estandar()).map_err(|e| e.to_string()));
    match resultado {
        Ok(()) => 0,
        Err(m) => {
            eprintln!("❌ Error: {m}");
            1
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::argumentos::Lectura;
    use crate::instalador::entorno::Reloj;
    use crate::tuberia::Plataforma;
    use std::collections::HashMap;

    fn a(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn ayuda_y_opciones_desconocidas_no_configuran() {
        assert!(matches!(GRAMATICA.analizar(&a(&[])), Lectura::Leidos(_)));
        assert!(matches!(
            GRAMATICA.analizar(&a(&["--help"])),
            Lectura::Ayuda(_)
        ));
        assert!(matches!(
            GRAMATICA.analizar(&a(&["--dry-run", "-h"])),
            Lectura::Uso { .. }
        ));
        assert!(matches!(
            GRAMATICA.analizar(&a(&["--dry-run"])),
            Lectura::Uso { .. }
        ));
    }

    fn entorno_en(dir: &std::path::Path) -> Entorno {
        let d = dir.to_string_lossy().into_owned();
        Entorno {
            plataforma: Plataforma::actual(),
            home: d.clone(),
            cwd: d.clone(),
            cwd_origen: d.clone(),
            raiz: d,
            variables: HashMap::new(),
            reloj: Reloj::escalonado(1_700_000_000_000, 1000),
            ejecutor_claude: Box::new(|_| None),
            sonda_gpu: Box::new(Default::default),
            nombre_corto: Box::new(|_| None),
            editores: crate::instalador::extension_editor::MundoEditores::de_prueba(),
            path_usuario: crate::instalador::orden_en_path::MundoPath::de_prueba(),
            exe_actual: String::new(),
            version: "0.0.0".into(),
        }
    }

    #[test]
    fn reescribir_respalda_y_conserva_bom_y_finales_de_linea() {
        let dir = std::env::temp_dir().join(format!("engram-vscode-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".vscode")).unwrap();
        let ruta = dir.join(".vscode").join("settings.json");
        let previo = "\u{feff}{\r\n  \"editor.fontSize\": 14\r\n}\r\n";
        std::fs::write(&ruta, previo).unwrap();
        let entorno = entorno_en(&dir);
        let (mut consola, _) = Consola::en_memoria();
        ejecutar(&entorno, &mut consola).unwrap();
        let nuevo = std::fs::read_to_string(&ruta).unwrap();
        assert!(
            nuevo.starts_with('\u{feff}') && nuevo.contains("\r\n"),
            "{nuevo:?}"
        );
        assert!(nuevo.contains("editor.fontSize") && nuevo.contains("claude.mcp.servers"));
        let copias: Vec<_> = std::fs::read_dir(dir.join(".vscode"))
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains(".bak-"))
            .collect();
        assert_eq!(copias.len(), 1, "debe quedar una copia previa");
        assert_eq!(std::fs::read_to_string(copias[0].path()).unwrap(), previo);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Ejecuta `preparar-vscode` sobre unos ajustes previos y devuelve (ajustes finales, salida).
    fn preparar_con(previo: Option<&str>, etiqueta: &str) -> (String, String) {
        let dir =
            std::env::temp_dir().join(format!("engram-vscode-{etiqueta}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".vscode")).unwrap();
        let ruta = dir.join(".vscode").join("settings.json");
        if let Some(p) = previo {
            std::fs::write(&ruta, p).unwrap();
        }
        let (mut consola, memoria) = Consola::en_memoria();
        ejecutar(&entorno_en(&dir), &mut consola).unwrap();
        let final_ = std::fs::read_to_string(&ruta).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        (final_, memoria.texto())
    }

    #[test]
    fn entrada_ausente_se_escribe() {
        let (ajustes, _) = preparar_con(Some("{\"a\": 1}"), "ausente");
        assert!(
            ajustes.contains("\"engram\"") && ajustes.contains("\"mcp\""),
            "{ajustes}"
        );
        assert!(ajustes.contains("\"a\": 1"), "{ajustes}");
    }

    #[test]
    fn entrada_4x_de_node_se_reemplaza() {
        // Forma que escribía Engram 4.x: `node <raíz>/src/server.js`, con barras de Unix y de Windows.
        for servidor in [
            "/r/Engram/src/server.js",
            "C:\\\\r\\\\Engram\\\\src\\\\server.js",
        ] {
            let previo = format!(
                "{{\"claude.mcp.servers\":{{\"engram\":{{\"command\":\"node\",\"args\":[\"{servidor}\"],\"env\":{{\"ENGRAM_ROOT\":\"/r/Engram\"}}}}}}}}"
            );
            let (ajustes, salida) = preparar_con(Some(&previo), "4x");
            assert!(
                !ajustes.contains("server.js") && ajustes.contains("\"mcp\""),
                "{ajustes}"
            );
            assert!(!salida.contains("no se toca"), "{salida}");
        }
    }

    #[test]
    fn entrada_5_0_se_actualiza_a_esta_instalacion() {
        let previo = "{\"claude.mcp.servers\":{\"engram\":{\"command\":\"/otra/ruta/bin/engram\",\"args\":[\"mcp\"],\"env\":{\"ENGRAM_ROOT\":\"/otra/ruta\"}}}}";
        let (ajustes, salida) = preparar_con(Some(previo), "5x");
        assert!(!ajustes.contains("/otra/ruta"), "{ajustes}");
        assert!(!salida.contains("no se toca"), "{salida}");
    }

    #[test]
    fn instalar_limpia_la_raiz_de_nuestra_entrada_y_la_segunda_pasada_no_escribe() {
        let dir = std::env::temp_dir().join(format!("engram-vscode-limpia-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".vscode")).unwrap();
        let ruta = dir.join(".vscode").join("settings.json");
        let entorno = entorno_en(&dir);
        let previo = "{\"claude.mcp.servers\":{\"engram\":{\"command\":\"/o/bin/engram\",\"args\":[\"mcp\"],\"env\":{\"ENGRAM_ROOT\":\"/o\",\"A\":\"1\"}}}}";
        std::fs::write(&ruta, previo).unwrap();
        let accion = planificar_limpieza(&entorno).expect("hay que limpiar");
        assert!(matches!(accion.efecto, Efecto::LimpiarVscode { .. }));
        let (mut consola, _) = Consola::en_memoria();
        let mut cx = Contexto {
            entorno: &entorno,
            consola: &mut consola,
        };
        aplicar_limpieza(&mut cx, &accion.ruta).unwrap();
        let nuevo = std::fs::read_to_string(&ruta).unwrap();
        assert!(
            !nuevo.contains("ENGRAM_ROOT") && nuevo.contains("\"A\": \"1\""),
            "{nuevo}"
        );
        assert!(planificar_limpieza(&entorno).is_none());
        // Una entrada ajena con esa variable no es nuestra: no se planifica nada.
        std::fs::write(&ruta, previo.replace("/o/bin/engram", "otro")).unwrap();
        assert!(planificar_limpieza(&entorno).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn entrada_ajena_queda_intacta_y_avisa() {
        let previo = "{\"claude.mcp.servers\":{\"engram\":{\"command\":\"otro-programa\",\"args\":[\"--serve\"]},\"miura-recall\":{\"command\":\"x\"}}}";
        let (ajustes, salida) = preparar_con(Some(previo), "ajena");
        assert_eq!(ajustes, previo, "ni el contenido ni el formato se tocan");
        assert!(
            salida.contains("ya hay una entrada \"engram\" que no es de SUGO Engram (\"otro-programa\"): no se toca. Si quieres usar la de Engram, renombra o borra esa entrada"),
            "{salida}"
        );
    }
}
