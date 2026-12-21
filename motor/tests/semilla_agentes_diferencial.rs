//! Prueba DIFERENCIAL de `bloque_semilla` y `agentes` contra `src/bloque-semilla.js` y
//! `src/agent-definitions.js` de Node (importados en solo lectura): marcadores, detección de
//! bloque completo en textos y ficheros, frontmatter y búsqueda/veredicto de agentes sobre
//! árboles de definiciones reales en carpetas temporales. Casos fijos de cada rama y miles al
//! azar de semilla fija.
//!
//! Oráculo CONGELADO: `tests/datos/semilla_agentes_diferencial_node.json`, grabado el 2026-12-10 con
//! `congelar_llamadas.mjs` (Node 24) a partir de las entradas de esta misma prueba (semilla fija).
//! Las carpetas de los casos viajan como árbol y sus rutas como la marca `{{RAIZ}}`. Ya no lanza
//! `node`; tras borrarlo el JSON se mantiene como los vectores del instalador (D-369): se edita a
//! propósito revisando el diff. Plataforma: independiente.
//!
//! DIFERENCIA DELIBERADA CON NODE desde la 5.2.0: una definición de usuario o de proyecto manda sobre la lista de integrados (`carga_claude_md` mira primero la definición). El oráculo se editó a propósito en los 34 casos de `agentLoadsClaudeMd` con definición hallada y tipo integrado (Node respondía «agente integrado»; ahora cuenta `omitClaudeMd`); regenerarlo desde Node perdería el cambio, así que NO se regenera.

mod comun;

const ORACULO: &str = "semilla_agentes_diferencial_node.json";

use comun::congelado::{evaluar_modulo, evaluar_modulo_en};
use comun::{dir_temporal, Azar};
use engram_motor::agentes::{buscar_definicion, carga_claude_md, parsear_frontmatter};
use engram_motor::bloque_semilla::{
    fichero_tiene_bloque_semilla, marcadores, tiene_bloque_semilla,
};
use engram_motor::json::{Objeto, Valor};
use std::path::Path;

fn t(s: &str) -> Valor {
    Valor::Texto(s.to_string())
}
fn obj(pares: Vec<(&str, Valor)>) -> Valor {
    Valor::Objeto(Objeto::desde_pares(
        pares.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
    ))
}
fn lista<I: IntoIterator<Item = Valor>>(v: I) -> Valor {
    Valor::Lista(v.into_iter().collect())
}
fn b(x: bool) -> Valor {
    Valor::Booleano(x)
}

#[test]
fn los_marcadores_son_los_de_node() {
    let m = marcadores().unwrap();
    let nodo = evaluar_modulo(
        ORACULO,
        "src/bloque-semilla.js",
        "return [m.ENGRAM_MD_START_PREFIX, m.ENGRAM_MD_START, m.ENGRAM_MD_END];",
        &lista([Valor::Nulo]),
    );
    let esperado = lista([lista([
        t(&m.prefijo_apertura),
        t(&m.apertura),
        t(&m.cierre),
    ])]);
    assert_eq!(nodo, esperado);
}

#[test]
fn deteccion_de_bloque_en_textos() {
    let m = marcadores().unwrap();
    let piezas: Vec<String> = vec![
        m.prefijo_apertura.clone(),
        m.apertura.clone(),
        m.cierre.clone(),
        "<!-- SUGO-ENGRAM:START · otro comentario -->".into(),
        "<!-- SUGO-ENGRAM:END".into(),
        "texto libre\n".into(),
        "ñandú 🙂 ".into(),
        "".into(),
        "\r\n".into(),
    ];
    let mut a = Azar::new(0x5EED_B10C);
    let mut textos: Vec<String> = vec![
        String::new(),
        m.prefijo_apertura.clone(),
        format!("{}{}", m.apertura, m.cierre),
        format!("{}{}", m.cierre, m.apertura),
        format!("{}{}", m.prefijo_apertura, m.cierre),
        format!("{} {}", m.prefijo_apertura, m.cierre),
    ];
    for _ in 0..6000 {
        let n = 1 + a.hasta(6);
        textos.push((0..n).map(|_| a.elegir(&piezas).as_str()).collect());
    }
    let casos = lista(textos.iter().map(|s| t(s)));
    let nodo = evaluar_modulo(
        ORACULO,
        "src/bloque-semilla.js",
        "return m.tieneBloqueSemilla(caso);",
        &casos,
    );
    let esperado = lista(textos.iter().map(|s| b(tiene_bloque_semilla(s))));
    assert_eq!(nodo, esperado);
    // No-cadena: Node responde false; en Rust el tipo ya lo impide.
    let raros = evaluar_modulo(
        ORACULO,
        "src/bloque-semilla.js",
        "return m.tieneBloqueSemilla(caso);",
        &lista([Valor::Nulo, Valor::Numero(3.0), b(true)]),
    );
    assert_eq!(raros, lista([b(false), b(false), b(false)]));
}

