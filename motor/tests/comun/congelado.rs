//! Oráculos CONGELADOS de Node para las pruebas diferenciales de `motor/tests`: en la 5.0 Node sale
//! del repositorio y estas pruebas ya no lo lanzan, leen lo que Node respondió a cada llamada.
//!
//! Cada `tests/datos/<x>_node.json` es una lista de LLAMADAS `{guion, args, salida}`: el guion de
//! Node, sus argumentos (los ficheros de entrada viajan como su CONTENIDO, nunca como una ruta de
//! esta máquina) y el stdout que dio. [`salida`] busca la llamada igual a la que haría la prueba y
//! devuelve su salida; si no hay ninguna igual, falla diciendo qué cambió (la prueba generó otra
//! entrada que la grabada: el JSON ES el oráculo y se edita a propósito, D-369, no se regenera solo).
//!
//! Las pruebas que aplican una función de un módulo de Node a una lista de casos usan [`evaluar_modulo`]
//! y hermanas (el guion lo arma este módulo); si los casos apuntan a ficheros de una carpeta montada, la
//! carpeta viaja como árbol y sus rutas como marca; si la respuesta pesaría decenas de MB, se guarda una
//! huella por caso ([`evaluar_huellas`]).
//!
//! Los oráculos que dejaban BASES de Node en una carpeta se cargan con [`cargar_bases`].
//!
//! Las pruebas que no llamaban a un guion sino que CONVERSABAN con un proceso de Node en vivo (un demonio
//! por la tubería, un hook paso a paso) guardan lo que Node respondió en cada ESCENARIO y lo leen con
//! [`escenario`]: la forma de cada escenario la decide la prueba, que es su único dueño.
//!
//! Cómo se grabaron: con Node 24, por última vez el 10/12/2026, con un generador de Node que ejecutaba
//! las llamadas que las pruebas apuntaban y las añadía a los `*_node.json` (`congelar_llamadas.mjs` y
//! `congelar_bases.mjs`, retirados con Node en la 5.0, D-721 y D-724; siguen en el historial de git).
//! Ya no se pueden regrabar: una llamada que falte es un fallo de la prueba, y el JSON se edita a mano
//! revisando el diff. Este lector es el dueño del formato ([`Arg`]).

use engram_motor::cifra::{hex_codificar, sha256};
use engram_motor::json::{escribir, leer, Objeto, Valor};
use std::path::Path;

