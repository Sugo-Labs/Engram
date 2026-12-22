//! Prueba DIFERENCIAL de `catalogo` contra `src/env-catalog.js`, `src/config/HookConfig.js` y
//! `src/env-service.js` de Node (importados en solo lectura): los datos normalizados (las 135
//! entradas, grupos, tipos y niveles, y el esquema de los 24 diales), la resolución de los
//! diales con sus errores, los interruptores, el enmascarado y la validación de valores, y el
//! servicio del `.env` (listar y aplicar sobre ficheros reales en carpetas temporales, con el
//! texto resultante comparado). Casos fijos de cada rama y miles al azar de semilla fija.
//!
//! Oráculo CONGELADO: `tests/datos/catalogo_diferencial_node.json`, grabado el 2026-12-10 con
//! `congelar_llamadas.mjs` (Node 24) a partir de las entradas de esta misma prueba (semilla fija).
//! Los casos del servicio del `.env` viajan con la carpeta como árbol y la marca `{{RAIZ}}`; las
//! respuestas enormes (la resolución de los diales y el servicio) se guardan como huellas de 64 bits
//! por caso (`evaluar_huellas`), no enteras: ante una diferencia la prueba dice QUÉ caso falla y lo
//! propio, pero no lo que dijo Node. Ya no lanza `node`; tras borrarlo el JSON se mantiene como los
//! vectores del instalador (D-369): se edita a propósito revisando el diff. Plataforma:
//! independiente.
//!
//! D-732: Rust retiró las entradas sin lector (las de `catalogo::retiradas`; en la 5.2.0 salen también
//! `ENGRAM_DISABLE_TOPIC_NOTICE` y `ENGRAM_DISABLE_PENDING_HARVEST_NOTICE`, porque los avisos de
//! topics y de cosecha salieron del arranque y los enseña `engram verificar`, y los umbrales y la ventana
//! y el interruptor del aviso de higiene por tamaño de contexto, que dejó de existir) y cambió tres textos
//! que mandaban a `npm`. Las pruebas
//! corren la lógica de Rust sobre el catálogo que tenía Node (`env_catalog_node.json`, congelado) y
//! una aparte fija que el de Rust es ese menos lo declarado en `catalogo::retiradas`.

mod comun;

const ORACULO: &str = "catalogo_diferencial_node.json";

use comun::congelado::{evaluar_huellas, evaluar_modulo, huella_de_valor};
use comun::{dir_temporal, Azar};
use engram_motor::catalogo::diales::{esquema, resolver, TipoDial};
use engram_motor::catalogo::retiradas::{a_forma_de_rust, catalogo_de_node};
use engram_motor::catalogo::servicio::{aplicar_env_en, listar_env_en};
use engram_motor::catalogo::valores::{
    enmascarar, interpretar_bool, interpretar_triestado, validar_valor,
};
use engram_motor::catalogo::{catalogo, Catalogo};
use engram_motor::config::Config;
use engram_motor::error::ErrorServicioEnv;
use engram_motor::json::{Objeto, Valor};
use std::collections::HashMap;

fn t(s: &str) -> Valor {
    Valor::Texto(s.to_string())
}
fn n(x: f64) -> Valor {
    Valor::Numero(x)
}
fn b(x: bool) -> Valor {
    Valor::Booleano(x)
}
fn obj(pares: Vec<(&str, Valor)>) -> Valor {
    Valor::Objeto(Objeto::desde_pares(
        pares.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
    ))
}
fn lista<I: IntoIterator<Item = Valor>>(v: I) -> Valor {
    Valor::Lista(v.into_iter().collect())
}

