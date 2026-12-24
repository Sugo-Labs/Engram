//! Pruebas DIFERENCIALES de `engram canario`, `afinar`, `demanda` y `pulso` contra los
//! `bin/analyze-hook-log.js`, `bin/autodepth-tune.js`, `bin/demand-probe.js` y `bin/pulse.js` de
//! Node (casos de `tests/datos/gen_consola.mjs`: registros y transcripts sintéticos con semilla
//! fija, vacíos, de pocas líneas, con líneas corruptas y de miles de líneas; todas las opciones;
//! argumentos inválidos). Las órdenes que escriben (`afinar`, `pulso`) comparan además el estado de
//! las tablas y el diario después. Zona UTC+2 fija y reloj del caso en los dos lados.
//!
//! Cambian los nombres de la orden y de las opciones (se traducen aquí), la ayuda y el uso erróneo
//! se comparan por código y nº de líneas, y se normaliza solo lo que no tiene gemelo: las rutas de
//! la máquina que generó el oráculo y los textos que nombran la orden. Lo demás, byte a byte.

use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use super::{orden_afinar, orden_canario, orden_demanda, orden_pulso, Entorno, Orden};
use crate::almacen::consola::banco::{igual, Banco, Caso};
use crate::almacen::consola::marcadores::Marcadores;
use crate::almacen::diferencial::estado::{diferencias, Estado};
use crate::almacen::diferencial::jugador::{fijar_reloj, reloj_del_arnes};
use crate::almacen::pruebas_comunes::Carpeta;
use crate::almacen::{Almacen, ModoAlmacen, Opciones};
use crate::colores::Paleta;
use crate::compat_js::ZonaHoraria;
use crate::config::Config;
use crate::instalador::orden_en_path::orden_del_proceso;
use crate::transcripts::slug_de;

/// Un caso montado en disco: sus ficheros y los dobles del entorno.
struct Montaje {
    dir: Carpeta,
    config: Config,
    registro: Option<PathBuf>,
    diario: PathBuf,
    datos: PathBuf,
    hogar: PathBuf,
    cwd: String,
    /// Las rutas de este montaje como las lleva el oráculo (carpeta del caso y slug del cwd).
    marcadores: Marcadores,
}

fn montar(c: &Caso) -> Montaje {
    let dir = Carpeta::nueva();
    let hogar = dir.fichero("hogar");
    std::fs::create_dir_all(&hogar).unwrap();
    // El oráculo guarda el cwd relativo a la carpeta del caso; el slug de sus transcripts sale
    // del cwd de ESTA máquina, con la misma regla que usa el producto.
    let cwd = dir.fichero(&c.rutas.cwd);
    for (ruta, contenido, mtime) in &c.archivos {
        let destino = match (ruta.strip_prefix("proyecto/"), ruta.strip_prefix("hogar/")) {
            (Some(r), _) => hogar
                .join(".claude/projects")
                .join(slug_de(&cwd.display().to_string()))
                .join(r),
            (_, Some(r)) => hogar.join(r),
            _ => dir.fichero(ruta),
        };
        std::fs::create_dir_all(destino.parent().unwrap()).unwrap();
        std::fs::write(&destino, contenido).unwrap();
        if *mtime != 0 {
            let f = std::fs::File::options().write(true).open(&destino).unwrap();
            f.set_modified(UNIX_EPOCH + Duration::from_millis(*mtime as u64))
                .unwrap();
        }
    }
    let diario = dir.fichero("data/pulse-journal.jsonl");
    std::fs::create_dir_all(diario.parent().unwrap()).unwrap();
    if let Some(previo) = &c.diario_previo {
        std::fs::write(&diario, previo).unwrap();
    }
    let datos = dir.fichero("datos");
    std::fs::create_dir_all(&datos).unwrap();
    if let Some(a) = &c.anclajes {
        std::fs::write(datos.join("anchors-qwen-gguf.default.json"), a).unwrap();
    }
    // Lo que el script de Node ve en sus variables, con las rutas `@x` bajo la carpeta del caso.
    let pares: Vec<(String, String)> = c
        .env
        .iter()
        .map(|(k, v)| {
            let v = match v.strip_prefix('@') {
                Some(rel) => dir.fichero(rel).display().to_string(),
                None => v.clone(),
            };
            (k.clone(), v)
        })
        .collect();
    let registro = match pares.iter().find(|(k, _)| k == "ENGRAM_HOOK_LOG") {
        Some((_, v)) if v == "off" => None,
        Some((_, v)) => Some(PathBuf::from(v)),
        None => Some(dir.fichero("sin-registro-por-defecto.jsonl")),
    };
    Montaje {
        config: Config::desde_pares(pares),
        registro,
        diario,
        datos,
        hogar,
        cwd: cwd.display().to_string(),
        marcadores: Marcadores::nuevos()
            .con_ruta("@@dir", dir.ruta())
            .con_slug_de("@@slug", &cwd),
        dir,
    }
}

