//! Pruebas de la migración 5 (tráfico de la Colmena): qué añade, que no toca nada de lo anterior, que
//! es idempotente y que hace UNA copia previa solo si hay datos.

use super::huella::{huella_esquema, huella_tabla, huellas_de_tablas, TABLAS_DE_DATOS};
use super::*;
use crate::almacen::pruebas_comunes::{abrir, Carpeta};

/// Una base en el esquema 4 con una memoria y una entrega servida.
fn base_en_4(c: &Conexion) {
    preparar_hasta(c, &PERFIL_POR_DEFECTO, 4, true).unwrap();
    c.ejecutar("INSERT INTO memories (trigger, lesson, content_hash, created_at, updated_at) VALUES ('t', 'l', 'h', 1, 1)")
        .unwrap();
    c.ejecutar("INSERT INTO hive_serves (spark_id, ask_id, to_owner, to_peer, served_at) VALUES (1, 'a', 'o', 'p', 1)")
        .unwrap();
    assert_eq!(leer_version(c).unwrap(), 4);
}

#[test]
fn una_base_del_esquema_4_pasa_a_5_sin_tocar_ninguna_fila() {
    let dir = Carpeta::nueva();
    let c = abrir(&dir.fichero("t.db"));
    base_en_4(&c);
    let antes = huellas_de_tablas(&c).unwrap();

    let informe = preparar(&c).unwrap();

    assert_eq!((informe.version_inicial, informe.version_final), (4, 5));
    assert_eq!(informe.migraciones.len(), 1);
    assert_eq!(informe.migraciones[0].0, 5);
    assert_eq!(
        informe.migraciones[0].2.tablas_creadas,
        trafico_colmena::TABLAS
    );
    assert!(informe.migraciones[0].2.columnas_anadidas.is_empty());
    let despues: Vec<_> = huellas_de_tablas(&c)
        .unwrap()
        .into_iter()
        .filter(|h| !trafico_colmena::TABLAS.contains(&h.tabla))
        .collect();
    assert_eq!(despues, antes, "ninguna fila anterior cambia");
    for tabla in trafico_colmena::TABLAS {
        assert_eq!(huella_tabla(&c, tabla).unwrap().filas, 0);
        assert!(TABLAS_DE_DATOS.contains(&tabla));
    }
    let copia = informe.copia_previa.expect("hay copia previa");
    assert!(copia.ruta.is_file());
    assert_eq!(copia.ruta.parent().unwrap(), dir.fichero("pre-5.3.0"));
    assert_eq!(esquema_de_fichero(&copia.ruta).unwrap(), Some(4));
}

#[test]
fn repetir_la_migracion_5_no_cambia_nada() {
    let dir = Carpeta::nueva();
    let c = abrir(&dir.fichero("t.db"));
    base_en_4(&c);
    preparar(&c).unwrap();
    let huellas = huellas_de_tablas(&c).unwrap();
    let esquema = huella_esquema(&c).unwrap();

    let segunda = preparar(&c).unwrap();

    assert_eq!((segunda.version_inicial, segunda.version_final), (5, 5));
    assert!(segunda.migraciones.is_empty() && segunda.copia_previa.is_none());
    let repetida = en_transaccion_inmediata(&c, trafico_colmena::migracion_5).unwrap();
    assert!(repetida.es_vacio(), "{repetida:?}");
    assert_eq!(huellas_de_tablas(&c).unwrap(), huellas);
    assert_eq!(huella_esquema(&c).unwrap(), esquema);
}

#[test]
fn una_base_nueva_lleva_la_tabla_sin_copia_previa() {
    let dir = Carpeta::nueva();
    let c = abrir(&dir.fichero("t.db"));
    let informe = preparar(&c).unwrap();
    assert_eq!((informe.version_inicial, informe.version_final), (0, 5));
    assert!(informe.copia_previa.is_none());
    for tabla in trafico_colmena::TABLAS {
        assert!(existe_tabla(&c, tabla).unwrap(), "falta {tabla}");
    }
}
