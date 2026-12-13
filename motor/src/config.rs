//! Lectura de la configuración del motor: entorno del proceso + fichero `.env`.
//!
//! Porte fiel de `src/env.js` (`loadEnv`, `applyEngramCompat`) y de la semántica de
//! interruptores de `interpretarBool` (`src/env-catalog.js`). El lado escritor del
//! `.env` (`src/env-file.js`) y el catálogo de variables NO se portan aquí.
//!
//! Qué analizador sigue y por qué: `loadEnv` usa primero `process.loadEnvFile` (el
//! analizador nativo de Node, el mismo de `util.parseEnv`) y solo si ESE falla cae a
//! un analizador manual con regex. Como el nativo es el que decide en toda
//! instalación real (el manual solo corre si la lectura del fichero ya falló, y
//! entonces también fallaría), se porta el nativo, calibrado contra el Node del
//! proyecto por la prueba diferencial (`tests/config_diferencial.rs`): comillas
//! simples, dobles y de acento grave, `export `, comentarios al final de línea,
//! valores multilinea entre comillas y `\n` expandido solo en comillas dobles.
//!
//! Precedencia (idéntica a Node): una variable ya presente en el entorno del
//! proceso NO se pisa con el fichero; dentro del fichero gana la última aparición.
//! Tras cargar se aplica la lectura dual `MIURA_RECALL_*`/`MIURA_*` -> `ENGRAM_*`
//! (solo si la `ENGRAM_*` no existe).
//!
//! Por qué un `Config` con mapa propio y no `std::env::set_var`: mutar el entorno
//! del proceso es una carrera con cualquier hilo que lo lea y exige `unsafe` en
//! ediciones modernas. El mapa se construye una vez y se lee sin sincronizar.
//!
//! Divergencias asumidas: los nombres de variable distinguen mayúsculas (Windows
//! no lo hace en `process.env`) y, si `MIURA_FOO` y `MIURA_RECALL_FOO` coexisten, el
//! orden de resolución es el alfabético de los nombres (en Node depende del SO).
//!
//! Números: [`Config::numero`] es el lector ÚNICO de las variables numéricas del catálogo
//! (`recursos/env-catalog.json`): tipo y rango los pone el catálogo, con la regla del panel, y un
//! valor que no los cumple no se obedece (rige el defecto de quien lee) y deja un aviso que el
//! proceso drena con [`drenar_avisos`] (una vez por clave y valor). Si la entrada lo declara
//! (`fueraDeRango: recortar`), un número fuera de rango se recorta al extremo en vez de descartarse.
//!
//! Puerta pública: [`Config`], [`analizar_env`], [`drenar_avisos`].

use crate::compat_js::{a_minusculas, recortar_js};
use crate::error::ErrorConfig;
use crate::lectura_acotada::{leer_texto_laxo, TOPE_CONFIGURACION};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Mutex;

/// Tope de lectura de un `.env` (único dueño, lo usan todos los lectores del fichero): son decenas
/// de líneas y lo leído de disco es entrada no fiable; uno gigante ajeno no debe cargarse entero
/// en cada arranque del demonio ni de cada hook.
pub const TOPE_ENV: u64 = TOPE_CONFIGURACION;

/// Variables de configuración ya resueltas (entorno del proceso + `.env`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Config {
    variables: BTreeMap<String, String>,
}

