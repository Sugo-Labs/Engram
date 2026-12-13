#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Prueba DIFERENCIAL de `transcripts` contra `src/transcripts.js` de Node (importado en solo
//! lectura): carpetas de workspace, carpeta por slug (con las dos capitalizaciones) y
//! transcripts de una ventana temporal, sobre árboles reales en carpetas temporales con horas
//! de modificación fijadas. Casos fijos de cada rama y cientos al azar de semilla fija.
//!
//! Oráculo CONGELADO: `tests/datos/transcripts_diferencial_node.json`, grabado el 2026-12-10 con
//! `congelar_llamadas.mjs` (Node 24) a partir de las entradas de esta misma prueba (semilla fija).
//! El árbol viaja con las fechas de sus ficheros (las lee Node), las rutas como `{{RAIZ}}` y la
//! carpeta personal de `defaultProjectsRoot` como `{{HOME}}`. Ya no lanza `node`; tras borrarlo el
//! JSON se mantiene como los vectores del instalador (D-369): se edita a propósito revisando el
//! diff. Plataforma: independiente.

mod comun;

const ORACULO: &str = "transcripts_diferencial_node.json";

use comun::congelado::evaluar_modulo;
use engram_motor::json::Valor;
use engram_motor::transcripts::raiz_de_proyectos;
use std::path::Path;

fn t(s: &str) -> Valor {
    Valor::Texto(s.to_string())
}
fn lista<I: IntoIterator<Item = Valor>>(v: I) -> Valor {
    Valor::Lista(v.into_iter().collect())
}
fn ruta(p: &Path) -> Valor {
    t(&p.to_str().unwrap().replace('\\', "/"))
}

#[test]
fn la_raiz_por_defecto_es_la_de_node() {
    let nodo = evaluar_modulo(
        ORACULO,
        "src/transcripts.js",
        "return m.defaultProjectsRoot().replace(/\\\\/g, '/');",
        &lista([Valor::Nulo]),
    );
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .unwrap();
    assert_eq!(nodo, lista([ruta(&raiz_de_proyectos(Path::new(&home)))]));
}

/// Solo Windows: el oráculo congelado lo grabó Node en Windows y la llamada se reconoce por su
/// entrada, que incluye el árbol generado: allí las dos capitalizaciones de una carpeta por slug son
/// la misma (sistema de ficheros sin mayúsculas) y `read_dir` da orden alfabético, así que en Unix el
/// árbol y la carpeta elegida salen distintos y no hay llamada grabada que case. Su oráculo de Linux y
/// macOS no llegó a grabarse y ya no se puede sin Node (D-721): fuera de Windows no se compila.
#[cfg(windows)]
mod descubrimiento {
    use super::{lista, ruta, t, ORACULO};
    use crate::comun::congelado::evaluar_modulo_en;
    use crate::comun::{dir_temporal, primera_diferencia, Azar};
    use engram_motor::json::{Objeto, Valor};
    use engram_motor::transcripts::{carpeta_por_slug, carpetas_de_workspace, transcripts_en};
    use std::path::Path;
    use std::time::{Duration, UNIX_EPOCH};

    fn n(x: f64) -> Valor {
        Valor::Numero(x)
    }
    fn obj(pares: Vec<(&str, Valor)>) -> Valor {
        Valor::Objeto(Objeto::desde_pares(
            pares.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
        ))
    }

    const CWDS: &[&str] = &[
        r"C:\Users\Alguien\repo",
        r"c:\Users\Alguien\repo.v2",
        "/home/a.b/c",
        "",
        "ñandú/x",
        "😀/x",
        "Z:",
        "relativa/sin/raiz",
    ];

