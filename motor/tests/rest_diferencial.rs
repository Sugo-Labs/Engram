#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Prueba DIFERENCIAL del REST local contra el `RestServer` REAL de Node (`src/http-server.js`,
//! solo ejecutado: `tests/datos/gen_rest.mjs`).
//!
//! Oráculo CONGELADO: `tests/datos/rest_diferencial_node.json`, grabado con
//! `congelar_bases.mjs` (Node 24): la `referencia.json` que escribía el generador (cada petición con su
//! texto exacto y lo que respondió Node) y la base inicial como volcado que Rust reconstruye; la carpeta
//! de trabajo de la grabación viaja como `{{RAIZ}}`. Ya no lanza `node`; tras borrarlo el JSON se
//! mantiene como los vectores del instalador: se edita a propósito revisando el diff.
//!
//! DIFERENCIA DELIBERADA CON NODE desde la 5.1.0 (spec de las capas, apartado 2): las preferencias salen en orden estable (por «orden» y, a igualdad, por id ascendente), cada una lleva el campo nuevo «capa» y el JS del panel que sirve la ruta lo muestra; Node no tiene nada de eso. El oráculo se
//! editó a propósito en el commit de la fase 4; regenerarlo desde Node perdería ese cambio, así que
//! NO se regenera: si hay que tocarlo, se edita a mano revisando el diff.
//!
//! El oráculo arrancaba el servidor de Node con puerto 0 en loopback sobre una base sintética,
//! le manda por un socket en bruto cada petición de su lista (cliente cortés y hostil) y guarda
//! estado, cabeceras del contrato y cuerpo. Aquí se repite el MISMO texto de petición, byte a byte,
//! contra el REST de Rust sobre una copia de la misma base, y se exige igualdad de estado,
//! cabeceras y cuerpo, salvo lo volátil (marcas de tiempo, ruta del `.env`) y las divergencias
//! catalogadas en [`DIVERGENCIAS`] (cada una con su motivo y lo que Rust debe hacer en su lugar).
//! Ni el puerto 3001 ni el demonio de la máquina intervienen: puerto 0, carpeta temporal, pipe propio.
//!
//! DIFERENCIA DELIBERADA CON NODE, las capas en las interfaces: `get_preferences` añade la lista
//! `capas` y el panel las enseña en un bloque plegable cada una. Esos cuerpos, `index.html`,
//! `panel.js` y `panel.css` se editaron en el oráculo en el mismo commit.
//!
//! DIFERENCIA DELIBERADA CON NODE, la sesión del panel: el REST de Rust exige
//! `Authorization: Bearer <sesión>` en la API y Node no exige nada. Cada petición del oráculo se
//! repite aquí con una sesión abierta añadida tras la línea de petición ([`con_sesion`]); Node la
//! habría ignorado, así que lo comparado sigue siendo el contrato. Lo que pasa SIN sesión lo fijan las
//! pruebas de `demonio_rest.rs` y `demonio_rest_sesion.rs`. Los ficheros del panel que cambian por ella
//! (`index.html`, `panel.js`) se editaron en el oráculo en el mismo commit.
//!
//! DIFERENCIA DELIBERADA CON NODE, la pestaña de pendientes y la tarjeta de tráfico de la Colmena:
//! `index.html`, `panel.js` y `panel.css` las llevan y se editaron en el oráculo.

mod comun;

use comun::armado::Armado;
use comun::congelado::cargar_bases;
use comun::herramientas::{con_variables, UnCubo};
use comun::rest::pedir;
use comun::rest::{enviar, servir, Recibida};
use comun::{dir_temporal, LimpiezaAlPasar};
use engram_motor::config::Config;
use engram_motor::demonio::Documentos;
use engram_motor::json::{escribir, leer, Objeto, Valor};
use std::sync::Arc;

/// Claves cuyo valor depende del reloj o de la máquina: se comparan por presencia, no por valor.
const VOLATILES: &[&str] = &[
    "timestamp",
    "created_at",
    "updated_at",
    "created_at_iso",
    "updated_at_iso",
    "newest",
    "newest_iso",
    "envPath",
];

