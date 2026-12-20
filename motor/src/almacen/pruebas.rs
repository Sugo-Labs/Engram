//! Pruebas de la puerta [`Almacen`] y de la transacción (especificación §10, paso 5): la copia en
//! memoria de los vectores solo cambia cuando SQLite confirma, una transacción deshecha no deja
//! rastro, otra conexión que escribe provoca la recarga y la carga de solo lectura desde las
//! `vec0` de un fichero de Node es la misma que la de tras migrar.

use std::panic::{catch_unwind, AssertUnwindSafe};

use super::*;
use crate::almacen::esquema::hay_vec0_declaradas;
use crate::almacen::id::idm;
use crate::almacen::pruebas_comunes::{
    abrir, bytes_de, caso, construir, leer_referencia, vector_de_semilla, Carpeta,
};
use crate::error::MotivoVector;
use crate::json::Valor as Json;

/// Dimensión pequeña para las pruebas que no necesitan el tamaño real (la migración copia
/// también con otra dimensión: el perfil solo marca qué se carga).
const DIM: usize = 8;

const ALTA: &str = "INSERT INTO memories(id, trigger, lesson, content_hash, created_at, updated_at, type) VALUES (?1, 'disparador', 'leccion', ?2, 0, 0, ?3)";
const BAJA: &str = "DELETE FROM memories WHERE id = ?1";
const CONTAR_TRIGGER: &str = "SELECT COUNT(*) FROM memory_vectors_trigger";
const CONTAR_LESSON: &str = "SELECT COUNT(*) FROM memory_vectors_lesson";

/// Opciones de producción (perfil por defecto, 1.024 dimensiones) para el fichero de la carpeta,
/// en el modo dado.
fn en_modo(dir: &Carpeta, modo: ModoAlmacen) -> Opciones {
    Opciones {
        sincronizacion: Sincronizacion::Normal,
        modo,
        ..Opciones::nuevas(dir.fichero("t.db"))
    }
}

fn reloj_fijo() -> i64 {
    1_780_000_000_000
}

fn opciones(dir: &Carpeta, modo: ModoAlmacen, dimension: usize) -> Opciones {
    Opciones {
        ruta: dir.fichero("t.db"),
        perfil: PerfilEmbebedor {
            dimension,
            ..PERFIL_POR_DEFECTO
        },
        sincronizacion: Sincronizacion::Normal,
        modo,
        reloj: reloj_fijo,
        estricto: false,
    }
}

/// Almacén nuevo (migraciones 1 y 2 sobre un fichero vacío) con memorias 1 a 20 normales y 21 y
/// 22 de tipo `preference`, y sin ningún vector.
fn almacen_con_memorias(dir: &Carpeta) -> Almacen {
    let (mut a, _) = Almacen::abrir(opciones(dir, ModoAlmacen::Demonio, DIM)).unwrap();
    a.escribir(|tx| {
        for id in 1..=22_i64 {
            alta(tx, id, if id > 20 { Some("preference") } else { None })?;
        }
        Ok(())
    })
    .unwrap();
    a
}

fn alta(tx: &Transaccion<'_>, id: i64, tipo: Option<&str>) -> Result<(), ErrorAlmacen> {
    tx.conexion()
        .preparar(ALTA)?
        .ejecutar(&[&id, &format!("h{id}"), &tipo])?;
    Ok(())
}

fn v(semilla: i64) -> Vec<f32> {
    vector_de_semilla(semilla, DIM)
}

fn contar(a: &Almacen, sql: &'static str) -> i64 {
    a.conexion
        .preparar(sql)
        .unwrap()
        .una(&[], |f| f.entero(0))
        .unwrap()
        .unwrap()
}

fn ids_de(a: &Almacen, e: Espacio, consulta: &[f32]) -> Vec<i64> {
    let n = a.indice().len(e);
    a.indice()
        .vecinos(e, consulta, n, None, &[])
        .unwrap()
        .iter()
        .map(|x| x.id.valor())
        .collect()
}

/// El índice vivo debe ser igual al que se reconstruye leyendo las tablas (la propiedad central
/// de la coherencia).
fn comprobar_igual_a_las_tablas(a: &Almacen) {
    let (recargado, informe) = IndiceVectorial::cargar_de_tablas(&a.conexion, DIM).unwrap();
    assert!(
        a.indice().equivale(&recargado),
        "el índice vivo difiere de las tablas"
    );
    assert_eq!(informe.trigger.malformados + informe.lesson.malformados, 0);
}

#[test]
fn una_base_nueva_abre_vacia_en_la_version_3_con_un_informe_de_carga() {
    let dir = Carpeta::nueva();
    let (a, informe) = Almacen::abrir(opciones(&dir, ModoAlmacen::Demonio, DIM)).unwrap();
    let e = informe.esquema.as_ref().unwrap();
    assert_eq!((e.version_inicial, e.version_final), (0, 3));
    assert_eq!(informe.indice.origen, OrigenCarga::Tablas);
    assert_eq!(
        informe.indice.trigger.cargados + informe.indice.lesson.cargados,
        0
    );
    assert!(informe.avisos.is_empty(), "avisos: {:?}", informe.avisos);
    assert_eq!(a.indice().dimension(), DIM);
    assert!(a.cerrar().is_ok());
}

