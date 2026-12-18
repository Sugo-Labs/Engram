//! Prueba DIFERENCIAL de `engram almacen reparar` contra `bin/repair.js` de Node (casos de
//! `tests/datos/gen_consola.mjs`): bases sanas, vacía, con datos y destrozadas (vectores ausentes,
//! `content_hash` legacy, sesiones mal etiquetadas), reales y simuladas, y con el embebedor
//! fallando a mitad. Se compara el bloque que imprime `repair.js` (la salida de Rust lo lleva al
//! final, tras la fase de vectores sueltos, propia de Rust), el código y el estado de las tablas.
//!
//! `--dry-run` de Node es `--simular` de Rust. El embebedor es el sintético, gemelo del de Node.

use std::path::Path;

use super::banco::{correr, estado_de, Banco};
use crate::almacen::diferencial::estado::{diferencias, Estado};
use crate::herramientas::diferencial::dobles::EmbebedorSintetico;
use crate::herramientas::SinEmbebedor;

/// Los argumentos del caso de Node, traducidos, más la suborden y la base.
fn args_de(args: &[String], ruta: &Path) -> Vec<String> {
    let mut v = vec!["reparar".to_owned()];
    v.extend(args.iter().map(|a| {
        if a == "--dry-run" {
            "--simular".to_owned()
        } else {
            a.clone()
        }
    }));
    v.push("--db".to_owned());
    v.push(ruta.to_str().unwrap().to_owned());
    v
}

/// `engram almacen <args>` con el embebedor dado (la orden `almacen` no es una `OrdenDeConsola`).
fn almacen(
    args: &[String],
    reloj: i64,
    documentos: &dyn crate::herramientas::FuenteDeDocumento,
) -> (i32, String, String) {
    correr(
        |a, e, o, r| super::ejecutar_con(a, e, o, r),
        args,
        reloj,
        documentos,
        &SinEmbebedor,
    )
}

#[test]
fn reparar_da_lo_mismo_que_repair_js() {
    let banco = Banco::cargar();
    let casos = banco.casos("reparar");
    assert!(casos.len() >= 10, "faltan casos de repair.js");
    for c in casos {
        let (_carpeta, ruta) = banco.montar_base(c.base.as_deref().unwrap());
        let (codigo, out, err) = almacen(&args_de(&c.args, &ruta), c.reloj, &EmbebedorSintetico);
        // Divergencia deliberada: `repair.js` recalculaba `(trigger, lesson)` para TODAS las filas y
        // pisaba el hash propio del relevo y de la pendiente de límite (que llevan ámbito y
        // sesión), así que cada reparación «migraba» 1 fila y la siguiente escritura del tipo la
        // devolvía a su fórmula. Rust respeta la fórmula de cada tipo: no detecta nada y el único
        // desvío con el estado grabado de Node es el `content_hash` de esas filas. El vector de
        // Node no se edita: el caso se comprueba contra la divergencia.
        if c.nombre == "reparar-cosecha" {
            assert_eq!(codigo, 0, "{}: stderr: {err}", c.nombre);
            assert!(!out.contains("content_hash legacy"), "{out}");
            assert!(out.contains("sin vectores ausentes que reparar"), "{out}");
            let node = Estado::de_json(c.estado.as_ref().unwrap()).unwrap();
            let d = diferencias(&node, &estado_de(&ruta));
            assert!(
                d.iter().all(|x| matches!(
                    x,
                    crate::almacen::diferencial::estado::Diferencia::Tabla { tabla, .. }
                        if tabla == "memories"
                )),
                "{}: más diferencias que el hash de la fila: {d:?}",
                c.nombre
            );
            continue;
        }
        assert_eq!(codigo, c.codigo, "{}: código; stderr: {err}", c.nombre);
        if c.codigo == 0 {
            assert!(
                out.ends_with(&crate::herramientas::diferencial::textos::a_texto_de_rust(
                    &c.stdout
                )),
                "{}: el bloque de repair.js no es el de Node\n--- rust:\n{out}\n--- node:\n{}",
                c.nombre,
                c.stdout
            );
            assert_eq!(err, "", "{}: stderr", c.nombre);
        } else {
            // Node muere con la traza del error del embebedor; Rust, con una línea.
            assert!(
                err.contains("reparación interrumpida"),
                "{}: {err}",
                c.nombre
            );
        }
        let node = Estado::de_json(c.estado.as_ref().unwrap()).unwrap();
        let d = diferencias(&node, &estado_de(&ruta));
        assert!(d.is_empty(), "{}: estado distinto: {d:?}", c.nombre);
    }
}

#[test]
fn reparar_sin_embebedor_falla_con_1_y_solo_si_hay_vectores_que_embeber() {
    let banco = Banco::cargar();
    // Con vectores ausentes: se necesita el embebedor.
    let (_c, ruta) = banco.montar_base("reparable");
    let (codigo, _, err) = almacen(&args_de(&[], &ruta), 1_780_003_600_000, &SinEmbebedor);
    assert_eq!(codigo, 1, "{err}");
    assert!(err.contains("reparación interrumpida"), "{err}");
    // Sin ellos (base de datos sana) no se toca el embebedor.
    let (_c, ruta) = banco.montar_base("distintos");
    let (codigo, _, err) = almacen(&args_de(&[], &ruta), 1_780_003_600_000, &SinEmbebedor);
    assert_eq!(codigo, 0, "{err}");
}

#[test]
fn reparar_json_cuelga_el_informe_del_corpus() {
    let banco = Banco::cargar();
    let (_c, ruta) = banco.montar_base("reparable");
    let mut args = args_de(&["--dry-run".to_owned()], &ruta);
    args.push("--json".to_owned());
    let (codigo, out, err) = almacen(&args, 1_780_003_600_000, &SinEmbebedor);
    assert_eq!(codigo, 0, "{err}");
    let v = crate::json::leer(out.trim_end()).unwrap();
    let corpus = v.campo("reparacion").unwrap();
    assert_eq!(corpus.campo("dryRun").unwrap().como_booleano(), Some(true));
    assert!(
        corpus
            .campo("repaired")
            .unwrap()
            .como_lista()
            .unwrap()
            .len()
            >= 4
    );
    assert!(v.campo("total_retirado").is_some());
}
