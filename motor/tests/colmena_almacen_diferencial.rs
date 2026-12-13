#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Pruebas DIFERENCIALES de lo que la colmena pide al almacén, contra el Node REAL.. Cada generador de `tests/datos/` crea con el almacén de Node bases temporales (en una
//! carpeta que se borra al acabar) y escribe un `referencia.json`; Rust abre ESAS bases y compara.
//!
//! - `ya_es_local_como_make_already_local`: `makeAlreadyLocal` (`src/hive-recall.js`) sobre una
//!   base con Sparks activos, supersedidos, pendientes, preferencias y handoff, con los pares
//!   propios y variaciones mínimas que cambian el hash (espacios, mayúsculas, NFD, cruzados).
//! - `emparejado_y_seccion_como_hive_node`: `HiveNode.matchLocal` sobre tres bases (con todos los
//!   casos de compartición del gate, una grande con la mayoría privada y una vacía), diez
//!   combinaciones de entorno (tope, umbral, orgánico) y trece consultas por base, y
//!   `buildHiveSection` + `renderHive` con cientos de casos de entregas de varios nodos (sparks
//!   malformados, evidencias y similitudes raras, empates, ya locales, topes raros).
//!
//! Oráculo CONGELADO: `tests/datos/colmena_ya_local_node.json` y `colmena_emparejado_node.json`, grabado el 2026-12-10 con `congelar_bases.mjs` a partir de
//! `gen_colmena_ya_local.mjs` y `gen_colmena_emparejado.mjs` (Node 24): la referencia que escribía el generador y sus bases como volcados que
//! `comun::congelado::cargar_bases` reconstruye en la carpeta de la prueba. Ya no lanza `node`; tras
//! borrarlo el JSON se mantiene como los vectores del instalador (D-369): se edita a propósito revisando
//! el diff. Plataforma: independiente.

mod comun;

use comun::congelado::cargar_bases;
use comun::{dir_temporal, Limpieza};
use engram_motor::almacen::colmena::ya_es_local;
use engram_motor::almacen::{Almacen, Opciones};
use engram_motor::catalogo::entorno_de_node::{traducir, Traduccion};
use engram_motor::colmena::emparejar::{emparejar_local, ConfigEmparejado};
use engram_motor::colmena::seccion::{
    construir_seccion, EntregaDePar, ResultadoDelAsker, TOP_N_DE_LA_SECCION,
};
use engram_motor::config::Config;
use engram_motor::error::ErrorAlmacen;
use engram_motor::formato::{render_colmena, SeccionColmena, SparkDeColmena};
use engram_motor::json::Valor;
use std::path::Path;

fn lista<'a>(v: &'a Valor, campo: &str) -> &'a [Valor] {
    v.campo(campo).and_then(Valor::como_lista).unwrap()
}

fn texto<'a>(v: &'a Valor, campo: &str) -> &'a str {
    v.campo(campo).and_then(Valor::como_texto).unwrap()
}

fn booleano(v: &Valor, campo: &str) -> bool {
    v.campo(campo).and_then(Valor::como_booleano).unwrap()
}

#[test]
fn ya_es_local_como_make_already_local() {
    let dir = dir_temporal("colmena-ya-local");
    let _limpieza = Limpieza(dir.clone());
    let referencia = cargar_bases("colmena_ya_local_node.json", &dir);
    let mut almacen = Almacen::abrir(Opciones::nuevas(dir.join("principal.db")))
        .unwrap()
        .0;
    let casos = lista(&referencia, "casos");
    let mut locales = 0;
    for c in casos {
        let (trigger, leccion) = (texto(c, "trigger"), texto(c, "lesson"));
        let esperado = booleano(c, "local");
        let es = almacen.leer(|l| ya_es_local(l, trigger, leccion)).unwrap();
        assert_eq!(es, esperado, "{trigger:?} / {leccion:?}");
        // Sin base nada cuenta como local (`makeAlreadyLocal(null)`): es del llamador, que no
        // llama al almacén; aquí solo se comprueba que el oráculo lo confirma.
        assert!(!booleano(c, "sin_base"));
        locales += usize::from(esperado);
    }
    // Las entradas sin forma válida no llegan al almacén: Node responde false sin mirar la base.
    assert!(lista(&referencia, "sin_forma")
        .iter()
        .all(|v| v.como_booleano() == Some(false)));
    eprintln!("{} pares iguales a Node ({locales} locales)", casos.len());
    assert!(casos.len() >= 50 && locales >= 20);
}

// ── matchLocal ───────────────────────────────────────────────────────────────────────────────

fn f32s(v: &Valor) -> Vec<f32> {
    v.como_lista()
        .unwrap()
        .iter()
        .map(|x| x.como_numero().unwrap() as f32)
        .collect()
}

