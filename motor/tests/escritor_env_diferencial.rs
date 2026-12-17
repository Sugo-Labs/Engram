//! Prueba DIFERENCIAL de `escritor_env` contra `src/env-file.js` de Node (importado en solo
//! lectura): detección de final de línea, análisis de asignaciones, fijar y retirar claves (texto
//! resultante byte a byte) y la aplicación atómica sobre ficheros de verdad (en carpetas
//! temporales, nunca el `.env` real). Casos fijos de cada rama y miles al azar de semilla fija.
//!
//! Oráculo CONGELADO: `tests/datos/escritor_env_diferencial_node.json`, grabado el 2026-12-10 con
//! `congelar_llamadas.mjs` (Node 24) a partir de las entradas de esta misma prueba (semilla fija).
//! Ya no lanza `node`; tras borrarlo el JSON se mantiene como los vectores del instalador (D-369):
//! se edita a propósito revisando el diff. Plataforma: independiente.

mod comun;

const ORACULO: &str = "escritor_env_diferencial_node.json";

use comun::congelado::evaluar_modulo;
use comun::{dir_temporal, Azar};
use engram_motor::escritor_env::{
    analizar_asignaciones, aplicar_en_fichero, detectar_eol, fijar_clave, retirar_clave,
    valor_de_clave, Autor,
};
use engram_motor::json::{Objeto, Valor};

const MODULO: &str = "src/env-file.js";

fn t(s: &str) -> Valor {
    Valor::Texto(s.to_string())
}
fn n(x: f64) -> Valor {
    Valor::Numero(x)
}
fn lista<I: IntoIterator<Item = Valor>>(v: I) -> Valor {
    Valor::Lista(v.into_iter().collect())
}

/// Líneas típicas de un `.env` vivo, con sus rarezas.
const LINEAS: &[&str] = &[
    "# comentario",
    "  # comentario sangrado",
    "#A=1",
    "# ── Ajustado desde el panel (2026-09-21T10:00:00.000Z) ──",
    "# ── Ajustado desde el panel (2026-01-01T10:00:00.000Z) ──",
    "A=1",
    "A=2",
    "  A = 3",
    "B=hola",
    "B = \"con espacios\"",
    "C='simple'",
    "C=\"sin cerrar",
    "D=",
    "D=a#b",
    "E=1 # cola",
    "export A=1",
    "A",
    "=x",
    "Ñ=1",
    "_X9=ok",
    "9X=no",
    "A=ñandú",
    "B=\u{2028}x",
    "A=\"\"",
    "",
    "   ",
    "\t",
    "C:\\ruta\\sin\\escapar",
    "A=C:\\ruta\\sin\\escapar",
];

const CLAVES: &[&str] = &["A", "B", "C", "D", "E", "F", "Ñ", "_X9"];

const VALORES: &[&str] = &[
    "",
    "1",
    " x ",
    "a#b",
    "q\"uote",
    "C:\\dir\\sub",
    "ñandú",
    " ",
    "#",
    "'x'",
    "\"y\"",
    "a b",
    "\t",
];

/// Instantes: el del banner del día, el mismo día más tarde, el día siguiente y otro año.
const AHORAS: &[i64] = &[
    1_790_000_000_000,
    1_790_000_000_000 + 3_600_000,
    1_790_000_000_000 + 86_400_000,
    1_900_000_000_000,
    1_789_000_000_000,
];

fn texto_env_al_azar(az: &mut Azar) -> String {
    let k = az.hasta(9);
    let eol = *az.elegir(&["\n", "\r\n", "\n", "\r\n", "\r"]);
    let mut s: Vec<&str> = (0..k).map(|_| *az.elegir(LINEAS)).collect();
    if az.chance(10) {
        s.push("");
    }
    let mut texto = s.join(eol);
    // Un final mezclado y un salto final ausente o presente.
    if az.chance(60) {
        texto.push_str(eol);
    }
    if az.chance(15) {
        texto.push_str("\r\n");
    }
    texto
}

