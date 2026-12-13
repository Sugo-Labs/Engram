#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Prueba DIFERENCIAL de la parte de rutas de la tuberia contra Node: `path.resolve`,
//! `basename`, `dirname`, `toLowerCase`, `trim`, el extremo y el token de
//! `src/daemon/rutas-ipc.js` y el ambito de `src/project-scope.js`; y el nombre de usuario
//! contra el del sistema.
//!
//! Por que importa: una sola diferencia en el nombre del extremo hace que cliente y
//! demonio se busquen en sitios distintos. Los casos son fijos (relativas, `..`,
//! mayusculas, separadores mezclados, espacios, no ASCII, UNC, unidades) y de azar con
//! semilla fija (reproducibles).
//!
//! Oraculo CONGELADO: `tests/datos/tuberia_diferencial_node.json`, grabado el 2026-12-10 en Windows
//! con `congelar_llamadas.mjs` (Node 24) a partir de las entradas de esta misma prueba. Ya no lanza
//! `node`; tras borrarlo el JSON se mantiene como los vectores del instalador (D-369): se edita a
//! proposito revisando el diff. Para que lo grabado no dependa de la maquina, Node corrio con un
//! contexto FIJO que Rust reproduce en [`contexto_fijo`]: `process.cwd()` y el usuario de
//! `os.userInfo()` sustituidos por [`CWD_WIN`] y [`USUARIO`], y sin variables `=X:` (antes eran el
//! cwd, el usuario y las unidades reales del proceso). Con ese contexto explicito (reglas de Windows)
//! las comparaciones valen en cualquier sistema. El nombre de usuario, que es de la maquina y no se
//! puede congelar, se contrasta con la orden del sistema que lo da por otra via.

mod comun;

use comun::congelado::{salida, Arg};
use comun::Azar;
use engram_motor::compat_js::{a_minusculas, recortar_js};
use engram_motor::config::Config;
use engram_motor::json::{escribir, leer, Objeto, Valor};
use engram_motor::tuberia::extremo::resolver_instancia;
use engram_motor::tuberia::usuario::nombre_usuario;
use engram_motor::tuberia::{resolver_ambito, ContextoRutas, Plataforma};

/// Oraculo congelado de esta prueba.
const ORACULO: &str = "tuberia_diferencial_node.json";

/// `process.cwd()` con que se grabo el oraculo (Windows).
const CWD_WIN: &str = r"C:\Usuarios\Prueba\proyecto";

/// Usuario de `os.userInfo()` con que se grabo el oraculo.
const USUARIO: &str = "usuario-prueba";

/// El contexto con que se grabo: reglas de Windows, [`CWD_WIN`] y ninguna variable `=X:`.
fn contexto_fijo() -> ContextoRutas {
    ContextoRutas::nuevo(Plataforma::Windows, CWD_WIN)
}

fn texto(s: &str) -> Valor {
    Valor::Texto(s.to_string())
}

fn lista(v: &[String]) -> Valor {
    Valor::Lista(v.iter().map(|s| texto(s)).collect())
}

fn objeto(pares: Vec<(&str, Valor)>) -> Valor {
    Valor::Objeto(Objeto::desde_pares(
        pares.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
    ))
}

/// Comienzo de todos los guiones: lee la entrada (primer argumento) en `c` y fija el contexto con que
/// se graba (ver la cabecera). El segundo argumento es la raiz del repositorio.
const PRELUDIO: &str = r#"
const fs = require('fs'); const path = require('path'); const { pathToFileURL } = require('url');
const c = JSON.parse(fs.readFileSync(process.argv[1], 'utf8'));
process.cwd = () => c.cwd_win;
require('os').userInfo = () => ({ username: c.usuario });
for (const k of Object.keys(process.env)) if (k.startsWith('=')) delete process.env[k];
"#;

/// Lo que respondio Node al guion `cuerpo` (tras el [`PRELUDIO`]) sobre `entrada`, con el contexto fijo
/// anadido a la entrada.
fn correr(cuerpo: &str, entrada: Vec<(&str, Valor)>) -> Valor {
    let mut pares = entrada;
    pares.push(("cwd_win", texto(CWD_WIN)));
    pares.push(("usuario", texto(USUARIO)));
    let fichero = escribir(&objeto(pares)).unwrap();
    let guion = format!("{PRELUDIO}{cuerpo}");
    leer(&salida(
        ORACULO,
        &guion,
        &[Arg::Fichero(&fichero), Arg::Raiz],
    ))
    .unwrap()
}

fn textos(v: &Valor) -> Vec<String> {
    v.como_lista()
        .unwrap()
        .iter()
        .map(|x| x.como_texto().unwrap().to_string())
        .collect()
}

