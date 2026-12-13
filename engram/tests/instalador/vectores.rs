#![expect(
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]
//! Vectores congelados del instalador: estado inicial, plan impreso y árbol final.
//!
//! ORIGEN Y DUEÑO: estos ficheros son el ORÁCULO ÚNICO del instalador (D-369). Nacieron de la salida
//! de Node (el diferencial dio 0 diferencias con Rust salvo desviaciones anotadas) y desde entonces
//! los gobierna Rust: puede divergir de Node a propósito. Un cambio de comportamiento a propósito
//! se regenera con [`regenerar`] (`ENGRAM_REGENERAR_VECTORES="<motivo escrito>" cargo test -p engram
//! --test instalador_vectores regenerar_vectores -- --ignored`; no necesita Node) y se REVISA con `git diff`
//! antes de guardarlo: solo deben cambiar las líneas que el cambio explica.
//!
//! Qué se guarda por estado (y por qué así, para no pasar de unos pocos MB):
//! - `plan`: el texto del plan tal cual lo imprime (es lo que lee quien automatiza la instalación);
//! - `salida`: TODA la salida ya normalizada, una línea de texto por línea del fichero, para que el
//!   `git diff` de una regeneración enseñe QUÉ líneas cambiaron (antes solo había huella y tamaño,
//!   y un cambio a propósito solo se explicaba por inferencia). La comparación es exacta sobre esas
//!   líneas; `salida_sha` y `salida_bytes` se conservan como comprobación de integridad del vector;
//! - `arbol`: cada fichero resultante; los textos de más de [`TEXTO_MAXIMO`] caracteres (el
//!   `AGENTS.md`, el `.env`, el `settings.json` completo) como huella, tamaño y los primeros
//!   caracteres, que bastan para ver QUÉ cambió cuando una huella falla.
//!
//! Los vectores llevan la plataforma en la ruta: las órdenes de los hooks se escriben distinto en
//! Windows (`"C:\…\engram.exe" hook stop`) y en el resto (`"/…/engram" hook stop`).

use super::banco::{con_marcas_de_tiempo, sin_marcas_de_tiempo, Banco, Hoja, Quien};
use super::estado::{Contenido, Estado, ExeBin};
use super::normalizar::con_id_de_corpus;
use super::Observado;
use super::{casos, ilegibles};
use engram_motor::cifra::{hex_codificar, sha256};
use engram_motor::json::{escribir, leer, Objeto, Valor};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Tamaño a partir del cual un texto se guarda como huella.
const TEXTO_MAXIMO: usize = 1200;

/// Una hoja guardada.
#[derive(Clone, Debug, PartialEq)]
pub enum HojaVector {
    /// Texto completo.
    Texto(String),
    /// Texto largo: huella SHA-256, caracteres y arranque.
    Largo {
        sha: String,
        caracteres: usize,
        inicio: String,
    },
    /// Binario: huella y tamaño.
    Binario { sha: String, bytes: usize },
    /// Enlace a carpeta.
    Enlace(String),
}

/// Lo esperado de una ejecución.
#[derive(Clone, Debug, PartialEq)]
pub struct Esperado {
    /// Código de salida.
    pub codigo: i32,
    /// Sección del plan de la salida.
    pub plan: String,
    /// Huella de toda la salida.
    pub salida_sha: String,
    /// Tamaño de toda la salida.
    pub salida_bytes: usize,
    /// Toda la salida partida por `\n`: unida con `\n` la reproduce al byte (también si termina en
    /// salto o trae líneas vacías).
    pub salida: Vec<String>,
    /// Árbol de ficheros.
    pub arbol: BTreeMap<String, HojaVector>,
}

fn sha_de(texto: &str) -> String {
    hex_codificar(&sha256(texto.as_bytes()))
}

/// Sección «Paso 2 · Plan» de la salida (de su cabecera a la del paso siguiente, o al final).
fn seccion_del_plan(salida: &str) -> String {
    let barra = "═".repeat(64);
    let inicio = format!("\n{barra}\n  Paso 2 · Plan\n{barra}\n\n");
    let Some(i) = salida.find(&inicio) else {
        return String::new();
    };
    let desde = i + inicio.len();
    let fin = salida[desde..]
        .find(&format!("\n{barra}\n  Paso 3"))
        .map_or(salida.len(), |j| desde + j);
    salida[desde..fin].to_string()
}

