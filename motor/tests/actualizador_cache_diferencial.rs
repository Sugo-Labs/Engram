#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Prueba DIFERENCIAL de `actualizador::{cache, aviso}` contra `readUpdateCache`, `isCacheStale`,
//! `buildUpdateNotice` y `writeUpdateCache` de `src/update-check.js`: `tests/datos/
//! actualizador_cache_node.json` (lo genera `gen_actualizador_cache.mjs` con el código REAL de
//! Node) trae los bytes de cada caché, lo que Node lee de ella, el aviso de una tabla de pares y
//! los ficheros que escribe tras un éxito y tras un fallo. Reloj fijo, carpeta temporal propia.
//!
//! Lo que difiere A PROPÓSITO no se esconde: se clasifica, se cuenta y se exige que cada categoría
//! tenga casos (si no, la prueba no vale). Divergencias (`MIGRACION.md`, sección «Actualizador de
//! la 5.0»):
//! - D-450: un fallo conserva `latest` (Node lo borraba) y por eso un `error` no calla un `latest`
//!   previo en el aviso;
//! - D-451: escritura atómica y tope de 64 KiB al leer;
//! - D-740: el error se recorta a `TOPE_ERROR` (500) y no a los 200 de Node, para que el aviso de versión
//!   no verificada conserve la dirección de descarga;
//! - D-452: el texto del aviso cita `engram actualizar` (sin npm) y escribe SIEMPRE `v` delante de
//!   la versión nueva;
//! - D-711: una caché con `checked_at` FUTURO está rancia (Node la daba por vigente hasta que el reloj
//!   la alcanzara, que con un valor absurdo era nunca);
//! - D-483 (ya existente): el comparador es estricto, así que un `latest` o una instalada con
//!   blancos o ceros a la izquierda, que Node acepta, aquí no se comparan.
//!
//! Puente temporal (ver `MIGRACION.md`): al salir Node el JSON queda como vector congelado.

mod comun;

use comun::dir_temporal;
use engram_motor::actualizador::cache::{
    esta_rancia, leer, registrar_exito, registrar_fallo, Comprobacion, TOPE_ERROR,
};
use engram_motor::actualizador::{aviso_de_version, Version};
use engram_motor::cifra::hex_decodificar;
use engram_motor::json::{leer as leer_json, Valor};
use std::path::Path;

fn referencia() -> Valor {
    let ruta =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/datos/actualizador_cache_node.json");
    let texto = std::fs::read_to_string(&ruta).unwrap_or_else(|e| {
        panic!(
            "falta {} (node motor/tests/datos/gen_actualizador_cache.mjs): {e}",
            ruta.display()
        )
    });
    leer_json(&texto).unwrap()
}

fn lista<'a>(r: &'a Valor, campo: &str) -> &'a [Valor] {
    r.campo(campo).and_then(Valor::como_lista).unwrap()
}

fn texto<'a>(v: &'a Valor, campo: &str) -> &'a str {
    v.campo(campo).and_then(Valor::como_texto).unwrap()
}

fn opcional<'a>(v: &'a Valor, campo: &str) -> Option<&'a str> {
    v.campo(campo).and_then(Valor::como_texto)
}

fn ahora(r: &Valor) -> i64 {
    r.campo("ahora").and_then(Valor::como_numero).unwrap() as i64
}

/// Una versión de Node (`[x, y, z]`) como la de Rust.
fn de_semver(v: &Valor) -> Version {
    let n: Vec<f64> = v
        .como_lista()
        .unwrap()
        .iter()
        .map(|x| x.como_numero().unwrap())
        .collect();
    Version::nueva(n[0] as u32, n[1] as u32, n[2] as u32)
}

