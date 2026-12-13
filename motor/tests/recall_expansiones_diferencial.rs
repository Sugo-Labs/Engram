//! Prueba DIFERENCIAL de lo que el recall hace tras el ranking (refresco, expansión por entidad,
//! expansión semántica y cadena de supersesión) contra el `recall()` REAL de Node..
//!
//! `tests/datos/gen_recall_expansiones.mjs` crea con el almacén de Node dos bases con grafo
//! (entidades, aristas semánticas, supersesiones en cadena; una en la rama IDF y otra con PMI) y
//! ejecuta sobre cada una una SECUENCIA de `recall()` con refresco, guardando tras cada uno el
//! resultado y las columnas que el refresco escribe en TODA la tabla. Rust abre la copia inicial
//! de cada base, repite la secuencia con el orquestador del motor (`motor::recall::recuperar`) y
//! compara fila a fila (canal, puentes, `in_primary_topk`, exposición, cadena) y el estado de la
//! tabla tras cada llamada, al bit.
//!
//! La similitud de los anexos es la divergencia DA-2: Node la calcula con el vector pasado por
//! `vec_to_json` (6 decimales). La prueba reproduce ese redondeo para comparar al bit y acota la
//! distancia entre ese valor y el del motor por el error máximo del redondeo.
//!
//! Oráculo CONGELADO: `tests/datos/recall_expansiones_node.json`, grabado el 2026-12-10 con `congelar_bases.mjs` a partir de
//! `gen_recall_expansiones.mjs` (Node 24): la referencia que escribía el generador y sus bases como volcados que
//! `comun::congelado::cargar_bases` reconstruye en la carpeta de la prueba. Ya no lanza `node`; tras
//! borrarlo el JSON se mantiene como los vectores del instalador (D-369): se edita a propósito revisando
//! el diff. Plataforma: independiente.

mod comun;

use comun::congelado::cargar_bases;
use comun::recall::{
    columnas_de, comparar_estado, primera_columna_distinta, recall_de, similitud_como_node,
    vector_de,
};
use comun::{dir_temporal, Limpieza};
use engram_motor::almacen::{Almacen, Opciones};
use engram_motor::json::{escribir, Valor};
use engram_motor::recall::Puente;
use std::collections::BTreeMap;

#[test]
fn expansiones_refresco_y_cadenas_como_el_recall_de_node() {
    let dir = dir_temporal("recall-expansiones");
    // Declarada antes que las bases: se suelta DESPUÉS (en Windows un fichero abierto no se borra).
    let _limpieza = Limpieza(dir.clone());
    let referencia = cargar_bases("recall_expansiones_node.json", &dir);
    let columnas = columnas_de(&referencia, "columnas");
    let columnas: Vec<&str> = columnas.iter().map(String::as_str).collect();
    let recalls = referencia
        .campo("recalls")
        .and_then(Valor::como_lista)
        .unwrap();
    let mut bases: BTreeMap<String, Almacen> = BTreeMap::new();
    let (mut filas, mut anexos, mut cadenas, mut pmi, mut da2_max) = (0, 0, 0, 0, 0.0_f64);
    for (i, caso) in recalls.iter().enumerate() {
        let nombre = caso.campo("base").and_then(Valor::como_texto).unwrap();
        let almacen = bases.entry(nombre.to_string()).or_insert_with(|| {
            Almacen::abrir(Opciones::nuevas(dir.join(format!("{nombre}-inicial.db"))))
                .unwrap()
                .0
        });
        let vector = vector_de(caso);
        let resultado = recall_de(almacen, caso).filas;
        let esperado = caso.campo("filas").and_then(Valor::como_lista).unwrap();
        let contexto = format!(
            "recall {i} ({nombre}, {}): {} {}",
            caso.campo("consulta").and_then(Valor::como_texto).unwrap(),
            escribir(caso.campo("opciones").unwrap()).unwrap(),
            escribir(caso.campo("entorno").unwrap()).unwrap(),
        );
        assert_eq!(
            resultado.len(),
            esperado.len(),
            "cuántas filas en {contexto}"
        );
        for (j, (f, n)) in resultado.iter().zip(esperado).enumerate() {
            let (similitud_node, d) =
                similitud_como_node(almacen, &vector, f, &format!("la fila {j} de {contexto}"));
            da2_max = da2_max.max(d);
            if let Some(campo) =
                primera_columna_distinta(f, n.como_lista().unwrap(), &columnas, similitud_node)
            {
                panic!("fila {j}, «{campo}» distinto en {contexto}: {f:?} frente a {n:?}");
            }
            anexos += usize::from(f.puente.is_some());
            cadenas += usize::from(f.cadena.is_some());
            pmi += usize::from(matches!(f.puente, Some(Puente::Entidad { idf: None, .. })));
        }
        let estado = caso.campo("estado").and_then(Valor::como_lista).unwrap();
        comparar_estado(almacen, estado, &contexto);
        filas += resultado.len();
    }
    eprintln!(
        "{} recalls, {filas} filas, {anexos} anexos ({pmi} por la rama PMI), {cadenas} con cadena, DA-2 máx {da2_max:e}",
        recalls.len()
    );
    assert!(recalls.len() >= 30 && filas >= 250 && anexos >= 100 && pmi >= 10 && cadenas >= 5);
}