#[test]
fn lo_confirmado_entra_al_indice_y_lo_deshecho_no_deja_rastro() {
    let dir = Carpeta::nueva();
    let mut a = almacen_con_memorias(&dir);
    // Dentro de la transacción la búsqueda ya ve lo pendiente; el índice confirmado, no.
    a.escribir(|tx| {
        tx.poner_vector(Espacio::Trigger, idm(1), &v(11))?;
        tx.poner_vector(Espacio::Trigger, idm(2), &v(22))?;
        tx.poner_vector(Espacio::Lesson, idm(1), &v(33))?;
        let vistos = tx.lectura().vecinos(Espacio::Trigger, &v(11), 5, None)?;
        assert_eq!(
            vistos.iter().map(|x| x.id.valor()).collect::<Vec<_>>(),
            [1, 2]
        );
        assert_eq!(tx.lectura().vector(Espacio::Lesson, idm(1)), Some(v(33)));
        Ok(())
    })
    .unwrap();
    assert_eq!(ids_de(&a, Espacio::Trigger, &v(11)), [1, 2]);
    assert_eq!(a.indice().vector(Espacio::Lesson, idm(1), &[]), Some(v(33)));
    comprobar_igual_a_las_tablas(&a);

    // Error del llamador tras escribir: SQLite deshace y el índice no se toca.
    let fallo: Result<(), _> = a.escribir(|tx| {
        tx.poner_vector(Espacio::Trigger, idm(3), &v(44))?;
        tx.quitar_vector(Espacio::Trigger, idm(1))?;
        Err(ErrorAlmacen::Migracion {
            paso: "prueba".into(),
            detalle: "fallo a propósito".into(),
        })
    });
    assert!(fallo.is_err());
    assert_eq!(ids_de(&a, Espacio::Trigger, &v(11)), [1, 2]);
    assert_eq!(contar(&a, CONTAR_TRIGGER), 2);
    comprobar_igual_a_las_tablas(&a);

    // Pánico dentro de la transacción: el `Drop` deshace y el almacén sigue usable.
    let panico = catch_unwind(AssertUnwindSafe(|| {
        let _ = a.escribir(|tx| -> Result<(), ErrorAlmacen> {
            tx.poner_vector(Espacio::Trigger, idm(4), &v(55))?;
            panic!("pánico a propósito");
        });
    }));
    assert!(panico.is_err());
    assert!(!a.conexion.en_transaccion());
    assert!(!a.para_reabrir.get());
    assert_eq!(ids_de(&a, Espacio::Trigger, &v(11)), [1, 2]);
    assert_eq!(contar(&a, CONTAR_TRIGGER), 2);
    a.escribir(|tx| tx.poner_vector(Espacio::Trigger, idm(4), &v(55)))
        .unwrap();
    assert_eq!(ids_de(&a, Espacio::Trigger, &v(55)).len(), 3);
    comprobar_igual_a_las_tablas(&a);
}

/// Auditoría 09/12, M4-01: un pánico en la cláusula de `leer_coherente`, de `en_instantanea` o de
/// `en_transaccion_inmediata` no deja un `BEGIN` abierto (las escrituras siguientes seguirían
/// fallando hasta reiniciar) y el almacén sigue usable.
#[test]
fn un_panico_en_una_clausula_no_deja_la_transaccion_abierta() {
    let dir = Carpeta::nueva();
    let mut a = almacen_con_memorias(&dir);
    let previo = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));

    let r = catch_unwind(AssertUnwindSafe(|| {
        let _ =
            a.leer_coherente(|_| -> Result<(), ErrorAlmacen> { panic!("pánico a propósito") });
    }));
    assert!(r.is_err());
    assert!(
        !a.conexion.en_transaccion(),
        "leer_coherente dejó el BEGIN abierto"
    );

    let r = catch_unwind(AssertUnwindSafe(|| {
        let _ = en_instantanea(&a.conexion, |_| -> Result<(), ErrorAlmacen> {
            panic!("pánico a propósito")
        });
    }));
    assert!(r.is_err());
    assert!(
        !a.conexion.en_transaccion(),
        "en_instantanea dejó el BEGIN abierto"
    );

    let r = catch_unwind(AssertUnwindSafe(|| {
        let _ = esquema::en_transaccion_inmediata(&a.conexion, |_| -> Result<(), ErrorAlmacen> {
            panic!("pánico a propósito")
        });
    }));
    assert!(r.is_err());
    assert!(
        !a.conexion.en_transaccion(),
        "en_transaccion_inmediata dejó el BEGIN abierto"
    );
    std::panic::set_hook(previo);

    // Sigue usable: una escritura posterior no falla por «transacción ya abierta».
    a.escribir(|tx| tx.poner_vector(Espacio::Trigger, idm(4), &v(55)))
        .unwrap();
    assert_eq!(ids_de(&a, Espacio::Trigger, &v(55)), [4]);
    // Y la salida normal (Ok y Err) sigue confirmando o deshaciendo como antes.
    esquema::en_transaccion_inmediata(&a.conexion, |c| {
        c.ejecutar("UPDATE memories SET topic = 'x' WHERE id = 1")?;
        Ok(())
    })
    .unwrap();
    assert!(!a.conexion.en_transaccion());
    let fallo: Result<(), _> = esquema::en_transaccion_inmediata(&a.conexion, |c| {
        c.ejecutar("UPDATE memories SET topic = 'y' WHERE id = 1")?;
        Err(ErrorAlmacen::Migracion {
            paso: "prueba".into(),
            detalle: "fallo a propósito".into(),
        })
    });
    assert!(fallo.is_err());
    assert!(!a.conexion.en_transaccion());
}

