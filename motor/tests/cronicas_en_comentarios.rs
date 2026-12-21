//! Trinquete de crónicas en comentarios: el código no cuenta su historia.
//!
//! Por qué: un comentario con una fecha, un código de decisión o «arreglo de la auditoría» envejece
//! en cuanto se publica y nadie lo corrige; la historia va al mensaje del commit y la experiencia a
//! Engram. Limpiar de golpe lo existente no cabe en un solo cambio, así que esta prueba solo
//! impide que EMPEORE: por cada fichero de `motor/src` y `engram/src` cuenta las líneas de
//! comentario con alguna marca y las compara con `datos/cronicas-linea-base.txt`.
//!
//! - Más líneas que la base (o un fichero con marcas que no figura): falla; se quita la crónica.
//! - Menos líneas que la base (o un fichero que ya no existe): falla también, para que la mejora
//!   quede fijada y no se pueda volver a gastar en otro sitio del mismo fichero.
//! - Tras limpiar, `ENGRAM_REGENERAR_LINEA_BASE_CRONICAS=1 cargo test -p engram-motor --test
//!   cronicas_en_comentarios` reescribe la base con lo que hay.
//!
//! Solo se miran las líneas que EMPIEZAN por `//` (cubre `//`, `///` y `//!`); un comentario al
//! final de una línea de código no se detecta a propósito, para no analizar cadenas ni literales.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Variable que, con cualquier valor no vacío, reescribe la línea base en vez de compararla.
const VARIABLE_REGENERAR: &str = "ENGRAM_REGENERAR_LINEA_BASE_CRONICAS";

/// Carpetas de fuentes vigiladas, relativas a la raíz del repositorio.
const CARPETAS: [&str; 2] = ["motor/src", "engram/src"];

/// Línea base versionada, relativa a la raíz del repositorio.
const LINEA_BASE: &str = "motor/tests/datos/cronicas-linea-base.txt";

/// Raíz del repositorio (el crate vive en `<raíz>/motor`).
fn raiz() -> PathBuf {
    let manifiesto = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifiesto
        .parent()
        .map_or(manifiesto.clone(), Path::to_path_buf)
}

fn es_digito(b: &[u8], i: usize) -> bool {
    b.get(i).is_some_and(u8::is_ascii_digit)
}

/// Fin (exclusivo) de la racha de dígitos que empieza en `i`.
fn fin_racha(b: &[u8], i: usize) -> usize {
    let mut f = i;
    while es_digito(b, f) {
        f += 1;
    }
    f
}

/// Valor numérico de `b[i..f]` (rachas de a lo sumo 4 dígitos: no desborda).
fn valor(b: &[u8], i: usize, f: usize) -> u32 {
    b[i..f].iter().fold(0, |a, d| a * 10 + u32::from(d - b'0'))
}

fn es_dia(n: u32) -> bool {
    (1..=31).contains(&n)
}

fn es_mes(n: u32) -> bool {
    (1..=12).contains(&n)
}

/// Código de decisión: `D-` más 2 a 4 dígitos, sin letra o dígito pegado delante ni dígito detrás.
fn tiene_codigo_decision(linea: &str) -> bool {
    let b = linea.as_bytes();
    (0..b.len()).any(|i| {
        b[i] == b'D'
            && b.get(i + 1) == Some(&b'-')
            && (i == 0 || !b[i - 1].is_ascii_alphanumeric())
            && es_digito(b, i + 2)
            && (2..=4).contains(&(fin_racha(b, i + 2) - (i + 2)))
    })
}