#[test]
fn deteccion_de_bloque_en_ficheros() {
    let m = marcadores().unwrap();
    let dir = dir_temporal("semilla");
    let contenidos = [
        format!("x\n{}\ny\n{}\n", m.apertura, m.cierre),
        format!("{}\nsin cierre", m.apertura),
        "nada".to_string(),
        String::new(),
    ];
    let mut rutas: Vec<String> = Vec::new();
    for (i, c) in contenidos.iter().enumerate() {
        let f = dir.join(format!("f{i}.md"));
        std::fs::write(&f, c).unwrap();
        rutas.push(f.to_str().unwrap().to_string());
    }
    // Bytes no UTF-8: la lectura de Node sustituye por U+FFFD y la de Rust también.
    let f = dir.join("binario.md");
    let mut bin = vec![0xFF, 0xFE];
    bin.extend_from_slice(m.apertura.as_bytes());
    bin.extend_from_slice(m.cierre.as_bytes());
    std::fs::write(&f, bin).unwrap();
    rutas.push(f.to_str().unwrap().to_string());
    rutas.push(dir.join("no-existe.md").to_str().unwrap().to_string());
    rutas.push(dir.to_str().unwrap().to_string()); // una carpeta, no un fichero
    rutas.push(String::new());

    let nodo = evaluar_modulo_en(
        ORACULO,
        "src/bloque-semilla.js",
        "return m.ficheroTieneBloqueSemilla(caso);",
        &lista(rutas.iter().map(|r| t(r))),
        &dir,
        false,
    );
    let esperado = lista(
        rutas
            .iter()
            .map(|r| b(fichero_tiene_bloque_semilla(Some(Path::new(r))))),
    );
    assert_eq!(nodo, esperado);
    assert!(!fichero_tiene_bloque_semilla(None));
    let _ = std::fs::remove_dir_all(&dir);
}

const LINEAS_FM: &[&str] = &[
    "name: reviewer",
    "name: \"reviewer\"",
    "name: 'impl'",
    "name:impl",
    "name :  spaced  ",
    "omitClaudeMd: true",
    "omitClaudeMd: TRUE",
    "omitClaudeMd: \"true\"",
    "omitClaudeMd: false",
    "omitClaudeMd:",
    "omitClaudeMd: 'true",
    "model: sonnet",
    "tools: Read, Edit",
    "x-y: 1",
    "_z: ñandú",
    "9bad: no",
    "sin dos puntos",
    "# comentario: no",
    "  indented: no",
    "name: dup1",
    "key: a\u{2028}b",
    "key:\u{2028}v",
    "k: tab\there",
    "",
    "description: \"con comillas\" y más",
    "q: \"",
    "q2: \"\"",
];

fn fm_azar(a: &mut Azar) -> String {
    let eol = if a.chance(30) { "\r\n" } else { "\n" };
    let mut s = String::new();
    if a.chance(8) {
        s.push('\u{feff}');
    }
    if a.chance(94) {
        s.push_str("---");
        s.push_str(eol);
        let n = a.hasta(6);
        for _ in 0..n {
            s.push_str(a.elegir(LINEAS_FM));
            s.push_str(if a.chance(10) { "\n" } else { eol });
        }
        if a.chance(93) {
            s.push_str("---");
        } else {
            s.push_str("--");
        }
        s.push_str("\ncuerpo del agente\n---\nmás");
    } else {
        s.push_str("texto sin cabecera\n---\nx: y\n---");
    }
    s
}

fn fm_a_valor(m: &std::collections::HashMap<String, String>) -> Valor {
    let mut claves: Vec<&String> = m.keys().collect();
    claves.sort();
    // Se compara como lista ordenada de pares: el orden de inserción del objeto de Node no
    // importa a quien consulta por clave.
    lista(claves.into_iter().map(|k| lista([t(k), t(&m[k])])))
}

#[test]
fn frontmatter_igual_que_node() {
    let mut a = Azar::new(0xF407_0001);
    let mut textos: Vec<String> = vec![
        String::new(),
        "---\n---".into(),
        "---\r\n---".into(),
        "---\nname: x\n---".into(),
        "---\nname: x\n--- ".into(),
        "\u{feff}---\nname: x\n---".into(),
        "---\nname: x".into(),
    ];
    for _ in 0..5000 {
        textos.push(fm_azar(&mut a));
    }
    let nodo = evaluar_modulo(
        ORACULO,
        "src/agent-definitions.js",
        "const fm = m.parseFrontmatter(caso); \
         return Object.keys(fm).filter((k) => k !== '__proto__').sort().map((k) => [k, fm[k]]);",
        &lista(textos.iter().map(|s| t(s))),
    );
    let esperado = lista(textos.iter().map(|s| fm_a_valor(&parsear_frontmatter(s))));
    assert_eq!(nodo, esperado);
    // Sanidad de la propia prueba: la mayoría de los casos sí traen pares.
    let con_pares = textos
        .iter()
        .filter(|s| !parsear_frontmatter(s).is_empty())
        .count();
    assert!(con_pares > 2500, "pocos casos con frontmatter: {con_pares}");
}