#[test]
fn alta_cambio_baja_y_borrado_en_cascada() {
    let dir = Carpeta::nueva();
    let mut a = almacen_con_memorias(&dir);
    a.escribir(|tx| {
        tx.poner_vector(Espacio::Trigger, idm(5), &v(1))?;
        tx.poner_vector(Espacio::Lesson, idm(5), &v(2))?;
        // DA-6: cambiar el vector de una memoria que no tenía el de lesson lo CREA (Node hacía un
        // UPDATE que cambiaba 0 filas en silencio).
        tx.poner_vector(Espacio::Lesson, idm(6), &v(3))?;
        Ok(())
    })
    .unwrap();
    assert_eq!(a.indice().len(Espacio::Lesson), 2);

    // Cambio: el mismo id con otro vector.
    a.escribir(|tx| tx.poner_vector(Espacio::Trigger, idm(5), &v(9)))
        .unwrap();
    assert_eq!(a.indice().vector(Espacio::Trigger, idm(5), &[]), Some(v(9)));
    assert_eq!(a.indice().len(Espacio::Trigger), 1);

    // Baja explícita: dice si había fila.
    let (primera, segunda) = a
        .escribir(|tx| {
            Ok((
                tx.quitar_vector(Espacio::Lesson, idm(6))?,
                tx.quitar_vector(Espacio::Lesson, idm(6))?,
            ))
        })
        .unwrap();
    assert_eq!((primera, segunda), (true, false));
    assert!(!a.indice().contiene(Espacio::Lesson, idm(6)));

    // Borrado de la memoria: la cascada del esquema quita las dos filas y la transacción anota
    // la baja para el índice (lo que hará `memorias::borrar`).
    a.escribir(|tx| {
        tx.conexion().preparar(BAJA)?.ejecutar(&[&5_i64])?;
        tx.anotar_baja(idm(5));
        assert_eq!(tx.lectura().vector(Espacio::Trigger, idm(5)), None);
        Ok(())
    })
    .unwrap();
    assert_eq!(contar(&a, CONTAR_TRIGGER) + contar(&a, CONTAR_LESSON), 0);
    assert_eq!(
        a.indice().len(Espacio::Trigger) + a.indice().len(Espacio::Lesson),
        0
    );
    comprobar_igual_a_las_tablas(&a);
}

#[test]
fn los_vectores_invalidos_se_rechazan_con_su_motivo_y_no_dejan_nada() {
    let dir = Carpeta::nueva();
    let mut a = almacen_con_memorias(&dir);
    let motivo = |a: &mut Almacen, e: Espacio, id: i64, vec: Vec<f32>| match a
        .escribir(|tx| tx.poner_vector(e, idm(id), &vec))
    {
        Err(ErrorAlmacen::Vector { motivo, id: i, .. }) => {
            assert_eq!(i, Some(idm(id)));
            motivo
        }
        otro => panic!("se esperaba un rechazo, hay {otro:?}"),
    };
    assert_eq!(
        motivo(&mut a, Espacio::Trigger, 1, vec![1.0; 3]),
        MotivoVector::Dimension {
            esperada: DIM,
            encontrada: 3
        }
    );
    assert_eq!(
        motivo(&mut a, Espacio::Trigger, 1, vec![0.0; DIM]),
        MotivoVector::NormaNula
    );
    let mut con_nan = v(1);
    con_nan[2] = f32::NAN;
    assert_eq!(
        motivo(&mut a, Espacio::Trigger, 1, con_nan),
        MotivoVector::NoFinito
    );
    assert_eq!(
        motivo(&mut a, Espacio::Lesson, 21, v(1)),
        MotivoVector::NoEmbebible
    );
    assert_eq!(
        motivo(&mut a, Espacio::Lesson, 999, v(1)),
        MotivoVector::SinMemoria
    );
    assert_eq!(contar(&a, CONTAR_TRIGGER) + contar(&a, CONTAR_LESSON), 0);
    assert_eq!(
        a.indice().len(Espacio::Trigger) + a.indice().len(Espacio::Lesson),
        0
    );
}

#[test]
fn un_punto_de_guardado_deshecho_recorta_los_pendientes_y_el_resto_se_confirma() {
    let dir = Carpeta::nueva();
    let mut a = almacen_con_memorias(&dir);
    a.escribir(|tx| {
        tx.poner_vector(Espacio::Trigger, idm(1), &v(1))?;
        let interna: Result<(), _> = tx.anidada(|t| {
            t.poner_vector(Espacio::Trigger, idm(2), &v(2))?;
            t.poner_vector(Espacio::Trigger, idm(1), &v(7))?;
            assert_eq!(t.lectura().vector(Espacio::Trigger, idm(1)), Some(v(7)));
            Err(ErrorAlmacen::Migracion {
                paso: "p".into(),
                detalle: "d".into(),
            })
        });
        assert!(interna.is_err());
        // Vuelve a lo que había al abrir el punto: el cambio del 1 y el alta del 2 desaparecen.
        assert_eq!(tx.lectura().vector(Espacio::Trigger, idm(1)), Some(v(1)));
        assert_eq!(tx.lectura().vector(Espacio::Trigger, idm(2)), None);
        // Una anidada que sale bien se funde con la transacción.
        tx.anidada(|t| t.poner_vector(Espacio::Trigger, idm(3), &v(3)))?;
        Ok(())
    })
    .unwrap();
    assert_eq!(a.indice().len(Espacio::Trigger), 2);
    assert_eq!(a.indice().vector(Espacio::Trigger, idm(1), &[]), Some(v(1)));
    assert_eq!(contar(&a, CONTAR_TRIGGER), 2);
    comprobar_igual_a_las_tablas(&a);
}

