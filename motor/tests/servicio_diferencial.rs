//! Prueba DIFERENCIAL del servicio de arranque contra Node (`src/daemon/servicio/` y `bin/service.js`).
//!
//! Tres comparaciones, todas SIN tocar el sistema (el oráculo `datos/servicio_oraculo.mjs` sustituía
//! en cada instancia de Node las puertas por las que toca el mundo, y Rust usa el doble de
//! `doble_servicio`):
//!
//! 1. ARTEFACTOS: para una matriz de raíces (con espacios, acentos, `ñ`, emojis y caracteres de XML),
//!    `HOME`, `XDG_CONFIG_HOME` y orden lanzada, lo que calcula Rust (ruta y contenido del VBS, valor
//!    y argumentos de `reg add`, unidad de systemd, plist) es IDÉNTICO byte a byte a lo de Node. Las
//!    dos formas de la orden (`node <raíz>/bin/engramd.js` y `<engram> demonio`) se comparan: la de
//!    Rust usa los parámetros `nodePath`/`daemonScript` de Node, que aceptan cualquier orden.
//! 2. SECUENCIAS: para cada sistema y orden, con y sin servicio registrado, con el demonio vivo o
//!    muerto y con fallos de cada programa del sistema, las llamadas que se le piden al mundo
//!    (programas con sus argumentos, ficheros escritos o borrados, consultas al demonio, en el mismo
//!    orden), lo que se imprime y el error coinciden. Los textos de Node que citan comandos de `npm`
//!    o la «tarea programada» se normalizan a su forma corregida.
//! 3. FORMATO y AYUDA: `formatearBytes`, `formatearUptime` y la ayuda y los errores de uso de la CLI.
//!
//! Oráculo CONGELADO: `tests/datos/servicio_diferencial_node.json`, grabado en Windows con
//! `congelar_llamadas.mjs` ejecutando `servicio_oraculo.mjs` sobre los casos de esta misma
//! prueba; la carpeta de los registros de las secuencias viaja como árbol y su ruta como `{{RAIZ}}`. No
//! lanza `node`; el JSON se mantiene como los vectores del instalador: se edita a propósito revisando
//! el diff.

// Solo Windows: el oráculo congelado lo grabó Node en Windows, y `src/daemon/servicio/` compone sus
// rutas con el `path` del sistema anfitrión (también las de Linux y macOS). Su oráculo de Linux y macOS
// no llegó a grabarse y no se puede sin Node: fuera de Windows la prueba no se compila; los
// artefactos de esas plataformas los fijan `servicio_secuencias` y las pruebas de `servicio::linux` y
// `servicio::macos`.
#![cfg(windows)]
#![expect(
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]
#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

mod comun;
mod doble_servicio;
/// Tabla única de textos que Rust dice distinto de Node (la misma que usan las pruebas del motor).
#[expect(
    dead_code,
    reason = "cada sitio que incluye la tabla usa solo una de sus dos funciones"
)]
#[path = "../src/herramientas/diferencial/textos.rs"]
mod textos;

use comun::congelado::{entrada_marcada, salida, Arg};
use comun::{dir_temporal, Limpieza};
use doble_servicio::{
    correr, definicion, orden_en_esta_maquina, Escenario, RespuestaPrograma, SistemaDoble,
};
use engram_motor::colores::Paleta;
use engram_motor::formato::formatear_bytes;
use engram_motor::json::{leer, objeto, Valor};
use engram_motor::servicio::informe::{estado_json, formatear_uptime};
use engram_motor::servicio::{
    consola, crear, linux, macos, windows, Ejecucion, OrdenLanzada, PlataformaServicio, Servicio,
};
use std::path::Path;

fn t(s: &str) -> Valor {
    Valor::Texto(s.to_string())
}

fn n(x: f64) -> Valor {
    Valor::Numero(x)
}

/// Oráculo congelado de esta prueba.
const ORACULO: &str = "servicio_diferencial_node.json";