#[test]
fn eol_y_asignaciones_como_node() {
    let mut az = Azar::new(0x5EED_0901);
    let mut casos: Vec<String> = (0..5000).map(|_| texto_env_al_azar(&mut az)).collect();
    casos.extend(["", "\n", "\r\n", "A=1", "\r", "A=1\r\nB=2\n"].map(String::from));
    let entrada = lista(casos.iter().map(|c| t(c)));
    let esperado = evaluar_modulo(
        ORACULO,
        MODULO,
        "return { eol: m.detectarEol(caso), mapa: [...m.parsearEnv(caso)].map(([k, v]) => [k, v.valor, v.linea]), a: m.valorDeClave(caso, 'A'), b: m.valorDeClave(caso, 'B') };",
        &entrada,
    );
    let mut con_asignaciones = 0;
    for (c, e) in casos.iter().zip(esperado.como_lista().unwrap()) {
        assert_eq!(
            detectar_eol(c),
            e.campo("eol").unwrap().como_texto().unwrap(),
            "{c:?}"
        );
        let propio = analizar_asignaciones(c);
        let nodo = e.campo("mapa").unwrap().como_lista().unwrap();
        assert_eq!(propio.len(), nodo.len(), "{c:?}");
        for (p, x) in propio.iter().zip(nodo) {
            let x = x.como_lista().unwrap();
            assert_eq!(p.clave, x[0].como_texto().unwrap(), "{c:?}");
            assert_eq!(p.valor, x[1].como_texto().unwrap(), "{c:?}");
            assert_eq!(p.linea as f64, x[2].como_numero().unwrap(), "{c:?}");
        }
        con_asignaciones += usize::from(!propio.is_empty());
        assert_eq!(
            valor_de_clave(c, "A").as_deref(),
            e.campo("a").unwrap().como_texto(),
            "{c:?}"
        );
        assert_eq!(
            valor_de_clave(c, "B").as_deref(),
            e.campo("b").unwrap().como_texto(),
            "{c:?}"
        );
    }
    assert!(con_asignaciones > 3000, "{con_asignaciones}");
}

struct Cambio {
    texto: String,
    clave: &'static str,
    valor: Option<&'static str>,
    ahora: i64,
}

fn cambios_al_azar(az: &mut Azar, cuantos: usize) -> Vec<Cambio> {
    (0..cuantos)
        .map(|_| Cambio {
            texto: texto_env_al_azar(az),
            clave: az.elegir(CLAVES),
            valor: az.chance(70).then(|| *az.elegir(VALORES)),
            ahora: *az.elegir(AHORAS),
        })
        .collect()
}

fn cambio_a_valor(c: &Cambio) -> Valor {
    let mut o = Objeto::new();
    o.insertar("texto", t(&c.texto));
    o.insertar("clave", t(c.clave));
    o.insertar("valor", c.valor.map_or(Valor::Nulo, t));
    o.insertar("ahora", n(c.ahora as f64));
    Valor::Objeto(o)
}

#[test]
fn fijar_y_retirar_como_node() {
    let mut az = Azar::new(0x5EED_0902);
    let casos = cambios_al_azar(&mut az, 6000);
    let entrada = lista(casos.iter().map(cambio_a_valor));
    let esperado = evaluar_modulo(
        ORACULO,
        MODULO,
        "const o = { ahora: new Date(caso.ahora) }; return { fijar: m.fijarClave(caso.texto, caso.clave, caso.valor ?? 'x', o), retirar: m.retirarClave(caso.texto, caso.clave, o) };",
        &entrada,
    );
    let (mut con_duplicados, mut con_banner_reusado, mut con_retiro) = (0, 0, 0);
    for (c, e) in casos.iter().zip(esperado.como_lista().unwrap()) {
        let valor = c.valor.unwrap_or("x");
        let fijado = fijar_clave(&c.texto, c.clave, valor, c.ahora, Autor::Panel);
        assert_eq!(
            fijado,
            e.campo("fijar").unwrap().como_texto().unwrap(),
            "fijarClave({:?}, {}, {valor:?}, {})",
            c.texto,
            c.clave,
            c.ahora
        );
        let retirado = retirar_clave(&c.texto, c.clave, c.ahora, Autor::Panel);
        assert_eq!(
            retirado,
            e.campo("retirar").unwrap().como_texto().unwrap(),
            "retirarClave({:?}, {}, {})",
            c.texto,
            c.clave,
            c.ahora
        );
        con_duplicados += usize::from(fijado.contains("# duplicado, desactivado"));
        con_banner_reusado += usize::from(
            fijado.matches("Ajustado desde el panel").count()
                > c.texto.matches("Ajustado desde el panel").count()
                && fijado.matches("Ajustado desde el panel").count() == 1,
        );
        con_retiro += usize::from(retirado != c.texto);
    }
    assert!(con_duplicados > 100, "duplicados {con_duplicados}");
    assert!(con_banner_reusado > 100, "banners {con_banner_reusado}");
    assert!(con_retiro > 500, "retiros {con_retiro}");
}