#[test]
fn una_transaccion_que_no_puede_volver_al_punto_queda_envenenada() {
    let dir = Carpeta::nueva();
    let mut a = almacen_con_memorias(&dir);
    let resultado = a.escribir(|tx| {
        tx.poner_vector(Espacio::Trigger, idm(1), &v(1))?;
        // Se tiene el punto por fuera (RELEASE a mano): su `ROLLBACK TO` ya no existe y hay que
        // caer al `ROLLBACK` completo, tras el cual SQLite queda en autocommit.
        let interna: Result<(), _> = tx.anidada(|t| {
            t.conexion()
                .preparar_sin_cache("RELEASE engram_p1")?
                .ejecutar(&[])?;
            Err(ErrorAlmacen::Migracion {
                paso: "p".into(),
                detalle: "d".into(),
            })
        });
        assert!(interna.is_err());
        // Un llamante que se traga el error no puede seguir: nada se escribe ni se confirma.
        assert!(tx.poner_vector(Espacio::Trigger, idm(2), &v(2)).is_err());
        assert!(tx.quitar_vector(Espacio::Trigger, idm(1)).is_err());
        assert!(tx.anidada(|_| Ok(())).is_err());
        assert!(tx.conexion().preparar(CONTAR_TRIGGER).is_err());
        Ok(())
    });
    assert!(resultado.is_err());
    assert_eq!(contar(&a, CONTAR_TRIGGER), 0);
    assert_eq!(a.indice().len(Espacio::Trigger), 0);
    // La siguiente transacción parte limpia.
    a.escribir(|tx| tx.poner_vector(Espacio::Trigger, idm(3), &v(3)))
        .unwrap();
    assert_eq!(contar(&a, CONTAR_TRIGGER), 1);
}

/// M4-17: `cerrar` vuelca el WAL aunque otra conexión siga abierta sobre el fichero (SQLite solo
/// lo consolida solo al cerrar la ÚLTIMA), y en solo lectura no intenta escribir.
#[test]
fn cerrar_consolida_el_wal_aunque_haya_otra_conexion_abierta() {
    let dir = Carpeta::nueva();
    let a = almacen_con_memorias(&dir);
    let otra = abrir(&dir.fichero("t.db"));
    let wal = |d: &Carpeta| std::fs::metadata(d.fichero("t.db-wal")).map_or(0, |m| m.len());
    assert!(wal(&dir) > 0, "la prueba necesita un WAL con páginas");
    a.cerrar().unwrap();
    assert_eq!(wal(&dir), 0);
    drop(otra);
    let (lectora, _) = Almacen::abrir(opciones(&dir, ModoAlmacen::SoloLectura, DIM)).unwrap();
    lectora.cerrar().unwrap();
}

/// M4-19: si el `RELEASE` de una anidada que fue bien falla, la transacción se deshace entera y
/// queda envenenada, igual que cuando no se puede volver al punto: nada de lo hecho se confirma
/// aunque el llamador se trague el error, y el índice no recibe ningún pendiente.
#[test]
fn una_anidada_cuyo_release_falla_deshace_y_envenena_la_transaccion() {
    let dir = Carpeta::nueva();
    let mut a = almacen_con_memorias(&dir);
    let resultado = a.escribir(|tx| {
        tx.poner_vector(Espacio::Trigger, idm(1), &v(1))?;
        // Se libera el punto por fuera: el `RELEASE` de `anidada` ya no lo encuentra y falla.
        let interna = tx.anidada(|t| {
            t.poner_vector(Espacio::Trigger, idm(2), &v(2))?;
            t.conexion()
                .preparar_sin_cache("RELEASE engram_p1")?
                .ejecutar(&[])?;
            Ok(())
        });
        assert!(interna.is_err());
        assert!(tx.poner_vector(Espacio::Trigger, idm(3), &v(3)).is_err());
        assert!(tx.conexion().preparar(CONTAR_TRIGGER).is_err());
        Ok(())
    });
    assert!(resultado.is_err());
    assert_eq!(contar(&a, CONTAR_TRIGGER), 0);
    assert_eq!(a.indice().len(Espacio::Trigger), 0);
    a.escribir(|tx| tx.poner_vector(Espacio::Trigger, idm(3), &v(3)))
        .unwrap();
    assert_eq!(contar(&a, CONTAR_TRIGGER), 1);
    comprobar_igual_a_las_tablas(&a);
}

#[test]
fn secuencias_al_azar_de_transacciones_dejan_el_indice_igual_a_las_tablas() {
    let dir = Carpeta::nueva();
    let mut a = almacen_con_memorias(&dir);
    let mut estado: u64 = 0x2545_F491_4F6C_DD1D;
    let mut azar = move |n: u64| {
        estado ^= estado << 13;
        estado ^= estado >> 7;
        estado ^= estado << 17;
        estado % n
    };
    for _ in 0..600 {
        let operaciones: Vec<(u64, i64, i64)> = (0..azar(6))
            .map(|_| (azar(4), azar(20) as i64 + 1, azar(50) as i64))
            .collect();
        let desenlace = azar(4);
        let resultado: Result<(), ErrorAlmacen> = a.escribir(|tx| {
            for (tipo, id, semilla) in &operaciones {
                let e = if semilla % 2 == 0 {
                    Espacio::Trigger
                } else {
                    Espacio::Lesson
                };
                match tipo {
                    0 | 1 => tx.poner_vector(e, idm(*id), &v(*semilla + 1))?,
                    2 => {
                        tx.quitar_vector(e, idm(*id))?;
                    }
                    _ => {
                        // Una operación dentro de un punto de guardado que a veces se deshace.
                        let _ = tx.anidada(|t| -> Result<(), ErrorAlmacen> {
                            t.poner_vector(e, idm(*id), &v(*semilla + 2))?;
                            if semilla % 3 == 0 {
                                Err(ErrorAlmacen::Migracion {
                                    paso: "p".into(),
                                    detalle: "d".into(),
                                })
                            } else {
                                Ok(())
                            }
                        });
                    }
                }
            }
            if desenlace == 0 {
                return Err(ErrorAlmacen::Migracion {
                    paso: "p".into(),
                    detalle: "deshacer todo".into(),
                });
            }
            Ok(())
        });
        assert_eq!(resultado.is_err(), desenlace == 0);
        comprobar_igual_a_las_tablas(&a);
    }
    assert!(a.indice().len(Espacio::Trigger) + a.indice().len(Espacio::Lesson) > 0);
}