#[test]
fn la_lectura_y_la_vigencia_coinciden_con_node() {
    let r = referencia();
    let ahora = ahora(&r);
    let dir = dir_temporal("cache-lectura");
    let fichero = dir.join("update-check.json");
    let casos = lista(&r, "lecturas");
    assert!(casos.len() >= 70, "referencia pequeña: {}", casos.len());
    let (mut ausentes, mut leidas, mut estrictas, mut recortadas) = (0, 0, 0, 0);
    for caso in casos {
        let nombre = texto(caso, "nombre");
        std::fs::write(&fichero, hex_decodificar(texto(caso, "hex")).unwrap()).unwrap();
        let rust = leer(&fichero);
        let rancia = caso.campo("rancia").and_then(Valor::como_booleano).unwrap();
        // La vigencia es idéntica siempre, también sin caché, salvo la fecha futura (D-711).
        let del_futuro = caso
            .campo("nodo")
            .filter(|n| !n.es_nulo())
            .is_some_and(|n| texto(n, "checked_at").parse::<f64>().unwrap() > ahora as f64);
        let rancia = rancia || del_futuro;
        assert_eq!(
            esta_rancia(rust.as_ref(), ahora),
            rancia,
            "{nombre}: vigencia"
        );
        let nodo = caso.campo("nodo").unwrap();
        if nodo.es_nulo() {
            assert_eq!(rust, None, "{nombre}: Node dice «nunca comprobada»");
            ausentes += 1;
            continue;
        }
        let c = rust.unwrap_or_else(|| panic!("{nombre}: Node la lee y Rust no"));
        leidas += 1;
        let esperado: f64 = texto(nodo, "checked_at").parse().unwrap();
        assert_eq!(c.comprobada_ms, esperado, "{nombre}: checked_at");
        // `latest` y `current`: un texto que Node reconoce como versión y Rust no es la
        // divergencia del comparador estricto; si Node no lo reconoce, Rust tampoco.
        for (campo, valor, semver) in [
            ("latest", c.ultima, "latest_semver"),
            ("current", c.actual, "current_semver"),
        ] {
            match (opcional(nodo, campo), nodo.campo(semver)) {
                (Some(_), Some(s)) if !s.es_nulo() => match valor {
                    Some(v) => assert_eq!(v, de_semver(s), "{nombre}: {campo}"),
                    None => estrictas += 1,
                },
                _ => assert_eq!(valor, None, "{nombre}: {campo} no es una versión en Node"),
            }
        }
        // `error`: la misma veracidad de JavaScript y, si es texto, el mismo texto (salvo el tope).
        let veraz = nodo
            .campo("error_veraz")
            .and_then(Valor::como_booleano)
            .unwrap();
        assert_eq!(c.error.is_some(), veraz, "{nombre}: veracidad del error");
        if let (Some(e), Some(t)) = (&c.error, opcional(nodo, "error_texto")) {
            if t.chars().count() > 200 {
                // D-740: Node cortaba a 200; Rust corta en `TOPE_ERROR` (su dueño) y conserva el
                // texto de Node como prefijo.
                assert_eq!(
                    *e,
                    t.chars().take(TOPE_ERROR).collect::<String>(),
                    "{nombre}"
                );
                assert!(
                    e.starts_with(&t.chars().take(200).collect::<String>()),
                    "{nombre}"
                );
                recortadas += 1;
            } else {
                assert_eq!(e, t, "{nombre}: texto del error");
            }
        }
    }
    eprintln!(
        "{} lecturas: {leidas} leídas igual, {ausentes} «nunca comprobada» en ambos; divergencias \
         declaradas: {estrictas} versiones no estrictas (D-483), {recortadas} errores más largos que el tope de Node (D-740)",
        casos.len()
    );
    assert!(leidas > 40 && ausentes > 15);
    assert!(estrictas > 0 && recortadas > 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Las líneas de un aviso salvo las dos que difieren por diseño (versión nueva con su `v` y la
/// orden de actualizar).
fn lineas_comunes(aviso: &str) -> Vec<&str> {
    aviso
        .split('\n')
        .enumerate()
        .filter(|(i, _)| *i != 2 && *i != 4)
        .map(|(_, l)| l)
        .collect()
}

#[test]
fn la_decision_de_avisar_coincide_con_node_salvo_las_divergencias_declaradas() {
    let r = referencia();
    assert_eq!(texto(&r, "sin_cache"), "");
    assert!(aviso_de_version(None, Version::nueva(4, 22, 1)).is_none());
    let casos = lista(&r, "avisos");
    assert!(casos.len() >= 250, "referencia pequeña: {}", casos.len());
    let (mut igual_sin, mut igual_con, mut por_error, mut por_estricto, mut sin_v) =
        (0, 0, 0, 0, 0);
    for caso in casos {
        let actual_txt = texto(caso, "actual");
        let latest_txt = opcional(caso, "latest");
        let error = opcional(caso, "error");
        let node = texto(caso, "node");
        let actual = Version::leer(actual_txt).ok();
        let ultima = latest_txt.and_then(|t| Version::leer(t).ok());
        let cache = Comprobacion {
            comprobada_ms: 1.0,
            actual,
            ultima,
            error: error.map(str::to_string),
        };
        let rust = actual.and_then(|a| aviso_de_version(Some(&cache), a));
        let id = format!("{actual_txt:?} frente a {latest_txt:?} (error {error:?})");
        match (node.is_empty(), rust) {
            (true, None) => igual_sin += 1,
            (false, Some(t)) => {
                assert_eq!(lineas_comunes(node), lineas_comunes(&t), "{id}");
                assert!(
                    t.contains("`engram actualizar`") && !t.contains("npm"),
                    "{id}"
                );
                // La línea de la versión: idéntica cuando Node ya escribe `v` + canónica.
                let linea = node.split('\n').nth(2).unwrap();
                if linea == t.split('\n').nth(2).unwrap() {
                    igual_con += 1;
                } else {
                    // D-452: Rust escribe siempre `vX.Y.Z` (Node, el texto de la caché tal cual).
                    assert!(latest_txt.is_some_and(|l| !l.starts_with('v')), "{id}");
                    sin_v += 1;
                }
            }
            (true, Some(_)) => {
                // Solo puede ser que Node calle por el error y Rust conserve la última conocida.
                assert!(error.is_some(), "{id}: Rust avisa y Node calla sin error");
                por_error += 1;
            }
            (false, None) => {
                // Solo puede ser el comparador estricto: alguna de las dos no es una versión
                // canónica para Rust.
                assert!(
                    actual.is_none() || ultima.is_none(),
                    "{id}: Node avisa y Rust no, con las dos versiones válidas"
                );
                por_estricto += 1;
            }
        }
    }
    eprintln!(
        "{} pares: {igual_sin} sin aviso en ambos, {igual_con} avisos iguales; divergencias \
         declaradas: {por_error} por conservar la última conocida con error (D-450), {sin_v} por \
         la `v` del texto (D-452), {por_estricto} por comparador estricto (D-483)",
        casos.len()
    );
    assert!(igual_sin > 100 && igual_con > 5);
    assert!(por_error > 0 && sin_v > 0 && por_estricto > 0);
}

#[test]
fn los_ficheros_que_escribe_rust_son_los_de_node_byte_a_byte() {
    let r = referencia();
    let dir = dir_temporal("cache-escritura");
    let casos = lista(&r, "escrituras");
    assert!(casos.len() >= 10);
    for (n, caso) in casos.iter().enumerate() {
        // Una caché nueva por caso: Node no conserva nada entre una escritura y la siguiente.
        let fichero = dir
            .join(format!("c{n}"))
            .join("data")
            .join("update-check.json");
        let actual = opcional(caso, "actual").map(|t| Version::leer(t).unwrap());
        let ahora_caso = caso.campo("ahora").and_then(Valor::como_numero).unwrap() as i64;
        match texto(caso, "tipo") {
            "exito" => {
                let latest = Version::leer(texto(caso, "latest")).unwrap();
                registrar_exito(&fichero, ahora_caso, actual, latest).unwrap();
            }
            "fallo" => registrar_fallo(&fichero, ahora_caso, actual, texto(caso, "error")).unwrap(),
            otro => panic!("tipo desconocido {otro}"),
        }
        assert_eq!(
            std::fs::read_to_string(&fichero).unwrap(),
            texto(caso, "node"),
            "caso {n}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn un_fallo_tras_un_exito_conserva_latest_con_el_formato_de_node() {
    let r = referencia();
    let dir = dir_temporal("cache-conservada");
    let casos = lista(&r, "conservadas");
    assert!(!casos.is_empty());
    for (n, caso) in casos.iter().enumerate() {
        let fichero = dir.join(format!("c{n}.json"));
        let actual = Some(Version::leer(texto(caso, "actual")).unwrap());
        let latest = Version::leer(texto(caso, "latest")).unwrap();
        let num = |c: &str| caso.campo(c).and_then(Valor::como_numero).unwrap() as i64;
        registrar_exito(&fichero, num("ahora_exito"), actual, latest).unwrap();
        registrar_fallo(&fichero, num("ahora_fallo"), actual, texto(caso, "error")).unwrap();
        assert_eq!(
            std::fs::read_to_string(&fichero).unwrap(),
            texto(caso, "node"),
            "caso {n}"
        );
        // Y lo que se lee de vuelta es esa versión con el error anotado (D-450).
        let c = leer(&fichero).unwrap();
        assert_eq!(c.ultima, Some(latest));
        assert_eq!(c.error.as_deref(), Some(texto(caso, "error")));
    }
    let _ = std::fs::remove_dir_all(&dir);
}