    /// Slug de Claude Code, escrito aquí a propósito de forma independiente del motor (D-719): todo
    /// carácter fuera de `[A-Za-z0-9-]` pasa a `-`, uno por unidad UTF-16.
    fn slug(c: &str) -> String {
        c.chars()
            .flat_map(|x| {
                let n = if x.is_ascii_alphanumeric() || x == '-' {
                    0
                } else {
                    x.len_utf16()
                };
                let literal = if n == 0 { Some(x) } else { None };
                literal.into_iter().chain(std::iter::repeat_n('-', n))
            })
            .collect()
    }

    /// Slug de Node (`src/transcripts.js`): solo `\`, `/`, `:` y `.`. Es la regla antigua que Rust
    /// corrige (D-719); donde ambas dan distinto, la comparación con Node no vale para el campo `slug`.
    fn slug_de_node(c: &str) -> String {
        c.chars()
            .map(|x| {
                if matches!(x, '\\' | '/' | ':' | '.') {
                    '-'
                } else {
                    x
                }
            })
            .collect()
    }

    fn fijar_mtime(p: &Path, ms: u64) {
        let f = std::fs::File::options().write(true).open(p).unwrap();
        f.set_modified(UNIX_EPOCH + Duration::from_millis(ms))
            .unwrap();
    }

    /// Escribe un fichero con fecha fija: la fecha viaja en el oráculo congelado (la lee Node y es parte de
    /// la clave de la llamada), así que un fichero con la fecha de «ahora» haría la entrada distinta en
    /// cada ejecución.
    fn escribir_fechado(p: &Path, texto: &str) {
        std::fs::write(p, texto).unwrap();
        fijar_mtime(p, 1_790_000_000_000);
    }