#[test]
fn otra_conexion_que_escribe_provoca_la_recarga_y_las_propias_escrituras_no() {
    let dir = Carpeta::nueva();
    let mut a = almacen_con_memorias(&dir);
    a.escribir(|tx| tx.poner_vector(Espacio::Trigger, idm(1), &v(1)))
        .unwrap();
    // Una escritura PROPIA no mueve `data_version`: no hay recarga que pagar.
    assert_eq!(a.conexion.version_de_datos().unwrap(), a.version_datos);

    // Otro proceso (otra conexión) añade un vector con SQL normal, con claves ajenas activas.
    {
        let otra = abrir(&dir.fichero("t.db"));
        let bytes = bytes_de(&v(2));
        otra.preparar("INSERT INTO memory_vectors_trigger(memory_id, embedding) VALUES (?1, ?2)")
            .unwrap()
            .ejecutar(&[&2_i64, &bytes])
            .unwrap();
    }
    assert!(
        !a.indice().contiene(Espacio::Trigger, idm(2)),
        "todavía no lo sabe"
    );
    a.leer(|l| {
        assert_eq!(l.vector(Espacio::Trigger, idm(2)), Some(v(2)));
        Ok(())
    })
    .unwrap();
    assert_eq!(a.indice().len(Espacio::Trigger), 2);
    assert_eq!(a.conexion.version_de_datos().unwrap(), a.version_datos);

    // También la recibe una escritura, y la ve la lectura coherente.
    {
        let otra = abrir(&dir.fichero("t.db"));
        otra.preparar("DELETE FROM memory_vectors_trigger WHERE memory_id = 1")
            .unwrap()
            .ejecutar(&[])
            .unwrap();
    }
    a.escribir(|tx| {
        assert_eq!(tx.lectura().vector(Espacio::Trigger, idm(1)), None);
        Ok(())
    })
    .unwrap();
    a.leer_coherente(|l| {
        assert_eq!(l.vecinos(Espacio::Trigger, &v(2), 5, None)?.len(), 1);
        Ok(())
    })
    .unwrap();
    comprobar_igual_a_las_tablas(&a);
}

#[test]
fn los_vectores_ajenos_o_malformados_de_las_tablas_se_dejan_fuera_y_se_avisan() {
    let dir = Carpeta::nueva();
    let ruta = dir.fichero("t.db");
    {
        let (mut a, _) = Almacen::abrir(opciones(&dir, ModoAlmacen::Demonio, DIM)).unwrap();
        a.escribir(|tx| {
            alta(tx, 1, None)?;
            alta(tx, 2, Some("handoff"))?;
            alta(tx, 3, None)?;
            tx.poner_vector(Espacio::Trigger, idm(1), &v(1))?;
            Ok(())
        })
        .unwrap();
    }
    // Lo que deja una herramienta externa sin claves ajenas: un vector de un tipo no embebible, otro
    // de una memoria que no existe, uno de longitud mala y uno nulo.
    {
        let externa = abrir(&ruta);
        externa.ejecutar("PRAGMA foreign_keys = OFF").unwrap();
        for (id, bytes) in [
            (2_i64, bytes_de(&v(2))),
            (99, bytes_de(&v(3))),
            (3, vec![0u8; 5]),
        ] {
            externa
                .preparar(
                    "INSERT INTO memory_vectors_trigger(memory_id, embedding) VALUES (?1, ?2)",
                )
                .unwrap()
                .ejecutar(&[&id, &bytes])
                .unwrap();
        }
        externa
            .preparar("INSERT INTO memory_vectors_lesson(memory_id, embedding) VALUES (1, ?1)")
            .unwrap()
            .ejecutar(&[&bytes_de(&[0.0; DIM])])
            .unwrap();
    }
    let (a, informe) = Almacen::abrir(opciones(&dir, ModoAlmacen::SoloLectura, DIM)).unwrap();
    let t = informe.indice.trigger;
    assert_eq!((t.cargados, t.ajenos, t.malformados), (1, 2, 1));
    let l = informe.indice.lesson;
    assert_eq!((l.cargados, l.ajenos, l.malformados), (0, 0, 1));
    assert!(informe.avisos.contains(&AvisoAlmacen::VectoresAjenos {
        espacio: Espacio::Trigger,
        cantidad: 2
    }));
    assert!(informe.avisos.contains(&AvisoAlmacen::VectoresMalformados {
        espacio: Espacio::Lesson,
        cantidad: 1
    }));
    assert_eq!(a.indice().len(Espacio::Trigger), 1);
}

// ── Fichero de Node sin migrar (decisión 1 a) ───────────────────────────────────────────

/// Ids y vectores que el oráculo del generador dice que debe tener cada espacio tras migrar.
fn esperados(caso: &Json, espacio: &str) -> Vec<(i64, Vec<f32>)> {
    caso.campo("esperado")
        .unwrap()
        .campo("vectores")
        .unwrap()
        .campo(espacio)
        .unwrap()
        .campo("copiados")
        .unwrap()
        .como_lista()
        .unwrap()
        .iter()
        .map(|p| {
            let p = p.como_lista().unwrap();
            let semilla = p[1].como_numero().unwrap() as i64;
            (
                p[0].como_numero().unwrap() as i64,
                vector_de_semilla(semilla, crate::embeddings::DIMENSION),
            )
        })
        .collect()
}

/// ¿Debe llevar esa memoria vector en ese espacio según `modelo::lleva_vector`?
fn lleva_en(a: &mut Almacen, id: i64, e: Espacio) -> bool {
    a.leer(|l| crate::almacen::memorias::por_id_ligera(l, idm(id)))
        .unwrap()
        .is_none_or(|m| crate::almacen::modelo::lleva_vector(m.tipo.as_deref(), e))
}