impl Config {
    /// Parte del entorno real del proceso (nombres/valores no UTF-8 se convierten
    /// con sustitución) y aplica la lectura dual del rebrand.
    pub fn desde_proceso() -> Self {
        Self::desde_pares(std::env::vars_os().map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.to_string_lossy().into_owned(),
            )
        }))
    }

    /// Parte de un entorno explícito (pruebas, entornos heredados) y aplica la
    /// lectura dual del rebrand.
    pub fn desde_pares<I, K, V>(pares: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: Into<String>,
    {
        let mut config = Self {
            variables: pares
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
        };
        config.aplicar_compatibilidad();
        config
    }

    /// Carga un `.env` sin pisar lo ya definido, como `loadEnv` de Node.
    ///
    /// Si el fichero no existe no hace nada (instalación sin `.env` todavía). Si
    /// existe y no se puede leer, devuelve [`ErrorConfig::Lectura`]: Node lo tragaba
    /// en silencio y arrancaba con la configuración a medias, aquí el llamador decide.
    ///
    /// # Errors
    ///
    /// [`ErrorConfig::Lectura`] si el fichero existe y no se puede leer: Node lo tragaba en
    /// silencio y arrancaba con la configuración a medias, aquí el llamador decide.
    pub fn cargar_env(&mut self, ruta: &Path) -> Result<(), ErrorConfig> {
        // Se lee directamente y solo `NotFound` cuenta como «sin .env»: `exists()` da `false`
        // también ante un error de permisos y trataría un `.env` ilegible como ausente, justo el
        // silencio que esta función dice evitar.
        match leer_texto_laxo(ruta, TOPE_ENV) {
            Ok(texto) => {
                for (clave, valor) in analizar_env(&texto) {
                    self.variables.entry(clave).or_insert(valor);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(ErrorConfig::Lectura {
                    ruta: ruta.to_path_buf(),
                    detalle: e.to_string(),
                })
            }
        }
        // También sin fichero: el entorno del shell puede traer nombres antiguos.
        self.aplicar_compatibilidad();
        Ok(())
    }

    /// `MIURA_RECALL_X` / `MIURA_X` -> `ENGRAM_X` cuando ésta no existe. Idempotente.
    /// Copia las claves una sola vez al cargar; después todo lee `ENGRAM_*` directo.
    fn aplicar_compatibilidad(&mut self) {
        let claves: Vec<String> = self.variables.keys().cloned().collect();
        for clave in claves {
            let destino = if let Some(resto) = clave.strip_prefix("MIURA_RECALL_") {
                format!("ENGRAM_{resto}")
            } else if let Some(resto) = clave.strip_prefix("MIURA_") {
                format!("ENGRAM_{resto}")
            } else {
                continue;
            };
            if !self.variables.contains_key(&destino) {
                if let Some(valor) = self.variables.get(&clave).cloned() {
                    self.variables.insert(destino, valor);
                }
            }
        }
    }

    /// Todas las variables, ordenadas por nombre.
    pub fn variables(&self) -> impl Iterator<Item = (&str, &str)> {
        self.variables.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    /// Valor crudo de una variable; `None` si no está definida (una definida vacía da `Some("")`).
    pub fn texto(&self, clave: &str) -> Option<&str> {
        self.variables.get(clave).map(String::as_str)
    }

    /// Valor de una variable si está definida y NO vacía: la verdad de `process.env.X ? … : defecto`
    /// en Node, donde la cadena vacía cuenta como ausente.
    pub fn definida(&self, clave: &str) -> Option<&str> {
        self.texto(clave).filter(|v| !v.is_empty())
    }

    /// Valor de una variable o `defecto` si no está definida.
    pub fn texto_o<'a>(&'a self, clave: &str, defecto: &'a str) -> &'a str {
        self.texto(clave).unwrap_or(defecto)
    }

    /// Interruptor con la semántica de `interpretarBool` de Node: ausente o vacío
    /// devuelve `defecto`; con `defecto = true` solo `0`/`false` lo apagan; con
    /// `defecto = false` solo `1`/`true` lo encienden (sin distinguir mayúsculas ni
    /// espacios alrededor). Por qué depende del defecto: los flags fail-safe OFF y los
    /// kill-switch ON no se apagan/encienden igual, y un valor tipográfico raro no
    /// debe invertir el estado de seguridad.
    pub fn booleano(&self, clave: &str, defecto: bool) -> bool {
        interpretar_bool(self.texto(clave), defecto)
    }

    /// Lector ÚNICO de una variable numérica del catálogo (`int` o `float`): la regla de tipo y
    /// rango es la del catálogo ([`crate::catalogo::valores::leer_numero`], la misma con la que el
    /// panel valida al escribir). Ausente o vacía devuelve `None`: rige el defecto de quien lee
    /// (el del catálogo o uno dinámico, como la ventana del modelo). Un valor que el catálogo no
    /// admite (no es del tipo, queda fuera de `[min, max]`, la clave no es numérica) también
    /// devuelve `None` y deja un aviso para [`drenar_avisos`]: antes cada lector tenía su `parse`
    /// y un `12abc` valía 12 en uno y nada en otro, y un valor fuera de rango se obedecía en
    /// silencio.
    pub fn numero(&self, clave: &str) -> Option<f64> {
        let crudo = self.definida(clave)?;
        use crate::catalogo::valores::{leer_numero, LecturaNumero};
        match leer_numero(clave, crudo) {
            Ok(LecturaNumero::Valida(n)) => Some(n),
            Ok(LecturaNumero::Recortada { valor, motivo }) => {
                avisar_numero(
                    clave,
                    crudo,
                    &format!(
                        "[engram] configuración: {motivo} Se recorta a {}.",
                        crate::json::numero_a_texto(valor)
                    ),
                );
                Some(valor)
            }
            Err(motivo) => {
                avisar_numero(clave, crudo, &texto_del_aviso(&motivo));
                None
            }
        }
    }
}

/// Avisos de valores numéricos rechazados del proceso: los ya avisados (por clave y valor, para no
/// repetir el mismo aviso en cada lectura) y los pendientes de drenar.
struct AvisosNumericos {
    vistos: BTreeSet<(String, String)>,
    pendientes: Vec<String>,
}

/// Un proceso lee la configuración desde varios hilos (demonio): un cerrojo breve, Zona 2.
static AVISOS_NUMERICOS: Mutex<AvisosNumericos> = Mutex::new(AvisosNumericos {
    vistos: BTreeSet::new(),
    pendientes: Vec::new(),
});

/// Anota `aviso` (la línea ya redactada) de `clave` con `crudo` si es la primera vez en el proceso.
fn avisar_numero(clave: &str, crudo: &str, aviso: &str) {
    // Un cerrojo envenenado (pánico de otro hilo con él tomado) sigue sirviendo: los avisos son
    // texto y perder la exclusión de un pánico ajeno no corrompe nada.
    let mut a = AVISOS_NUMERICOS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if a.vistos.insert((clave.to_string(), crudo.to_string())) {
        a.pendientes.push(aviso.to_string());
    }
}

/// La línea del aviso de un valor descartado: el motivo del catálogo y qué hace el motor.
fn texto_del_aviso(motivo: &str) -> String {
    format!("[engram] configuración: {motivo} Se ignora y rige el valor por defecto.")
}

/// ¿Ya se avisó de `clave` con `crudo` en este proceso? Solo para las pruebas: el drenado lo
/// comparten todas las del proceso y no se puede afirmar sobre él sin carreras.
#[cfg(test)]
fn ya_avisado(clave: &str, crudo: &str) -> bool {
    AVISOS_NUMERICOS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .vistos
        .contains(&(clave.to_string(), crudo.to_string()))
}

/// Saca los avisos de valores numéricos rechazados que aún no se han mostrado (ver
/// [`Config::numero`]). Quien drena decide dónde van: el hook, a su registro (su salida es
/// contrato con el cliente); la orden de consola, a stderr al acabar; el demonio, a su registro.
/// Cada aviso sale una sola vez por proceso.
pub fn drenar_avisos() -> Vec<String> {
    let mut a = AVISOS_NUMERICOS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    std::mem::take(&mut a.pendientes)
}

/// Porte de `interpretarBool` (`src/env-catalog.js`) sobre un valor crudo opcional.
pub fn interpretar_bool(crudo: Option<&str>, defecto: bool) -> bool {
    let Some(crudo) = crudo.filter(|c| !c.is_empty()) else {
        return defecto;
    };
    let v = a_minusculas(recortar_js(crudo));
    if defecto {
        v != "0" && v != "false"
    } else {
        v == "1" || v == "true"
    }
}

/// Analiza el contenido de un `.env` como lo hace el analizador nativo de Node
/// (`process.loadEnvFile` / `util.parseEnv`). Devuelve clave -> valor; si una clave
/// se repite gana la última.
pub fn analizar_env(contenido: &str) -> BTreeMap<String, String> {
    let mut almacen = BTreeMap::new();
    // Se eliminan los CR: los finales de línea de Windows no deben acabar en los valores.
    let sin_cr: String = contenido.chars().filter(|c| *c != '\r').collect();
    let mut resto: &str = recortar(&sin_cr);

    while let Some(&primero) = resto.as_bytes().first() {
        // Líneas vacías y comentarios. NO se recorta tras saltarlos: un comentario sangrado
        // que sigue a otro comentario o a una línea vacía (`  # nota=1`) cuenta como
        // clave `# nota`, rareza real del analizador de Node que se replica. Tras una
        // línea de valor o una inválida SÍ se recorta (más abajo).
        if primero == b'\n' || primero == b'#' {
            resto = match resto.find('\n') {
                Some(i) => &resto[i + 1..],
                None => "",
            };
            continue;
        }
        let Some(i) = resto.find(['=', '\n']) else {
            break;
        };
        if resto.as_bytes()[i] == b'\n' {
            // Línea sin `=`: inválida, se descarta.
            resto = recortar(&resto[i + 1..]);
            continue;
        }
        let mut clave = recortar(&resto[..i]);
        resto = &resto[i + 1..];
        if clave.is_empty() {
            // `=x`: Node descarta solo el `=` y sigue analizando lo que viene detrás
            // (recortada: ` # nota` tras un `=` suelto es comentario).
            resto = recortar(resto);
            continue;
        }
        // Valor ausente (`K=` + fin de línea): se guarda ANTES de quitar `export `, así que
        // `export K=` crea la clave literal `export K`. Es lo que hace Node; se replica.
        if resto.is_empty() || resto.starts_with('\n') {
            guardar(&mut almacen, clave, String::new());
            continue;
        }
        if let Some(sin_export) = clave.strip_prefix("export ") {
            clave = recortar(sin_export);
        }
        resto = recortar_inicio(resto);
        if resto.is_empty() {
            guardar(&mut almacen, clave, String::new());
            break;
        }
        let abre = resto.as_bytes()[0];
        if abre == b'"' || abre == b'\'' || abre == b'`' {
            if let Some(cierre) = resto[1..].find(abre as char).map(|p| p + 1) {
                let mut valor = resto[1..cierre].to_string();
                if abre == b'"' {
                    valor = valor.replace("\\n", "\n");
                }
                guardar(&mut almacen, clave, valor);
                resto = recortar(match resto[cierre + 1..].find('\n') {
                    Some(n) => &resto[cierre + 1 + n + 1..],
                    None => "",
                });
                continue;
            }
            // Comilla sin cerrar: la línea entera, comilla incluida, es el valor.
            match resto.find('\n') {
                Some(n) => {
                    guardar(&mut almacen, clave, resto[..n].to_string());
                    resto = recortar(&resto[n..]);
                }
                None => {
                    guardar(&mut almacen, clave, resto.to_string());
                    resto = "";
                }
            }
            continue;
        }
        // Valor normal: hasta fin de línea, sin comentario final, recortado.
        let (linea, siguiente) = match resto.find('\n') {
            Some(n) => (&resto[..n], &resto[n + 1..]),
            None => (resto, ""),
        };
        let valor = match linea.find('#') {
            Some(h) => &linea[..h],
            None => linea,
        };
        guardar(&mut almacen, clave, recortar(valor).to_string());
        resto = recortar(siguiente);
    }
    almacen
}

/// Guarda un par; una clave vacía se descarta (Node no llega a exportar `=x` al entorno).
fn guardar(almacen: &mut BTreeMap<String, String>, clave: &str, valor: String) {
    if !clave.is_empty() {
        almacen.insert(clave.to_string(), valor);
    }
}

/// Blancos que recorta el analizador de Node. Incluye el salto de línea: tras un
/// `=` seguido de espacios, el recorte se come también las líneas siguientes
/// (`A= \nB=2` da `A = "B=2"`), comportamiento real de Node que se replica tal cual.
fn es_blanco(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n')
}

/// Recorta los blancos del analizador de Node (espacio, tab y salto de línea; NO VT ni FF) por ambos extremos.
fn recortar(s: &str) -> &str {
    s.trim_matches(es_blanco)
}

fn recortar_inicio(s: &str) -> &str {
    s.trim_start_matches(es_blanco)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn booleanos_como_interpretar_bool() {
        let c = Config::desde_pares([
            ("A", "1"),
            ("B", "true"),
            ("C", "TRUE"),
            ("D", " 0 "),
            ("E", ""),
            ("F", "si"),
            ("G", "False"),
        ]);
        assert!(c.booleano("A", false));
        assert!(c.booleano("B", false));
        assert!(c.booleano("C", false));
        assert!(!c.booleano("D", true));
        assert!(c.booleano("E", true));
        assert!(!c.booleano("E", false));
        assert!(!c.booleano("F", false));
        assert!(c.booleano("F", true));
        assert!(!c.booleano("G", true));
        assert!(c.booleano("AUSENTE", true));
        assert!(!c.booleano("AUSENTE", false));
    }

    #[test]
    fn numero_sigue_el_tipo_y_el_rango_del_catalogo() {
        let c = Config::desde_pares([
            ("ENGRAM_TAP_REARM_MIN", " 45 "),
            ("ENGRAM_HANDOFF_TTL_DAYS", "2,5"),
            ("ENGRAM_QWEN_CTX", "12abc"),
            ("ENGRAM_UNLOAD_GRACE_MIN", "0"),
            ("ENGRAM_HIVE_TOP_N", "99"),
            ("ENGRAM_GAMMA", "1.5"),
            ("ENGRAM_HTTP_PORT", ""),
            ("ENGRAM_HOOK_LOG", "1"),
        ]);
        assert_eq!(c.numero("ENGRAM_TAP_REARM_MIN"), Some(45.0));
        assert_eq!(
            c.numero("ENGRAM_HANDOFF_TTL_DAYS"),
            Some(2.5),
            "la coma decimal vale"
        );
        assert_eq!(
            c.numero("ENGRAM_HTTP_PORT"),
            None,
            "vacía es ausente, sin aviso"
        );
        assert!(!ya_avisado("ENGRAM_HTTP_PORT", ""));
        assert_eq!(c.numero("ENGRAM_YA"), None, "ausente");
        for (clave, crudo) in [
            ("ENGRAM_QWEN_CTX", "12abc"),
            ("ENGRAM_UNLOAD_GRACE_MIN", "0"),
            ("ENGRAM_GAMMA", "1.5"),
            ("ENGRAM_HOOK_LOG", "1"),
        ] {
            assert_eq!(c.numero(clave), None, "{clave}={crudo} no se obedece");
            assert!(ya_avisado(clave, crudo), "{clave}={crudo} deja aviso");
        }
        // Una entrada que declara `fueraDeRango: recortar` recorta en vez de descartar, y avisa.
        assert_eq!(c.numero("ENGRAM_HIVE_TOP_N"), Some(20.0));
        assert!(ya_avisado("ENGRAM_HIVE_TOP_N", "99"));
        assert_eq!(
            texto_del_aviso("ENGRAM_HIVE_TOP_N no puede pasar de 20 (pediste 99)."),
            "[engram] configuración: ENGRAM_HIVE_TOP_N no puede pasar de 20 (pediste 99). Se ignora y rige el valor por defecto."
        );
    }

    #[test]
    fn compatibilidad_miura() {
        let c = Config::desde_pares([
            ("MIURA_RECALL_TOPK", "7"),
            ("MIURA_GPU", "1"),
            ("MIURA_YA", "viejo"),
            ("ENGRAM_YA", "nuevo"),
        ]);
        assert_eq!(c.texto("ENGRAM_TOPK"), Some("7"));
        assert_eq!(c.texto("ENGRAM_GPU"), Some("1"));
        assert_eq!(c.texto("ENGRAM_YA"), Some("nuevo"));
        assert_eq!(c.texto("MIURA_GPU"), Some("1"));
    }

    #[test]
    fn el_fichero_no_pisa_el_entorno() {
        let dir = std::env::temp_dir().join(format!("engram-motor-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ruta = dir.join(".env");
        std::fs::write(&ruta, "A=del_fichero\nB=nuevo\nMIURA_RECALL_C=3\n").unwrap();
        let mut c = Config::desde_pares([("A", "del_proceso")]);
        c.cargar_env(&ruta).unwrap();
        assert_eq!(c.texto("A"), Some("del_proceso"));
        assert_eq!(c.texto("B"), Some("nuevo"));
        assert_eq!(c.texto("ENGRAM_C"), Some("3"));
        assert_eq!(c.texto_o("NO", "defecto"), "defecto");
        // Un .env inexistente no es un error.
        assert!(c.cargar_env(&dir.join("no-existe")).is_ok());
        // Un directorio donde se esperaba el fichero sí lo es.
        assert!(matches!(
            c.cargar_env(&dir),
            Err(ErrorConfig::Lectura { .. })
        ));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn analizador_casos_basicos() {
        let m = analizar_env(
            "A=1\n# comentario\n\nB = dos  \nexport C=3\nD=\"x y\"\nE='s'\nF=`b`\nG=v # nota\nH=\n",
        );
        assert_eq!(m.get("A").map(String::as_str), Some("1"));
        assert_eq!(m.get("B").map(String::as_str), Some("dos"));
        assert_eq!(m.get("C").map(String::as_str), Some("3"));
        assert_eq!(m.get("D").map(String::as_str), Some("x y"));
        assert_eq!(m.get("E").map(String::as_str), Some("s"));
        assert_eq!(m.get("F").map(String::as_str), Some("b"));
        assert_eq!(m.get("G").map(String::as_str), Some("v"));
        assert_eq!(m.get("H").map(String::as_str), Some(""));
        assert_eq!(m.len(), 8);
    }

    /// Rarezas del analizador nativo de Node, descubiertas por la prueba diferencial y
    /// confirmadas contra él. Se fijan aquí para que un "arreglo" bienintencionado no las rompa.
    #[test]
    fn rarezas_del_analizador_de_node() {
        let v = |t: &str, k: &str| analizar_env(t).get(k).cloned();
        // El recorte tras `=` + espacios se come también los saltos de línea.
        assert_eq!(v("A= \nB=2", "A").as_deref(), Some("B=2"));
        // `export ` se quita DESPUÉS de decidir que el valor no está vacío.
        assert_eq!(v("export A=\nB=1", "export A").as_deref(), Some(""));
        assert_eq!(v("export A=\nB=1", "B").as_deref(), Some("1"));
        assert_eq!(v("export  A=1", "A").as_deref(), Some("1"));
        // Un comentario sangrado tras otro comentario es una clave; tras una línea de valor, no.
        assert_eq!(v("# a\n  # b=1", "# b").as_deref(), Some("1"));
        assert_eq!(v("A=1\n  # b=1\nC=2", "# b"), None);
        // Clave vacía: se descarta el `=` y el resto se analiza aparte.
        assert!(analizar_env("= #x=1").is_empty());
        assert_eq!(v("=A=1", "A").as_deref(), Some("1"));
        // VT y FF no se recortan; el tabulador sí.
        assert_eq!(v("A=\t\u{b}x\t", "A").as_deref(), Some("\u{b}x"));
        // El salto `\n` literal se expande solo entre comillas dobles; la comilla sin cerrar
        // queda dentro del valor.
        assert_eq!(v("A=\"a\\nb\"", "A").as_deref(), Some("a\nb"));
        assert_eq!(v("A='a\\nb'", "A").as_deref(), Some("a\\nb"));
        assert_eq!(v("A=\"abierta\nB=2", "A").as_deref(), Some("\"abierta"));
    }
}