/// Las variables de entorno de una combinación del generador.
fn entorno_de(e: &Valor) -> Config {
    let nombre = |clave: &str| match clave {
        "TOP_N" => "ENGRAM_HIVE_TOP_N",
        "UMBRAL" => "ENGRAM_HIVE_MATCH_THRESHOLD",
        "ORGANICO" => "ENGRAM_ORGANIC_THRESHOLDS",
        otra => panic!("clave de entorno desconocida: {otra}"),
    };
    let pares: Vec<(String, String)> = e
        .como_objeto()
        .unwrap()
        .iter()
        .map(|(k, v)| {
            let clave = nombre(k);
            // D-731: el valor de Node llega con el texto que da a Rust su mismo efecto (`"8x"` era
            // 8 para `parseInt`). Los diales de la Colmena recortan: siempre hay equivalente.
            match traducir(clave, v.como_texto().unwrap()) {
                Traduccion::Texto(t) => (clave.to_string(), t),
                Traduccion::NoComparable => panic!("{clave} sin equivalente en Rust"),
            }
        })
        .collect();
    Config::desde_pares(pares)
}

fn comprobar_emparejado(dir: &Path, referencia: &Valor) -> (usize, usize) {
    // Los anclajes orgánicos son los del repositorio, los mismos que lee Node (`data/`).
    let anclajes = Path::new(env!("CARGO_MANIFEST_DIR")).join("../data");
    let (mut comparados, mut con_resultado) = (0, 0);
    for base in lista(referencia, "bases") {
        let nombre = texto(base, "nombre");
        let mut almacen = Almacen::abrir(Opciones::nuevas(dir.join(format!("{nombre}.db"))))
            .unwrap()
            .0;
        for caso in lista(base, "casos") {
            let entorno = entorno_de(caso.campo("entorno").unwrap());
            let config = ConfigEmparejado::desde_config(&entorno, &anclajes);
            let consulta = f32s(caso.campo("consulta").unwrap());
            let que = format!(
                "{nombre}, entorno {:?}, consulta de {} dimensiones",
                caso.campo("entorno").map(|e| format!("{e:?}")),
                consulta.len()
            );
            let rust = almacen.leer(|l| emparejar_local(l, &consulta, &config));
            match (caso.campo("resultado"), caso.campo("error")) {
                (Some(esperados), None) => {
                    let rust = rust.unwrap_or_else(|e| panic!("{que}: Rust falla ({e})"));
                    let esperados = esperados.como_lista().unwrap();
                    assert_eq!(rust.len(), esperados.len(), "cuántos en {que}");
                    for (i, (r, n)) in rust.iter().zip(esperados).enumerate() {
                        let donde = format!("{que}, posición {i}");
                        assert_eq!(r.id.valor() as f64, num(n, "id"), "id de {donde}");
                        assert_eq!(r.trigger, texto(n, "trigger"), "trigger de {donde}");
                        assert_eq!(r.lesson, texto(n, "lesson"), "lesson de {donde}");
                        assert_eq!(
                            r.evidence.as_deref(),
                            n.campo("evidence").and_then(Valor::como_texto),
                            "evidence de {donde}"
                        );
                        assert_eq!(
                            r.created_at as f64,
                            num(n, "created_at"),
                            "created_at de {donde}"
                        );
                        assert_eq!(
                            r.sim.to_bits(),
                            num(n, "sim").to_bits(),
                            "sim de {donde}: {} frente a {}",
                            r.sim,
                            num(n, "sim")
                        );
                    }
                    con_resultado += usize::from(!esperados.is_empty());
                }
                (None, Some(mensaje)) => {
                    let e: ErrorAlmacen = rust.expect_err(&que);
                    assert_eq!(
                        e.to_string(),
                        mensaje.como_texto().unwrap(),
                        "error de {que}"
                    );
                }
                _ => panic!("caso mal formado: {que}"),
            }
            comparados += 1;
        }
    }
    (comparados, con_resultado)
}

fn num(v: &Valor, campo: &str) -> f64 {
    v.campo(campo).and_then(Valor::como_numero).unwrap()
}

// ── buildHiveSection + renderHive ────────────────────────────────────────────────────────────

/// El resultado crudo del asker tal como lo recibe `buildHiveSection`, desde su JSON. `None` si el
/// crudo no es un objeto (Node: `raw && Array.isArray(raw.results)`).
fn asker_de(raw: &Valor) -> Option<ResultadoDelAsker> {
    let campos = raw.como_objeto()?;
    let resultados = campos
        .obtener("results")
        .and_then(Valor::como_lista)
        .map(|rs| {
            rs.iter()
                .map(|r| EntregaDePar {
                    dueno: r
                        .campo("from_owner")
                        .and_then(Valor::como_texto)
                        .map(str::to_string),
                    par: r
                        .campo("from_peer")
                        .and_then(Valor::como_texto)
                        .map(str::to_string),
                    ask_id: None,
                    sparks: r
                        .campo("sparks")
                        .and_then(Valor::como_lista)
                        .map(<[Valor]>::to_vec),
                })
                .collect()
        });
    Some(ResultadoDelAsker {
        resultados,
        ms: campos.obtener("ms").and_then(Valor::como_numero),
    })
}

