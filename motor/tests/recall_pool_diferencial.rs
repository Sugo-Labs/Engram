//! Prueba DIFERENCIAL del pool del recall contra el `recall()` REAL de Node..
//!
//! `tests/datos/gen_recall_pool.mjs` crea con el almacén de Node una base de 4.300 memorias (más
//! que el tope de 4.096 vecinos, con supersedidas) y otra pequeña, ejecuta sobre ellas `recall()`
//! con opciones que cambian cuántos vecinos se piden (reordenado, filtros, supersedidas,
//! `ENGRAM_KNN_POOL`, profundidad automática) y cuáles entran (umbral, piso adaptativo, pata negra),
//! y deja el resultado en `referencia.json`. Rust abre ESOS ficheros (los migra, como en
//! producción), ejecuta el orquestador del motor (`motor::recall::recuperar`, sin refresco: los
//! casos piden `refresh: false`) y compara cada resultado: cuántos, cuáles y en qué orden, con similitud, puntuación, RRF y rango
//! léxico al bit, y el metadato de la profundidad automática.
//!
//! Oráculo CONGELADO: `tests/datos/recall_pool_node.json`, grabado el 2026-12-10 con `congelar_bases.mjs` a partir de
//! `gen_recall_pool.mjs` (Node 24): la referencia que escribía el generador y sus bases como volcados que
//! `comun::congelado::cargar_bases` reconstruye en la carpeta de la prueba. Ya no lanza `node`; tras
//! borrarlo el JSON se mantiene como los vectores del instalador (D-369): se edita a propósito revisando
//! el diff. Plataforma: independiente.

mod comun;

use comun::congelado::cargar_bases;
use comun::recall::{
    columnas_de, entorno_comparable, entorno_de, opciones_de, primera_columna_distinta, recall_de,
};
use comun::{dir_temporal, Limpieza};
use engram_motor::almacen::{Almacen, Opciones};
use engram_motor::json::{escribir, Valor};
use engram_motor::recall::{EstadoPersistido, Llamada};
use std::collections::BTreeMap;

#[test]
fn pool_como_el_recall_de_node() {
    let dir = dir_temporal("recall-pool");
    // Declarada antes que las bases: se suelta DESPUÉS (en Windows un fichero abierto no se borra).
    let _limpieza = Limpieza(dir.clone());
    let referencia = cargar_bases("recall_pool_node.json", &dir);
    let columnas = columnas_de(&referencia, "columnas");
    let columnas: Vec<&str> = columnas.iter().map(String::as_str).collect();
    let recalls = referencia
        .campo("recalls")
        .and_then(Valor::como_lista)
        .unwrap();
    let mut bases: BTreeMap<String, Almacen> = BTreeMap::new();
    let (mut filas, mut tope, mut disparos) = (0, 0, 0);
    let mut no_comparables = 0;
    for (i, caso) in recalls.iter().enumerate() {
        if !entorno_comparable(caso) {
            no_comparables += 1;
            continue;
        }
        let nombre = caso.campo("base").and_then(Valor::como_texto).unwrap();
        let almacen = bases.entry(nombre.to_string()).or_insert_with(|| {
            Almacen::abrir(Opciones::nuevas(dir.join(format!("{nombre}.db"))))
                .unwrap()
                .0
        });
        let r = recall_de(almacen, caso);
        let opciones = opciones_de(caso.campo("opciones").unwrap());
        let vecinos_pedidos = Llamada::resolver(
            &opciones,
            &entorno_de(caso),
            &EstadoPersistido::default(),
            1024,
        )
        .unwrap()
        .vecinos;
        let esperado = caso.campo("filas").and_then(Valor::como_lista).unwrap();
        let contexto = format!(
            "recall {i} ({nombre}, {}): {} {}",
            caso.campo("consulta").and_then(Valor::como_texto).unwrap(),
            escribir(caso.campo("opciones").unwrap()).unwrap(),
            escribir(caso.campo("entorno").unwrap()).unwrap(),
        );
        assert_eq!(
            r.filas.len(),
            esperado.len(),
            "cuántos entran en {contexto}"
        );
        for (j, (f, n)) in r.filas.iter().zip(esperado).enumerate() {
            if let Some(campo) =
                primera_columna_distinta(f, n.como_lista().unwrap(), &columnas, f.similitud)
            {
                panic!("fila {j}, «{campo}» distinto en {contexto}: {f:?} frente a {n:?}");
            }
        }
        let meta_node = caso.campo("auto_depth").unwrap();
        let meta_rust = r.profundidad.map_or(Valor::Nulo, |m| m.a_json());
        assert_eq!(
            escribir(&meta_rust).unwrap(),
            escribir(meta_node).unwrap(),
            "metadato de la profundidad en {contexto}"
        );
        filas += r.filas.len();
        tope += usize::from(vecinos_pedidos == engram_motor::recall::TOPE_DE_VECINOS);
        disparos +=
            usize::from(meta_node.campo("fired").and_then(Valor::como_booleano) == Some(true));
    }
    eprintln!(
        "{} recalls, {filas} filas, {tope} con el pool en el tope, {disparos} disparos de profundidad",
        recalls.len()
    );
    // Con los recalls sin equivalente en Rust saltados (D-731) quedan unas 8.800 filas.
    assert!(recalls.len() >= 40 && filas >= 8_000 && tope >= 5 && disparos >= 8);
    // D-731 ejercido: algún entorno de Node sin equivalente en Rust se salta.
    assert!(no_comparables >= 1, "D-731 sin ejercer");
}