/// Guion con que se grabó: carga `servicio_oraculo.mjs` del repositorio (primer argumento) sobre el
/// fichero de casos (segundo). El hueco que se abre en `argv` le deja los argumentos donde los lee el
/// oráculo, que se escribió para lanzarse como fichero y no con `-e`. Es parte de la CLAVE de lo
/// congelado: si cambia, hay que regrabar.
const GUION: &str = "process.argv.splice(1, 0, '');\n\
import(require('url').pathToFileURL(require('path').join(process.argv[2], 'motor', 'tests', 'datos', 'servicio_oraculo.mjs')).href);";

/// Lo que respondió Node a `casos` (un resultado por caso). `raiz` es la carpeta de ficheros que leen
/// los casos (viaja como árbol; sus rutas, como marca).
fn oraculo(casos: Vec<Valor>, raiz: Option<&Path>) -> Vec<Valor> {
    let entrada = entrada_marcada(&Valor::Lista(casos), raiz);
    let mut args = vec![Arg::Raiz, Arg::Fichero(&entrada)];
    if let Some(r) = raiz {
        args.push(Arg::Arbol(r));
    }
    leer(&salida(ORACULO, GUION, &args))
        .unwrap()
        .como_lista()
        .unwrap()
        .to_vec()
}

fn campo<'a>(v: &'a Valor, nombre: &str) -> &'a Valor {
    v.campo(nombre)
        .unwrap_or_else(|| panic!("falta `{nombre}` en {v:?}"))
}

fn texto<'a>(v: &'a Valor, nombre: &str) -> &'a str {
    campo(v, nombre).como_texto().unwrap()
}

const WIN: &str = "win32";
const LIN: &str = "linux";
const MAC: &str = "darwin";

fn plataforma(nombre: &str) -> PlataformaServicio {
    match nombre {
        WIN => PlataformaServicio::Windows,
        LIN => PlataformaServicio::Linux,
        _ => PlataformaServicio::Mac,
    }
}

/// Una combinación de entradas del servicio.
#[derive(Clone)]
struct Entrada {
    raiz: &'static str,
    home: &'static str,
    xdg: Option<&'static str>,
    /// `node` del PATH o el ejecutable de Rust, según `forma_rust`.
    programa: &'static str,
    forma_rust: bool,
    log: String,
}

impl Entrada {
    fn orden(&self) -> OrdenLanzada {
        if self.forma_rust {
            OrdenLanzada::demonio_de_rust(self.programa)
        } else {
            // La forma de Node no la genera el producto: se compone aquí para comparar
            // con el oráculo congelado, que la grabó con `nodePath` y `daemonScript`.
            OrdenLanzada::nueva(
                self.programa,
                vec![engram_motor::servicio::definicion::unir(
                    self.raiz,
                    &["bin", "engramd.js"],
                )],
            )
        }
    }

    fn definicion(&self) -> engram_motor::servicio::Definicion {
        // Como `entorno::construir`: un `XDG_CONFIG_HOME` vacío cuenta como ausente.
        definicion(
            self.raiz,
            self.home,
            self.xdg.filter(|x| !x.is_empty()),
            self.orden(),
            &self.log,
        )
    }

    /// La parte común del caso para el oráculo.
    fn a_json(&self, tipo: &str, plataforma: &str) -> Vec<(String, Valor)> {
        let mut c = vec![
            ("tipo".to_string(), t(tipo)),
            ("plataforma".to_string(), t(plataforma)),
            ("raiz".to_string(), t(self.raiz)),
            ("home".to_string(), t(self.home)),
            ("xdg".to_string(), self.xdg.map_or(Valor::Nulo, t)),
            ("node".to_string(), t(self.programa)),
            ("log".to_string(), t(&self.log)),
        ];
        if self.forma_rust {
            // `<engram> demonio`: el segundo elemento de la orden es el «script» de la forma de Node.
            c.push(("script".to_string(), t("demonio")));
        }
        c
    }
}

fn caso(campos: Vec<(String, Valor)>) -> Valor {
    Valor::Objeto(engram_motor::json::Objeto::desde_pares(campos))
}