fn tope_de(v: &Valor) -> f64 {
    match v {
        Valor::Nulo => TOP_N_DE_LA_SECCION,
        Valor::Texto(t) if t == "NaN" => f64::NAN,
        Valor::Texto(t) if t == "Infinity" => f64::INFINITY,
        Valor::Texto(t) if t == "-Infinity" => f64::NEG_INFINITY,
        otro => otro.como_numero().unwrap(),
    }
}

/// DIVERGENCIA DELIBERADA D-705 (tabla única de esta prueba): Rust sanea lo que llega de otros
/// nodos y convierte a espacio cada carácter de control; Node lo imprime crudo. El generador
/// ofrece una evidencia con salto de línea (`EVIDENCIAS` de `gen_colmena_emparejado.mjs`), así
/// que lo esperado de Node se lleva a la forma saneada. Lo que está dentro de tope y sin
/// controles sigue comparándose byte a byte.
const DIVERGENCIAS_D705: &[(&str, &str)] = &[("con\nsalto", "con salto")];

/// Aplica [`DIVERGENCIAS_D705`] a un texto esperado de Node.
fn con_d705(t: &str) -> String {
    DIVERGENCIAS_D705
        .iter()
        .fold(t.to_string(), |acc, (node, rust)| acc.replace(node, rust))
}

/// La sección de Node (`{sparks, peers, received, alreadyLocal, ms}`) en el tipo de Rust.
fn seccion_de(v: &Valor) -> SeccionColmena {
    let entero = |c: &str| v.campo(c).and_then(Valor::como_numero).map(|n| n as i64);
    SeccionColmena {
        sparks: lista(v, "sparks")
            .iter()
            .map(|s| SparkDeColmena {
                dueno: s
                    .campo("owner")
                    .and_then(Valor::como_texto)
                    .map(str::to_string),
                par: s
                    .campo("peer")
                    .and_then(Valor::como_texto)
                    .map(str::to_string),
                trigger: texto(s, "trigger").to_string(),
                leccion: texto(s, "lesson").to_string(),
                evidencia: s
                    .campo("evidence")
                    .and_then(Valor::como_texto)
                    .map(con_d705),
                sim: s.campo("sim").and_then(Valor::como_numero),
            })
            .collect(),
        nodos: entero("peers"),
        recibidos: entero("received"),
        ya_locales: entero("alreadyLocal"),
        ms: v.campo("ms").and_then(Valor::como_numero),
    }
}

fn comprobar_secciones(dir: &Path, referencia: &Valor) -> (usize, usize) {
    let mut almacen = Almacen::abrir(Opciones::nuevas(dir.join("principal.db")))
        .unwrap()
        .0;
    let (mut comparadas, mut con_contenido) = (0, 0);
    for (i, caso) in lista(referencia, "secciones").iter().enumerate() {
        let raw = caso.campo("raw").unwrap();
        let tope = tope_de(caso.campo("top_n").unwrap());
        let crudo = asker_de(raw);
        let rust = construir_seccion(crudo.as_ref(), tope, |t, l| {
            almacen.leer(|lec| ya_es_local(lec, t, l))
        })
        .unwrap();
        let que = format!("sección {i} (tope {tope})");
        match caso.campo("seccion").filter(|s| !s.es_nulo()) {
            None => assert_eq!(rust, None, "{que}"),
            Some(esperada) => {
                let esperada = seccion_de(esperada);
                let rust = rust.unwrap_or_else(|| panic!("{que}: Node da sección y Rust no"));
                assert_eq!(rust.sparks.len(), esperada.sparks.len(), "cuántos en {que}");
                for (r, n) in rust.sparks.iter().zip(&esperada.sparks) {
                    assert_eq!(
                        r.sim.map(f64::to_bits),
                        n.sim.map(f64::to_bits),
                        "sim de {que}"
                    );
                }
                assert_eq!(rust, esperada, "{que}");
                assert_eq!(
                    render_colmena(&rust),
                    con_d705(texto(caso, "render")),
                    "render de {que}"
                );
                con_contenido += 1;
            }
        }
        comparadas += 1;
    }
    (comparadas, con_contenido)
}

#[test]
fn emparejado_y_seccion_como_hive_node() {
    let dir = dir_temporal("colmena-emparejado");
    let _limpieza = Limpieza(dir.clone());
    let referencia = cargar_bases("colmena_emparejado_node.json", &dir);
    let (comparados, con_resultado) = comprobar_emparejado(&dir, &referencia);
    eprintln!("{comparados} matchLocal iguales a Node ({con_resultado} con Sparks ofrecidos)");
    assert!(comparados >= 240 && con_resultado >= 170);
    let (secciones, con_contenido) = comprobar_secciones(&dir, &referencia);
    eprintln!("{secciones} secciones iguales a Node ({con_contenido} con Sparks)");
    assert!(secciones >= 700 && con_contenido >= 200);
}