/// ¿Empieza `b` por una marca `AAAA-MM-DDThh:mm:ss.mmmZ`?
fn es_marca_iso(b: &[u8]) -> bool {
    const FORMA: &[u8; 24] = b"dddd-dd-ddTdd:dd:dd.dddZ";
    b.len() >= FORMA.len()
        && FORMA.iter().zip(b).all(|(f, c)| match f {
            b'd' => c.is_ascii_digit(),
            otro => otro == c,
        })
}

/// Sustituye toda marca ISO que aparezca dentro de un texto (p. ej. «Preferencia guardada <ISO>»):
/// el REST de Rust usa el reloj real y Node el congelado del oráculo.
fn sin_marcas_iso(t: &str) -> String {
    let mut fuera = String::with_capacity(t.len());
    let mut i = 0;
    while i < t.len() {
        if t.is_char_boundary(i) && es_marca_iso(&t.as_bytes()[i..]) {
            fuera.push_str("<iso>");
            i += 24;
        } else {
            let c = t[i..].chars().next().unwrap();
            fuera.push(c);
            i += c.len_utf8();
        }
    }
    fuera
}

/// Sustituye por un marcador el valor de las claves volátiles, en todo el árbol.
fn enmascarar(v: &Valor) -> Valor {
    match v {
        Valor::Objeto(o) => Valor::Objeto(Objeto::desde_pares(
            o.iter()
                .map(|(k, x)| {
                    let valor = if VOLATILES.contains(&k) && !x.es_nulo() {
                        Valor::Texto("<volatil>".to_string())
                    } else {
                        enmascarar(x)
                    };
                    (k.to_string(), valor)
                })
                .collect(),
        )),
        Valor::Lista(l) => Valor::Lista(l.iter().map(enmascarar).collect()),
        Valor::Texto(t) => Valor::Texto(sin_marcas_iso(t)),
        otro => otro.clone(),
    }
}

/// Tabla única de textos que Rust dice distinto de Node (la misma que usan las pruebas del motor).
#[expect(
    dead_code,
    reason = "cada sitio que incluye la tabla usa solo una de sus dos funciones"
)]
#[path = "../src/herramientas/diferencial/textos.rs"]
mod textos;

/// [`normalizar`] del cuerpo de NODE llevado antes a la forma de Rust donde hay divergencia
/// declarada (el catálogo sin las claves retiradas y los textos de la tabla única).
fn normalizar_de_node(cuerpo: &str) -> String {
    match leer(cuerpo) {
        Ok(mut v) => {
            engram_motor::catalogo::retiradas::a_forma_de_rust(
                &mut v,
                &textos::a_texto_de_catalogo,
            );
            escribir(&enmascarar(&v)).unwrap()
        }
        Err(_) => normalizar(cuerpo),
    }
}

/// [`normalizar`] del cuerpo de RUST sin las entradas del catálogo que Node no tenía (decisión 27,
/// `catalogo::retiradas::CLAVES_NUEVAS`).
fn normalizar_de_rust(cuerpo: &str) -> String {
    match leer(cuerpo) {
        Ok(mut v) => {
            engram_motor::catalogo::retiradas::sin_claves_nuevas(&mut v);
            escribir(&enmascarar(&v)).unwrap()
        }
        Err(_) => normalizar(cuerpo),
    }
}

/// Cuerpo normalizado: JSON enmascarado y reescrito, o el texto con los saltos de línea en `\n` si no
/// es JSON. Los estáticos del panel se sirven tal como están en la copia de trabajo, cuyos saltos los
/// decide `core.autocrlf` de cada máquina: el oráculo congelado los trae de la que lo grabó.
fn normalizar(cuerpo: &str) -> String {
    match leer(cuerpo) {
        Ok(v) => escribir(&enmascarar(&v)).unwrap(),
        Err(_) => cuerpo.replace("\r\n", "\n"),
    }
}

/// Cabeceras que el contrato fija (las mismas que guarda el oráculo), con el puerto como `{P}`.
fn cabeceras_del_contrato(r: &Recibida, puerto: u16) -> Vec<(String, String)> {
    const NOMBRES: &[&str] = &[
        "content-type",
        "vary",
        "access-control-allow-origin",
        "access-control-allow-methods",
        "access-control-allow-headers",
    ];
    NOMBRES
        .iter()
        .filter_map(|n| {
            r.cabecera(n)
                .map(|v| ((*n).to_string(), v.replace(&puerto.to_string(), "{P}")))
        })
        .collect()
}