#[test]
fn aplicar_en_fichero_como_node() {
    let mut az = Azar::new(0x5EED_0903);
    // Cada caso decide si el fichero existía antes.
    let casos: Vec<(Option<String>, &'static str, Option<&'static str>, i64)> = (0..500)
        .map(|_| {
            (
                az.chance(85).then(|| texto_env_al_azar(&mut az)),
                *az.elegir(CLAVES),
                az.chance(70).then(|| *az.elegir(VALORES)),
                *az.elegir(AHORAS),
            )
        })
        .collect();
    let entrada = lista(
        casos
            .iter()
            .enumerate()
            .map(|(i, (texto, clave, valor, ahora))| {
                let mut o = Objeto::new();
                o.insertar("i", n(i as f64));
                o.insertar("texto", texto.as_deref().map_or(Valor::Nulo, t));
                o.insertar("clave", t(clave));
                o.insertar("valor", valor.map_or(Valor::Nulo, t));
                o.insertar("ahora", n(*ahora as f64));
                Valor::Objeto(o)
            }),
    );
    let esperado = evaluar_modulo(
        ORACULO,
        MODULO,
        "const os = require('os'); const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'engram-envfile-')); const ruta = path.join(dir, '.env'); if (caso.texto !== null) fs.writeFileSync(ruta, caso.texto, 'utf-8'); const r = m.aplicarEnFichero(ruta, caso.clave, caso.valor, { ahora: new Date(caso.ahora) }); const contenido = fs.existsSync(ruta) ? fs.readFileSync(ruta, 'utf-8') : null; const huerfano = fs.existsSync(ruta + '.tmp'); fs.rmSync(dir, { recursive: true, force: true }); return { fileValue: r.fileValue, creado: r.creado, contenido, huerfano };",
        &entrada,
    );
    let dir = dir_temporal("escritor-env");
    let (mut creados, mut escritos) = (0, 0);
    for (i, ((texto, clave, valor, ahora), e)) in
        casos.iter().zip(esperado.como_lista().unwrap()).enumerate()
    {
        let ruta = dir.join(format!("caso{i}.env"));
        if let Some(tx) = texto {
            std::fs::write(&ruta, tx).unwrap();
        }
        let r = aplicar_en_fichero(&ruta, clave, *valor, *ahora).unwrap();
        let contenido = ruta
            .exists()
            .then(|| std::fs::read_to_string(&ruta).unwrap());
        assert_eq!(
            r.valor_en_fichero.as_deref(),
            e.campo("fileValue").unwrap().como_texto(),
            "caso {i}: {texto:?} {clave} {valor:?}"
        );
        assert_eq!(
            r.creado,
            e.campo("creado").unwrap().como_booleano().unwrap(),
            "caso {i}"
        );
        assert_eq!(
            contenido.as_deref(),
            e.campo("contenido").unwrap().como_texto(),
            "caso {i}"
        );
        assert!(!e.campo("huerfano").unwrap().como_booleano().unwrap());
        let mut temporal = ruta.as_os_str().to_owned();
        temporal.push(".tmp");
        assert!(
            !std::path::Path::new(&temporal).exists(),
            "temporal huérfano en el caso {i}"
        );
        creados += usize::from(r.creado);
        escritos += usize::from(contenido.is_some());
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(creados > 30 && escritos > 400, "{creados}/{escritos}");
}