/// Ejecuta `orden` con el entorno del montaje.
fn correr(m: &Montaje, orden: Orden, args: &[String], reloj: i64) -> (i32, String, String) {
    fijar_reloj(reloj);
    let reg = || Ok::<_, String>(m.registro.clone());
    let base = || Err::<PathBuf, String>("sin base por defecto".to_owned());
    let datos = || Some(m.datos.clone());
    let diario = || Ok::<_, String>(m.diario.clone());
    let entorno = Entorno {
        paleta: Paleta::SIN_COLOR,
        config: &m.config,
        ruta_registro: &reg,
        ruta_base: &base,
        dir_datos: &datos,
        ruta_diario: &diario,
        hogar: m.hogar.clone(),
        cwd: m.cwd.clone(),
        reloj: reloj_del_arnes,
        zona: ZonaHoraria::Fija { minutos: 120 },
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let c = orden(args, &entorno, &mut out, &mut err);
    (
        c,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

/// Traduce un argumento de Node a su nombre en Rust, con la forma `--x=valor` incluida.
fn traducir(a: &str, tabla: &[(&str, &str)], dir: &Path) -> String {
    if let Some(rel) = a.strip_prefix('@') {
        return dir.join(rel).display().to_string();
    }
    for (node, rust) in tabla {
        if a == *node {
            return (*rust).to_owned();
        }
        if let Some(valor) = a.strip_prefix(&format!("{node}=")) {
            return format!("{rust}={valor}");
        }
    }
    a.to_owned()
}

fn argumentos(c: &Caso, m: &Montaje, base: Option<&Path>, tabla: &[(&str, &str)]) -> Vec<String> {
    let mut v = Vec::new();
    if let Some(b) = base {
        v.push("--db".to_owned());
        v.push(b.display().to_string());
    }
    v.extend(
        c.args
            .iter()
            .map(|a| traducir(a, tabla, &m.dir.fichero(""))),
    );
    v
}

/// ¿El caso solo se compara por código y nº de líneas (ayuda y uso erróneo)?
fn solo_forma(nombre: &str) -> bool {
    [
        "ayuda",
        "desconocida",
        "posicional",
        "sin-valor",
        "de-bandera",
    ]
    .iter()
    .any(|p| nombre.contains(p))
}

/// Casos en los que Node seguía con un valor ilegible (o un negativo suelto, que `crate::argumentos`
/// da por ambiguo: se pega con `--muestras=-4`) y Rust lo rechaza como error de uso.
const DIVERGENTES_DE_USO: [&str; 2] = ["demanda-dias-sin-valor", "demanda-muestras-negativo"];

fn estado_de(ruta: &Path) -> Estado {
    let mut o = Opciones::nuevas(ruta);
    o.modo = ModoAlmacen::SoloLectura;
    let (a, _) = Almacen::abrir(o).unwrap();
    Estado::de_almacen(&a).unwrap()
}

/// Quita de una línea compacta del diario el campo `telemetry` (la exportación federada está
/// retirada: Rust no lo escribe).
fn sin_telemetria(l: &str) -> String {
    match l.find(",\"telemetry\":\"") {
        Some(i) => {
            let resto = &l[i + 14..];
            let fin = resto.find('"').map_or(resto.len(), |f| f + 1);
            format!("{}{}", &l[..i], &resto[fin..])
        }
        None => l.to_owned(),
    }
}

/// Divergencia deliberada: con la tasa-útil del primario en 0 (caso `canario-base-vacia`)
/// Node anunciaba «UMBRAL CANDIDATO» con `×NaN`/`×Infinity`; Rust dice «muestra insuficiente»
/// (`informe::base_de_referencia`). Se sustituyen las dos líneas de Node por las de Rust; el resto
/// sigue comparándose byte a byte.
fn con_d690(node: &str) -> String {
    let mut fuera: Vec<&str> = Vec::new();
    let mut lineas = node.split('\n');
    while let Some(l) = lineas.next() {
        let sin_base = l.contains("la tasa-útil CRECE con la similitud")
            && (l.ends_with("(×NaN).") || l.ends_with("(×Infinity)."));
        if sin_base {
            lineas.next();
            fuera.push("    Muestra insuficiente: <2 bandas con ≥5 ids cruzables (o sin primario de referencia).");
            fuera.push("    La curva sim↗tasa aún no es legible. Acumula más feedback (mark_useful) y repite.");
        } else {
            fuera.push(l);
        }
    }
    fuera.join("\n")
}

/// DIFERENCIA DELIBERADA CON NODE: de la higiene de sesión queda solo el recuento de
/// compactaciones (sin avisos, porcentajes, consejos ni mediana de tokens); esa sección del texto
/// y la clave `compactions` del JSON se editaron a mano en el oráculo.
#[test]
fn canario_da_lo_mismo_que_analyze_hook_log_js() {
    let banco = Banco::cargar();
    let tabla = [
        ("--help", "--ayuda"),
        ("--since", "--desde"),
        ("--graph", "--grafo"),
        ("--min-pair", "--min-par"),
    ];
    for c in banco.casos("canario") {
        let (_carpeta, base) = banco.montar_base(c.base.as_deref().unwrap());
        let m = montar(&c);
        let args = argumentos(&c, &m, Some(&base), &tabla);
        let (codigo, out, err) = correr(&m, orden_canario::ejecutar, &args, c.reloj);
        assert_eq!(codigo, c.codigo, "{}: código; stderr: {err}", c.nombre);
        if solo_forma(&c.nombre) {
            crate::argumentos::pruebas::comprobar_forma(&c.nombre, codigo, &out, &err);
            continue;
        }
        // La orden se llama `canario`, no `hook-stats`.
        // El aviso de la sonda nombra el servidor de Node; Rust dice «Engram».
        let esperado = crate::herramientas::diferencial::textos::a_texto_de_rust(&con_d690(
            &c.stdout.replace("— hook-stats (", "— canario ("),
        ));
        igual(
            &format!("{}: stdout", c.nombre),
            &m.marcadores.marcar(&out),
            &esperado,
        );
    }
}

#[test]
fn afinar_da_lo_mismo_que_autodepth_tune_js() {
    let banco = Banco::cargar();
    let tabla = [("--dry", "--seco"), ("--help", "--ayuda")];
    for c in banco.casos("afinar") {
        let (_carpeta, base) = banco.montar_base(c.base.as_deref().unwrap());
        let m = montar(&c);
        let args = argumentos(&c, &m, Some(&base), &tabla);
        let (codigo, out, err) = correr(&m, orden_afinar::ejecutar, &args, c.reloj);
        assert_eq!(codigo, c.codigo, "{}: código; stderr: {err}", c.nombre);
        if solo_forma(&c.nombre) {
            crate::argumentos::pruebas::comprobar_forma(&c.nombre, codigo, &out, &err);
            continue;
        }
        igual(
            &format!("{}: stdout", c.nombre),
            &m.marcadores.marcar(&out),
            &c.stdout,
        );
        let node = Estado::de_json(c.estado.as_ref().unwrap()).unwrap();
        let d = diferencias(&node, &estado_de(&base));
        assert!(d.is_empty(), "{}: estado distinto: {d:?}", c.nombre);
    }
}

/// DIFERENCIA DELIBERADA CON NODE: la sonda busca cada señal solo en su fuente, la prosa del
/// asistente o el mensaje del usuario (Node sumaba las dos), y el informe lo dice así; los casos del oráculo con esa lectura se editaron a mano.
#[test]
fn demanda_da_lo_mismo_que_demand_probe_js() {
    let banco = Banco::cargar();
    let tabla = [
        ("--days", "--dias"),
        ("--samples", "--muestras"),
        ("--project", "--proyecto"),
    ];
    for c in banco.casos("demanda") {
        let m = montar(&c);
        // Los transcripts sueltos de los casos explícitos cuelgan de la carpeta del caso.
        let args = argumentos(&c, &m, None, &tabla);
        let (codigo, out, err) = correr(&m, orden_demanda::ejecutar, &args, c.reloj);
        // Un valor ausente es error de uso (2) en todas las órdenes; Node lo tomaba como
        // `NaN` y seguía con el defecto.
        if DIVERGENTES_DE_USO.contains(&c.nombre.as_str()) {
            crate::argumentos::pruebas::comprobar_forma(&c.nombre, codigo, &out, &err);
            assert_eq!(codigo, 2, "{}: uso erróneo", c.nombre);
            continue;
        }
        assert_eq!(codigo, c.codigo, "{}: código; stderr: {err}", c.nombre);
        igual(
            &format!("{}: stdout", c.nombre),
            &m.marcadores.marcar(&out),
            &c.stdout,
        );
    }
}

/// DIFERENCIA DELIBERADA CON NODE: el porcentaje de lección perdida sale de la sonda que busca
/// cada señal solo en su fuente; la línea y el diario del caso `pulso-aa` se editaron a mano en el oráculo.
#[test]
fn pulso_da_lo_mismo_que_pulse_js() {
    let banco = Banco::cargar();
    let tabla = [
        ("--create-aa", "--crear-aa"),
        ("--create", "--crear"),
        ("--arm-b", "--brazo-b"),
        ("--dry-run", "--simulacro"),
        ("--abort", "--abortar"),
        ("--no-journal", "--sin-diario"),
    ];
    for c in banco.casos("pulso") {
        let (_carpeta, base) = banco.montar_base(c.base.as_deref().unwrap());
        let m = montar(&c);
        let args = argumentos(&c, &m, Some(&base), &tabla);
        let (codigo, out, err) = correr(&m, orden_pulso::ejecutar, &args, c.reloj);
        assert_eq!(codigo, c.codigo, "{}: código; stderr: {err}", c.nombre);
        // Sin gemelo en Rust: la línea «Telemetría» y el campo `telemetry`, la línea con la
        // ruta del diario (la de Node cuelga de su raíz temporal) y los nombres de la orden.
        let esperado: String = crate::herramientas::diferencial::textos::a_texto_de_rust(
            &c.stdout
                .split_inclusive('\n')
                .filter(|l| {
                    let t = l.trim_start();
                    !t.starts_with("Telemetría:")
                        && !t.starts_with("\"telemetry\":")
                        && !t.starts_with("Journal:")
                })
                .collect::<String>()
                .replace("Pulse --dry-run (simulacro", "Pulso --simulacro (simulacro"),
        );
        let obtenido: String = out
            .split_inclusive('\n')
            .filter(|l| !l.trim_start().starts_with("Journal:"))
            .collect();
        let esperado = esperado.replace("engram pulso", &orden_del_proceso(m.dir.ruta(), "pulso"));
        igual(
            &format!("{}: stdout", c.nombre),
            &m.marcadores.marcar(&obtenido),
            &m.marcadores.marcar(&esperado),
        );
        // El diario: lo mismo que escribió Node (sin el campo retirado) o ninguno.
        let escrito = std::fs::read_to_string(&m.diario).ok();
        let node = c.diario.as_ref().map(|d| {
            d.split_inclusive('\n')
                .map(sin_telemetria_con_salto)
                .collect::<String>()
        });
        assert_eq!(escrito, node, "{}: diario", c.nombre);
        let nodo = Estado::de_json(c.estado.as_ref().unwrap()).unwrap();
        let d = diferencias(&nodo, &estado_de(&base));
        assert!(d.is_empty(), "{}: estado distinto: {d:?}", c.nombre);
    }
}

/// `sin_telemetria` respetando el salto de línea final de cada línea del diario.
fn sin_telemetria_con_salto(l: &str) -> String {
    match l.strip_suffix('\n') {
        Some(sin) => format!("{}\n", sin_telemetria(sin)),
        None => sin_telemetria(l),
    }
}

/// Un montaje vacío para las pruebas de uso y de base ausente.
fn vacio() -> Montaje {
    montar(&Caso {
        nombre: String::new(),
        base: None,
        genoma: String::new(),
        args: Vec::new(),
        reloj: 0,
        codigo: 0,
        stdout: String::new(),
        stderr: String::new(),
        estado: None,
        archivos: Vec::new(),
        anclajes: None,
        env: Vec::new(),
        rutas: Default::default(),
        diario_previo: None,
        diario: None,
        raiz_previa: Vec::new(),
        raiz_tras: Vec::new(),
        copias: Vec::new(),
        corpus_congelado: None,
        fixtures_tras: Vec::new(),
    })
}

fn texto(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn las_ordenes_rechazan_los_usos_incorrectos() {
    let m = vacio();
    let casos: [(Orden, &[&str]); 8] = [
        (orden_canario::ejecutar, &["--rara"]),
        (orden_canario::ejecutar, &["--top"]),
        (orden_afinar::ejecutar, &["--rara"]),
        (orden_afinar::ejecutar, &["sobra"]),
        (orden_demanda::ejecutar, &["--rara"]),
        (orden_pulso::ejecutar, &["--rara"]),
        (orden_pulso::ejecutar, &["--crear"]),
        (orden_pulso::ejecutar, &["--crear", "x"]),
    ];
    for (orden, args) in casos {
        let (c, _, _) = correr(&m, orden, &texto(args), 0);
        assert_eq!(c, 2, "{args:?}");
    }
}

#[test]
fn sin_base_las_ordenes_que_la_necesitan_dan_3_y_no_la_crean() {
    let dir = Carpeta::nueva();
    let falta = dir.fichero("no-existe.db").display().to_string();
    let reg = dir.fichero("registro.jsonl");
    std::fs::write(
        &reg,
        "{\"ts\":\"2026-05-28T20:00:00.000Z\",\"injected\":[{\"id\":1,\"sim\":0.7}],\"auto_depth\":{\"fired\":true,\"n\":1}}\n",
    )
    .unwrap();
    let m = vacio();
    let log = reg.display().to_string();
    for (orden, args) in [
        (
            orden_canario::ejecutar as Orden,
            vec!["--log", &log, "--db", &falta],
        ),
        (
            orden_afinar::ejecutar as Orden,
            vec!["--log", &log, "--db", &falta],
        ),
        (orden_pulso::ejecutar as Orden, vec!["--db", &falta]),
        (
            orden_pulso::ejecutar as Orden,
            vec!["--crear-aa", "--db", &falta],
        ),
        (
            orden_pulso::ejecutar as Orden,
            vec!["--simulacro", "--db", &falta],
        ),
    ] {
        let (c, _, e) = correr(&m, orden, &texto(&args), 0);
        assert_eq!(c, 3, "{args:?}: {e}");
    }
    assert!(!Path::new(&falta).exists());
}

#[test]
fn canario_sin_ids_que_cruzar_no_necesita_base() {
    let dir = Carpeta::nueva();
    let reg = dir.fichero("registro.jsonl");
    std::fs::write(
        &reg,
        "{\"ts\":\"2026-05-28T20:00:00.000Z\",\"injected\":[]}\n",
    )
    .unwrap();
    let m = vacio();
    let args = texto(&["--log", &reg.display().to_string(), "--db", "no/existe.db"]);
    let (c, _, e) = correr(&m, orden_canario::ejecutar, &args, 0);
    assert_eq!(c, 0, "{e}");
}
