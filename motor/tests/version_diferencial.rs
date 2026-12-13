#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Prueba DIFERENCIAL de `actualizador::version` contra `parseSemver` y `compareSemver` de
//! `src/update-check.js`: cada caso de `tests/datos/version_node.json` (lo genera
//! `gen_version.mjs`) trae el texto y lo que Node saca de él.
//!
//! Donde Node rechaza, Rust rechaza. Donde Node acepta, Rust da los mismos números EXCEPTO en tres
//! divergencias deliberadas (D-483 de `MIGRACION.md`), que aquí se clasifican y se cuentan en vez
//! de esconderse: blancos alrededor (Node recorta), ceros a la izquierda y componentes mayores que
//! `u32`. El orden se compara entero, sin excepciones, sobre las versiones comparables.
//!
//! Puente temporal (ver `MIGRACION.md`): al salir Node el JSON queda como vector congelado.

use engram_motor::actualizador::{ErrorVersion, Version};
use engram_motor::compat_js::recortar_js;
use engram_motor::json::{leer, Valor};
use std::cmp::Ordering;
use std::path::Path;

fn referencia() -> Valor {
    let ruta = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/datos/version_node.json");
    let texto = std::fs::read_to_string(&ruta).unwrap_or_else(|e| {
        panic!(
            "falta {} (node motor/tests/datos/gen_version.mjs): {e}",
            ruta.display()
        )
    });
    leer(&texto).unwrap()
}

fn lista<'a>(r: &'a Valor, campo: &str) -> &'a [Valor] {
    r.campo(campo).and_then(Valor::como_lista).unwrap()
}

#[test]
fn el_analisis_coincide_con_parse_semver_salvo_las_divergencias_declaradas() {
    let r = referencia();
    let casos = lista(&r, "analisis");
    assert!(casos.len() >= 3000, "referencia pequeña: {}", casos.len());
    let (mut iguales, mut rechazados, mut por_blancos, mut por_ceros, mut por_desborde) =
        (0usize, 0usize, 0usize, 0usize, 0usize);
    for caso in casos {
        let par = caso.como_lista().unwrap();
        let texto = par[0].como_texto().unwrap();
        let rust = Version::leer(texto);
        let Some(esperado) = par[1].como_lista() else {
            // Node rechaza: Rust rechaza por forma (nunca por ceros ni desborde, que presuponen
            // tres números).
            assert!(
                matches!(rust, Err(ErrorVersion::Forma { .. })),
                "{texto:?}: Node rechaza y Rust dio {rust:?}"
            );
            rechazados += 1;
            continue;
        };
        let numeros: Vec<f64> = esperado.iter().map(|n| n.como_numero().unwrap()).collect();
        if texto != recortar_js(texto) {
            // Divergencia 1: Node recorta blancos y Rust no.
            assert!(matches!(rust, Err(ErrorVersion::Forma { .. })), "{texto:?}");
            // Lo recortado sí se lee igual que Node (con las otras dos divergencias aparte).
            if let Ok(v) = Version::leer(recortar_js(texto)) {
                assert_eq!(
                    [v.mayor(), v.menor(), v.parche()].map(f64::from).to_vec(),
                    numeros
                );
            }
            por_blancos += 1;
            continue;
        }
        let cuerpo = texto.strip_prefix('v').unwrap_or(texto);
        let con_cero = cuerpo.split('.').any(|c| c.len() > 1 && c.starts_with('0'));
        let desborda = numeros.iter().any(|n| *n > f64::from(u32::MAX));
        match rust {
            Ok(v) => {
                assert!(!con_cero && !desborda, "{texto:?}: debía rechazarse");
                assert_eq!(
                    [v.mayor(), v.menor(), v.parche()].map(f64::from).to_vec(),
                    numeros,
                    "{texto:?}"
                );
                iguales += 1;
            }
            Err(ErrorVersion::CeroInicial { .. }) => {
                assert!(con_cero, "{texto:?}");
                por_ceros += 1;
            }
            Err(ErrorVersion::Desborde { .. }) => {
                assert!(desborda && !con_cero, "{texto:?}");
                por_desborde += 1;
            }
            Err(e) => panic!("{texto:?}: Node acepta y Rust dio {e}"),
        }
    }
    eprintln!(
        "{} casos: {iguales} iguales a Node, {rechazados} rechazados por ambos; divergencias \
         declaradas: {por_blancos} por blancos, {por_ceros} por ceros a la izquierda, \
         {por_desborde} por mayor que u32",
        casos.len()
    );
    // La prueba no vale si una categoría se queda sin casos.
    assert!(iguales > 300 && rechazados > 300);
    assert!(por_blancos > 0 && por_ceros > 0 && por_desborde > 0);
}

#[test]
fn el_orden_coincide_con_compare_semver() {
    let r = referencia();
    let pares = lista(&r, "orden");
    assert!(pares.len() >= 3000, "referencia pequeña: {}", pares.len());
    let (mut menor, mut igual, mut mayor) = (0usize, 0usize, 0usize);
    for p in pares {
        let p = p.como_lista().unwrap();
        let (a, b) = (p[0].como_texto().unwrap(), p[1].como_texto().unwrap());
        let esperado = p[2].como_numero().unwrap();
        let obtenido = Version::leer(a).unwrap().cmp(&Version::leer(b).unwrap());
        let signo = match obtenido {
            Ordering::Less => -1.0,
            Ordering::Equal => 0.0,
            Ordering::Greater => 1.0,
        };
        assert_eq!(signo, esperado, "{a} frente a {b}");
        match obtenido {
            Ordering::Less => menor += 1,
            Ordering::Equal => igual += 1,
            Ordering::Greater => mayor += 1,
        }
    }
    eprintln!(
        "{} pares iguales a Node: {menor} menores, {igual} iguales, {mayor} mayores",
        pares.len()
    );
    assert!(menor > 100 && igual > 100 && mayor > 100);
}