/// El oráculo es lo que copia la migración de `sqlite-vec`, que incluye el vector de lesson de las
/// pendientes; el índice, en cambio, deja fuera lo que `lleva_vector` no admite (decisión del
/// dueño: las pendientes no llevan lesson), así que el esperado se filtra con la misma regla.
fn comprobar_indice_contra_oraculo(a: &mut Almacen, caso: &Json, nombre: &str) {
    for (e, clave) in [(Espacio::Trigger, "trigger"), (Espacio::Lesson, "lesson")] {
        let omitido = caso
            .campo("esperado")
            .unwrap()
            .campo("vectores")
            .unwrap()
            .campo(clave)
            .unwrap()
            .campo("omitido")
            .unwrap()
            .como_booleano()
            .unwrap_or(false);
        let esperados: Vec<_> = esperados(caso, clave)
            .into_iter()
            .filter(|(id, _)| lleva_en(a, *id, e))
            .collect();
        if omitido {
            assert!(
                a.indice().esta_vacio(e),
                "{nombre}/{clave}: debía quedar vacío"
            );
            continue;
        }
        assert_eq!(
            a.indice().len(e),
            esperados.len(),
            "{nombre}/{clave}: cuántos"
        );
        for (id, vector) in &esperados {
            assert_eq!(
                a.indice().vector(e, idm(*id), &[]).as_ref(),
                Some(vector),
                "{nombre}/{clave}: id {id}"
            );
        }
    }
}

#[test]
fn la_carga_de_solo_lectura_desde_vec0_es_la_misma_que_la_de_tras_migrar() {
    let r = leer_referencia("vec0_node.json");
    // `perfil_distinto` queda fuera a propósito: la migración no copia NINGÚN espacio cuando el
    // sello del corpus no cuadra con el perfil, mientras que el solo lectura no compara perfiles
    // (la especificación §4.2 no lo pide: lee lo que hay para consultar).
    for nombre in [
        "basica",
        "multitrozo",
        "sin_vectores",
        "otra_dimension",
        "forma_desconocida",
    ] {
        let dir = Carpeta::nueva();
        let caso = caso(&r, nombre);
        drop(construir(&dir, caso));
        let por_defecto = |modo| en_modo(&dir, modo);

        // 1. Solo lectura sobre el fichero de Node tal cual (esquema 1, con sus `vec0`).
        let (mut solo, informe_ro) = Almacen::abrir(por_defecto(ModoAlmacen::SoloLectura)).unwrap();
        assert_eq!(informe_ro.indice.origen, OrigenCarga::Vec0, "{nombre}");
        assert!(informe_ro.esquema.is_none());
        assert_eq!(solo.origen(), OrigenCarga::Vec0);
        comprobar_indice_contra_oraculo(&mut solo, caso, nombre);
        // Y no ha escrito nada: sigue en la versión 1 con sus `vec0`.
        assert_eq!(leer_version(&solo.conexion).unwrap(), 1);
        assert!(hay_vec0_declaradas(&solo.conexion).unwrap());

        // 2. Se migra (copia previa incluida) y se carga desde las tablas nuevas.
        let (mut migrado, informe_rw) = Almacen::abrir(por_defecto(ModoAlmacen::Demonio)).unwrap();
        assert_eq!(informe_rw.indice.origen, OrigenCarga::Tablas);
        assert!(informe_rw.esquema.as_ref().unwrap().copia_previa.is_some());
        comprobar_indice_contra_oraculo(&mut migrado, caso, nombre);
        assert!(
            solo.indice().equivale(migrado.indice()),
            "{nombre}: vec0 en solo lectura != tras migrar"
        );
        // Mismos descartes contados por los dos caminos.
        for e in Espacio::TODOS {
            let (x, y) = (informe_ro.indice.de(e), informe_rw.indice.de(e));
            assert_eq!(x.cargados, y.cargados, "{nombre}: cargados");
        }
    }
}

#[test]
fn el_informe_de_la_carga_desde_vec0_cuenta_los_descartes_de_la_migracion() {
    let r = leer_referencia("vec0_node.json");
    let caso = caso(&r, "basica");
    let dir = Carpeta::nueva();
    drop(construir(&dir, caso));
    let (mut a, informe) = Almacen::abrir(en_modo(&dir, ModoAlmacen::SoloLectura)).unwrap();
    for (e, clave) in [(Espacio::Trigger, "trigger"), (Espacio::Lesson, "lesson")] {
        // Lo que el oráculo copia pero la regla de tipos deja fuera del índice (en el lesson, las
        // pendientes): se cuenta como ajeno en lugar de cargado.
        let fuera = esperados(caso, clave)
            .iter()
            .filter(|(id, _)| !lleva_en(&mut a, *id, e))
            .count() as u64;
        let ex = caso
            .campo("esperado")
            .unwrap()
            .campo("vectores")
            .unwrap()
            .campo(clave)
            .unwrap();
        let n = |campo: &str| ex.campo(campo).unwrap().como_numero().unwrap() as u64;
        let i = informe.indice.de(e);
        assert_eq!(
            i.cargados,
            ex.campo("copiados").unwrap().como_lista().unwrap().len() as u64 - fuera
        );
        assert_eq!(
            i.ajenos,
            n("huerfanos") + n("no_embebibles") + fuera,
            "{clave}"
        );
        assert_eq!(i.malformados, n("invalidos"), "{clave}");
    }
}

#[test]
fn una_otra_dimension_o_una_forma_desconocida_se_avisan_y_dejan_vacio_ese_espacio() {
    let r = leer_referencia("vec0_node.json");
    for (nombre, espacio) in [
        ("otra_dimension", Espacio::Trigger),
        ("forma_desconocida", Espacio::Lesson),
    ] {
        let dir = Carpeta::nueva();
        drop(construir(&dir, caso(&r, nombre)));
        let (a, informe) = Almacen::abrir(en_modo(&dir, ModoAlmacen::SoloLectura)).unwrap();
        assert!(a.indice().esta_vacio(espacio), "{nombre}");
        assert!(informe.indice.de(espacio).omitido.is_some(), "{nombre}");
        assert!(informe.avisos.iter().any(
            |x| matches!(x, AvisoAlmacen::EspacioOmitido { espacio: e, .. } if *e == espacio)
        ));
    }
}