const RAICES: [&str; 7] = [
    r"C:\Engram",
    r"C:\Program Files\SUGO Engram",
    r"C:\Usuarios\José Ñandú\Engram 5",
    r#"D:\Raíz & <Co> "x" 'y'"#,
    "/opt/engram",
    "/opt/mi engram/ñandú 😀",
    "/home/josé/engram & co",
];
const HOMES: [&str; 5] = [
    r"C:\Users\javi",
    "C:/Users/javi/",
    "/home/sugo",
    "/home/josé ñ/",
    "/Users/María Núñez",
];
const XDGS: [Option<&str>; 4] = [None, Some(""), Some("/xdg conf/ñ"), Some(r"C:\cfg dir")];
const PROGRAMAS: [(&str, bool); 4] = [
    (r"C:\Program Files\nodejs\node.exe", false),
    ("/home/x/.nvm/versions/node/v24.11.0/bin/node", false),
    (r"C:\Engram Raíz\bin\engram.exe", true),
    ("/opt/mi engram/bin/engram", true),
];

fn matriz() -> Vec<Entrada> {
    let mut v = Vec::new();
    for raiz in RAICES {
        for home in HOMES {
            for xdg in XDGS {
                for (programa, forma_rust) in PROGRAMAS {
                    v.push(Entrada {
                        raiz,
                        home,
                        xdg,
                        programa,
                        forma_rust,
                        log: String::new(),
                    });
                }
            }
        }
    }
    v
}

// ── 1. Artefactos ────────────────────────────────────────────────────────────────────────────────