/// Marca con la que se guarda el ejecutable instalado cuando es IDÉNTICO al que está corriendo:
/// su huella cambia con cada compilación (depuración, publicación) y no es lo que el vector prueba.
const EJECUTABLE_PROPIO: &str = "<ejecutable propio>";

/// El mismo, con el byte de más con el que el banco simula un instalado distinto.
const EJECUTABLE_ALTERADO: &str = "<ejecutable propio + 1 byte>";

fn hoja_de(h: &Hoja, clave: &str, exe_propio: &[(String, &'static str); 2]) -> HojaVector {
    match h {
        Hoja::Binario(sha, _) if clave.starts_with("raiz/bin/engram") => HojaVector::Binario {
            sha: exe_propio
                .iter()
                .find(|(s, _)| s == sha)
                .map_or_else(|| sha.clone(), |(_, marca)| (*marca).to_string()),
            bytes: 0,
        },
        Hoja::Texto(t) if t.chars().count() <= TEXTO_MAXIMO => HojaVector::Texto(t.clone()),
        Hoja::Texto(t) => HojaVector::Largo {
            sha: sha_de(t),
            caracteres: t.chars().count(),
            inicio: t.chars().take(80).collect(),
        },
        Hoja::Binario(sha, n) => HojaVector::Binario {
            sha: sha.clone(),
            bytes: *n,
        },
        Hoja::Enlace(d) => HojaVector::Enlace(d.clone()),
    }
}

/// Huellas del ejecutable que corre las pruebas y de su variante «+ 1 byte», con su marca. Se
/// calculan UNA vez por proceso: el SHA-256 propio en depuración tarda segundos sobre un binario de
/// decenas de MB y se pedía tres veces por caso (cientos de casos, más de media hora).
fn huellas_del_ejecutable(exe: &std::path::Path) -> &'static [(String, &'static str); 2] {
    static HUELLAS: std::sync::OnceLock<[(String, &'static str); 2]> = std::sync::OnceLock::new();
    HUELLAS.get_or_init(|| {
        let bytes = std::fs::read(exe).unwrap();
        let mut alterado = bytes.clone();
        alterado.push(b'\n');
        [
            (hex_codificar(&sha256(&bytes)), EJECUTABLE_PROPIO),
            (hex_codificar(&sha256(&alterado)), EJECUTABLE_ALTERADO),
        ]
    })
}

/// Describe la primera línea en la que dos salidas difieren (o dónde una termina antes), con su
/// número, para que el fallo de la prueba diga QUÉ cambió sin volcar la salida entera.
fn primera_linea_distinta(vector: &[String], ahora: &[String]) -> String {
    let i = vector
        .iter()
        .zip(ahora)
        .position(|(a, b)| a != b)
        .unwrap_or_else(|| vector.len().min(ahora.len()));
    let linea = |l: &[String]| {
        l.get(i)
            .map_or("<no hay línea>", String::as_str)
            .to_string()
    };
    format!(
        "salida completa: difiere desde la línea {} (vector {} líneas / ahora {} líneas)\n  vector: {:?}\n  ahora:  {:?}",
        i + 1,
        vector.len(),
        ahora.len(),
        linea(vector),
        linea(ahora)
    )
}

impl Esperado {
    /// Lo esperado a partir de lo observado. `exe` es el ejecutable que corre las pruebas: un
    /// `bin/engram` idéntico a él se guarda como [`EJECUTABLE_PROPIO`].
    pub fn de(o: &Observado, exe: &std::path::Path) -> Self {
        let exe_propio = huellas_del_ejecutable(exe);
        Self {
            codigo: o.codigo,
            plan: seccion_del_plan(&o.stdout),
            salida_sha: sha_de(&o.stdout),
            salida_bytes: o.stdout.len(),
            salida: o.stdout.split('\n').map(str::to_string).collect(),
            arbol: o
                .arbol
                .iter()
                .map(|(k, h)| (k.clone(), hoja_de(h, k, exe_propio)))
                .collect(),
        }
    }

    /// Diferencias con otro esperado (vacío = iguales).
    pub fn diferencias(&self, otro: &Esperado) -> Vec<String> {
        let mut d = Vec::new();
        if self.codigo != otro.codigo {
            d.push(format!(
                "código: vector {} / ahora {}",
                self.codigo, otro.codigo
            ));
        }
        if self.plan != otro.plan {
            d.push(format!(
                "plan:\n--- vector\n{}\n--- ahora\n{}",
                self.plan, otro.plan
            ));
        }
        if self.salida != otro.salida {
            d.push(primera_linea_distinta(&self.salida, &otro.salida));
        } else if self.salida_sha != otro.salida_sha || self.salida_bytes != otro.salida_bytes {
            // Las líneas coinciden y la huella no: el vector guardado está manipulado o corrupto.
            d.push("salida completa: las líneas coinciden pero la huella o el tamaño del vector no (vector alterado a mano)".to_string());
        }
        let claves: std::collections::BTreeSet<_> =
            self.arbol.keys().chain(otro.arbol.keys()).collect();
        for k in claves {
            match (self.arbol.get(k), otro.arbol.get(k)) {
                (Some(a), Some(b)) if a == b => {}
                (a, b) => d.push(format!("fichero {k}:\n  vector: {a:?}\n  ahora:  {b:?}")),
            }
        }
        d
    }
}

// ───────────────────────── (de)serialización ─────────────────────────

fn texto(s: &str) -> Valor {
    Valor::Texto(s.to_string())
}

fn hoja_a_valor(h: &HojaVector) -> Valor {
    let mut o = Objeto::new();
    match h {
        HojaVector::Texto(t) => o.insertar("t", texto(t)),
        HojaVector::Largo {
            sha,
            caracteres,
            inicio,
        } => {
            o.insertar("sha", texto(sha));
            o.insertar("n", Valor::Numero(*caracteres as f64));
            o.insertar("ini", texto(inicio));
        }
        HojaVector::Binario { sha, bytes } => {
            o.insertar("bin", texto(sha));
            o.insertar("n", Valor::Numero(*bytes as f64));
        }
        HojaVector::Enlace(d) => o.insertar("enlace", texto(d)),
    }
    Valor::Objeto(o)
}

fn hoja_de_valor(v: &Valor) -> HojaVector {
    let t = |c: &str| v.campo(c).and_then(Valor::como_texto).map(str::to_string);
    let n = v.campo("n").and_then(Valor::como_numero).unwrap_or(0.0) as usize;
    if let Some(x) = t("t") {
        HojaVector::Texto(x)
    } else if let Some(sha) = t("sha") {
        HojaVector::Largo {
            sha,
            caracteres: n,
            inicio: t("ini").unwrap_or_default(),
        }
    } else if let Some(sha) = t("bin") {
        HojaVector::Binario { sha, bytes: n }
    } else {
        HojaVector::Enlace(t("enlace").expect("hoja de vector sin tipo conocido"))
    }
}

impl Esperado {
    /// Todo salvo `salida`, que va aparte en [`escribir_caso`] (una línea de texto por línea).
    fn a_valor(&self) -> Valor {
        let mut o = Objeto::new();
        o.insertar("codigo", Valor::Numero(f64::from(self.codigo)));
        o.insertar("plan", texto(&self.plan));
        o.insertar("salida_sha", texto(&self.salida_sha));
        o.insertar("salida_bytes", Valor::Numero(self.salida_bytes as f64));
        let mut a = Objeto::new();
        for (k, h) in &self.arbol {
            a.insertar(k.clone(), hoja_a_valor(h));
        }
        o.insertar("arbol", Valor::Objeto(a));
        Valor::Objeto(o)
    }

    /// `lineas` son las de `salida`, que el fichero guarda fuera del objeto `esperado`.
    fn de_valor(v: &Valor, lineas: Vec<String>) -> Self {
        Self {
            salida: lineas,
            // Todos estos campos los escribe `a_valor` siempre: un vector que no los trae está
            // corrupto y debe romper la carga, no comparar contra un valor inventado.
            codigo: v
                .campo("codigo")
                .and_then(Valor::como_numero)
                .expect("vector sin `codigo`") as i32,
            plan: v
                .campo("plan")
                .and_then(Valor::como_texto)
                .expect("vector sin `plan`")
                .to_string(),
            salida_sha: v
                .campo("salida_sha")
                .and_then(Valor::como_texto)
                .expect("vector sin `salida_sha`")
                .to_string(),
            salida_bytes: v
                .campo("salida_bytes")
                .and_then(Valor::como_numero)
                .expect("vector sin `salida_bytes`") as usize,
            arbol: v
                .campo("arbol")
                .and_then(Valor::como_objeto)
                .expect("vector sin `arbol`")
                .iter()
                .map(|(k, h)| (k.to_string(), hoja_de_valor(h)))
                .collect(),
        }
    }
}

/// Un vector: un estado y lo esperado.
pub struct Vector {
    /// Estado inicial.
    pub estado: Estado,
    /// Lo esperado.
    pub esperado: Esperado,
}

/// Carpeta de los vectores de la plataforma en la que se ejecuta.
pub fn carpeta() -> PathBuf {
    crate::comun::raiz_repo()
        .join("engram")
        .join("tests")
        .join("vectores-instalador")
        .join(if cfg!(windows) { "windows" } else { "unix" })
}

/// Un caso como cadena JSON: `estado` y `esperado` en una línea y `salida` con UNA línea de texto
/// por línea del fichero. Ese reparto es lo que hace legible el `git diff` de la salida.
fn escribir_caso(e: &Estado, x: &Esperado) -> String {
    let json = |v: &Valor| escribir(v).unwrap();
    let lineas = x
        .salida
        .iter()
        .map(|l| json(&Valor::Texto(l.clone())))
        .collect::<Vec<_>>()
        .join(",\n");
    format!(
        "{{\"estado\":{},\"esperado\":{},\"salida\":[\n{lineas}\n]}}",
        json(&e.a_valor()),
        json(&x.a_valor())
    )
}

/// Guarda un grupo de vectores.
pub fn guardar(grupo: &str, vectores: &[(Estado, Esperado)]) {
    std::fs::create_dir_all(carpeta()).unwrap();
    let cuerpo = vectores
        .iter()
        .map(|(e, x)| escribir_caso(e, x))
        .collect::<Vec<_>>()
        .join(",\n");
    std::fs::write(
        carpeta().join(format!("{grupo}.json")),
        format!("[\n{cuerpo}\n]\n"),
    )
    .unwrap();
}

/// Carga un grupo de vectores (vacío si no existe).
pub fn cargar(grupo: &str) -> Vec<Vector> {
    let Ok(texto) = std::fs::read_to_string(carpeta().join(format!("{grupo}.json"))) else {
        return Vec::new();
    };
    let Valor::Lista(items) = leer(&texto).unwrap() else {
        panic!("el vector {grupo} no es una lista");
    };
    items
        .iter()
        .map(|v| {
            let lineas = match v.campo("salida") {
                Some(Valor::Lista(l)) => l
                    .iter()
                    .map(|x| x.como_texto().unwrap_or("").to_string())
                    .collect(),
                _ => panic!("un caso del vector {grupo} no trae la salida en líneas"),
            };
            Vector {
                estado: Estado::de_valor(v.campo("estado").unwrap()),
                esperado: Esperado::de_valor(v.campo("esperado").unwrap(), lineas),
            }
        })
        .collect()
}

// ───────────────────────── regeneración ─────────────────────────

/// Variable de entorno que autoriza la regeneración y cuyo valor es el MOTIVO escrito.
pub const VARIABLE_MOTIVO: &str = "ENGRAM_REGENERAR_VECTORES";

/// Respuestas «de interruptor» que no explican nada: la salvaguarda las rechaza para que un
/// cambio del oráculo deje siempre una razón legible en la salida y en el commit.
const MOTIVOS_TRIVIALES: [&str; 12] = [
    "1", "0", "true", "false", "si", "sí", "yes", "no", "ok", "on", "x", "y",
];

/// Longitud mínima (caracteres) de un motivo que cuenta como escrito.
const MOTIVO_MINIMO: usize = 12;

/// Motivo de regeneración si el entorno lo trae escrito y no trivial; `None` si no está puesto.
/// Un valor presente pero trivial es un error ruidoso (no se ignora en silencio: quien lo puso
/// creía estar regenerando).
pub fn motivo_de_regeneracion() -> Option<String> {
    let valor = std::env::var(VARIABLE_MOTIVO).ok()?;
    let motivo = valor.trim();
    let trivial = MOTIVOS_TRIVIALES.contains(&motivo.to_lowercase().as_str());
    assert!(
        !trivial && motivo.chars().count() >= MOTIVO_MINIMO,
        "{VARIABLE_MOTIVO} debe llevar un MOTIVO escrito (mínimo {MOTIVO_MINIMO} caracteres, no «1», «true», «si»…); recibido: «{motivo}»"
    );
    Some(motivo.to_string())
}

/// Marca de tiempo fija (válida: el instalador la lee como cualquier otra) que sustituye a la de
/// la generación en el estado inicial de la segunda pasada.
const ISO_FIJA: &str = "2000-01-01T00:00:00.000Z";

/// Idéntica, en la forma de los nombres de copia.
const ISO_FIJA_GUIONES: &str = "2000-01-01T00-00-00-000Z";

/// Identidad de corpus fija (12 hex) que sustituye a la del espejo generado.
const CORPUS_FIJO: &str = "000000000000";

/// Fija lo que varía en cada generación (fechas y id del corpus del espejo) para que regenerar los
/// vectores con el árbol tal cual deje el `git diff` vacío: el estado inicial de la segunda pasada
/// sale de una instalación real hecha ahora, con reloj y ruta de banco nuevos. Las reglas de qué es
/// una fecha o un id son las de la normalización (un solo dueño).
fn sin_volatiles(texto: &str) -> String {
    con_id_de_corpus(
        &con_marcas_de_tiempo(texto, ISO_FIJA, ISO_FIJA_GUIONES),
        CORPUS_FIJO,
    )
}

/// Estado de «instalación previa completa» a partir de lo que dejó `quien` en el banco: lo que
/// hay en disco TAL CUAL, para que la segunda pasada parta de una instalación real y no de una
/// escrita a mano.
pub fn imagen_de_una_instalacion(banco: &Banco, quien: Quien, base: &Estado) -> Estado {
    banco.preparar(base);
    let r = banco.ejecutar(quien, base);
    assert_eq!(
        r.codigo, 0,
        "la primera pasada de {quien:?} falló:\n{}\n{}",
        r.stdout, r.stderr
    );
    let logica = |p: &str| -> String {
        let p = p.replace('\\', "/");
        for (pre, dir) in [
            ("raiz", &banco.raiz),
            ("ws", &banco.ws),
            ("home", &banco.home),
        ] {
            let d = dir.to_string_lossy().replace('\\', "/");
            if let Some(resto) = p.strip_prefix(&d) {
                return format!("{pre}{resto}");
            }
        }
        p
    };
    let mut e = base.clone();
    e.ficheros.clear();
    e.enlaces.clear();
    e.exe_bin = None;
    // Los nombres de copia llevan la hora de su creación: se numeran por orden (el árbol viene
    // ordenado, o sea cronológico) bajo la misma marca fija, igual que `arbol_comparable`.
    let mut copias: std::collections::HashMap<String, usize> = Default::default();
    let mut clave_fija = |ruta: &str| -> String {
        let n = copias.entry(sin_marcas_de_tiempo(ruta)).or_insert(0);
        *n += 1;
        let guiones = format!("2000-01-01T00-00-00-{:03}Z", *n);
        con_marcas_de_tiempo(ruta, ISO_FIJA, &guiones)
    };
    for (ruta, hoja) in banco.arbol() {
        match hoja {
            Hoja::Texto(t) => e.ficheros.push((
                clave_fija(&ruta),
                Contenido::Texto(sin_volatiles(&banco.a_marcas(&t))),
            )),
            Hoja::Enlace(d) => e.enlaces.push((clave_fija(&ruta), logica(&d))),
            Hoja::Binario(..) if ruta.starts_with("raiz/bin/engram") => {
                e.exe_bin = Some(ExeBin::Igual)
            }
            Hoja::Binario(..) => panic!("binario inesperado en la imagen: {ruta}"),
        }
    }
    e
}

/// Escribe en disco lo que hace AHORA el instalador de Rust con cada estado de los casos.
/// El vector es el oráculo: Rust puede divergir de Node a propósito y quien regenera revisa el
/// `git diff` de `vectores-instalador/` antes de guardarlo en un commit.
pub fn regenerar(banco: &Banco, exe: &std::path::Path) {
    let esperado_de = |e: &Estado| Esperado::de(&super::observar(banco, Quien::Rust, e), exe);
    for (grupo, estados) in casos::grupos() {
        let vectores: Vec<_> = estados
            .into_iter()
            .map(|e| {
                let x = esperado_de(&e);
                (e, x)
            })
            .collect();
        guardar(grupo, &vectores);
    }
    // Segunda pasada: parten de lo que el propio Rust dejó instalado.
    let mut segunda = Vec::new();
    for base in casos::bases_segunda_pasada() {
        let mut e = imagen_de_una_instalacion(banco, Quien::Rust, &base);
        e.nombre = format!("segunda-pasada-de-{}", base.nombre);
        let x = esperado_de(&e);
        segunda.push((e, x));
    }
    guardar(casos::GRUPO_SEGUNDA_PASADA, &segunda);
    let ilegibles: Vec<_> = ilegibles::ilegibles()
        .into_iter()
        .map(|i| {
            let x = esperado_de(&i.estado);
            (i.estado, x)
        })
        .collect();
    guardar(casos::GRUPO_ILEGIBLES, &ilegibles);
}