/// Un argumento de la línea de órdenes de Node, con su valor ya resuelto.
pub enum Arg<'a> {
    /// Un argumento de texto tal cual.
    Texto(&'a str),
    /// Una RUTA de fichero cuyo contenido es el texto dado (el generador lo escribe en una carpeta
    /// temporal y pasa su ruta; la ruta de la máquina que grabó no se guarda).
    Fichero(&'a str),
    /// Varios ficheros con esos contenidos y, como argumento, la ruta de un fichero de LISTA con las
    /// rutas de todos, una por línea (el formato con que `config` le da a Node sus `.env`).
    Ficheros(&'a [String]),
    /// La raíz del repositorio de Node (la ruta de la máquina que ejecute el generador).
    Raiz,
    /// Una carpeta con ficheros (la que ha montado la prueba): viaja como su ÁRBOL (rutas relativas y
    /// contenidos) y el generador lo monta en una carpeta temporal y pasa su ruta. Esa ruta, si Node la
    /// escribe en su salida, se guarda como la marca `{{RAIZ}}` y aquí se restituye con la de `Path`.
    Arbol(&'a Path),
    /// Como [`Arg::Arbol`] y además con la fecha de modificación (en milisegundos) de cada fichero, para
    /// las pruebas que fijan fechas y las lee Node (el generador las restituye con `utimes`).
    ArbolFechado(&'a Path),
}

impl Arg<'_> {
    /// Forma JSON del argumento, la misma en el volcado, el fichero congelado y la búsqueda.
    fn a_json(&self) -> Valor {
        let uno = |clave: &str, v: Valor| {
            let mut o = Objeto::new();
            o.insertar(clave, v);
            Valor::Objeto(o)
        };
        match self {
            Arg::Texto(t) => uno("t", Valor::Texto((*t).to_string())),
            Arg::Fichero(c) => uno("f", Valor::Texto((*c).to_string())),
            Arg::Ficheros(cs) => uno(
                "l",
                Valor::Lista(cs.iter().map(|c| Valor::Texto(c.clone())).collect()),
            ),
            Arg::Raiz => uno("raiz", Valor::Booleano(true)),
            Arg::Arbol(dir) => uno("arbol", Valor::Lista(arbol_de(dir, dir, false))),
            Arg::ArbolFechado(dir) => uno("arbol", Valor::Lista(arbol_de(dir, dir, true))),
        }
    }
}

/// Las entradas del árbol bajo `raiz`, en orden de ruta: `{ruta, carpeta}`, `{ruta, texto}` o, si el
/// fichero no es UTF-8, `{ruta, hex}`; con `fechas`, los ficheros llevan además `mtime` (ms).
fn arbol_de(raiz: &Path, dir: &Path, fechas: bool) -> Vec<Valor> {
    let mut hijos: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().collect();
    hijos.sort_by_key(|e| e.file_name());
    let mut entradas = Vec::new();
    for h in hijos {
        let ruta = h.path();
        let relativa = ruta
            .strip_prefix(raiz)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let mut o = Objeto::new();
        o.insertar("ruta", Valor::Texto(relativa));
        if ruta.is_dir() {
            o.insertar("carpeta", Valor::Booleano(true));
            entradas.push(Valor::Objeto(o));
            entradas.extend(arbol_de(raiz, &ruta, fechas));
        } else {
            let bytes = std::fs::read(&ruta).unwrap();
            match String::from_utf8(bytes) {
                Ok(texto) => o.insertar("texto", Valor::Texto(texto)),
                // Node lee estos bytes con sustitución U+FFFD: el generador necesita los bytes exactos.
                Err(e) => o.insertar("hex", Valor::Texto(hex_codificar(e.as_bytes()))),
            }
            if fechas {
                let ms = std::fs::metadata(&ruta)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_millis());
                o.insertar("mtime", Valor::Numero(ms as f64));
            }
            entradas.push(Valor::Objeto(o));
        }
    }
    entradas
}

/// Sustituye en `texto` las marcas de ruta `{{<marca>}}`, `{{<marca>:esc}}` (barras de JSON duplicadas),
/// `{{<marca>:esc2}}` (cuadruplicadas: un JSON dentro de un texto JSON) y `{{<marca>:fwd}}` (barras
/// normales) por la ruta de esta máquina. Es la inversa de `crearMarcas` de
/// `tests/datos/comun_marcas.mjs`.
fn restituir(texto: &str, marcas: &[(&str, &Path)]) -> String {
    let mut t = texto.to_string();
    for (marca, ruta) in marcas {
        let natural = ruta.to_string_lossy().into_owned();
        t = t
            .replace(
                &format!("{{{{{marca}:esc2}}}}"),
                &natural.replace('\\', "\\\\\\\\"),
            )
            .replace(
                &format!("{{{{{marca}:esc}}}}"),
                &natural.replace('\\', "\\\\"),
            )
            .replace(&format!("{{{{{marca}:fwd}}}}"), &natural.replace('\\', "/"))
            .replace(&format!("{{{{{marca}}}}}"), &natural);
    }
    t
}

/// Serializa los argumentos de una llamada (su clave de búsqueda).
fn clave_de(args: &[Arg<'_>]) -> String {
    escribir(&Valor::Lista(args.iter().map(Arg::a_json).collect())).unwrap()
}

/// Modo de grabación de una llamada: la salida entera o solo sus huellas.
#[derive(Clone, Copy, PartialEq)]
enum Modo {
    /// El stdout de Node tal cual.
    Salida,
    /// Una huella por elemento de la lista que Node responde (para los lotes enormes; ver
    /// [`huellas_de_lote`]).
    Huellas,
    /// Una huella por elemento de la lista de resultados de un guion de [`evaluar_huellas`] (ver ese
    /// ayudante).
    HuellasDeLista,
}

impl Modo {
    fn nombre(self) -> &'static str {
        match self {
            Modo::Salida => "salida",
            Modo::Huellas => "huellas",
            Modo::HuellasDeLista => "huellas_lista",
        }
    }
}

/// Huella corta (los 8 primeros bytes del SHA-256, en hexadecimal) de un texto: 64 bits, de sobra para
/// detectar una diferencia (la probabilidad de una colisión accidental es ~2^-64 por comparación).
/// Dueño único: el generador calcula la misma con `createHash('sha256')` sobre el mismo texto.
pub fn huella(texto: &str) -> String {
    hex_codificar(&sha256(texto.as_bytes())[..8])
}

/// La llamada congelada `(guion, clave)` en `oraculo` en el `modo` dado, si el fichero la tiene.
fn buscar(oraculo: &str, guion: &str, clave: &str, modo: Modo) -> Option<Valor> {
    let ruta = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/datos")
        .join(oraculo);
    let doc = leer(&std::fs::read_to_string(ruta).ok()?).unwrap();
    let llamadas = doc.campo("llamadas").and_then(Valor::como_lista).unwrap();
    let huella_args = hex_codificar(&sha256(clave.as_bytes()));
    llamadas
        .iter()
        .find(|l| {
            l.campo("guion").and_then(Valor::como_texto) == Some(guion)
                && l.campo("modo")
                    .and_then(Valor::como_texto)
                    .unwrap_or("salida")
                    == modo.nombre()
                && match modo {
                    // Una llamada con argumentos grandes no los guarda (pesarían MB): solo su huella.
                    Modo::Salida => match l.campo("args") {
                        Some(a) => escribir(a).unwrap() == clave,
                        None => {
                            l.campo("huella_args").and_then(Valor::como_texto) == Some(&huella_args)
                        }
                    },
                    Modo::Huellas | Modo::HuellasDeLista => {
                        l.campo("huella_args").and_then(Valor::como_texto) == Some(&huella_args)
                    }
                }
        })
        .cloned()
}

/// Busca la llamada; si falta, falla (la entrada que genera la prueba ya no es la grabada).
fn encontrar(oraculo: &str, guion: &str, args: &[Arg<'_>], modo: Modo) -> Valor {
    let clave = clave_de(args);
    if let Some(entrada) = buscar(oraculo, guion, &clave, modo) {
        return entrada;
    }
    panic!(
        "{oraculo}: no hay una llamada congelada igual a esta (guion de {} bytes, {} argumentos de \
         {} bytes): la entrada que genera la prueba difiere de la grabada",
        guion.len(),
        args.len(),
        clave.len()
    );
}

/// La salida que Node dio en `oraculo` (nombre de un fichero de `tests/datos/`) al ejecutar `guion`
/// con `args`.
///
/// # Panics
/// Si el fichero no existe o no tiene una llamada igual (la entrada que genera la prueba ya no es
/// la que se grabó): es el fallo de la prueba.
pub fn salida(oraculo: &str, guion: &str, args: &[Arg<'_>]) -> String {
    let e = encontrar(oraculo, guion, args, Modo::Salida);
    let grabada = e.campo("salida").and_then(Valor::como_texto).unwrap();
    // Marcas: `{{REPO}}` es la raíz del repositorio y `{{RAIZ}}` el árbol que pasó la prueba (si pasó uno).
    let repo = super::raiz_repo();
    let mut marcas: Vec<(&str, &Path)> = vec![("REPO", repo.as_path())];
    if let Some(Arg::Arbol(dir) | Arg::ArbolFechado(dir)) = args
        .iter()
        .find(|a| matches!(a, Arg::Arbol(_) | Arg::ArbolFechado(_)))
    {
        marcas.push(("RAIZ", dir));
    }
    // `{{HOME}}`: la carpeta personal de quien lee (la que ve `os.homedir()` de Node en el generador).
    let casa = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
    let casa = casa.map(std::path::PathBuf::from);
    if let Some(c) = casa.as_deref() {
        marcas.push(("HOME", c));
    }
    restituir(grabada, &marcas)
}

/// Lo que Node respondió a un LOTE de casos, reducido a huellas: el guion responde una lista con un
/// elemento por caso, y cada elemento es `{"err": ...}` (Node rechaza el patrón; aquí `None`) o
/// `{"r": [...]}` con un resultado por texto (aquí, la [`huella`] del JSON de cada uno).
///
/// Por qué huellas: la respuesta entera de los lotes de expresiones regulares ocupa decenas o cientos
/// de MB (cada texto devuelve sus coincidencias, los `replace` y el `split`) y no cabe en un
/// repositorio. Con la huella la prueba sigue señalando QUÉ texto de QUÉ patrón difiere, pero ya no
/// muestra lo que dijo Node (solo lo que dice el motor): ese detalle exige regrabar el oráculo.
///
/// # Panics
/// Igual que [`salida`].
pub fn huellas_de_lote(oraculo: &str, guion: &str, args: &[Arg<'_>]) -> Vec<Option<Vec<String>>> {
    let e = encontrar(oraculo, guion, args, Modo::Huellas);
    e.campo("huellas")
        .and_then(Valor::como_lista)
        .unwrap()
        .iter()
        .map(|c| {
            c.como_lista().map(|l| {
                l.iter()
                    .map(|h| h.como_texto().unwrap().to_string())
                    .collect()
            })
        })
        .collect()
}

/// Una huella por elemento de la lista que Node respondió a `guion`, para los resultados que no caben en
/// un repositorio (decenas de MB): cada elemento se reduce a la [`huella`] de su JSON. La prueba compara
/// con [`huella_de_valor`] del valor que ella calcula. A cambio de peso se pierde ver lo que dijo Node:
/// ante una diferencia solo se sabe QUÉ caso falla; para el detalle hay que regrabar el oráculo.
///
/// # Panics
/// Igual que [`salida`].
fn huellas_de_lista(oraculo: &str, guion: &str, args: &[Arg<'_>]) -> Vec<String> {
    let e = encontrar(oraculo, guion, args, Modo::HuellasDeLista);
    e.campo("huellas")
        .and_then(Valor::como_lista)
        .unwrap()
        .iter()
        .map(|h| h.como_texto().unwrap().to_string())
        .collect()
}

/// La [`huella`] del JSON de `v`, la que el generador calcula con `JSON.stringify` sobre el resultado de
/// Node de ese mismo caso: el orden de las claves y la forma de los números tienen que ser los de Node.
///
/// # Panics
/// Si `v` no se puede serializar (un número no finito): es un fallo de la prueba.
pub fn huella_de_valor(v: &Valor) -> String {
    huella(&escribir(v).unwrap())
}

/// Sustituye las marcas de ruta en cada texto de `v` (las claves no llevan marcas).
fn restituir_valor(v: &Valor, marcas: &[(&str, &Path)]) -> Valor {
    match v {
        Valor::Texto(t) => Valor::Texto(restituir(t, marcas)),
        Valor::Lista(l) => Valor::Lista(l.iter().map(|x| restituir_valor(x, marcas)).collect()),
        Valor::Objeto(o) => Valor::Objeto(Objeto::desde_pares(
            o.iter()
                .map(|(k, x)| (k.to_string(), restituir_valor(x, marcas)))
                .collect(),
        )),
        otro => otro.clone(),
    }
}

/// Carga el oráculo congelado de un generador que dejaba BASES de Node en una carpeta (`oraculo`, de
/// `tests/datos/`, lo empaqueta `congelar_bases.mjs`): reconstruye cada base desde su volcado en
/// `dir/<fichero>` (la misma ruta en que la dejaba el generador) y devuelve la `referencia.json` que
/// escribía, con `{{RAIZ}}` = `dir` y `{{REPO}}` = la raíz del repositorio. Es lo que devolvía el retirado
/// `oraculo_en`, así que la prueba solo cambia de dónde sale la referencia.
///
/// # Panics
/// Si el fichero falta o está mal formado: es el fallo de la prueba.
pub fn cargar_bases(oraculo: &str, dir: &Path) -> Valor {
    let ruta = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/datos")
        .join(oraculo);
    let texto = std::fs::read_to_string(&ruta)
        .unwrap_or_else(|e| panic!("falta el oráculo congelado {}: {e}", ruta.display()));
    let doc = leer(&texto).unwrap();
    for base in doc.campo("bases").and_then(Valor::como_lista).unwrap() {
        let fichero = dir.join(base.campo("fichero").and_then(Valor::como_texto).unwrap());
        engram_motor::almacen::volcado::construir_en(&fichero, base.campo("volcado").unwrap());
    }
    let repo = super::raiz_repo();
    restituir_valor(
        doc.campo("referencia").unwrap(),
        &[("REPO", repo.as_path()), ("RAIZ", dir)],
    )
}

/// Sustituye, en cada texto de `v` que EMPIEZA por la ruta de una de las `raices`, ese prefijo por su
/// marca `{{<marca>:esc}}` y deja el resto con barras normales (las mismas en Windows y en Linux, así la
/// clave de la llamada no depende de la máquina que la grabó). Se usa la forma `:esc` porque el texto
/// acaba dentro de un JSON y el generador la restituye con las barras duplicadas. Inversa, para la
/// salida de Node, de lo que hace [`restituir`] con las marcas de ruta.
fn marcar_rutas(v: &Valor, raices: &[(&str, &Path)]) -> Valor {
    match v {
        Valor::Texto(t) => {
            for (marca, ruta) in raices {
                if let Some(resto) = t.strip_prefix(ruta.to_string_lossy().as_ref()) {
                    return Valor::Texto(format!(
                        "{{{{{marca}:esc}}}}{}",
                        resto.replace('\\', "/")
                    ));
                }
            }
            v.clone()
        }
        Valor::Lista(l) => Valor::Lista(l.iter().map(|x| marcar_rutas(x, raices)).collect()),
        Valor::Objeto(o) => Valor::Objeto(Objeto::desde_pares(
            o.iter()
                .map(|(k, x)| (k.to_string(), marcar_rutas(x, raices)))
                .collect(),
        )),
        otro => otro.clone(),
    }
}

/// El JSON de `casos` listo para viajar como [`Arg::Fichero`] junto a un [`Arg::Arbol`] de `raiz`: cada
/// texto que empieza por `raiz` (o por la raíz del repositorio) lleva esa carpeta como marca y el resto
/// con barras normales, así la clave de la llamada no depende de la máquina ni de la carpeta temporal
/// de esta ejecución. Quien pasa la ruta también a Rust debe darle la MISMA forma (carpeta natural y
/// resto con `/`), que es la que Node recibe al restituir la marca.
///
/// # Panics
/// Si `casos` no se puede serializar (un número no finito): es un fallo de la prueba.
pub fn entrada_marcada(casos: &Valor, raiz: Option<&Path>) -> String {
    let repo = super::raiz_repo();
    let mut raices: Vec<(&str, &Path)> = Vec::new();
    if let Some(r) = raiz {
        raices.push(("RAIZ", r));
    }
    raices.push(("REPO", repo.as_path()));
    escribir(&marcar_rutas(casos, &raices)).unwrap()
}

/// Cuerpo común de las pruebas que evalúan una función de un módulo de Node (o un incorporado de
/// JavaScript) sobre una lista de casos: lo importa, aplica `cuerpo` a cada caso y escribe la lista de
/// resultados en JSON. Es el guion que antes armaba `comun::evaluar`; vive aquí porque su texto es parte
/// de la CLAVE de la llamada congelada (si cambia, el oráculo hay que regrabarlo).
fn guion_de_evaluar(cuerpo: &str, env: &[(&str, &str)]) -> String {
    let mut guion = String::new();
    for (k, v) in env {
        // Las variables van antes del `import`: algunos módulos de Node leen su configuración al cargar.
        guion.push_str(&format!(
            "process.env[{}] = {};\n",
            super::literal_json(k),
            super::literal_json(v)
        ));
    }
    guion.push_str(&format!(
        "const fs = require('fs'); const {{ pathToFileURL }} = require('url'); const path = require('path');\n\
         (async () => {{\n\
           const m = process.argv[2] ? await import(pathToFileURL(path.join(process.argv[3], process.argv[2])).href) : undefined;\n\
           const casos = JSON.parse(fs.readFileSync(process.argv[1], 'utf8'));\n\
           const f = (caso) => {{ {cuerpo} }};\n\
           process.stdout.write(JSON.stringify(casos.map(f)));\n\
         }})();"
    ));
    guion
}

/// Arma la llamada de Node que aplica `cuerpo` a cada caso de `casos` (guion y argumentos, la CLAVE de
/// lo congelado) y se la da a `llamar`. Si `modulo` (ruta relativa a la raíz del repo, p. ej.
/// `src/adn.js`) es `Some`, `m` es su espacio de nombres; `env` se pone antes de importarlo; `raiz` es la
/// carpeta que la prueba ha montado y a la que apuntan rutas de `casos` (viaja como árbol, con las fechas
/// de sus ficheros si el `bool` es cierto, y las rutas como marca). Los números salen de `JSON.stringify`
/// (`NaN` e infinitos serían `null`).
fn con_llamada<R>(
    modulo: Option<&str>,
    cuerpo: &str,
    casos: &Valor,
    env: &[(&str, &str)],
    raiz: Option<(&Path, bool)>,
    llamar: impl FnOnce(&str, &[Arg<'_>]) -> R,
) -> R {
    let entrada = entrada_marcada(casos, raiz.map(|(r, _)| r));
    let guion = guion_de_evaluar(cuerpo, env);
    let mut args = vec![
        Arg::Fichero(&entrada),
        Arg::Texto(modulo.unwrap_or("")),
        Arg::Raiz,
    ];
    match raiz {
        Some((r, true)) => args.push(Arg::ArbolFechado(r)),
        Some((r, false)) => args.push(Arg::Arbol(r)),
        None => {}
    }
    llamar(&guion, &args)
}

/// Lo que Node respondió en `oraculo` al aplicar `cuerpo` a cada caso de `casos`, ya leído (ver
/// [`con_llamada`] para los parámetros).
fn evaluar(
    oraculo: &str,
    modulo: Option<&str>,
    cuerpo: &str,
    casos: &Valor,
    env: &[(&str, &str)],
    raiz: Option<(&Path, bool)>,
) -> Valor {
    con_llamada(modulo, cuerpo, casos, env, raiz, |guion, args| {
        leer(&salida(oraculo, guion, args)).unwrap()
    })
}

/// Como [`evaluar_modulo`] (o [`evaluar_js`] si `modulo` es `None`, y con las variables de entorno
/// `env`) pero devuelve solo la [`huella_de_valor`] del resultado de Node de cada caso: para las
/// pruebas cuya respuesta entera pesaría decenas de MB. Ver [`huellas_de_lista`] para lo que se pierde.
/// `raiz` es la carpeta montada por la prueba, como en [`evaluar_modulo_en`].
///
/// # Panics
/// Igual que [`salida`].
pub fn evaluar_huellas(
    oraculo: &str,
    modulo: Option<&str>,
    cuerpo: &str,
    casos: &Valor,
    env: &[(&str, &str)],
    raiz: Option<&Path>,
) -> Vec<String> {
    con_llamada(
        modulo,
        cuerpo,
        casos,
        env,
        raiz.map(|r| (r, false)),
        |guion, args| huellas_de_lista(oraculo, guion, args),
    )
}

/// Respuesta congelada de Node a `cuerpo` sobre cada caso de `casos`, con `m` = el módulo ESM `modulo`.
///
/// # Panics
/// Igual que [`salida`].
pub fn evaluar_modulo(oraculo: &str, modulo: &str, cuerpo: &str, casos: &Valor) -> Valor {
    evaluar(oraculo, Some(modulo), cuerpo, casos, &[], None)
}

/// Como [`evaluar_modulo`] con variables de entorno puestas antes de importar el módulo.
///
/// # Panics
/// Igual que [`salida`].
pub fn evaluar_modulo_con_env(
    oraculo: &str,
    modulo: &str,
    cuerpo: &str,
    casos: &Valor,
    env: &[(&str, &str)],
) -> Valor {
    evaluar(oraculo, Some(modulo), cuerpo, casos, env, None)
}

/// Como [`evaluar_modulo`] para casos que apuntan a ficheros bajo `raiz` (la carpeta que ha montado la
/// prueba): `raiz` viaja como su árbol (con las fechas de sus ficheros si `fechas`) y las rutas de
/// `casos` como la marca `{{RAIZ}}`.
///
/// # Panics
/// Igual que [`salida`].
pub fn evaluar_modulo_en(
    oraculo: &str,
    modulo: &str,
    cuerpo: &str,
    casos: &Valor,
    raiz: &Path,
    fechas: bool,
) -> Valor {
    evaluar(
        oraculo,
        Some(modulo),
        cuerpo,
        casos,
        &[],
        Some((raiz, fechas)),
    )
}

/// Respuesta congelada de Node a `cuerpo` sobre cada caso, sin módulo: contrasta un incorporado de
/// JavaScript (`normalize`, `localeCompare`...); `m` queda sin definir.
///
/// # Panics
/// Igual que [`salida`].
pub fn evaluar_js(oraculo: &str, cuerpo: &str, casos: &Valor) -> Valor {
    evaluar(oraculo, None, cuerpo, casos, &[], None)
}

/// Lo que Node dio en el escenario `nombre` de `oraculo` (fichero de `tests/datos/` con la forma
/// `{origen, escenarios: {<nombre>: <valor>}}`): la transcripción, ya normalizada por la propia prueba,
/// de una conversación con un proceso de Node en vivo. Se grabó en la última pasada en vivo, antes de
/// sacar Node del repositorio, y desde entonces se mantiene a mano revisando el diff (D-369).
///
/// # Panics
/// Si el fichero falta, está mal formado o no tiene el escenario: es el fallo de la prueba.
pub fn escenario(oraculo: &str, nombre: &str) -> Valor {
    let ruta = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/datos")
        .join(oraculo);
    let texto = std::fs::read_to_string(&ruta)
        .unwrap_or_else(|e| panic!("falta el oráculo congelado {}: {e}", ruta.display()));
    leer(&texto)
        .unwrap()
        .campo("escenarios")
        .and_then(|e| e.campo(nombre))
        .cloned()
        .unwrap_or_else(|| panic!("{oraculo}: no tiene el escenario «{nombre}»"))
}