/// Divergencia: en `ExecStart=` Rust escapa `\` y `"` dentro de cada palabra entre
/// comillas (Node las deja crudas y produce una unidad inválida con esas rutas). La tolerancia es
/// acotada: solo se reescribe la línea `ExecStart=` de Node, con el escapado calculado aquí de forma
/// independiente, y solo si alguna palabra lleva esos caracteres; el resto de la unidad se compara
/// byte a byte sin tocar.
fn unidad_de_node_con_escapado_de_rust(
    unidad_de_node: &str,
    def: &engram_motor::servicio::Definicion,
) -> String {
    if !def.orden.elementos().any(|e| e.contains(['\\', '"'])) {
        return unidad_de_node.to_string();
    }
    let palabras: Vec<String> = def
        .orden
        .elementos()
        .map(|e| format!("\"{}\"", e.replace('\\', "\\\\").replace('"', "\\\"")))
        .collect();
    let linea = format!("ExecStart={}", palabras.join(" "));
    unidad_de_node
        .split('\n')
        .map(|l| {
            if l.starts_with("ExecStart=") {
                linea.as_str()
            } else {
                l
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn los_artefactos_de_rust_son_identicos_byte_a_byte_a_los_de_node() {
    let entradas = matriz();
    let mut casos = Vec::new();
    for e in &entradas {
        for p in [WIN, LIN, MAC] {
            casos.push(caso(e.a_json("artefactos", p)));
        }
    }
    let resultados = oraculo(casos, None);
    assert_eq!(resultados.len(), entradas.len() * 3);
    let mut comparados = 0;
    for (i, e) in entradas.iter().enumerate() {
        let def = e.definicion();
        for (j, p) in [WIN, LIN, MAC].into_iter().enumerate() {
            let nodo = &resultados[i * 3 + j];
            let contexto = format!(
                "{p} raiz={} home={} xdg={:?} prog={}",
                e.raiz, e.home, e.xdg, e.programa
            );
            assert_eq!(
                texto(nodo, "log_servicio"),
                def.log_servicio(),
                "log del servicio ({contexto})"
            );
            let (ruta, contenido) = match p {
                WIN => {
                    let a = windows::artefactos(&def, "wscript.exe");
                    assert_eq!(
                        texto(nodo, "valor_run"),
                        a.valor_run,
                        "valor de Run ({contexto})"
                    );
                    let args: Vec<String> = campo(nodo, "args")
                        .como_lista()
                        .unwrap()
                        .iter()
                        .map(|a| a.como_texto().unwrap().to_string())
                        .collect();
                    assert_eq!(args, a.args_reg_add, "args de reg add ({contexto})");
                    (a.ruta_vbs, a.contenido_vbs)
                }
                LIN => {
                    let a = linux::artefactos(&def);
                    (a.ruta_unidad, a.contenido_unidad)
                }
                _ => {
                    let a = macos::artefactos(&def);
                    (a.ruta_plist, a.contenido_plist)
                }
            };
            assert_eq!(texto(nodo, "ruta"), ruta, "ruta ({contexto})");
            let de_node = textos::a_texto_de_rust(texto(nodo, "contenido"));
            let esperado = if p == LIN {
                unidad_de_node_con_escapado_de_rust(&de_node, &def)
            } else {
                de_node
            };
            assert_eq!(esperado, contenido, "contenido ({contexto})");
            comparados += 1;
        }
    }
    // 7 raíces x 5 home x 4 xdg x 4 órdenes x 3 sistemas.
    assert_eq!(comparados, 1680);
}

// ── 2. Secuencias ────────────────────────────────────────────────────────────────────────────────

/// Respuesta fijada de un programa: (prefijo de su línea, status (`None` = sin código), stdout,
/// stderr, no_encontrado).
type ProgramaFalso = (&'static str, Option<i32>, &'static str, &'static str, bool);

/// Un escenario del mundo, en las dos representaciones (la de Node y la del doble de Rust).
#[derive(Clone)]
struct Mundo {
    nombre: String,
    existe: bool,
    demonio: Option<&'static str>,
    apagado: bool,
    programas: Vec<ProgramaFalso>,
}

impl Mundo {
    fn a_json(&self) -> Valor {
        let programas = self
            .programas
            .iter()
            .map(|(prefijo, status, stdout, stderr, no_enc)| {
                objeto([
                    ("prefijo", t(prefijo)),
                    ("status", status.map_or(Valor::Nulo, |s| n(s as f64))),
                    ("stdout", t(stdout)),
                    ("stderr", t(stderr)),
                    ("noEncontrado", Valor::Booleano(*no_enc)),
                ])
            })
            .collect();
        objeto([
            ("existe", Valor::Booleano(self.existe)),
            (
                "demonio",
                self.demonio.map_or(Valor::Nulo, |d| leer(d).unwrap()),
            ),
            ("apagado", Valor::Booleano(self.apagado)),
            ("run", Valor::Lista(programas)),
        ])
    }

    fn escenario(&self, artefacto: String) -> Escenario {
        Escenario {
            artefacto: artefacto.into(),
            existe_artefacto: self.existe,
            contenidos: Vec::new(),
            programas: self
                .programas
                .iter()
                .map(
                    |(prefijo, status, stdout, stderr, no_enc)| RespuestaPrograma {
                        prefijo: prefijo.to_string(),
                        ejecucion: Ejecucion {
                            status: *status,
                            stdout: stdout.to_string(),
                            stderr: stderr.to_string(),
                            no_encontrado: *no_enc,
                        },
                    },
                )
                .collect(),
            demonio: self.demonio.map(|d| leer(d).unwrap()),
            apagado_ok: self.apagado,
            tras_borrar: None,
            // Node no espera ni anota sondeos: el resto del doble conserva su valor neutro para que
            // la secuencia comparada con el oráculo congelado no gane llamadas que él no tiene.
            ..Default::default()
        }
    }
}

const DEMONIOS: [Option<&str>; 4] = [
    None,
    Some(
        r#"{"version":"4.22.0","uptime_ms":3725000,"sessions":2,"pid":123,"embedder":{"loaded":true,"backend":"qwen-gguf"},"hive":{"enabled":true,"connected":true,"peer_id":"p-1","owner":"yo"},"http":{"enabled":true,"port":3001}}"#,
    ),
    Some(
        r#"{"uptime_ms":"x","pid":1.5,"embedder":{"loaded":false},"hive":{"enabled":true,"connected":false},"http":{"enabled":true}}"#,
    ),
    Some(r#"{}"#),
];

/// Fallos de programas del sistema por plataforma, además del caso sin fallos.
fn fallos(plataforma: &str) -> Vec<(&'static str, Vec<ProgramaFalso>)> {
    let mut v = vec![("sin fallos", vec![])];
    match plataforma {
        WIN => {
            v.push((
                "reg add falla",
                vec![("reg add", Some(1), "", " Acceso denegado \r\n", false)],
            ));
            v.push((
                "reg query falla",
                vec![("reg query", Some(1), "", "no se encontró", false)],
            ));
            v.push((
                "reg delete falla",
                vec![("reg delete", Some(1), "salida", "", false)],
            ));
            v.push((
                "wscript falla",
                vec![("wscript.exe", Some(2), "", "no pudo", false)],
            ));
            v.push((
                "taskkill falla",
                vec![("taskkill", Some(128), "", "no existe", false)],
            ));
            v.push((
                "reg ausente",
                vec![("reg", None, "", "spawn reg ENOENT", true)],
            ));
        }
        LIN => {
            v.push((
                "sin systemctl",
                vec![("systemctl", None, "", "spawn systemctl ENOENT", true)],
            ));
            v.push((
                "sin bus",
                vec![(
                    "systemctl --user --version",
                    Some(1),
                    "",
                    "Failed to connect to bus: No medium found",
                    false,
                )],
            ));
            v.push((
                "version falla sin ser el bus",
                vec![(
                    "systemctl --user --version",
                    Some(1),
                    "",
                    "otro error",
                    false,
                )],
            ));
            v.push((
                "daemon-reload falla",
                vec![(
                    "systemctl --user daemon-reload",
                    Some(1),
                    "",
                    "fallo reload",
                    false,
                )],
            ));
            v.push((
                "enable falla",
                vec![("systemctl --user enable", Some(1), "", "", false)],
            ));
            v.push((
                "start falla",
                vec![("systemctl --user start", Some(5), "fuera", "", false)],
            ));
            v.push((
                "stop falla",
                vec![("systemctl --user stop", Some(5), "", " no cargada ", false)],
            ));
            v.push((
                "disable falla",
                vec![("systemctl --user disable", Some(1), "", "no existe", false)],
            ));
            v.push((
                "is-enabled disabled",
                vec![(
                    "systemctl --user is-enabled",
                    Some(1),
                    "disabled\n",
                    "",
                    false,
                )],
            ));
            v.push((
                "is-enabled vacío",
                vec![("systemctl --user is-enabled", Some(1), "", "", false)],
            ));
            v.push((
                "is-enabled ok",
                vec![(
                    "systemctl --user is-enabled",
                    Some(0),
                    "enabled\n",
                    "",
                    false,
                )],
            ));
        }
        _ => {
            v.push((
                "bootstrap falla",
                vec![(
                    "launchctl bootstrap",
                    Some(5),
                    "",
                    "Bootstrap failed",
                    false,
                )],
            ));
            v.push((
                "bootstrap y load fallan",
                vec![
                    ("launchctl bootstrap", Some(5), "", " uno ", false),
                    ("launchctl load", Some(1), "", " dos ", false),
                ],
            ));
            v.push((
                "bootout falla",
                vec![("launchctl bootout", Some(3), "", "No such process", false)],
            ));
            v.push((
                "kickstart falla",
                vec![("launchctl kickstart", Some(113), "", " no existe ", false)],
            ));
            v.push((
                "bootstrap y kickstart fallan",
                vec![
                    (
                        "launchctl bootstrap",
                        Some(37),
                        "",
                        "already bootstrapped",
                        false,
                    ),
                    ("launchctl kickstart", Some(113), "", "x", false),
                ],
            ));
        }
    }
    v
}

fn mundos(plataforma: &str) -> Vec<Mundo> {
    let mut v = Vec::new();
    for (nombre, programas) in fallos(plataforma) {
        for existe in [false, true] {
            for demonio in DEMONIOS {
                for apagado in [false, true] {
                    v.push(Mundo {
                        nombre: format!(
                            "{nombre} / existe={existe} / demonio={} / apagado={apagado}",
                            demonio.map_or("muerto", |d| if d.len() > 100 {
                                "completo"
                            } else {
                                "mínimo"
                            })
                        ),
                        existe,
                        demonio,
                        apagado,
                        programas: programas.clone(),
                    });
                }
            }
        }
    }
    v
}

const ORDENES: [&str; 6] = ["install", "uninstall", "start", "stop", "restart", "status"];

/// Carpeta con un registro presente (con generación previa) y la ruta de uno ausente. Las rutas llevan
/// la carpeta en su forma natural y el resto con `/`: es la forma en que Node las recibió al grabar
/// (ver `entrada_marcada`), y Rust tiene que ver la misma ruta que Node para escribir lo mismo.
fn registros() -> (Limpieza, String, String) {
    let d = dir_temporal("servicio-registros");
    std::fs::write(
        d.join("presente.log"),
        "2026-11-29T10:00:00.000Z uno\r\n2026-11-29T10:00:01.000Z [engramd] listo\r\n\r\n",
    )
    .unwrap();
    std::fs::write(d.join("presente.log.1"), "viejo").unwrap();
    let base = d.to_string_lossy().into_owned();
    (
        Limpieza(d),
        format!("{base}/presente.log"),
        format!("{base}/ausente.log"),
    )
}

#[test]
fn las_secuencias_de_cada_orden_coinciden_con_las_de_node() {
    let (dir, presente, ausente) = registros();
    let entradas = [
        Entrada {
            raiz: r"C:\Program Files\SUGO Engram",
            home: r"C:\Users\javi",
            xdg: None,
            programa: r"C:\Program Files\nodejs\node.exe",
            forma_rust: false,
            log: presente.clone(),
        },
        Entrada {
            raiz: "/opt/mi engram/ñandú",
            home: "/home/josé ñ/",
            xdg: Some("/xdg conf/ñ"),
            programa: "/opt/mi engram/ñandú/bin/engram",
            forma_rust: true,
            log: ausente.clone(),
        },
    ];

    // Todos los casos en UNA ejecución de Node, con el mismo orden en el que se comparan.
    let mut casos = Vec::new();
    let mut indice: Vec<(Entrada, &str, &str, Mundo)> = Vec::new();
    for e in &entradas {
        for p in [WIN, LIN, MAC] {
            for m in mundos(p) {
                for o in ORDENES {
                    let mut c = e.a_json("secuencia", p);
                    c.push(("orden".to_string(), t(o)));
                    c.push(("escenario".to_string(), m.a_json()));
                    casos.push(caso(c));
                    indice.push((e.clone(), p, o, m.clone()));
                }
            }
        }
    }
    let resultados = oraculo(casos, Some(&dir.0));
    assert_eq!(resultados.len(), indice.len());

    for (nodo, (e, p, o, m)) in resultados.iter().zip(indice.iter()) {
        let contexto = format!("{p} {o} [{}] forma_rust={}", m.nombre, e.forma_rust);
        let def = e.definicion();
        let servicio: Box<dyn Servicio> = crear(plataforma(p), def.clone()).unwrap();
        let artefacto = match plataforma(p) {
            PlataformaServicio::Windows => windows::artefactos(&def, "wscript.exe").ruta_vbs,
            PlataformaServicio::Linux => linux::artefactos(&def).ruta_unidad,
            PlataformaServicio::Mac => macos::artefactos(&def).ruta_plist,
        };
        let doble = SistemaDoble::nuevo(m.escenario(artefacto.clone()));
        let (salida, error) = correr(servicio.as_ref(), o, &doble);

        // Divergencia: si `reg` no llega a ejecutarse (escenario «reg ausente»), Node lo leía
        // como «sin entrada» y Rust dice que no pudo comprobarlo. Con `status` cambia la frase; con
        // `uninstall` Rust, además, NO borra nada (no sabe de quién es la entrada) y falla en lugar
        // de anunciar «eliminada». Con `reg` respondiendo, «sin entrada» es verdad y no diverge.
        let reg_ausente = *p == WIN && m.nombre.starts_with("reg ausente");
        let desinstala_sin_leer = reg_ausente && *o == "uninstall";

        // Las llamadas al mundo, en orden y con sus argumentos.
        let esperado: Vec<Vec<String>> = campo(nodo, "anotaciones")
            .como_lista()
            .unwrap()
            .iter()
            .map(|a| {
                a.como_lista()
                    .unwrap()
                    .iter()
                    .map(|x| textos::a_texto_de_rust(x.como_texto().unwrap()))
                    .collect::<Vec<String>>()
            })
            .map(|mut llamada| {
                // Divergencia: la unidad escrita en Linux lleva el escapado de `ExecStart=`.
                if *p == LIN && llamada.len() == 3 && llamada[0] == "escribir" {
                    llamada[2] = unidad_de_node_con_escapado_de_rust(&llamada[2], &def);
                }
                // Divergencia: Node terminaba el demonio con `taskkill /pid <pid> /f`; Rust
                // pide al dueño único de los procesos que lo termine (y confirme su muerte).
                if let [orden, programa, opcion, pid, forzar] = llamada.as_slice() {
                    if orden == "ejecutar"
                        && programa == "taskkill"
                        && opcion == "/pid"
                        && forzar == "/f"
                    {
                        return vec!["terminar_proceso".to_string(), pid.clone()];
                    }
                }
                llamada
            })
            // Divergencia de `reg` ausente (ver arriba): sin poder leer el registro, Rust
            // no borra el lanzador.
            .filter(|l| !(desinstala_sin_leer && l.first().map(String::as_str) == Some("borrar")))
            .collect();
        // Divergencia: tras un `reg delete` con éxito Rust RELEE el valor y solo entonces
        // borra el lanzador (Node daba por bueno el código de salida): una llamada más al sistema.
        let mut esperado = esperado;
        let baja = esperado.iter().position(|l| {
            l.get(1).map(String::as_str) == Some("reg")
                && l.get(2).map(String::as_str) == Some("delete")
        });
        if let (true, Some(i), false) = (*p == WIN, baja, m.nombre.starts_with("reg delete falla"))
        {
            esperado.insert(
                i + 1,
                vec![
                    "ejecutar".to_string(),
                    "reg".to_string(),
                    "query".to_string(),
                    windows::CLAVE_RUN.to_string(),
                    "/v".to_string(),
                    windows::NOMBRE_VALOR.to_string(),
                ],
            );
        }
        assert_eq!(
            doble.anotaciones(),
            esperado,
            "llamadas al sistema ({contexto})"
        );

        // Lo que imprime y el error.
        // La frase de Node, tal cual y escapada para JSON (`status --json` la lleva en `detail`).
        let sin_entrada = format!(
            "sin entrada «{}» en HKCU\\…\\Run (instálala: engram servicio install)",
            windows::NOMBRE_VALOR
        );
        let no_se_pudo = "no se pudo consultar el registro de Windows (spawn reg ENOENT)";
        let d742 = |t: String| -> String {
            if !reg_ausente {
                return t;
            }
            t.replace(&sin_entrada, no_se_pudo)
                .replace(&sin_entrada.replace("\\", "\\\\"), no_se_pudo)
        };
        // Divergencia: las órdenes que se piden teclear salen como se teclean en este equipo
        // (ruta completa sin `engram` en el PATH). `en_json` escapa la ruta para `status --json`.
        let dictadas = |t: String, en_json: bool| -> String {
            ["servicio start", "servicio install"]
                .iter()
                .fold(t, |t, resto| {
                    let orden = orden_en_esta_maquina(e.raiz, resto);
                    let orden = if en_json {
                        orden.replace('\\', "\\\\").replace('"', "\\\"")
                    } else {
                        orden
                    };
                    t.replace(&format!("engram {resto}"), &orden)
                })
        };
        let mut salida_node = dictadas(d742(textos::a_texto_de_rust(texto(nodo, "salida"))), false);
        let mut error_node = campo(nodo, "error")
            .como_texto()
            .map(textos::a_texto_de_rust);
        if desinstala_sin_leer {
            // Se quita de la salida de Node el «eliminada» que Rust ya no anuncia y se espera el error.
            salida_node = salida_node
                .lines()
                .filter(|l| !l.contains("eliminada (registro + lanzador)"))
                .map(|l| format!("{l}\n"))
                .collect();
            error_node = Some(format!(
                "No se pudo leer el registro de Windows (spawn reg ENOENT): no se ha tocado la entrada de arranque. Compruébala a mano: {}, valor «{}».",
                windows::CLAVE_RUN,
                windows::NOMBRE_VALOR
            ));
        }
        assert_eq!(salida, salida_node, "salida ({contexto})");
        assert_eq!(error, error_node, "error ({contexto})");

        // `status --json`: la misma línea (el resto de órdenes no tienen JSON).
        if *o == "status" {
            let doble2 = SistemaDoble::nuevo(m.escenario(artefacto));
            let json = estado_json(&servicio.estado(&doble2)).unwrap();
            assert_eq!(
                json,
                dictadas(d742(textos::a_texto_de_rust(texto(nodo, "json"))), true),
                "status --json ({contexto})"
            );
        }
    }
}

// ── 3. Formato y ayuda ───────────────────────────────────────────────────────────────────────────

#[test]
fn formatear_bytes_y_uptime_coinciden_con_node() {
    let bytes = [
        0.0,
        1.0,
        812.0,
        999.0,
        1000.0,
        1049.0,
        1050.0,
        1234.0,
        17_400.0,
        17_450.0,
        999_949.0,
        999_950.0,
        999_999.0,
        1_000_000.0,
        5_000_000.0,
        12_345_678.0,
        999_999_999.0,
        1e9,
        1.5e12,
        1e15,
        7e18,
        -1.0,
    ];
    let uptimes: Vec<Valor> = vec![
        n(0.0),
        n(999.0),
        n(1000.0),
        n(45_000.0),
        n(59_999.0),
        n(60_000.0),
        n(125_000.0),
        n(3_599_999.0),
        n(3_600_000.0),
        n(3_660_000.0),
        n(86_399_000.0),
        n(86_400_000.0),
        n(90_061_000.0),
        n(1e12),
        n(1e20),
        n(-5.0),
        n(1500.7),
        t("x"),
        Valor::Nulo,
        Valor::Booleano(true),
    ];
    let c = objeto([
        ("tipo", t("formato")),
        ("bytes", Valor::Lista(bytes.iter().map(|b| n(*b)).collect())),
        ("uptime", Valor::Lista(uptimes.clone())),
    ]);
    let r = oraculo(vec![c], None);
    let node_bytes = campo(&r[0], "bytes").como_lista().unwrap();
    for (b, esperado) in bytes.iter().zip(node_bytes) {
        assert_eq!(
            formatear_bytes(*b),
            esperado.como_texto().unwrap(),
            "bytes {b}"
        );
    }
    let node_uptime = campo(&r[0], "uptime").como_lista().unwrap();
    for (u, esperado) in uptimes.iter().zip(node_uptime) {
        assert_eq!(
            formatear_uptime(Some(u)),
            esperado.como_texto().unwrap(),
            "uptime {u:?}"
        );
    }
}

#[test]
fn la_ayuda_y_los_errores_de_uso_coinciden_con_node() {
    let usos: Vec<Vec<&str>> = vec![
        vec![],
        vec!["--json"],
        vec!["help"],
        vec!["-h"],
        vec!["--help"],
        vec!["HELP"],
        vec!["Instalar"],
        vec!["frobnicar"],
    ];
    let casos = usos
        .iter()
        .map(|a| {
            objeto([
                ("tipo", t("ayuda")),
                ("args", Valor::Lista(a.iter().map(|x| t(x)).collect())),
            ])
        })
        .collect();
    let resultados = oraculo(casos, None);
    for (args, nodo) in usos.iter().zip(&resultados) {
        let args_rust: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let fabrica = || Err(engram_motor::error::ErrorServicio::SinDirectorioPersonal);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let codigo =
            consola::ejecutar_con(&args_rust, &Paleta::SIN_COLOR, &fabrica, &mut out, &mut err);
        assert_eq!(
            codigo as f64,
            campo(nodo, "codigo").como_numero().unwrap(),
            "código de {args:?}"
        );
        // La ayuda y el uso erróneo los genera `engram_motor::argumentos` y no replican el
        // texto de Node: ayuda pedida = stdout con algo; uso erróneo = stderr con lo que falla y
        // la línea que remite a la ayuda (Node lo imprimía por stdout junto a la ayuda).
        let (out, err) = (
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        );
        if codigo == 0 {
            assert!(
                out.contains("engram servicio") && err.is_empty(),
                "{args:?}: {out}{err}"
            );
        } else {
            assert!(out.is_empty(), "stdout de {args:?}: {out}");
            assert!(
                err.contains("engram servicio --help"),
                "stderr de {args:?}: {err}"
            );
            if let Some(culpable) = args.iter().find(|a| !a.starts_with('-')) {
                assert!(err.contains(culpable), "stderr de {args:?}: {err}");
            }
        }
    }
}
