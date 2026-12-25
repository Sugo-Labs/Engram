//! Pruebas de la migración 4 (vida de los pendientes): qué añade, que no toca nada de lo anterior,
//! que es idempotente, que hace UNA copia previa solo si hay datos y que una base aún en el esquema
//! 3 se lee en solo lectura con los valores por defecto.

use super::huella::{huella_esquema, huella_tabla, huellas_de_tablas, TABLAS_DE_DATOS};
use super::*;
use crate::almacen::pruebas_comunes::{abrir, Carpeta};
use crate::error::{ClaseSqlite, TipoRestriccion};

const ALTA: &str = "INSERT INTO memories (trigger, lesson, content_hash, created_at, updated_at, type, cue_kind) VALUES (?1, ?2, ?3, 10, 20, ?4, ?5)";

/// Una base en el esquema 3 con tres pendientes y una memoria.
fn base_en_3(c: &Conexion) {
    preparar_hasta(c, &PERFIL_POR_DEFECTO, 3, true).unwrap();
    for i in 0..4 {
        let (tipo, cue) = if i < 3 {
            ("prospective", Some("event"))
        } else {
            ("memory", None)
        };
        c.preparar(ALTA)
            .unwrap()
            .ejecutar(&[
                &format!("título {i}"),
                &format!("detalle {i}"),
                &format!("hash{i}"),
                &tipo,
                &cue,
            ])
            .unwrap();
    }
    assert_eq!(leer_version(c).unwrap(), 3);
}

#[test]
fn una_base_del_esquema_3_pasa_a_4_sin_tocar_ninguna_fila() {
    let dir = Carpeta::nueva();
    let c = abrir(&dir.fichero("t.db"));
    base_en_3(&c);
    let antes = huellas_de_tablas(&c).unwrap();

    // Hasta la 4: lo que añade la 5 lo cubren sus pruebas.
    let informe = preparar_hasta(&c, &PERFIL_POR_DEFECTO, 4, true).unwrap();

    assert_eq!((informe.version_inicial, informe.version_final), (3, 4));
    assert_eq!(informe.migraciones.len(), 1);
    assert_eq!(informe.migraciones[0].0, 4);
    assert_eq!(
        informe.migraciones[0].2.tablas_creadas,
        vida_pendientes::TABLAS
    );
    assert!(informe.migraciones[0].2.columnas_anadidas.is_empty());
    let despues: Vec<_> = huellas_de_tablas(&c)
        .unwrap()
        .into_iter()
        .filter(|h| !vida_pendientes::TABLAS.contains(&h.tabla))
        .collect();
    assert_eq!(despues, antes, "ninguna fila anterior cambia");
    for tabla in vida_pendientes::TABLAS {
        assert_eq!(huella_tabla(&c, tabla).unwrap().filas, 0);
        assert!(TABLAS_DE_DATOS.contains(&tabla));
    }
    let copia = informe.copia_previa.expect("hay copia previa");
    assert!(copia.ruta.is_file());
    assert_eq!(copia.ruta.parent().unwrap(), dir.fichero("pre-5.2.0"));
    assert_eq!(esquema_de_fichero(&copia.ruta).unwrap(), Some(3));
}

#[test]
fn repetir_la_migracion_4_no_cambia_nada() {
    let dir = Carpeta::nueva();
    let c = abrir(&dir.fichero("t.db"));
    base_en_3(&c);
    preparar_hasta(&c, &PERFIL_POR_DEFECTO, 4, true).unwrap();
    let huellas = huellas_de_tablas(&c).unwrap();
    let esquema = huella_esquema(&c).unwrap();

    let segunda = preparar_hasta(&c, &PERFIL_POR_DEFECTO, 4, true).unwrap();

    assert_eq!((segunda.version_inicial, segunda.version_final), (4, 4));
    assert!(segunda.migraciones.is_empty() && segunda.copia_previa.is_none());
    let repetida = en_transaccion_inmediata(&c, vida_pendientes::migracion_4).unwrap();
    assert!(repetida.es_vacio(), "{repetida:?}");
    assert_eq!(huellas_de_tablas(&c).unwrap(), huellas);
    assert_eq!(huella_esquema(&c).unwrap(), esquema);
}