/// Forma canónica: claves de objeto ordenadas, para que el orden de inserción (que no es
/// contractual en la proyección) no cuente como diferencia.
fn canon(v: &Valor) -> Valor {
    match v {
        Valor::Lista(l) => Valor::Lista(l.iter().map(canon).collect()),
        Valor::Objeto(o) => {
            let mut pares: Vec<(String, Valor)> =
                o.iter().map(|(k, x)| (k.to_string(), canon(x))).collect();
            pares.sort_by(|a, b| a.0.cmp(&b.0));
            // Se construye por `insertar` en orden: `desde_pares` ya pone los índices primero.
            Valor::Objeto(Objeto::desde_pares(pares))
        }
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

/// El catálogo que tenía Node (D-732): la lógica de Rust se compara con la de Node sobre LOS MISMOS
/// datos; que el catálogo de Rust es el de Node menos las claves retiradas y con los textos de la
/// tabla única lo fija `los_datos_normalizados_son_los_de_node`.
fn catalogo_node() -> Result<Catalogo, String> {
    let ruta =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/datos/env_catalog_node.json");
    let texto = std::fs::read_to_string(&ruta)
        .map_err(|e| format!("falta el catálogo congelado {}: {e}", ruta.display()))?;
    catalogo_de_node(&texto).map_err(|e| e.to_string())
}

fn caso_unico() -> Valor {
    lista([Valor::Nulo])
}

#[test]
fn los_datos_normalizados_son_los_de_node() {
    let c = catalogo_node().unwrap();
    let nodo = evaluar_modulo(
        ORACULO,
        "src/env-catalog.js",
        "return { entradas: m.ENV_CATALOG, grupos: m.GRUPOS, tipos: m.TIPOS, niveles: m.NIVELES_EDICION };",
        &caso_unico(),
    );
    let nodo = &nodo.como_lista().unwrap()[0];
    let esperado = obj(vec![
        ("entradas", lista(c.entradas.iter().map(|e| e.a_valor()))),
        ("grupos", lista(c.grupos.iter().map(|s| t(s)))),
        ("tipos", lista(c.tipos.iter().map(|s| t(s)))),
        ("niveles", lista(c.niveles_edicion.iter().map(|s| t(s)))),
    ]);
    // El orden de las ENTRADAS sí es contractual (grupo y luego declaración): la lista se
    // compara en orden; solo las claves de cada objeto se canonizan.
    assert_eq!(canon(nodo), canon(&esperado));
    assert_eq!(c.entradas.len(), 135);
    // D-732: el catálogo de Rust es el de Node sin las diecisiete claves sin lector y con los textos de
    // la tabla única, y nada más.
    let mut de_node = nodo.clone();
    a_forma_de_rust(&mut de_node, &textos::a_texto_de_catalogo);
    let rust = catalogo().unwrap();
    let mut propio = obj(vec![
        ("entradas", lista(rust.entradas.iter().map(|e| e.a_valor()))),
        ("grupos", lista(rust.grupos.iter().map(|s| t(s)))),
        ("tipos", lista(rust.tipos.iter().map(|s| t(s)))),
        ("niveles", lista(rust.niveles_edicion.iter().map(|s| t(s)))),
    ]);
    // Y las nueve que Node no tenía (las ocho de la decisión 27 y la del freno de las capas), se
    // quitan del lado de Rust.
    assert!(engram_motor::catalogo::retiradas::sin_claves_nuevas(
        &mut propio
    ));
    assert_eq!(canon(&de_node), canon(&propio));
    assert_eq!(rust.entradas.len(), 127);
}

#[test]
fn el_esquema_de_los_diales_es_el_de_node() {
    let nodo = evaluar_modulo(
        ORACULO,
        "src/config/HookConfig.js",
        "return m.getSchema();",
        &caso_unico(),
    );
    let propio = lista(esquema().unwrap().iter().map(|p| {
        let mut pares = vec![
            ("name", t(&p.nombre)),
            ("envKey", t(&p.clave_env)),
            (
                "type",
                t(match p.tipo {
                    TipoDial::Int => "int",
                    TipoDial::Float => "float",
                    TipoDial::Texto => "string",
                    TipoDial::Booleano => "boolean",
                }),
            ),
            ("default", p.por_defecto.clone()),
            ("description", t(&p.descripcion)),
            ("reason", t(&p.motivo)),
        ];
        if let Some(x) = p.minimo {
            pares.push(("min", n(x)));
        }
        if let Some(x) = p.maximo {
            pares.push(("max", n(x)));
        }
        if let Some(l) = &p.permitidos {
            pares.push(("allowed", lista(l.iter().map(|s| t(s)))));
        }
        if let Some(i) = &p.incidencia {
            pares.push(("issue", t(i)));
        }
        obj(pares)
    }));
    assert_eq!(canon(&nodo.como_lista().unwrap()[0]), canon(&propio));
}

fn valores_de_dial(a: &mut Azar, tipo: TipoDial) -> String {
    let pool: &[&str] = match tipo {
        TipoDial::Int => &[
            "5",
            "10",
            "50",
            "51",
            "0",
            "-1",
            "1e3",
            "12abc",
            "abc",
            "",
            " 7",
            "7 ",
            "+3",
            "99999999999999999999",
            "3.9",
            "365",
            "9000",
            "999",
            "1000",
        ],
        TipoDial::Float => &[
            "0.5", "1", "1.5", "-0.1", ".5", "0.9x", "abc", "", "1e-2", "0.78", "0.04", "0.2",
            "0.21", "Infinity", "0.0",
        ],
        TipoDial::Booleano => &[
            "0", "1", "true", "false", "TRUE", "False", "yes", "", " 1", "0 ", "2",
        ],
        TipoDial::Texto => &[
            "similarity",
            "created_at_desc",
            "created_at_asc",
            "updated_at_desc",
            "otro",
            "",
            "SIMILARITY",
        ],
    };
    a.elegir(pool).to_string()
}

#[test]
fn resolver_los_diales_igual_que_node() {
    let esq = esquema().unwrap();
    let mut a = Azar::new(0xD1A1_E500);
    let mut entornos: Vec<HashMap<String, String>> = vec![HashMap::new()];
    for _ in 0..6000 {
        let mut e = HashMap::new();
        for p in esq {
            if a.chance(15) {
                e.insert(p.clave_env.clone(), valores_de_dial(&mut a, p.tipo));
            }
        }
        entornos.push(e);
    }
    let casos = lista(entornos.iter().map(|e| {
        let mut ks: Vec<&String> = e.keys().collect();
        ks.sort();
        obj(ks.into_iter().map(|k| (k.as_str(), t(&e[k]))).collect())
    }));
    // Huellas: la respuesta entera (6001 resoluciones de todos los diales) pesa unos 39 MB.
    let nodo = evaluar_huellas(
        ORACULO,
        Some("src/config/HookConfig.js"),
        "try { return { ok: m.resolve(caso) }; } catch (e) { return { err: e.message, nombre: e.name }; }",
        &casos,
        &[],
        None,
    );
    assert_eq!(nodo.len(), entornos.len());
    let mut con_error = 0;
    for (e, esperado) in entornos.iter().zip(nodo.iter()) {
        let propio = match resolver(|c| e.get(c).cloned()) {
            Ok(o) => obj(vec![("ok", Valor::Objeto(o))]),
            Err(err) => {
                con_error += 1;
                let nombre = match err {
                    engram_motor::catalogo::diales::ErrorDial::Rango { .. } => "RangeError",
                    _ => "TypeError",
                };
                obj(vec![("err", t(&err.to_string())), ("nombre", t(nombre))])
            }
        };
        assert_eq!(
            &huella_de_valor(&propio),
            esperado,
            "entorno {e:?}: la resolución propia {propio:?} no tiene la huella de la de Node"
        );
    }
    // Sanidad: hubo de las dos clases (si no, la prueba no distinguiría nada).
    assert!(
        con_error > 500 && con_error < nodo.len() - 500,
        "{con_error}"
    );
}

const CRUDOS: &[&str] = &[
    "",
    " ",
    "1",
    "0",
    "true",
    "FALSE",
    "False",
    " TRUE ",
    "yes",
    "12",
    "-5",
    "1,5",
    "1.5",
    ".5",
    "1.",
    "abc",
    "99999999999999999999",
    "0x10",
    "a\nb",
    "línea\r\nx",
    "ñandú",
    " 7 ",
    "12345678",
    "123456789",
    "abcdefghijk",
    "ñandúñandú",
    "-",
    ",5",
    "--1",
    "1e3",
    "\u{feff}1",
    "\u{a0}0",
    "sk-abcdef123456",
    "x",
    "replace",
    "rrf",
    "cpu",
    "auto",
    "off",
];

fn valor_azar(a: &mut Azar, entrada_min_max: (Option<f64>, Option<f64>)) -> Valor {
    match a.hasta(12) {
        0 => Valor::Nulo,
        1 => b(a.chance(50)),
        2 => n([3.0, 1.5, -0.0, 1e21, 0.0, 100.0, 65535.0][a.hasta(7)]),
        3 => lista([n(1.0), Valor::Nulo, t("x")]),
        4 => obj(vec![]),
        5 => {
            // En torno a los límites declarados.
            let base = entrada_min_max.0.unwrap_or(0.0);
            let tope = entrada_min_max.1.unwrap_or(10.0);
            t(&engram_motor::json::numero_a_texto(
                [base - 1.0, base, tope, tope + 1.0][a.hasta(4)],
            ))
        }
        _ => t(a.elegir(CRUDOS)),
    }
}

#[test]
fn valores_interruptores_y_mascaras_igual_que_node() {
    let cat = catalogo_node().unwrap();
    let mut a = Azar::new(0x7A10_0001);
    let mut casos: Vec<Valor> = Vec::new();
    let mut propios: Vec<Valor> = Vec::new();
    // Cada entrada del catálogo con valores propios y valores al azar.
    for e in cat.entradas.iter() {
        for _ in 0..40 {
            let mut valor = valor_azar(&mut a, (e.minimo, e.maximo));
            if let Some(vs) = &e.valores_enum {
                if a.chance(60) {
                    valor = t(a.elegir(vs));
                }
            }
            let crudo = if a.chance(15) {
                Valor::Nulo
            } else {
                t(a.elegir(CRUDOS))
            };
            let por_defecto = a.chance(50);
            casos.push(obj(vec![
                ("key", t(&e.clave)),
                ("valor", valor.clone()),
                ("crudo", crudo.clone()),
                ("def", b(por_defecto)),
            ]));
            let crudo_s = crudo.como_texto();
            let validado = match validar_valor(e, &valor) {
                Ok(v) => obj(vec![
                    ("ok", b(true)),
                    ("valor", v.map_or(Valor::Nulo, |s| t(&s))),
                ]),
                Err(err) => obj(vec![("ok", b(false)), ("error", t(&err.mensaje))]),
            };
            propios.push(obj(vec![
                ("bool", b(interpretar_bool(crudo_s, por_defecto))),
                ("tri", interpretar_triestado(crudo_s).map_or(Valor::Nulo, b)),
                (
                    "mask",
                    enmascarar(crudo_s).map_or(Valor::Nulo, Valor::Texto),
                ),
                ("val", validado),
            ]));
        }
    }
    let nodo = evaluar_modulo(
        ORACULO,
        "src/env-catalog.js",
        "const e = m.buscarEntrada(caso.key); const c = caso.crudo; \
         return { bool: m.interpretarBool(c, caso.def), tri: m.interpretarTriestado(c), \
         mask: m.enmascarar(c), val: m.validarValor(e, caso.valor) };",
        &lista(casos),
    );
    // `validarValor` devuelve `{ok:true, valor}` con `valor` ausente cuando es null? No: lo
    // devuelve siempre (null o texto); `error` solo en el fallo.
    let nodo = nodo.como_lista().unwrap();
    assert_eq!(nodo.len(), propios.len());
    let mut rechazos = 0;
    let mut aceptados = 0;
    for (i, (p, x)) in propios.iter().zip(nodo.iter()).enumerate() {
        assert_eq!(p, x, "caso {i}");
        if p.campo("val").and_then(|v| v.campo("ok")) == Some(&b(true)) {
            aceptados += 1;
        } else {
            rechazos += 1;
        }
    }
    assert!(aceptados > 500 && rechazos > 500, "{aceptados}/{rechazos}");
}

const CLAVES_AJENAS: &[&str] = &["NO_EXISTE", "ENGRAM_", "engram_reranker", "PATH"];
const VALORES_ENV: &[&str] = &[
    "1",
    "0",
    "true",
    "x",
    "",
    "5",
    "\"c o m\"",
    "C:\\ruta",
    "cpu",
];

fn texto_env_azar(a: &mut Azar, claves: &[&str]) -> String {
    let eol = if a.chance(25) { "\r\n" } else { "\n" };
    let mut s = String::new();
    for _ in 0..a.hasta(9) {
        let k = if a.chance(10) {
            *a.elegir(CLAVES_AJENAS)
        } else {
            *a.elegir(claves)
        };
        let v = *a.elegir(VALORES_ENV);
        let linea = match a.hasta(6) {
            0 => format!("# {k}={v}"),
            1 => format!("#{k}={v}"),
            2 => format!("{k} = {v}"),
            3 => "# comentario libre".to_string(),
            4 => String::new(),
            _ => format!("{k}={v}"),
        };
        s.push_str(&linea);
        s.push_str(eol);
    }
    if a.chance(20) {
        s.pop();
    }
    s
}

/// Quita la marca de tiempo del banner del panel: Node pone su `Date.now()` y Rust el suyo.
fn sin_hora(texto: &str) -> String {
    let mut salida = String::new();
    let mut resto = texto;
    while let Some(i) = resto.find("desde el panel (") {
        let fin_cabecera = i + "desde el panel (".len();
        salida.push_str(&resto[..fin_cabecera]);
        resto = &resto[fin_cabecera..];
        let cierre = resto.find(')').unwrap_or(resto.len());
        salida.push_str("<hora>");
        resto = &resto[cierre..];
    }
    salida.push_str(resto);
    salida
}

/// Reduce `antes.envPath` de un resultado al nombre del fichero: el resto de la ruta es la carpeta
/// temporal de quien ejecute, distinta en cada máquina y, en el oráculo congelado, irreproducible.
fn envpath_a_nombre(v: &mut Valor) {
    let Valor::Objeto(raiz) = v else { return };
    if let Some(Valor::Objeto(antes)) = raiz.obtener_mut("antes") {
        if let Some(Valor::Texto(ruta)) = antes.obtener_mut("envPath") {
            *ruta = ruta
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or_default()
                .to_string();
        }
    }
}

#[test]
fn servicio_listar_y_aplicar_igual_que_node() {
    let cat = catalogo_node().unwrap();
    let claves: Vec<&str> = cat.entradas.iter().map(|e| e.clave.as_str()).collect();
    let mut a = Azar::new(0x5E21_C100);
    let raiz = dir_temporal("servicio-env");

    struct Caso {
        ruta: std::path::PathBuf,
        texto: String,
        existe: bool,
        entorno: Vec<(String, String)>,
        peticion: Valor,
    }
    let mut casos: Vec<Caso> = Vec::new();
    for i in 0..400 {
        let texto = texto_env_azar(&mut a, &claves);
        let mut entorno = Vec::new();
        for k in &claves {
            if a.chance(8) {
                entorno.push((k.to_string(), a.elegir(VALORES_ENV).to_string()));
            }
        }
        // La petición: casi siempre una clave real editable o no, a veces una ajena o ausente.
        let e = &cat.entradas[a.hasta(cat.entradas.len())];
        let mut pares: Vec<(&str, Valor)> = Vec::new();
        match a.hasta(12) {
            0 => {}
            1 => pares.push(("key", t(""))),
            2 => pares.push(("key", t(a.elegir(CLAVES_AJENAS)))),
            3 => pares.push(("key", n(3.0))),
            _ => pares.push(("key", t(&e.clave))),
        }
        match a.hasta(8) {
            0 => {}
            1 => pares.push(("value", Valor::Nulo)),
            2 => pares.push(("value", b(a.chance(50)))),
            3 => {
                if let Some(vs) = &e.valores_enum {
                    pares.push(("value", t(a.elegir(vs))));
                } else {
                    pares.push(("value", t("1")));
                }
            }
            _ => pares.push(("value", t(a.elegir(CRUDOS)))),
        }
        let peticion = if a.chance(3) { Valor::Nulo } else { obj(pares) };
        casos.push(Caso {
            ruta: raiz.join(format!("c{i}.env")),
            existe: !a.chance(12),
            texto,
            entorno,
            peticion,
        });
    }

    let casos_node = lista(casos.iter().map(|c| {
        // `\0` cuando el texto es "sin fichero": se prueba también el `.env` ausente.
        obj(vec![
            ("ruta", t(c.ruta.to_str().unwrap())),
            ("texto", t(&c.texto)),
            (
                "env",
                obj(c.entorno.iter().map(|(k, v)| (k.as_str(), t(v))).collect()),
            ),
            ("peticion", c.peticion.clone()),
            ("existe", b(c.existe)),
        ])
    }));
    // Huellas: la respuesta entera (el listado de todo el catálogo por caso) pesa unos 39 MB. Para poder
    // reducirla el guion ya entrega lo que la prueba compara: sin la hora que Node escribe en el
    // texto, con la ruta reducida a su nombre (una huella no admite la marca de ruta) y con las claves
    // ordenadas (la forma de `canon`).
    let nodo = evaluar_huellas(
        ORACULO,
        Some("src/env-service.js"),
        "if (caso.existe) fs.writeFileSync(caso.ruta, caso.texto); \
         const antes = m.listarEnv(caso.ruta, caso.env); \
         let res; \
         try { res = { ok: m.aplicarEnv(caso.ruta, caso.peticion, caso.env) }; } \
         catch (e) { res = { err: e.message, status: e.status ?? null, politica: e.name === 'ErrorEnv' }; } \
         let despues = fs.existsSync(caso.ruta) ? fs.readFileSync(caso.ruta, 'utf8') : null; \
         if (despues !== null) despues = despues.replace(/(desde el panel \\()[^)]*/g, '$1<hora>'); \
         antes.envPath = path.basename(antes.envPath); \
         const canon = (v) => Array.isArray(v) ? v.map(canon) : (v !== null && typeof v === 'object') ? Object.fromEntries(Object.keys(v).sort().map((k) => [k, canon(v[k])])) : v; \
         return canon({ antes, res, despues });",
        &casos_node,
        &[],
        Some(&raiz),
    );
    assert_eq!(nodo.len(), casos.len());

    let mut politicas = 0;
    let mut escrituras = 0;
    for (c, esperado) in casos.iter().zip(&nodo) {
        let _ = std::fs::remove_file(&c.ruta);
        if c.existe {
            std::fs::write(&c.ruta, &c.texto).unwrap();
        }
        let config = Config::desde_pares(c.entorno.clone());
        let antes = listar_env_en(&cat, &c.ruta, &config).unwrap();
        let res = match aplicar_env_en(&cat, &c.ruta, &c.peticion, &config) {
            Ok(v) => {
                escrituras += 1;
                obj(vec![("ok", v)])
            }
            Err(ErrorServicioEnv::Politica { mensaje, estado }) => {
                politicas += 1;
                obj(vec![
                    ("err", t(&mensaje)),
                    ("status", n(f64::from(estado))),
                    ("politica", b(true)),
                ])
            }
            Err(otro) => panic!("fallo de infraestructura inesperado: {otro}"),
        };
        let despues = std::fs::read(&c.ruta).ok().map_or(Valor::Nulo, |bs| {
            t(&sin_hora(&String::from_utf8_lossy(&bs)))
        });
        let mut propio = obj(vec![("antes", antes), ("res", res), ("despues", despues)]);
        envpath_a_nombre(&mut propio);
        let propio = canon(&propio);
        assert_eq!(
            &huella_de_valor(&propio),
            esperado,
            "caso {} peticion {:?}: lo propio {propio:?} no tiene la huella de lo de Node",
            c.ruta.display(),
            c.peticion
        );
    }
    assert!(
        politicas > 80 && escrituras > 80,
        "{politicas}/{escrituras}"
    );
    let _ = std::fs::remove_dir_all(&raiz);
}