/// Fecha. Criterio: rachas de dígitos que no tocan otro dígito y casan con
/// `dd/mm` (día 1-31, mes 1-12, al menos uno de los dos con dos dígitos: `1/2` es una fracción y
/// no cuenta; cubre también `dd/mm/aaaa`), `dd-mm-aaaa` o `aaaa-mm-dd` (año de cuatro dígitos).
fn tiene_fecha(linea: &str) -> bool {
    let b = linea.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if !es_digito(b, i) || (i > 0 && es_digito(b, i - 1)) {
            i += 1;
            continue;
        }
        let e1 = fin_racha(b, i);
        let l1 = e1 - i;
        let sep = b.get(e1).copied();
        if matches!(sep, Some(b'/' | b'-')) && es_digito(b, e1 + 1) {
            let e2 = fin_racha(b, e1 + 1);
            let l2 = e2 - (e1 + 1);
            let (n1, n2) = (valor(b, i, e1), valor(b, e1 + 1, e2));
            let tercera = (b.get(e2).copied() == sep && es_digito(b, e2 + 1)).then(|| {
                let e3 = fin_racha(b, e2 + 1);
                (e3 - (e2 + 1), valor(b, e2 + 1, e3))
            });
            if sep == Some(b'/')
                && l1 <= 2
                && l2 <= 2
                && (l1 == 2 || l2 == 2)
                && es_dia(n1)
                && es_mes(n2)
            {
                return true;
            }
            if sep == Some(b'-') {
                if l1 <= 2
                    && l2 == 2
                    && es_dia(n1)
                    && es_mes(n2)
                    && tercera.is_some_and(|(l, _)| l == 4)
                {
                    return true;
                }
                if l1 == 4
                    && l2 == 2
                    && es_mes(n2)
                    && tercera.is_some_and(|(l, d)| l == 2 && es_dia(d))
                {
                    return true;
                }
            }
        }
        i = e1;
    }
    false
}

/// Todas las marcas de crónica; una línea con varias cuenta una sola vez.
fn tiene_cronica(linea: &str) -> bool {
    let minusculas = linea.to_lowercase();
    tiene_codigo_decision(linea)
        || tiene_fecha(linea)
        || minusculas.contains("auditoría")
        || minusculas.contains("auditoria")
        || minusculas.contains("fix de")
        || linea
            .match_indices("Spark #")
            .any(|(i, m)| es_digito(linea.as_bytes(), i + m.len()))
        || linea.contains("rust.md")
}

/// Líneas de comentario (empiezan por `//` tras los espacios) con alguna marca.
fn lineas_marcadas(fuente: &str) -> usize {
    fuente
        .lines()
        .filter(|l| l.trim_start().starts_with("//") && tiene_cronica(l))
        .count()
}

/// Los `.rs` bajo `dir`, recursivamente.
fn ficheros_rs(dir: &Path, salida: &mut Vec<PathBuf>) -> Result<(), String> {
    let entradas = fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entrada in entradas {
        let ruta = entrada.map_err(|e| e.to_string())?.path();
        if ruta.is_dir() {
            ficheros_rs(&ruta, salida)?;
        } else if ruta.extension().is_some_and(|x| x == "rs") {
            salida.push(ruta);
        }
    }
    Ok(())
}

/// Recuento actual por ruta relativa con barras normales; solo ficheros con recuento > 0.
fn recuento_actual(raiz: &Path) -> Result<BTreeMap<String, usize>, String> {
    let mut rutas = Vec::new();
    for carpeta in CARPETAS {
        ficheros_rs(&raiz.join(carpeta), &mut rutas)?;
    }
    let mut mapa = BTreeMap::new();
    for ruta in rutas {
        let fuente = fs::read_to_string(&ruta).map_err(|e| format!("{}: {e}", ruta.display()))?;
        let n = lineas_marcadas(&fuente);
        if n > 0 {
            let rel = ruta.strip_prefix(raiz).map_err(|e| e.to_string())?;
            mapa.insert(rel.to_string_lossy().replace('\\', "/"), n);
        }
    }
    Ok(mapa)
}

fn leer_base(ruta: &Path) -> Result<BTreeMap<String, usize>, String> {
    let texto = fs::read_to_string(ruta).map_err(|e| format!("{}: {e}", ruta.display()))?;
    let mut mapa = BTreeMap::new();
    for linea in texto.lines().filter(|l| !l.is_empty()) {
        let (r, n) = linea
            .split_once('\t')
            .ok_or_else(|| format!("línea base mal formada: {linea:?}"))?;
        let n = n
            .parse()
            .map_err(|_| format!("recuento ilegible: {linea:?}"))?;
        mapa.insert(r.to_owned(), n);
    }
    Ok(mapa)
}