#[test]
fn busqueda_y_veredicto_de_agentes() {
    let mut a = Azar::new(0xA6E1_7001);
    let raiz = dir_temporal("agentes");
    let nombres = ["alfa", "beta", "gamma", "Explore", "Plan", "delta"];
    // Un árbol de definiciones por caso: cwd y home con subconjuntos al azar. Algunos ficheros
    // llevan el nombre del agente, otros se llaman distinto y solo lo declaran por `name`.
    let mut casos = Vec::new();
    let mut esperados = Vec::new();
    for i in 0..400 {
        let caso = raiz.join(format!("c{i}"));
        let mut dirs: Vec<Option<std::path::PathBuf>> = Vec::new();
        for ambito in ["cwd", "home"] {
            if a.chance(15) {
                dirs.push(None);
                continue;
            }
            let base = caso.join(ambito);
            let agentes = base.join(".claude").join("agents");
            if a.chance(90) {
                std::fs::create_dir_all(&agentes).unwrap();
                for _ in 0..a.hasta(4) {
                    let nombre = *a.elegir(&nombres);
                    let fichero = if a.chance(60) {
                        format!("{nombre}.md")
                    } else {
                        format!("otro-{}.md", a.hasta(5))
                    };
                    let omite = ["true", "false", "TRUE", "\"true\"", ""][a.hasta(5)];
                    let mut txt = format!("---\nname: {nombre}\n");
                    if !omite.is_empty() {
                        txt.push_str(&format!("omitClaudeMd: {omite}\n"));
                    }
                    txt.push_str("---\ncuerpo\n");
                    if a.chance(10) {
                        txt = "sin frontmatter".to_string();
                    }
                    std::fs::write(agentes.join(fichero), txt).unwrap();
                }
                if a.chance(5) {
                    // Una carpeta llamada como un agente: existe pero no se puede leer.
                    let _ = std::fs::create_dir_all(agentes.join("alfa.md"));
                }
                if a.chance(10) {
                    std::fs::write(agentes.join("nota.txt"), "no es md").unwrap();
                }
            }
            dirs.push(Some(base));
        }
        let tipo = if a.chance(8) {
            String::new()
        } else {
            a.elegir(&nombres).to_string()
        };
        let ruta = |d: &Option<std::path::PathBuf>| match d {
            Some(p) => t(p.to_str().unwrap()),
            None => Valor::Nulo,
        };
        casos.push(obj(vec![
            ("tipo", t(&tipo)),
            ("cwd", ruta(&dirs[0])),
            ("home", ruta(&dirs[1])),
        ]));
        let cwd = dirs[0].as_deref();
        let home = dirs[1].as_deref();
        let def = buscar_definicion(&tipo, cwd, home);
        let v = carga_claude_md(&tipo, cwd, home).unwrap();
        esperados.push(obj(vec![
            (
                "def",
                match def {
                    // Se compara solo el trozo bajo la carpeta del caso: Node y Rust escriben la
                    // misma ruta, pero la prueba no depende de cómo separe cada uno.
                    Some(d) => lista([
                        t(&d.ruta.to_str().unwrap().replace('\\', "/")),
                        fm_a_valor(&d.frontmatter),
                    ]),
                    None => Valor::Nulo,
                },
            ),
            ("carga", b(v.carga)),
            ("motivo", t(&v.motivo)),
        ]));
    }
    let nodo = evaluar_modulo_en(
        ORACULO,
        "src/agent-definitions.js",
        "const o = { agentType: caso.tipo, cwd: caso.cwd, home: caso.home }; \
         const d = m.findAgentDefinition(o); const v = m.agentLoadsClaudeMd(o); \
         const fm = d ? Object.keys(d.frontmatter).sort().map((k) => [k, d.frontmatter[k]]) : null; \
         return { def: d ? [d.path.replace(/\\\\/g, '/'), fm] : null, carga: v.loads, motivo: v.reason };",
        &lista(casos),
        &raiz,
        false,
    );
    assert_eq!(nodo, lista(esperados.clone()));
    // Sanidad: se ejercitan las tres salidas (definición hallada, omite, integrado).
    let cuenta = |motivo: &str| {
        esperados
            .iter()
            .filter(|e| {
                e.campo("motivo")
                    .and_then(Valor::como_texto)
                    .is_some_and(|m| m.starts_with(motivo))
            })
            .count()
    };
    assert!(cuenta("omitClaudeMd") > 20);
    assert!(cuenta("definición de") > 20);
    assert!(cuenta("agente integrado") > 20);
    assert!(cuenta("definición no encontrada") > 5);
    let _ = std::fs::remove_dir_all(&raiz);
}