/// Divergencia conocida y deliberada entre Node y Rust: la petición (por nombre), por qué difiere
/// y la comprobación de lo que Rust responde en su lugar (el valor de Node lo fija el oráculo).
struct Divergencia {
    nombre: &'static str,
    motivo: &'static str,
    rust: fn(&Recibida) -> bool,
}

/// El cuerpo de `r` como JSON.
fn cuerpo_json(r: &Recibida) -> Valor {
    leer(&r.texto()).unwrap()
}

/// `GET /api/daemon/status`: el demonio de Rust se conoce a sí mismo (Node, sin proveedor, `null`).
fn demonio_se_conoce(r: &Recibida) -> bool {
    r.estado == 200 && matches!(cuerpo_json(r).campo("daemon"), Some(Valor::Objeto(_)))
}

/// `GET /api/doctor`: informe propio del motor y bandera `cached` según sea la 1.ª o la 2.ª vez.
fn doctor_con_cache(r: &Recibida, esperada: bool) -> bool {
    let v = cuerpo_json(r);
    r.estado == 200
        && matches!(v.campo("doctor"), Some(Valor::Objeto(_)))
        && v.campo("cached") == Some(&Valor::Booleano(esperada))
}

/// Catálogo de divergencias deliberadas, cada una con su motivo.
const DIVERGENCIAS: &[Divergencia] = &[
    Divergencia {
        nombre: "daemon",
        motivo: "el REST vive dentro del demonio y devuelve su foto; Node sin proveedor devuelve {daemon:null}",
        rust: demonio_se_conoce,
    },
    Divergencia {
        nombre: "doctor",
        motivo: "el informe es el del doctor de Rust (D-165), no el del proceso de Node que el oráculo sustituye",
        rust: |r| doctor_con_cache(r, false),
    },
    Divergencia {
        nombre: "doctor otra vez",
        motivo: "el informe es el del doctor de Rust (D-165); la caché de 5 minutos sí se comporta igual",
        rust: |r| doctor_con_cache(r, true),
    },
    Divergencia {
        nombre: "estático mayúsculas",
        motivo: "el estático de Rust casa por igualdad exacta; Node en Windows lee del disco, que no distingue mayúsculas (en Linux también daría 404)",
        rust: |r| r.estado == 404,
    },
    Divergencia {
        nombre: "host ausente",
        motivo: "ambos dan 400, pero el cuerpo de Node es vacío y el de Rust un texto de error",
        rust: |r| r.estado == 400,
    },
    Divergencia {
        nombre: "objetivo absoluto",
        motivo: "Rust solo admite la forma de origen (`/ruta`); Node acepta `http://host/ruta` y enruta por su ruta",
        rust: |r| r.estado == 400,
    },
    Divergencia {
        nombre: "objetivo asterisco",
        motivo: "Rust solo admite la forma de origen; Node contesta 204 al `OPTIONS *`",
        rust: |r| r.estado == 400,
    },
    Divergencia {
        nombre: "método en minúsculas",
        motivo: "Node rechaza el método con 400 en su analizador; Rust lo toma como un método desconocido y da 404",
        rust: |r| r.estado == 404,
    },
    Divergencia {
        nombre: "connect",
        motivo: "Node cierra la conexión sin contestar a `CONNECT`; Rust lo trata como un método sin ruta (404)",
        rust: |r| r.estado == 404,
    },
    Divergencia {
        nombre: "ruta con doble barra inicial",
        motivo: "Node interpreta `//mcp/stats` como un URL con host `mcp` y enruta `/stats` (rareza del analizador); Rust enruta la ruta tal cual y la nombra en el 404",
        rust: |r| r.estado == 404 && r.texto().contains("GET //mcp/stats"),
    },
    Divergencia {
        nombre: "ruta con fragmento",
        motivo: "Node corta el `#fragmento` (que ningún cliente envía en una petición); Rust lo deja en la ruta y da 404",
        rust: |r| r.estado == 404,
    },
];