#[test]
fn una_base_nueva_queda_en_la_ultima_version_sin_copia_previa() {
    let dir = Carpeta::nueva();
    let c = abrir(&dir.fichero("t.db"));
    let informe = preparar(&c).unwrap();
    assert_eq!(
        (informe.version_inicial, informe.version_final),
        (0, VERSION_MAXIMA)
    );
    assert!(informe.copia_previa.is_none());
    for tabla in vida_pendientes::TABLAS {
        assert!(existe_tabla(&c, tabla).unwrap(), "falta {tabla}");
    }
}

#[test]
fn un_esquema_posterior_es_futuro_y_no_se_toca() {
    let dir = Carpeta::nueva();
    let c = abrir(&dir.fichero("t.db"));
    preparar(&c).unwrap();
    fijar_version(&c, VERSION_MAXIMA + 1).unwrap();
    let antes = huella_esquema(&c).unwrap();
    assert_eq!(
        preparar(&c),
        Err(ErrorAlmacen::EsquemaFuturo {
            version: i64::from(VERSION_MAXIMA) + 1,
            maxima: VERSION_MAXIMA
        })
    );
    assert_eq!(huella_esquema(&c).unwrap(), antes);
}

#[test]
fn el_esquema_impone_los_valores_y_la_cascada() {
    let dir = Carpeta::nueva();
    let c = abrir(&dir.fichero("t.db"));
    base_en_3(&c);
    preparar(&c).unwrap();
    let restriccion = |sql: &'static str| c.ejecutar(sql).unwrap_err().clase();
    assert_eq!(
        restriccion("INSERT INTO pendientes_estado (memory_id, espera) VALUES (1, 'nadie')"),
        ClaseSqlite::Restriccion(TipoRestriccion::Comprobacion)
    );
    assert_eq!(
        restriccion("INSERT INTO pendientes_cerradas (id, trigger, lesson, created_at, updated_at, cierre, cerrada_en) VALUES (9, 't', 'l', 1, 1, 'olvidado', 1)"),
        ClaseSqlite::Restriccion(TipoRestriccion::Comprobacion)
    );
    c.ejecutar("INSERT INTO pendientes_estado (memory_id) VALUES (1)")
        .unwrap();
    c.ejecutar("DELETE FROM memories WHERE id = 1").unwrap();
    assert_eq!(huella_tabla(&c, "pendientes_estado").unwrap().filas, 0);
}

/// Una base recién actualizada y aún en el esquema 3 se abre en SOLO LECTURA antes de que el demonio
/// la migre: sus pendientes se leen con el estado por defecto y el histórico está vacío.
#[test]
fn una_base_sin_migrar_se_lee_en_solo_lectura_con_los_valores_por_defecto() {
    use crate::almacen::pendientes::cierre::listar_cerradas;
    use crate::almacen::pendientes::estado::Espera;
    use crate::almacen::pendientes::listar_pendientes;
    use crate::almacen::{Almacen, ModoAlmacen, Opciones};

    let dir = Carpeta::nueva();
    let ruta = dir.fichero("t.db");
    base_en_3(&abrir(&ruta));
    let mut o = Opciones::nuevas(&ruta);
    o.modo = ModoAlmacen::SoloLectura;
    let (mut a, _) = Almacen::abrir(o).unwrap();
    a.leer(|l| {
        let filas = listar_pendientes(l, None, 100)?;
        assert_eq!(filas.len(), 3);
        for f in &filas {
            assert_eq!(f.espera, Espera::Asistente);
            assert_eq!((f.veces_dicha, f.revisada_en, f.dicha_en), (0, None, None));
            assert_eq!((&f.carpeta_origen, f.pospuesta_hasta), (&None, None));
        }
        assert!(listar_cerradas(l, 20)?.is_empty());
        Ok(())
    })
    .unwrap();
}