#[test]
fn un_fichero_ajeno_o_de_esquema_futuro_se_rechaza_tambien_en_solo_lectura() {
    let dir = Carpeta::nueva();
    {
        let c = abrir(&dir.fichero("t.db"));
        c.ejecutar("CREATE TABLE otra_cosa (x INTEGER)").unwrap();
    }
    let ajeno = Almacen::abrir(opciones(&dir, ModoAlmacen::SoloLectura, DIM));
    assert!(matches!(ajeno, Err(ErrorAlmacen::NoEsEngram { .. })));

    let dir = Carpeta::nueva();
    drop(Almacen::abrir(opciones(&dir, ModoAlmacen::Demonio, DIM)).unwrap());
    abrir(&dir.fichero("t.db"))
        .ejecutar("PRAGMA user_version = 4")
        .unwrap();
    let futuro = Almacen::abrir(opciones(&dir, ModoAlmacen::SoloLectura, DIM));
    assert!(matches!(
        futuro,
        Err(ErrorAlmacen::EsquemaFuturo { version: 4, .. })
    ));
    let futuro = Almacen::abrir(opciones(&dir, ModoAlmacen::Demonio, DIM));
    assert!(matches!(
        futuro,
        Err(ErrorAlmacen::EsquemaFuturo { version: 4, .. })
    ));
}

#[test]
fn las_vec0_que_un_node_recreo_se_avisan_en_solo_lectura_y_se_absorben_al_abrir_en_escritura() {
    let r = leer_referencia("vec0_node.json");
    let ciclo = caso(&r, "ciclo");
    let dir = Carpeta::nueva();
    drop(construir(&dir, ciclo));
    // Solo lectura: no toca nada, carga lo de las tablas y avisa de que hay `vec0` sin absorber.
    let (ro, informe) = Almacen::abrir(en_modo(&dir, ModoAlmacen::SoloLectura)).unwrap();
    assert_eq!(ro.origen(), OrigenCarga::Tablas);
    assert!(informe
        .avisos
        .contains(&AvisoAlmacen::Vec0Reaparecidas { absorbidas: false }));
    // Escritura: absorbe (copia lo que escribió Node, ON CONFLICT DO UPDATE) y retira las `vec0`.
    let (rw, informe) = Almacen::abrir(en_modo(&dir, ModoAlmacen::Mantenimiento)).unwrap();
    assert!(informe.esquema.as_ref().unwrap().absorcion.is_some());
    assert!(informe
        .avisos
        .contains(&AvisoAlmacen::Vec0Reaparecidas { absorbidas: true }));
    assert!(!hay_vec0_declaradas(&rw.conexion).unwrap());
    // El índice contiene el estado final que dice el generador (lo de Node ya absorbido).
    for (e, clave) in [(Espacio::Trigger, "trigger"), (Espacio::Lesson, "lesson")] {
        let finales = ciclo
            .campo("esperado")
            .unwrap()
            .campo("finales")
            .unwrap()
            .campo(clave)
            .unwrap()
            .como_lista()
            .unwrap();
        // Los de tipo no embebible no viven en el índice aunque estén en la tabla.
        let mut vivos = 0;
        for p in finales {
            let p = p.como_lista().unwrap();
            let id = p[0].como_numero().unwrap() as i64;
            let semilla = p[1].como_numero().unwrap() as i64;
            if let Some(vector) = rw.indice().vector(e, idm(id), &[]) {
                assert_eq!(
                    vector,
                    vector_de_semilla(semilla, crate::embeddings::DIMENSION),
                    "{clave} id {id}"
                );
                vivos += 1;
            }
        }
        assert_eq!(
            vivos,
            rw.indice().len(e),
            "{clave}: el índice no tiene nada que no sea del estado final"
        );
        assert!(vivos > 0);
    }
}

/// M4-03 y su consecuencia: una `vec0` de un espacio OMITIDO (aquí, perfil con otra dimensión) se
/// conserva a propósito. No es una «reaparecida»: tiene su propio aviso, sin proponer `migrar`, y
/// la recarga no vuelve a intentar absorberla (no cuenta como absorción en ningún modo).
#[test]
fn una_vec0_conservada_por_omitida_tiene_su_aviso_y_no_se_reintenta_absorber() {
    let r = leer_referencia("vec0_node.json");
    let dir = Carpeta::nueva();
    drop(construir(&dir, caso(&r, "ciclo")));
    let otro_perfil = |modo| Opciones {
        perfil: PerfilEmbebedor {
            dimension: 8,
            ..PERFIL_POR_DEFECTO
        },
        ..en_modo(&dir, modo)
    };
    let conservadas = |avisos: &[AvisoAlmacen]| {
        Espacio::TODOS.map(|e| {
            avisos
                .iter()
                .any(|a| matches!(a, AvisoAlmacen::Vec0Conservada { espacio, .. } if *espacio == e))
        })
    };
    let (mut ro, informe) = Almacen::abrir(otro_perfil(ModoAlmacen::SoloLectura)).unwrap();
    assert_eq!(conservadas(&informe.avisos), [true, true]);
    assert!(!informe
        .avisos
        .iter()
        .any(|a| matches!(a, AvisoAlmacen::Vec0Reaparecidas { .. })));
    // El texto no propone `migrar` (no las absorbería) y dice el porqué.
    let texto = informe
        .avisos
        .iter()
        .find(|a| matches!(a, AvisoAlmacen::Vec0Conservada { .. }))
        .unwrap()
        .to_string();
    assert!(
        texto.contains("conserva intacta") && !texto.contains("migrar"),
        "{texto}"
    );
    // Una recarga forzada mantiene el aviso veraz.
    ro.revisar_vec0 = true;
    ro.leer(|_| Ok(())).unwrap();
    assert_eq!(conservadas(ro.avisos()), [true, true]);
    drop(ro);
    // En escritura no hay absorción que informar y las `vec0` siguen ahí, intactas.
    let (rw, informe) = Almacen::abrir(otro_perfil(ModoAlmacen::Mantenimiento)).unwrap();
    assert!(informe.esquema.as_ref().unwrap().absorcion.is_none());
    assert!(hay_vec0_declaradas(&rw.conexion).unwrap());
    assert!(!rw
        .avisos()
        .iter()
        .any(|a| matches!(a, AvisoAlmacen::Vec0Reaparecidas { .. })));
}