    #[test]
    fn descubrimiento_igual_que_node() {
        let mut a = Azar::new(0x7A25_C001);
        let base = dir_temporal("transcripts");
        let mut casos = Vec::new();
        let mut vistos = 0;
        for i in 0..300 {
            let raiz = base.join(format!("c{i}"));
            // Una raíz inexistente o que es un fichero, de vez en cuando.
            match a.hasta(12) {
                0 => {}
                1 => escribir_fechado(&raiz, "no soy carpeta"),
                _ => {
                    std::fs::create_dir_all(&raiz).unwrap();
                    for _ in 0..a.hasta(5) {
                        let cwd = *a.elegir(CWDS);
                        let s = slug(cwd);
                        // Mayúscula, minúscula o ni una ni otra.
                        let nombre = match a.hasta(3) {
                            0 => s.clone(),
                            1 => {
                                let mut cs = s.chars();
                                match cs.next() {
                                    Some(c) => format!("{}{}", c.to_lowercase(), cs.as_str()),
                                    None => s.clone(),
                                }
                            }
                            _ => format!("otro-{}", a.hasta(4)),
                        };
                        if nombre.is_empty() {
                            continue;
                        }
                        let d = raiz.join(&nombre);
                        std::fs::create_dir_all(&d).unwrap();
                        for k in 0..a.hasta(6) {
                            let nombre_f = match a.hasta(6) {
                                0 => format!("nota{k}.txt"),
                                1 => format!("hilo{k}.jsonl.bak"),
                                _ => format!("hilo{k}.jsonl"),
                            };
                            let f = d.join(nombre_f);
                            std::fs::write(&f, "{}\n").unwrap();
                            let ms = 1_790_000_000_000u64
                                + (a.hasta(40) as u64) * 1_000
                                + (a.hasta(3) as u64);
                            fijar_mtime(&f, ms);
                            vistos += 1;
                        }
                        if a.chance(10) {
                            std::fs::create_dir_all(d.join("subagente")).unwrap();
                            escribir_fechado(&d.join("subagente").join("x.jsonl"), "{}");
                        }
                    }
                    if a.chance(15) {
                        escribir_fechado(&raiz.join("suelto.txt"), "fichero en la raíz");
                    }
                }
            }
            let cwd = *a.elegir(CWDS);
            // Ventana: antes de todo, en medio o después de todo.
            let desde = 1_789_999_990_000.0 + (a.hasta(60) as f64) * 1_000.0;
            // Una carpeta del workspace al azar entre las que cuelgan de la raíz (o inexistente).
            let dir = match std::fs::read_dir(&raiz).ok().and_then(|mut r| r.next()) {
                Some(Ok(e)) if a.chance(85) => e.path(),
                _ => raiz.join("no-existe"),
            };
            casos.push((raiz, cwd.to_string(), dir, desde));
        }
        assert!(vistos > 100);

        let nodo = evaluar_modulo_en(
            ORACULO,
            "src/transcripts.js",
            "const norm = (p) => p.replace(/\\\\/g, '/'); \
             let tr; try { tr = m.transcriptsIn(caso.dir, caso.desde).map((x) => ({ ruta: norm(x.path), mtime: x.mtime })); } catch (e) { tr = null; } \
             const d = m.cwdSlugDir(caso.raiz, caso.cwd); \
             let ws; try { ws = m.workspaceDirs(caso.raiz).map(norm); } catch (e) { ws = null; } \n         return { ws, slug: d ? norm(d) : null, tr };",
            &lista(casos.iter().map(|(raiz, cwd, dir, desde)| {
                obj(vec![
                    ("raiz", t(raiz.to_str().unwrap())),
                    ("cwd", t(cwd)),
                    ("dir", t(dir.to_str().unwrap())),
                    ("desde", n(*desde)),
                ])
            })),
            &base,
            true,
        );
        let nodo = nodo.como_lista().unwrap();
        let mut con_transcripts = 0;
        let mut con_slug = 0;
        for ((raiz, cwd, dir, desde), esperado) in casos.iter().zip(nodo.iter()) {
            let tr = match transcripts_en(dir, *desde) {
                Ok(v) => {
                    if !v.is_empty() {
                        con_transcripts += 1;
                    }
                    lista(
                        v.iter()
                            .map(|x| obj(vec![("ruta", ruta(&x.ruta)), ("mtime", n(x.mtime_ms))])),
                    )
                }
                Err(_) => Valor::Nulo,
            };
            let slug_dir = carpeta_por_slug(raiz, cwd);
            if slug_dir.is_some() {
                con_slug += 1;
            }
            // Donde la regla de Node difiere (D-719) el campo `slug` no es comparable con Node: se
            // comprueba contra la expectativa propia (la primera de las dos capitalizaciones que
            // exista) y se le pasa a la comparación el valor de Node para ese campo.
            let slug_propio = slug_dir.map_or(Valor::Nulo, |p| ruta(&p));
            let slug_a_comparar = if slug(cwd) == slug_de_node(cwd) {
                slug_propio
            } else {
                let nombre = slug(cwd);
                let minuscula = {
                    let mut cs = nombre.chars();
                    cs.next()
                        .map(|c| format!("{}{}", c.to_lowercase(), cs.as_str()))
                        .unwrap_or_default()
                };
                let esperado_propio = [nombre, minuscula]
                    .iter()
                    .map(|n| raiz.join(n))
                    .find(|d| d.exists())
                    .map_or(Valor::Nulo, |d| ruta(&d));
                assert_eq!(slug_propio, esperado_propio, "cwd {cwd:?}");
                esperado.campo("slug").cloned().unwrap_or(Valor::Nulo)
            };
            let propio = obj(vec![
                (
                    "ws",
                    carpetas_de_workspace(raiz)
                        .map_or(Valor::Nulo, |v| lista(v.iter().map(|p| ruta(p)))),
                ),
                ("slug", slug_a_comparar),
                ("tr", tr),
            ]);
            if let Some(d) = primera_diferencia(&propio, esperado) {
                panic!(
                    "raíz {} cwd {cwd:?} dir {}: {d}",
                    raiz.display(),
                    dir.display()
                );
            }
        }
        assert!(
            con_transcripts > 40 && con_slug > 40,
            "{con_transcripts}/{con_slug}"
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