/// Rutas de prueba: fijas y de azar con semilla.
fn rutas_de_prueba() -> Vec<String> {
    let mut v: Vec<String> = [
        "",
        ".",
        "..",
        "a",
        "a/b",
        r"a\b",
        r"data\memories.db",
        "data/../memories.db",
        r"..\..\..\..\..\..\x",
        r"C:\Users\Alguien\Datos\Mem.DB",
        r"c:\users\ALGUIEN\datos\mem.db",
        r"C:/Users/Alguien/x.db",
        r"C:\Users/Alguien\mezcla/x.db",
        r"C:\a\..\b\.\c.db",
        r"C:\a\b\..\..\..\..\x.db",
        r"C:\con espacios\y  doble\m.db",
        r"C:\Datos\Ñandú\memoria.db",
        r"C:\日本語\ファイル.db",
        "C:\\emoji\\😀\\x.db",
        r"C:\a\b\",
        r"C:\\\a\\\b\\\",
        r"C:\",
        "C:",
        "C:foo",
        r"C:foo\bar",
        r"c:Foo",
        r"D:\otra\unidad.db",
        r"D:foo",
        r"d:",
        r"E:..\x",
        r"\",
        r"\x\y.db",
        "/x/y.db",
        "//",
        r"\\",
        r"\\srv\share",
        r"\\srv\share\x\..\y.db",
        r"\\srv\share\",
        "//srv/share/dir/m.db",
        r"\\srv",
        r"\\\srv\share",
        r"\\?\C:\largo\m.db",
        r"\\.\pipe\algo",
        "/",
        "/a/b/../../..",
        "/a//b///c/",
        "/a/./b",
        "a/./b/../../..",
        "./x",
        "x/.",
        "...",
        ".../x",
        "a/.../b",
        "./.../..",
        " ",
        " a ",
        "a b/c d",
        "\t",
        "é/ü/ñ",
        "😀/..",
        "😀😀/..",
        "😀/a/..",
        "ab/😀/../..",
        "a/..",
        "a/b/..",
        "ab/..",
        "abc/..",
        "abc/../..",
        "..a",
        "a..",
        "a../..",
        "\u{FEFF}x",
        "x\u{85}",
        "C:\\ÀÉÎ\\ΑΣ\\İstanbul.db",
        "C:\\SİSTEMA\\x.db",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let piezas = [
        "a",
        "B",
        "..",
        ".",
        "",
        "é",
        "日本",
        "😀",
        "x y",
        " ",
        "C:",
        "c:",
        "D:",
        r"\\srv\share",
        "//srv/share",
        "/",
        r"\",
        "Ñ",
        "ß",
        "Σ",
        "İ",
        "...",
        "dir.db",
    ];
    let seps = ["/", r"\", r"\\", "//", "/\\", ""];
    let mut azar = Azar::new(0x7E_B0_C0_DE);
    for _ in 0..1500 {
        let n = 1 + azar.hasta(7);
        let mut s = String::new();
        for i in 0..n {
            if i > 0 {
                s.push_str(azar.elegir(&seps));
            }
            s.push_str(azar.elegir(&piezas));
        }
        v.push(s);
    }
    v
}

fn compara(nombre: &str, entradas: &[String], rust: Vec<String>, node: Vec<String>) {
    assert_eq!(entradas.len(), node.len());
    let fallos: Vec<String> = entradas
        .iter()
        .zip(rust.iter().zip(node.iter()))
        .filter(|(_, (r, n))| r != n)
        .take(15)
        .map(|(e, (r, n))| format!("  entrada {e:?}\n    rust: {r:?}\n    node: {n:?}"))
        .collect();
    assert!(
        fallos.is_empty(),
        "{nombre}: {} casos distintos de {} (primeros):\n{}",
        entradas
            .iter()
            .zip(rust.iter().zip(node.iter()))
            .filter(|(_, (r, n))| r != n)
            .count(),
        entradas.len(),
        fallos.join("\n")
    );
}

const GUION_PATH: &str = r#"
const out = {
  win_resolve: c.rutas.map(p => path.win32.resolve(p)),
  pos_resolve: c.rutas.map(p => path.posix.resolve(c.cwd_posix, p)),
  win_base: c.rutas.map(p => path.win32.basename(p)),
  pos_base: c.rutas.map(p => path.posix.basename(p)),
  win_dir: c.rutas.map(p => path.win32.dirname(p)),
  pos_dir: c.rutas.map(p => path.posix.dirname(p)),
  lower: c.rutas.map(p => p.toLowerCase()),
  trim: c.rutas.map(p => p.trim()),
};
process.stdout.write(JSON.stringify(out));
"#;

#[test]
fn rutas_resolver_basename_dirname_lower_trim_contra_node() {
    let rutas = rutas_de_prueba();
    let cwd_posix = "/home/usuario/proyecto";
    let node = correr(
        GUION_PATH,
        vec![("rutas", lista(&rutas)), ("cwd_posix", texto(cwd_posix))],
    );

    let pos = ContextoRutas::nuevo(Plataforma::Posix, cwd_posix);
    compara(
        "posix resolve",
        &rutas,
        rutas.iter().map(|r| pos.resolver(r)).collect(),
        textos(node.campo("pos_resolve").unwrap()),
    );
    compara(
        "posix basename",
        &rutas,
        rutas.iter().map(|r| pos.nombre_base(r)).collect(),
        textos(node.campo("pos_base").unwrap()),
    );
    compara(
        "posix dirname",
        &rutas,
        rutas.iter().map(|r| pos.directorio_de(r)).collect(),
        textos(node.campo("pos_dir").unwrap()),
    );

    // Windows: `resolve` usa el cwd y las variables `=X:`, las del contexto fijo con que se grabo.
    let win = contexto_fijo();
    compara(
        "win32 basename",
        &rutas,
        rutas.iter().map(|r| win.nombre_base(r)).collect(),
        textos(node.campo("win_base").unwrap()),
    );
    compara(
        "win32 dirname",
        &rutas,
        rutas.iter().map(|r| win.directorio_de(r)).collect(),
        textos(node.campo("win_dir").unwrap()),
    );
    compara(
        "win32 resolve",
        &rutas,
        rutas.iter().map(|r| win.resolver(r)).collect(),
        textos(node.campo("win_resolve").unwrap()),
    );

    compara(
        "toLowerCase",
        &rutas,
        rutas.iter().map(|r| a_minusculas(r)).collect(),
        textos(node.campo("lower").unwrap()),
    );
    compara(
        "trim",
        &rutas,
        rutas.iter().map(|r| recortar_js(r).to_string()).collect(),
        textos(node.campo("trim").unwrap()),
    );
}

#[test]
fn minusculas_y_recorte_con_casos_unicode_especiales() {
    let casos: Vec<String> = [
        "ΑΣ",
        "ΑΣ Β",
        "ΣΑΣ",
        "Σ",
        "İ",
        "I\u{307}",
        "ǅ",
        "ẞ",
        "Å",
        "ÀÉÎ",
        "😀",
        "𐐀",
        "Ⅷ",
        "ΌΣΟΣ",
        "\u{A0}x\u{A0}",
        "\u{FEFF}x",
        "\u{85}x\u{85}",
        "\u{2028}x\u{2029}",
        "\u{180E}x",
        "\u{200B}x",
        "\u{3000}x\u{3000}",
        "  \t\n\r x \u{B}\u{C}",
        "",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let node = correr(
        GUION_PATH,
        vec![("rutas", lista(&casos)), ("cwd_posix", texto("/"))],
    );
    compara(
        "toLowerCase unicode",
        &casos,
        casos.iter().map(|r| a_minusculas(r)).collect(),
        textos(node.campo("lower").unwrap()),
    );
    compara(
        "trim unicode",
        &casos,
        casos.iter().map(|r| recortar_js(r).to_string()).collect(),
        textos(node.campo("trim").unwrap()),
    );
}

/// El usuario es de la maquina y no se puede congelar: antes se contrastaba con
/// `os.userInfo().username` de Node; ahora con la orden del sistema que da el mismo dato por otra
/// via (`whoami` en Windows, que responde `equipo\usuario` en minusculas; `id -un` en Unix, que como
/// libuv mira el usuario efectivo).
#[test]
fn nombre_de_usuario_contra_el_del_sistema() {
    let rust = nombre_usuario().unwrap();
    let (programa, args): (&str, &[&str]) = if cfg!(windows) {
        ("whoami", &[])
    } else {
        ("id", &["-un"])
    };
    let salida = std::process::Command::new(programa)
        .args(args)
        .output()
        .unwrap();
    assert!(salida.status.success(), "{programa} fallo");
    let sistema = String::from_utf8_lossy(&salida.stdout).trim().to_string();
    if cfg!(windows) {
        let nombre = sistema.rsplit('\\').next().unwrap_or_default();
        assert_eq!(
            nombre.to_lowercase(),
            rust.to_lowercase(),
            "whoami: {sistema}"
        );
    } else {
        assert_eq!(sistema, rust);
    }
}

const GUION_EXTREMO: &str = r#"
(async () => {
  const r = await import(pathToFileURL(path.join(process.argv[2], 'src', 'daemon', 'rutas-ipc.js')).href);
  const out = { extremo: [], token: [] };
  for (const p of c.rutas) {
    out.extremo.push(r.ipcEndpoint(p));
    out.token.push(r.tokenPath(p));
  }
  process.stdout.write(JSON.stringify(out));
})();
"#;

#[test]
fn extremo_y_token_contra_rutas_ipc_de_node() {
    let mut rutas = rutas_de_prueba();
    rutas.truncate(400); // el diferencial de rutas ya cubre el azar; aqui basta una muestra amplia
    let node = correr(GUION_EXTREMO, vec![("rutas", lista(&rutas))]);
    let ctx = contexto_fijo();
    // En Windows el extremo no mira el entorno (es una tuberia con nombre, no un socket en disco).
    let config = Config::desde_pares::<_, &str, &str>([]);

    let mut extremos = Vec::new();
    let mut tokens = Vec::new();
    for r in &rutas {
        let i = resolver_instancia(&ctx, USUARIO, r, &config).unwrap();
        extremos.push(i.extremo);
        tokens.push(i.ruta_token.to_string_lossy().into_owned());
    }
    compara(
        "extremo",
        &rutas,
        extremos,
        textos(node.campo("extremo").unwrap()),
    );
    compara(
        "token",
        &rutas,
        tokens,
        textos(node.campo("token").unwrap()),
    );
}

const GUION_AMBITO: &str = r#"
(async () => {
  const m = await import(pathToFileURL(path.join(process.argv[2], 'src', 'project-scope.js')).href);
  const out = { r: [] };
  for (const k of c.casos) {
    const env = k.entorno === null ? {} : { ENGRAM_PROJECT_SCOPE: k.entorno };
    const r = m.resolveProjectScope({ explicit: k.explicito === null ? undefined : k.explicito, env, cwd: k.cwd, home: k.home === null ? '' : k.home });
    out.r.push(r === null ? null : r);
  }
  process.stdout.write(JSON.stringify(out));
})();
"#;
#[test]
fn ambito_de_proyecto_contra_resolve_project_scope() {
    let explicitos: [Option<&str>; 5] = [
        None,
        Some(""),
        Some("  "),
        Some(" Fijo \u{FEFF}"),
        Some("\u{85}x"),
    ];
    let entornos: [Option<&str>; 5] = [
        None,
        Some(""),
        Some("\t"),
        Some(" Desde Env "),
        Some("\u{A0}\u{FEFF}"),
    ];
    let cwds = [
        r"C:\Users\Javi\Proyectos\Alfa",
        r"C:\Users\Javi\Proyectos\Alfa\",
        r"c:\users\javi",
        r"C:\Users\Javi\",
        r"C:\Users\JAVI\.",
        r"C:\Users\Javi\x\..",
        r"C:\",
        r"C:\Proyecto Ñandú 😀",
        r"\\srv\share\Proyecto",
        r"\\srv\share",
        "",
        "Relativa",
        r"..\Padre",
        "/home/u/p",
    ];
    let homes: [Option<&str>; 5] = [
        None,
        Some(""),
        Some(r"C:\Users\Javi"),
        Some(r"c:\USERS\javi\"),
        Some(r"D:\otro"),
    ];

    let mut casos = Vec::new();
    for e in explicitos {
        for en in entornos {
            for cwd in cwds {
                for h in homes {
                    casos.push((e, en, cwd, h));
                }
            }
        }
    }
    // 5*5*14*5 = 1750 casos.
    let valores: Vec<Valor> = casos
        .iter()
        .map(|(e, en, cwd, h)| {
            let opt = |o: &Option<&str>| o.map_or(Valor::Nulo, texto);
            objeto(vec![
                ("explicito", opt(e)),
                ("entorno", opt(en)),
                ("cwd", texto(cwd)),
                ("home", opt(h)),
            ])
        })
        .collect();
    let node = correr(GUION_AMBITO, vec![("casos", Valor::Lista(valores))]);
    // Node lo grabo en Windows: sus reglas de rutas y el contexto fijo.
    let ctx = contexto_fijo();
    let esperados = node.campo("r").unwrap().como_lista().unwrap();
    let mut fallos = Vec::new();
    for ((e, en, cwd, h), n) in casos.iter().zip(esperados) {
        // Node usa `home: ''` para «sin home»: la guarda exige home no vacio.
        let rust = resolver_ambito(&ctx, *e, *en, cwd, *h);
        let node_v = n.como_texto().map(str::to_string);
        if rust != node_v {
            fallos.push(format!(
                "explicito={e:?} entorno={en:?} cwd={cwd:?} home={h:?}\n    rust: {rust:?}\n    node: {node_v:?}"
            ));
        }
    }
    assert!(
        fallos.is_empty(),
        "{} de {} casos distintos:\n{}",
        fallos.len(),
        casos.len(),
        fallos
            .iter()
            .take(10)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}