/// `crudo` con `Authorization: Bearer <sesión>` justo tras la línea de petición. Un texto sin salto
/// de línea (ninguno del oráculo) se deja tal cual.
fn con_sesion(crudo: &str, sesion: &str) -> String {
    match crudo.split_once("\r\n") {
        Some((linea, resto)) => format!("{linea}\r\nAuthorization: Bearer {sesion}\r\n{resto}"),
        None => crudo.to_string(),
    }
}

/// Texto del cuerpo de una respuesta (los estáticos son UTF-8).
fn texto(r: &Recibida) -> String {
    r.texto()
}

#[test]
fn el_rest_responde_como_el_de_node() {
    let dir = dir_temporal("rest-diferencial");
    // Se borra solo si la prueba pasa: al fallar queda el rastro (la base reconstruida).
    let _limpieza = LimpiezaAlPasar(dir.clone());
    let referencia = cargar_bases("rest_diferencial_node.json", &dir);
    let entorno: Vec<(String, String)> = referencia
        .campo("cabecera")
        .and_then(|c| c.campo("entorno"))
        .and_then(Valor::como_objeto)
        .unwrap()
        .iter()
        .map(|(k, v)| (k.to_string(), v.como_texto().unwrap().to_string()))
        .collect();

    // La misma base inicial y el mismo `.env` que tuvo Node.
    let mut a = Armado::nuevo("rest-diferencial-demonio");
    std::fs::copy(dir.join("rest-inicial.db"), &a.bd).unwrap();
    let env_inicial = referencia
        .campo("cabecera")
        .and_then(|c| c.campo("env_inicial"))
        .and_then(Valor::como_texto)
        .unwrap();
    std::fs::write(a.dir.join(".env"), env_inicial).unwrap();
    // El hogar del espejo es el que ya usó Node (viaja en `entorno`): así el valor que `/api/env`
    // lista para esas variables es idéntico por construcción, y el espejo se escribe en una carpeta
    // temporal propia, nunca en el `~/.claude` real.
    let hogar = entorno
        .iter()
        .find(|(k, _)| k == "ENGRAM_PREFS_MIRROR_HOME")
        .map(|(_, v)| std::path::PathBuf::from(v))
        .unwrap();
    std::fs::create_dir_all(hogar.join(".claude")).unwrap();
    let extra: Vec<(&str, &str)> = entorno
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    // `/api/env` enseña también las variables que Node no tuvo. Ninguna petición de aquí escribe en el
    // registro del canario, así que quitar el del montaje no ensucia el de la raíz.
    a.config = Config::desde_pares(
        a.config
            .variables()
            .filter(|(k, _)| *k != "ENGRAM_HOOK_LOG"),
    );
    a.config = con_variables(&a.config, &extra);
    a.arrancar_con(|o| o.documentos = Documentos(Arc::new(UnCubo)));
    let s = servir(&a);
    let puerto = s.puerto();

    let pasos = referencia
        .campo("pasos")
        .and_then(Valor::como_lista)
        .unwrap();
    let (mut fallos, mut catalogadas) = (Vec::new(), 0usize);
    for paso in pasos {
        // Dos altas seguidas en el mismo milisegundo empatarían en `updated_at` y el orden entre
        // ellas quedaría a merced del motor; 2 ms entre pasos las separan siempre y la prueba
        // compara el orden de la fecha, no un desempate (el del almacén lleva su propia prueba).
        std::thread::sleep(std::time::Duration::from_millis(2));
        let nombre = paso.campo("nombre").and_then(Valor::como_texto).unwrap();
        let crudo = paso.campo("crudo").and_then(Valor::como_texto).unwrap();
        let crudo = con_sesion(&crudo.replace("{P}", &puerto.to_string()), &s.sesion);
        let r = enviar(&s, crudo.as_bytes());
        let divergencia = DIVERGENCIAS.iter().find(|d| d.nombre == nombre);
        if let Some(d) = divergencia {
            // Lo catalogado se exige AL REVÉS: Rust debe hacer exactamente lo anotado, y Node
            // distinto (si coincidieran, la entrada sobra y es una mentira en el catálogo).
            catalogadas += 1;
            let node_estado = paso.campo("estado").and_then(Valor::como_numero).unwrap() as u16;
            let node_cuerpo = paso.campo("cuerpo").and_then(Valor::como_texto).unwrap();
            if node_estado == r.estado
                && normalizar(&node_cuerpo.replace("{P}", &puerto.to_string()))
                    == normalizar(&texto(&r))
            {
                fallos.push(format!(
                    "{nombre}: figura como divergencia ({}) pero Rust y Node responden igual",
                    d.motivo
                ));
            }
            if !(d.rust)(&r) {
                fallos.push(format!(
                    "{nombre}: la divergencia catalogada ({}) ya no es la que hace Rust: {} {:?}",
                    d.motivo,
                    r.estado,
                    texto(&r)
                ));
            }
            continue;
        }
        let esperado_estado = paso.campo("estado").and_then(Valor::como_numero).unwrap() as u16;
        let esperadas: Vec<(String, String)> = paso
            .campo("cabeceras")
            .and_then(Valor::como_objeto)
            .unwrap()
            .iter()
            .map(|(k, v)| (k.to_string(), v.como_texto().unwrap().to_string()))
            .collect();
        let esperado_cuerpo = paso
            .campo("cuerpo")
            .and_then(Valor::como_texto)
            .unwrap()
            .replace("{P}", &puerto.to_string());
        let (e, g) = (
            normalizar_de_node(&esperado_cuerpo),
            normalizar_de_rust(&texto(&r)),
        );
        let mut diferencias = Vec::new();
        if r.estado != esperado_estado {
            diferencias.push(format!("estado Rust {} / Node {esperado_estado}", r.estado));
        }
        let reales = cabeceras_del_contrato(&r, puerto);
        if reales != esperadas {
            diferencias.push(format!("cabeceras Rust {reales:?} / Node {esperadas:?}"));
        }
        if e != g {
            let i = e.chars().zip(g.chars()).take_while(|(x, y)| x == y).count();
            let trozo = |t: &str| {
                t.chars()
                    .skip(i.saturating_sub(60))
                    .take(160)
                    .collect::<String>()
            };
            diferencias.push(format!(
                "cuerpo difiere en el carácter {i}\n    Rust: {:?}\n    Node: {:?}",
                trozo(&g),
                trozo(&e)
            ));
        }
        if !diferencias.is_empty() {
            fallos.push(format!("{nombre}: {}", diferencias.join("; ")));
        }
    }
    assert!(
        fallos.is_empty(),
        "{} de {} peticiones difieren ({catalogadas} catalogadas):\n{}",
        fallos.len(),
        pasos.len(),
        fallos.join("\n")
    );
}