fn escribir_base(ruta: &Path, mapa: &BTreeMap<String, usize>) -> Result<(), String> {
    let mut texto = String::new();
    for (r, n) in mapa {
        texto.push_str(&format!("{r}\t{n}\n"));
    }
    fs::write(ruta, texto).map_err(|e| format!("{}: {e}", ruta.display()))
}

/// Diferencias entre la base y lo actual, una línea por fichero.
fn diferencias(base: &BTreeMap<String, usize>, ahora: &BTreeMap<String, usize>) -> Vec<String> {
    let mut rutas: Vec<&String> = base.keys().chain(ahora.keys()).collect();
    rutas.sort();
    rutas.dedup();
    rutas
        .into_iter()
        .filter_map(|r| {
            let (b, a) = (
                base.get(r).copied().unwrap_or(0),
                ahora.get(r).copied().unwrap_or(0),
            );
            match a.cmp(&b) {
                std::cmp::Ordering::Equal => None,
                std::cmp::Ordering::Greater => Some(format!("  SUBE   {r}: base {b}, ahora {a}")),
                std::cmp::Ordering::Less => Some(format!("  BAJA   {r}: base {b}, ahora {a}")),
            }
        })
        .collect()
}

#[test]
fn las_cronicas_en_comentarios_no_crecen_ni_se_olvidan_de_bajar() {
    let raiz = raiz();
    let ruta_base = raiz.join(LINEA_BASE);
    let ahora = recuento_actual(&raiz).expect("recorrer los fuentes");
    if std::env::var_os(VARIABLE_REGENERAR).is_some_and(|v| !v.is_empty()) {
        escribir_base(&ruta_base, &ahora).expect("escribir la línea base");
        return;
    }
    let base = leer_base(&ruta_base).expect("leer la línea base");
    let dif = diferencias(&base, &ahora);
    assert!(
        dif.is_empty(),
        "\nCrónicas en comentarios distintas de la línea base ({LINEA_BASE}):\n{}\n\n\
         SUBE: quita la crónica del comentario (fecha, código de decisión, «auditoría», «fix de», \
         «Spark #n», «rust.md»); la historia va al commit y la experiencia a Engram.\n\
         BAJA: has limpiado; regenera la base con {VARIABLE_REGENERAR}=1 para fijar la mejora.\n",
        dif.join("\n")
    );
}

#[test]
fn detector_codigo_de_decision() {
    for si in ["// ver D-728", "// (D-83)", "//D-12 y", "// D-1234."] {
        assert!(tiene_codigo_decision(si), "{si}");
    }
    for no in [
        "// ID-728",
        "// D-7",
        "// D-12345",
        "// d-728",
        "// D-",
        "// D-ab",
    ] {
        assert!(!tiene_codigo_decision(no), "{no}");
    }
}

#[test]
fn detector_fechas() {
    for si in [
        "// el 03/11/2026",
        "// el 3-11-2026",
        "// 2026-11-03",
        "// el 20/12",
        "// 3/11",
        "// 31/12/26",
    ] {
        assert!(tiene_fecha(si), "{si}");
    }
    for no in [
        "// la fracción 1/2",
        "// 1/2/3",
        "// 32/12",
        "// 20/13",
        "// 2026-13-01",
        "// 2026-11-32",
        "// 10-12",
        "// 123/12",
        "// 3-11-26",
    ] {
        assert!(!tiene_fecha(no), "{no}");
    }
}

#[test]
fn detector_palabras_y_referencias() {
    for si in [
        "// la auditoría",
        "// AUDITORIA previa",
        "// Fix de la carrera",
        "// Spark #12",
        "// según rust.md",
    ] {
        assert!(tiene_cronica(si), "{si}");
    }
    for no in [
        "// auditable",
        "// fixture de pruebas",
        "// Spark # sin número",
        "// Spark 12",
        "// rustamd",
        "// texto sin más",
    ] {
        assert!(!tiene_cronica(no), "{no}");
    }
}

#[test]
fn solo_cuentan_lineas_de_comentario_y_una_vez_cada_una() {
    let fuente =
        "let a = \"D-728\";\n  /// D-728 y 03/11/2026 y auditoría\n//! rust.md\n// limpio\n";
    assert_eq!(lineas_marcadas(fuente), 2);
}