/// El demonio absorbe las `vec0` que un Node vivo recreó pero NO las retira (otro proceso las usa);
/// solo el mantenimiento las borra. Regresión: la apertura retiraba siempre.
#[test]
fn el_demonio_absorbe_las_vec0_reaparecidas_sin_retirarlas() {
    let r = leer_referencia("vec0_node.json");
    let dir = Carpeta::nueva();
    drop(construir(&dir, caso(&r, "ciclo")));
    let (a, informe) = Almacen::abrir(en_modo(&dir, ModoAlmacen::Demonio)).unwrap();
    assert!(informe.esquema.as_ref().unwrap().absorcion.is_some());
    assert!(hay_vec0_declaradas(&a.conexion).unwrap());
}

#[test]
fn en_solo_lectura_no_se_puede_escribir() {
    let dir = Carpeta::nueva();
    drop(Almacen::abrir(opciones(&dir, ModoAlmacen::Demonio, DIM)).unwrap());
    let (mut a, _) = Almacen::abrir(opciones(&dir, ModoAlmacen::SoloLectura, DIM)).unwrap();
    let r = a.escribir(|tx| alta(tx, 1, None));
    assert!(matches!(r, Err(ErrorAlmacen::Sqlite(_))), "{r:?}");
    assert!(!a.conexion.en_transaccion());
}

/// Auditoría 09/12, gemelo de M4-01: un pánico (o un error) en la RECARGA del índice, dentro de la
/// transacción que abren `escribir` y `leer_coherente`, no deja el `BEGIN` abierto, y si no pasa
/// nada la transacción sigue viva para la cláusula del llamador.
#[test]
fn un_panico_en_la_recarga_dentro_de_la_transaccion_no_la_deja_abierta() {
    let dir = Carpeta::nueva();
    let mut a = almacen_con_memorias(&dir);
    let previo = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));

    // Fuerza la recarga: la versión de datos que cree tener ya no es la de la base.
    a.version_datos = -1;
    a.conexion.iniciar(TipoTransaccion::Inmediata).unwrap();
    let r = catch_unwind(AssertUnwindSafe(|| {
        let _ = a.sincronizar_dentro_con(|_, _, _| panic!("pánico a propósito"));
    }));
    assert!(r.is_err());
    assert!(
        !a.conexion.en_transaccion(),
        "la recarga con pánico dejó el BEGIN abierto"
    );
    assert!(!a.para_reabrir.get());

    // El error ordinario de la carga también deshace.
    a.conexion.iniciar(TipoTransaccion::Inmediata).unwrap();
    let e = a.sincronizar_dentro_con(|_, _, _| {
        Err(ErrorAlmacen::Migracion {
            paso: "prueba".into(),
            detalle: "fallo a propósito".into(),
        })
    });
    assert!(e.is_err());
    assert!(!a.conexion.en_transaccion());
    std::panic::set_hook(previo);

    // Camino bueno: recarga real y la transacción sigue abierta para quien llama.
    a.version_datos = -1;
    a.conexion.iniciar(TipoTransaccion::Inmediata).unwrap();
    a.sincronizar_dentro().unwrap();
    assert!(a.conexion.en_transaccion());
    assert_ne!(a.version_datos, -1);
    a.conexion.deshacer().unwrap();

    // Y el almacén sigue usable.
    a.escribir(|tx| tx.poner_vector(Espacio::Trigger, idm(4), &v(55)))
        .unwrap();
}

/// Causa raíz: el porcentaje «embebible» dividía TODAS las filas de `memory_vectors_lesson` entre
/// las memorias embebibles, así que un vector colgado de una preferencia o de un relevo de sesión
/// (filas que no deberían tenerlo) lo sacaba de 100 %. El numerador es el mismo conjunto que el
/// denominador.
#[test]
fn la_cobertura_embebible_no_cuenta_vectores_de_filas_no_embebibles() {
    let dir = Carpeta::nueva();
    let mut a = almacen_con_memorias(&dir);
    a.escribir(|tx| {
        for id in 1..=20_i64 {
            tx.poner_vector(Espacio::Lesson, idm(id), &v(id))?;
        }
        // Vectores de las dos preferencias (21 y 22), puestos a mano: la API de la puerta no los
        // admite, pero una base heredada de la 4.x puede traerlos.
        for id in [21_i64, 22] {
            tx.conexion()
                .preparar(
                    "INSERT INTO memory_vectors_lesson(memory_id, embedding) VALUES (?1, ?2)",
                )?
                .ejecutar(&[&id, &bytes_de(&v(id))])?;
        }
        Ok(())
    })
    .unwrap();
    let c = a.leer(crate::almacen::memorias::cobertura_leccion).unwrap();
    assert_eq!(c.total_con_lesson, 20);
    assert_eq!(c.vectores_con_lesson, 20);
    assert_eq!(c.porcentaje_con_lesson, 100.0);
    // Lo que compara la prueba diferencial con Node no cambia: cuenta todas las filas.
    assert_eq!(c.vectores_lesson, 22);
}