/// Las seis rutas `POST /mcp/{recall,remember,mark_useful,forget,supersede,correct}` NO se portan
/// (decisión pendiente del dueño) y por eso no se mandan a Node en el diferencial:
/// el fallo R-1 de Node las convierte en una caída del proceso con una petición vacía o inválida,
/// y las válidas mutan el corpus por una vía que Rust no tiene. Aquí se fija lo que Rust hace en
/// su lugar: 404 JSON para TODA petición (vacía, inválida, `null`, válida) y el servicio sigue en
/// pie después, es decir, R-1 NO se replica.
#[test]
fn las_seis_rutas_sin_portar_dan_404_y_ninguna_peticion_tumba_el_servicio() {
    let mut a = Armado::nuevo("rest-sin-portar");
    a.arrancar_con(|o| o.documentos = Documentos(Arc::new(UnCubo)));
    let s = servir(&a);
    let cuerpos = ["", "{no es json", "null", "[]", r#"{"memoryId":999999}"#];
    for ruta in [
        "recall",
        "remember",
        "mark_useful",
        "forget",
        "supersede",
        "correct",
    ] {
        for cuerpo in cuerpos {
            let r = pedir(&s, "POST", &format!("/mcp/{ruta}"), "", Some(cuerpo));
            assert_eq!(r.estado, 404, "{ruta} con {cuerpo:?}");
            assert_eq!(
                cuerpo_json(&r).campo("error").and_then(Valor::como_texto),
                Some(format!("No encontrado: POST /mcp/{ruta}").as_str()),
                "{ruta}"
            );
        }
        // El servicio sigue vivo tras cada ráfaga.
        assert_eq!(pedir(&s, "GET", "/mcp/health", "", None).estado, 200);
    }
}
