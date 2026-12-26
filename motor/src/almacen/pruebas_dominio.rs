//! Pruebas de las funciones de dominio que NO tienen oráculo en el arnés diferencial: o bien
//! necesitan el modelo en Node (`updatePending`, la fila nueva de `upsertWakeLimite`), o bien son
//! garantías propias de Rust (el índice de vectores sigue a las bajas, el alta es atómica).
//! Sobre una base nueva y vacía, con el reloj congelado.

use super::ciclo::{
    borrar_arbol, buscar_contradicciones, reflexionar, superseder, OpcionesContradicciones,
    OpcionesReflexion,
};
use super::grafo::{
    calcular_aristas_semanticas, escribir_aristas_semanticas, podar_corecall, poner_entidades,
    reconstruir_aristas_semanticas,
};
use super::memorias::{alta, borrar, cambiar, listar_por_tipo, CamposEditables, NuevaMemoria};
use super::pendientes::handoff::{barrer_handoffs, guardar_handoff};
use super::pendientes::{
    actualizar_pendiente, fijar_limite, hash_de_pendiente, insertar_pendiente, limite_de_sesion,
    limpiar_despertar, CambiosPendiente, FijarLimite, NuevaPendiente,
};
use super::preferencias::guardar_preferencia;
use super::pruebas_comunes::{vector_de_semilla, Carpeta};
use super::sesiones;
use super::vivas::{CopiaDeVivas, HuellaDeVivas};
use super::{Almacen, Espacio, ModoAlmacen, Opciones, Sincronizacion, PERFIL_POR_DEFECTO};
use crate::almacen::id::{idm, IdMemoria};

pub(super) const T0: i64 = 1_780_000_000_000;

pub(super) fn abrir(c: &Carpeta) -> Almacen {
    abrir_a_las(c, || T0)
}

fn abrir_a_las(c: &Carpeta, reloj: fn() -> i64) -> Almacen {
    Almacen::abrir(Opciones {
        ruta: c.fichero("d.db"),
        perfil: PERFIL_POR_DEFECTO,
        estricto: false,
        sincronizacion: Sincronizacion::Normal,
        modo: ModoAlmacen::Demonio,
        reloj,
    })
    .unwrap()
    .0
}

pub(super) fn v(semilla: i64) -> Vec<f32> {
    vector_de_semilla(semilla, PERFIL_POR_DEFECTO.dimension)
}

pub(super) fn memoria(trigger: &str, semilla: i64) -> NuevaMemoria {
    NuevaMemoria {
        trigger: trigger.into(),
        lesson: format!("Lección de {trigger}"),
        vector: v(semilla),
        ..NuevaMemoria::default()
    }
}

fn pendiente<'a>(trigger: &'a str, vector: &'a [f32]) -> NuevaPendiente<'a> {
    NuevaPendiente {
        trigger,
        cue_kind: "event",
        vector,
        ..NuevaPendiente::default()
    }
}

#[test]
fn los_hashes_legacy_distinguen_el_duplicado_real_de_cualquier_otro_fallo() {
    use super::memorias::{hash_de_contenido, migrar_hashes_legacy};
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let (m1, m2) = (memoria("uno", 1), memoria("dos", 2));
    let id1 = a.escribir(|t| alta(t, &m1)).unwrap().id;
    let id2 = a.escribir(|t| alta(t, &m2)).unwrap().id;
    // `uno` tiene un hash rancio; `dos` ya ocupa el canónico de `uno`: duplicado REAL.
    let canonico_uno = hash_de_contenido(&m1.trigger, &m1.lesson);
    a.escribir(|t| {
        t.conexion()
            .preparar("UPDATE memories SET content_hash = 'rancio' WHERE id = ?1")?
            .ejecutar(&[&id1])?;
        t.conexion()
            .preparar("UPDATE memories SET content_hash = ?1 WHERE id = ?2")?
            .ejecutar(&[&canonico_uno.as_str(), &id2])?;
        Ok(())
    })
    .unwrap();
    let r = a.escribir(|t| migrar_hashes_legacy(t, false)).unwrap();
    assert_eq!(r.duplicados, vec![id1]);
    assert_eq!(r.arreglados, 1, "`dos` sí migra a su canónico");

    // Un fallo que no es UNIQUE (aquí un disparador que aborta) se propaga y no sale como duplicado.
    a.escribir(|t| {
        t.conexion().ejecutar(
            "CREATE TRIGGER falla_hash BEFORE UPDATE OF content_hash ON memories              BEGIN SELECT RAISE(ABORT, 'fallo simulado'); END",
        )?;
        Ok(())
    })
    .unwrap();
    let e = a.escribir(|t| migrar_hashes_legacy(t, false)).unwrap_err();
    assert!(!e.es_violacion_unica(), "{e}");
    assert!(e.to_string().contains("fallo simulado"), "{e}");
}

/// Los hashes de todas las filas, por id: para comprobar que una migración no los toca.
fn hashes_de_todas(a: &mut Almacen) -> Vec<(i64, String)> {
    a.escribir(|t| {
        Ok(t.conexion()
            .preparar("SELECT id, content_hash FROM memories ORDER BY id")?
            .filas(&[], |f| Ok((f.entero(0)?, f.texto(1)?.to_owned())))?)
    })
    .unwrap()
}

#[test]
fn la_migracion_de_hashes_respeta_la_formula_propia_del_relevo_y_del_limite() {
    use super::memorias::{hash_de_contenido, migrar_hashes_legacy};
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let normal = memoria("normal", 1);
    let id_normal = a.escribir(|t| alta(t, &normal)).unwrap().id;
    a.escribir(|t| guardar_handoff(t, "resumen", Some("detalle"), Some("proyecto-x")))
        .unwrap();
    let vec_limite = v(2);
    a.escribir(|t| {
        fijar_limite(
            t,
            &FijarLimite {
                sesion: "sesion-1",
                due_at: T0 + 60_000,
                project_scope: None,
                accion: "retomar",
                detalle: Some("detalle del límite"),
            },
            Some(&vec_limite),
        )
    })
    .unwrap();
    let antes = hashes_de_todas(&mut a);

    // Causa raíz: la migración recalculaba `(trigger, lesson)` para TODAS las filas y pisaba los
    // hashes que el relevo y el límite firman con su ámbito y su sesión. Con fórmula respetada,
    // un corpus recién escrito no tiene nada que migrar, ni en simulacro ni aplicado.
    let simulacro = a.escribir(|t| migrar_hashes_legacy(t, true)).unwrap();
    assert_eq!(simulacro.detectados, 0, "{simulacro:?}");
    let r = a.escribir(|t| migrar_hashes_legacy(t, false)).unwrap();
    assert_eq!((r.detectados, r.arreglados), (0, 0), "{r:?}");
    assert_eq!(hashes_de_todas(&mut a), antes);

    // Una fila normal con hash antiguo se sigue arreglando a su canónico.
    a.escribir(|t| {
        t.conexion()
            .preparar("UPDATE memories SET content_hash = 'rancio' WHERE id = ?1")?
            .ejecutar(&[&id_normal])?;
        Ok(())
    })
    .unwrap();
    let r = a.escribir(|t| migrar_hashes_legacy(t, false)).unwrap();
    assert_eq!((r.detectados, r.arreglados), (1, 1), "{r:?}");
    let canonico = hash_de_contenido(&normal.trigger, &normal.lesson);
    assert_eq!(hashes_de_todas(&mut a), {
        let mut esperado = antes;
        esperado[0].1 = canonico;
        esperado
    });
}

#[test]
fn borrar_quita_los_dos_vectores_del_indice_y_de_las_tablas() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let mut m = memoria("uno", 1);
    m.vector_leccion = Some(v(2));
    let id = a.escribir(|t| alta(t, &m)).unwrap().id;
    assert!(a.indice().vector(Espacio::Lesson, id, &[]).is_some());
    assert!(a.escribir(|t| borrar(t, id)).unwrap());
    assert!(a.indice().vector(Espacio::Trigger, id, &[]).is_none());
    assert!(a.indice().vector(Espacio::Lesson, id, &[]).is_none());
    assert!(!a.escribir(|t| borrar(t, id)).unwrap());
}

/// El alta escribe `type = 'memory'`, el mismo valor que la migración deja en las filas
/// heredadas; ninguna memoria del alta nace con el tipo NULL.
#[test]
fn el_alta_escribe_el_tipo_memory() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let id = a.escribir(|t| alta(t, &memoria("tipo", 9))).unwrap().id;
    let tipo = a
        .leer(|l| {
            Ok(l.conexion()
                .preparar("SELECT type FROM memories WHERE id = ?1")?
                .una(&[&id], |f| f.texto(0).map(str::to_owned))?)
        })
        .unwrap();
    assert_eq!(tipo.as_deref(), Some("memory"));
}

#[test]
fn un_alta_que_falla_a_mitad_no_deja_nada() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    // El vector de lesson de otra dimensión falla DESPUÉS del INSERT: el punto de guardado lo
    // deshace todo, también el vector de trigger ya anotado para el índice.
    let mut m = memoria("dos", 3);
    m.vector_leccion = Some(vec![1.0; 8]);
    assert!(a.escribir(|t| alta(t, &m)).is_err());
    let total = a
        .leer(|l| {
            Ok(l.conexion()
                .preparar("SELECT COUNT(*) FROM memories")?
                .una(&[], |f| f.entero(0))?)
        })
        .unwrap();
    assert_eq!(total, Some(0));
    assert_eq!(a.indice().len(Espacio::Trigger), 0);
}

#[test]
fn cambiar_valida_el_orden_de_los_errores_y_el_hash_sigue_al_contenido() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let id = a.escribir(|t| alta(t, &memoria("tres", 4))).unwrap().id;
    let campos = CamposEditables {
        lesson: Some(Some("Otra lección".into())),
        topic: Some(None),
        ..CamposEditables::default()
    };
    assert!(a.escribir(|t| cambiar(t, id, &campos, None, None)).unwrap());
    let m = a.leer(|l| super::memorias::por_id(l, id)).unwrap().unwrap();
    assert_eq!(
        m.content_hash,
        super::memorias::hash_de_contenido("tres", "Otra lección")
    );
    let error = a
        .escribir(|t| cambiar(t, idm(999), &campos, None, None))
        .unwrap_err();
    assert_eq!(error.to_string(), "updateMemory: id 999 no existe");
    // Sin campos ni vectores no hay escritura.
    assert!(!a
        .escribir(|t| cambiar(t, id, &CamposEditables::default(), None, None))
        .unwrap());
}

#[test]
fn las_entidades_se_deduplican_por_clave_y_conservan_la_primera_forma() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let id = a.escribir(|t| alta(t, &memoria("cuatro", 5))).unwrap().id;
    let lista = ["  Horno ", "horno", "", "Sierra"].map(String::from);
    let r = a
        .escribir(|t| poner_entidades(t, id, &lista, false))
        .unwrap();
    assert_eq!((r.anadidas, r.distintas), (2, 2));
    let otra = a
        .escribir(|t| poner_entidades(t, id, &lista, false))
        .unwrap();
    assert_eq!((otra.anadidas, otra.distintas), (0, 2));
}

#[test]
fn actualizar_pendiente_exige_el_vector_nuevo_si_cambia_el_trigger() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let vec = v(6);
    let id = a
        .escribir(|t| insertar_pendiente(t, &pendiente("Regar", &vec)))
        .unwrap()
        .id;

    // Sin cambios reales: no escribe.
    let r = a
        .escribir(|t| actualizar_pendiente(t, id, &CambiosPendiente::default(), None))
        .unwrap();
    assert!(!r.actualizada && r.campos_cambiados.is_empty());

    // Trigger nuevo sin vector: error y nada cambia (F-4: Node dejaba fila nueva y vector viejo).
    let cambios = CambiosPendiente {
        trigger: Some("Regar de noche"),
        ..CambiosPendiente::default()
    };
    let error = a
        .escribir(|t| actualizar_pendiente(t, id, &cambios, None))
        .unwrap_err();
    assert!(error.to_string().contains("falta el vector"), "{error}");
    let m = a.leer(|l| super::memorias::por_id(l, id)).unwrap().unwrap();
    assert_eq!(m.trigger, "Regar");

    // Con vector: fila y vector cambian juntos.
    let nuevo = v(7);
    let r = a
        .escribir(|t| actualizar_pendiente(t, id, &cambios, Some(&nuevo)))
        .unwrap();
    assert!(r.actualizada && r.vector_cambiado);
    assert_eq!(r.campos_cambiados, vec!["trigger"]);
    assert_eq!(a.indice().vector(Espacio::Trigger, id, &[]), Some(nuevo));
}

#[test]
fn una_pendiente_con_due_at_fuera_del_rango_de_fechas_no_se_guarda() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let vec = v(9);
    let con = |due: i64| NuevaPendiente {
        trigger: "Llamar",
        cue_kind: "time",
        due_at: Some(due),
        vector: &vec,
        ..NuevaPendiente::default()
    };
    // Dentro de 2^53-1 pero por encima del límite de `Date`: antes escribía y fallaba después.
    let error = a
        .escribir(|t| insertar_pendiente(t, &con(8_640_000_000_000_001)))
        .unwrap_err();
    assert_eq!(error.to_string(), "Invalid time value");
    let total = a
        .leer(|l| {
            Ok(l.conexion()
                .preparar("SELECT COUNT(*) FROM memories")?
                .una(&[], |f| f.entero(0))?)
        })
        .unwrap();
    assert_eq!(total, Some(0), "no queda nada escrito");
    // El límite exacto sí es un instante válido.
    assert!(
        a.escribir(|t| insertar_pendiente(t, &con(8_640_000_000_000_000)))
            .unwrap()
            .creada
    );
}

#[test]
fn actualizar_pendiente_rechaza_un_due_at_fuera_del_rango_de_fechas() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let vec = v(7);
    let id = a
        .escribir(|t| insertar_pendiente(t, &pendiente("Esperar", &vec)))
        .unwrap()
        .id;
    let mut pedir = |due: i64| {
        a.escribir(|t| {
            let cambios = CambiosPendiente {
                cue_kind: Some("time"),
                due_at: Some(Some(due)),
                ..CambiosPendiente::default()
            };
            actualizar_pendiente(t, id, &cambios, None)
        })
        .map_err(|e| e.to_string())
    };
    assert_eq!(
        pedir(8_640_000_000_000_001).unwrap_err(),
        "Invalid time value"
    );
    // El límite exacto sí vale, y lo rechazado no dejó nada escrito.
    assert!(pedir(8_640_000_000_000_000).unwrap().actualizada);
}

#[test]
fn actualizar_pendiente_aplica_las_reglas_de_cue_y_despertar_con_los_mensajes_de_node() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let vec = v(8);
    let id = a
        .escribir(|t| insertar_pendiente(t, &pendiente("Esperar", &vec)))
        .unwrap()
        .id;
    let mut pedir = |cambios: CambiosPendiente<'_>| {
        a.escribir(|t| actualizar_pendiente(t, id, &cambios, None))
            .map_err(|e| e.to_string())
    };
    assert_eq!(
        pedir(CambiosPendiente {
            cue_kind: Some("time"),
            ..CambiosPendiente::default()
        })
        .unwrap_err(),
        "updatePending: cue \"time\" exige due_at (ms epoch entero > 0)"
    );
    assert_eq!(
        pedir(CambiosPendiente {
            wake_origin: Some(Some("usuario")),
            ..CambiosPendiente::default()
        })
        .unwrap_err(),
        "updatePending: el despertar (wake) exige cue \"time\" con due_at"
    );
    // Pasar a `time` con plazo y despertar en el mismo acto es válido y cambia tres campos.
    let r = pedir(CambiosPendiente {
        cue_kind: Some("time"),
        due_at: Some(Some(T0 + 5)),
        wake_origin: Some(Some("usuario")),
        ..CambiosPendiente::default()
    })
    .unwrap();
    assert_eq!(
        r.campos_cambiados,
        vec!["cue_kind", "due_at", "wake_origin"]
    );
    // Y volver a `event` borra el plazo (el cue event nunca lleva reloj) pero exige quitar el
    // despertar.
    assert!(pedir(CambiosPendiente {
        cue_kind: Some("event"),
        ..CambiosPendiente::default()
    })
    .is_err());
    assert_eq!(
        pedir(CambiosPendiente {
            trigger: Some("x"),
            ..CambiosPendiente::default()
        })
        .unwrap_err(),
        "updatePending: falta el vector del trigger nuevo"
    );
}

#[test]
fn fijar_limite_crea_la_fila_nueva_con_su_vector_y_despues_solo_la_mueve() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let datos = FijarLimite {
        sesion: "s1",
        due_at: T0 + 10,
        project_scope: None,
        accion: "Retomar",
        detalle: Some("Detalle"),
    };
    assert!(a
        .escribir(|t| fijar_limite(t, &datos, None))
        .unwrap_err()
        .to_string()
        .contains("falta el vector"));
    let vec = v(9);
    let r = a.escribir(|t| fijar_limite(t, &datos, Some(&vec))).unwrap();
    assert!(r.creada);
    assert!(a.indice().vector(Espacio::Trigger, r.id, &[]).is_some());
    let mover = FijarLimite {
        due_at: T0 + 20,
        detalle: None,
        ..datos
    };
    let r2 = a.escribir(|t| fijar_limite(t, &mover, None)).unwrap();
    assert_eq!((r2.id, r2.creada), (r.id, false));
    let viva = a.leer(|l| limite_de_sesion(l, "s1")).unwrap().unwrap();
    assert_eq!(viva.id, r.id);
}

fn limite_de_prueba() -> FijarLimite<'static> {
    FijarLimite {
        sesion: "s1",
        due_at: T0 + 10,
        project_scope: None,
        accion: "Retomar",
        detalle: Some("Detalle"),
    }
}

/// Causa raíz: `limpiar_despertar` quitaba el despertar pero dejaba el hash de la fórmula de
/// «límite» (que incluye la sesión), así que la fila quedaba con un hash que ya no le tocaba y
/// `repair` la «arreglaba» después. Invariante: sin despertar, el hash es el de una pendiente
/// normal desde el mismo acto.
#[test]
fn limpiar_despertar_recalcula_el_hash_a_la_formula_normal() {
    use super::memorias::migrar_hashes_legacy;
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let vec = v(9);
    let id = a
        .escribir(|t| fijar_limite(t, &limite_de_prueba(), Some(&vec)))
        .unwrap()
        .id;
    let con_limite = hashes_de_todas(&mut a);
    assert_eq!(
        con_limite[0].1,
        hash_de_pendiente("Retomar", "Detalle", Some("limite"), Some("s1"))
    );
    a.escribir(|t| limpiar_despertar(t, id)).unwrap();
    let despues = hashes_de_todas(&mut a);
    assert_eq!(
        despues[0].1,
        hash_de_pendiente("Retomar", "Detalle", None, None)
    );
    assert_ne!(despues, con_limite);
    // Nada que reparar después: el hash ya es el canónico.
    let r = a.escribir(|t| migrar_hashes_legacy(t, true)).unwrap();
    assert_eq!(r.detectados, 0, "{r:?}");
}

/// Si el hash normal ya es de OTRA pendiente (UNIQUE), no se pierde nada: el despertar se quita
/// igualmente (el toque se entrega una sola vez), el hash queda como estaba y la duplicada real
/// la sigue informando `repair`, que no resuelve duplicados por su cuenta (es decisión humana).
#[test]
fn limpiar_despertar_con_hash_ya_ocupado_quita_el_despertar_y_no_pierde_filas() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let vec = v(9);
    let limite = a
        .escribir(|t| fijar_limite(t, &limite_de_prueba(), Some(&vec)))
        .unwrap()
        .id;
    // Otra pendiente normal con el mismo trigger y detalle: su hash es el que tocaría al limpiar.
    let otra = a
        .escribir(|t| {
            insertar_pendiente(
                t,
                &NuevaPendiente {
                    lesson: Some("Detalle"),
                    ..pendiente("Retomar", &vec)
                },
            )
        })
        .unwrap();
    assert!(otra.creada);
    let antes = hashes_de_todas(&mut a);
    a.escribir(|t| limpiar_despertar(t, limite)).unwrap();
    let despues = hashes_de_todas(&mut a);
    assert_eq!(despues, antes, "el hash no cambia si colisiona");
    let wake: Option<String> = a
        .leer(|l| {
            Ok(l.conexion()
                .preparar("SELECT wake_origin FROM memories WHERE id = ?1")?
                .una(&[&limite], |f| {
                    f.opcional(0, |f, i| f.texto(i).map(str::to_owned))
                })?
                .flatten())
        })
        .unwrap();
    assert_eq!(wake, None);
}

#[test]
fn barrer_handoffs_pasa_por_el_unico_camino_de_borrado() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    a.escribir(|t| guardar_handoff(t, "viejo", None, Some("p1")))
        .unwrap();
    assert_eq!(
        a.escribir(|t| barrer_handoffs(t, 60_000, T0 + 120_000))
            .unwrap(),
        1
    );
    assert_eq!(
        a.escribir(|t| barrer_handoffs(t, 60_000, T0 + 120_000))
            .unwrap(),
        0
    );
}

/// Auditoría 09/12, M4-06: una ventana negativa, `NaN` o infinita es un error y no borra nada (con
/// la negativa el corte caía en el futuro y la poda se llevaba todo).
#[test]
fn las_podas_rechazan_una_ventana_negativa_o_no_finita_y_no_borran() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    a.escribir(|t| guardar_handoff(t, "vivo", None, Some("p1")))
        .unwrap();
    let ahora = T0 + 120_000;
    assert!(a.escribir(|t| barrer_handoffs(t, -1, ahora)).is_err());
    for mala in [-1.0, f64::NEG_INFINITY, f64::INFINITY, f64::NAN] {
        assert!(a
            .escribir(|t| sesiones::podar(t, Some(mala), ahora))
            .is_err());
        assert!(a.escribir(|t| podar_corecall(t, mala, ahora)).is_err());
    }
    // El handoff sigue ahí: con una ventana válida (mayor que su antigüedad) no caduca.
    assert_eq!(
        a.escribir(|t| barrer_handoffs(t, 10 * 60_000, ahora))
            .unwrap(),
        0
    );
}

// ── Garantías propias de Rust del grafo y del ciclo de vida (paso 8, primera mitad) ───────

/// Número de filas de una tabla (los nombres son los de este módulo de pruebas).
fn filas(a: &mut Almacen, sentencia: &'static str) -> i64 {
    a.leer(|l| {
        Ok(l.conexion()
            .preparar(sentencia)?
            .una(&[], |f| f.entero(0))?)
    })
    .unwrap()
    .unwrap_or(0)
}

/// Memoria nueva con topic, para las pruebas de contradicciones y reflexión.
fn con_topic(a: &mut Almacen, trigger: &str, topic: &str, semilla: i64) -> IdMemoria {
    let mut m = memoria(trigger, semilla);
    m.topic = Some(topic.into());
    a.escribir(|t| alta(t, &m)).unwrap().id
}

#[test]
fn borrar_arbol_borra_las_predecesoras_y_la_cabeza_y_el_indice_lo_sigue() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let ids: Vec<IdMemoria> = (1..=4)
        .map(|i| {
            a.escribir(|t| alta(t, &memoria(&format!("m{i}"), i)))
                .unwrap()
                .id
        })
        .collect();
    // Una fusión: 1 y 2 sustituidas por 3; 4 sin relación.
    a.escribir(|t| {
        superseder(
            t,
            ids[0].valor() as f64,
            ids[2].valor() as f64,
            None,
            "manual",
        )
    })
    .unwrap();
    a.escribir(|t| {
        superseder(
            t,
            ids[1].valor() as f64,
            ids[2].valor() as f64,
            None,
            "manual",
        )
    })
    .unwrap();
    // Se pide por la predecesora: el árbol entero cae, en orden de borrado seguro.
    let borrados = a.escribir(|t| borrar_arbol(t, ids[0])).unwrap();
    assert_eq!(borrados, vec![ids[0], ids[1], ids[2]]);
    assert_eq!(filas(&mut a, "SELECT COUNT(*) FROM memories"), 1);
    assert_eq!(a.indice().len(Espacio::Trigger), 1);
    // Un id que no existe no borra nada.
    assert!(a
        .escribir(|t| borrar_arbol(t, idm(999)))
        .unwrap()
        .is_empty());
}

#[test]
fn borrar_arbol_no_deja_nada_a_medias_si_un_borrado_falla() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let vieja = a.escribir(|t| alta(t, &memoria("vieja", 1))).unwrap().id;
    let nueva = con_topic(&mut a, "nueva", "sabotaje", 2);
    a.escribir(|t| {
        superseder(
            t,
            vieja.valor() as f64,
            nueva.valor() as f64,
            None,
            "manual",
        )
    })
    .unwrap();
    // DA-4 (F-2): el borrado de la cabeza falla DESPUÉS del de la predecesora. En Node, que borra
    // cada una en su transacción, la predecesora ya se habría ido.
    a.escribir(|t| {
        t.conexion().ejecutar("CREATE TRIGGER prueba_sabotaje BEFORE DELETE ON memories WHEN old.topic = 'sabotaje' BEGIN SELECT RAISE(ABORT, 'sabotaje'); END")?;
        Ok(())
    })
    .unwrap();
    assert!(a.escribir(|t| borrar_arbol(t, vieja)).is_err());
    assert_eq!(filas(&mut a, "SELECT COUNT(*) FROM memories"), 2);
    // El índice tampoco se tocó: la baja anotada de la predecesora se tiró con la transacción.
    assert_eq!(a.indice().len(Espacio::Trigger), 2);
}

#[test]
fn reconstruir_aristas_semanticas_conserva_las_viejas_si_la_nueva_falla() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    // Dos memorias idénticas: una arista con coseno 1.
    for i in 1..=2 {
        a.escribir(|t| alta(t, &memoria(&format!("gemela {i}"), 7)))
            .unwrap();
    }
    let r = a
        .escribir(|t| reconstruir_aristas_semanticas(t, 0.9, 10, T0))
        .unwrap();
    assert_eq!((r.aristas, r.nodos), (1, 2));
    // F-3 / DA-4: el vaciado y el retejido son una unidad. Con un disparador que impide insertar,
    // el retejido falla y la tabla NO queda vacía (en Node, el `DELETE` ya estaba hecho).
    a.escribir(|t| {
        t.conexion().ejecutar("CREATE TRIGGER prueba_sin_aristas BEFORE INSERT ON memory_semantic_edges BEGIN SELECT RAISE(ABORT, 'sabotaje'); END")?;
        Ok(())
    })
    .unwrap();
    assert!(a
        .escribir(|t| reconstruir_aristas_semanticas(t, 0.9, 10, T0 + 1))
        .is_err());
    assert_eq!(
        filas(&mut a, "SELECT COUNT(*) FROM memory_semantic_edges"),
        1
    );
}

/// Las aristas guardadas, con los bits de su similitud.
fn aristas(a: &mut Almacen) -> Vec<(i64, i64, u64)> {
    a.leer(|l| {
        Ok(l.conexion()
            .preparar("SELECT memory_id_a, memory_id_b, similarity FROM memory_semantic_edges ORDER BY 1, 2")?
            .filas(&[], |f| {
                Ok((f.entero(0)?, f.entero(1)?, f.numero(2)?.to_bits()))
            })?)
    })
    .unwrap()
}

/// Calcular sobre una copia y escribir después da el mismo grafo que reconstruir de una vez, y lo
/// que deja de estar vivo entre medias no se escribe ni hace fallar el lote.
#[test]
fn calcular_aparte_da_el_mismo_grafo_y_omite_lo_que_ya_no_vive() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let ids: Vec<IdMemoria> = (0..5)
        .map(|i| {
            let mut m = memoria(&format!("cercana {i}"), 5);
            m.vector[0] += 0.01 * i as f32;
            a.escribir(|t| alta(t, &m)).unwrap().id
        })
        .collect();
    a.escribir(|t| reconstruir_aristas_semanticas(t, 0.9, 10, T0))
        .unwrap();
    let de_una_vez = aristas(&mut a);
    assert_eq!(de_una_vez.len(), 10);

    let copia = a.leer(CopiaDeVivas::de).unwrap();
    let calculadas = calcular_aristas_semanticas(&copia, 0.9, 10, &|| true)
        .unwrap()
        .unwrap();
    a.escribir(|t| escribir_aristas_semanticas(t, &calculadas, T0))
        .unwrap();
    assert_eq!(aristas(&mut a), de_una_vez);

    // Con el cálculo hecho, una se borra y otra se sustituye: quedan tres vivas y sus tres parejas.
    a.escribir(|t| borrar(t, ids[0])).unwrap();
    let (vieja, nueva) = (ids[1].valor() as f64, ids[2].valor() as f64);
    a.escribir(|t| superseder(t, vieja, nueva, None, "manual"))
        .unwrap();
    let r = a
        .escribir(|t| escribir_aristas_semanticas(t, &calculadas, T0))
        .unwrap();
    assert_eq!(r.aristas, 3);
    let muertas = [ids[0].valor(), ids[1].valor()];
    assert!(aristas(&mut a)
        .iter()
        .all(|(x, y, _)| !muertas.contains(x) && !muertas.contains(y)));
}

/// La huella se mueve con todo lo que puede cambiar el grafo.
#[test]
fn la_huella_de_las_vivas_cambia_con_altas_bajas_y_correcciones() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let huella = |a: &mut Almacen| a.leer(HuellaDeVivas::de).unwrap();
    let vacia = huella(&mut a);
    let una = a.escribir(|t| alta(t, &memoria("una", 1))).unwrap().id;
    let con_una = huella(&mut a);
    assert_ne!(con_una, vacia);
    let dos = a.escribir(|t| alta(t, &memoria("dos", 2))).unwrap().id;
    let con_dos = huella(&mut a);
    assert_ne!(con_dos, con_una);
    assert_eq!(huella(&mut a), con_dos);
    let tres = a.escribir(|t| alta(t, &memoria("tres", 3))).unwrap().id;
    let con_tres = huella(&mut a);
    a.escribir(|t| borrar(t, tres)).unwrap();
    assert_ne!(huella(&mut a), con_tres);
    let (vieja, nueva) = (una.valor() as f64, dos.valor() as f64);
    // Una corrección en el sitio no cambia cuántas hay: la delata su fecha.
    drop(a);
    let mut a = abrir_a_las(&c, || T0 + 1);
    let campos = CamposEditables {
        trigger: Some(Some("dos corregida".into())),
        ..CamposEditables::default()
    };
    a.escribir(|t| cambiar(t, dos, &campos, Some(&v(4)), None))
        .unwrap();
    let corregida = huella(&mut a);
    assert_ne!(corregida, con_dos);
    a.escribir(|t| superseder(t, vieja, nueva, None, "manual"))
        .unwrap();
    assert_ne!(huella(&mut a), corregida);
}

/// DA-8 (decisión del dueño, 5.1.0): las supersedidas se descartan ANTES del corte de los `k`
/// vecinos. Node (y el motor hasta la 5.0) cortaba primero y filtraba después: una memoria muy
/// corregida tiene gemelas supersedidas casi idénticas que ocupan los puestos del corte y, ya
/// descartadas, la memoria y sus vecinas vivas se quedaban sin las aristas que les tocaban.
#[test]
fn las_aristas_semanticas_no_pierden_vecinas_vivas_por_gemelas_supersedidas() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let cercana = |a: &mut Almacen, trigger: &str, desvio: f32| {
        let mut m = memoria(trigger, 5);
        m.vector[0] += desvio;
        a.escribir(|t| alta(t, &m)).unwrap().id
    };
    // Tres vivas (madre y dos hermanas) y tres gemelas más cercanas que cualquiera de ellas, que
    // acabarán supersedidas por una memoria lejana.
    cercana(&mut a, "madre", 0.0);
    cercana(&mut a, "viva uno", 0.01);
    cercana(&mut a, "viva dos", 0.02);
    let gemelas: Vec<IdMemoria> = (1..=3)
        .map(|i| cercana(&mut a, &format!("gemela {i}"), 0.001 * i as f32))
        .collect();
    let lejana = a.escribir(|t| alta(t, &memoria("lejana", 99))).unwrap().id;
    for g in &gemelas {
        a.escribir(|t| superseder(t, g.valor() as f64, lejana.valor() as f64, None, "manual"))
            .unwrap();
    }
    // k = 2 vecinas por nodo: las tres vivas se emparejan entre sí (3 aristas) y ninguna arista
    // toca una supersedida.
    let r = a
        .escribir(|t| reconstruir_aristas_semanticas(t, 0.9, 2, T0))
        .unwrap();
    assert_eq!((r.nodos, r.aristas), (4, 3));
    assert_eq!(
        filas(&mut a, "SELECT COUNT(*) FROM memory_semantic_edges"),
        3
    );
    assert_eq!(
        filas(
            &mut a,
            "SELECT COUNT(*) FROM memory_semantic_edges e JOIN memories m ON m.id IN (e.memory_id_a, e.memory_id_b) WHERE m.superseded_by IS NOT NULL"
        ),
        0
    );
}

/// M4-13: entradas no finitas se rechazan con error de dominio antes de escribir: un umbral NaN
/// (que no filtraba nada y tejía una arista por vecino) y una importancia o volatilidad NaN (que
/// SQLite guardaba como NULL y la columna rechazaba con un error de restricción).
#[test]
fn los_valores_no_finitos_se_rechazan_con_error_de_dominio() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    for i in 1..=2 {
        a.escribir(|t| alta(t, &memoria(&format!("gemela {i}"), 7)))
            .unwrap();
    }
    a.escribir(|t| reconstruir_aristas_semanticas(t, 0.9, usize::MAX, T0))
        .unwrap();
    let error = a
        .escribir(|t| reconstruir_aristas_semanticas(t, f64::NAN, 10, T0 + 1))
        .unwrap_err();
    assert!(
        matches!(error, crate::error::ErrorAlmacen::Regla { .. }),
        "{error:?}"
    );
    assert_eq!(
        filas(&mut a, "SELECT COUNT(*) FROM memory_semantic_edges"),
        1
    );
    for (importancia, volatilidad) in [(Some(f64::NAN), None), (None, Some(f64::NAN))] {
        let m = NuevaMemoria {
            importance: importancia,
            volatility: volatilidad,
            ..memoria("con NaN", 3)
        };
        let error = a.escribir(|t| alta(t, &m)).unwrap_err();
        assert!(error.to_string().contains("NaN"), "{error}");
    }
    assert_eq!(filas(&mut a, "SELECT COUNT(*) FROM memories"), 2);
}

#[test]
fn la_reflexion_deja_fuera_a_las_memorias_sin_vector() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    // DA-12 (ver `ciclo::reflexion`): una preferencia activa no tiene vector y en
    // Node haría fallar la búsqueda de vecinos; aquí no es candidata.
    a.escribir(|t| guardar_preferencia(t, "Preferencia", "Frases cortas."))
        .unwrap();
    let ids: Vec<IdMemoria> = (1..=3)
        .map(|i| con_topic(&mut a, &format!("gemela {i}"), "riego", 9))
        .collect();
    let o = OpcionesReflexion {
        umbral: 0.9,
        ..OpcionesReflexion::default()
    };
    let r = a.leer(|l| reflexionar(l, &o)).unwrap();
    assert_eq!(r.total_candidatas, 3);
    assert_eq!(r.clusters.len(), 1);
    assert_eq!(r.clusters[0].ids, ids);
    assert_eq!(r.clusters[0].topic_dominante, "riego");
    // Con menos candidatas que el mínimo, el mensaje de Node.
    let o = OpcionesReflexion {
        tamano_minimo: 5,
        ..o
    };
    let r = a.leer(|l| reflexionar(l, &o)).unwrap();
    assert!(r.clusters.is_empty());
    assert_eq!(
        r.mensaje.as_deref(),
        Some("corpus insuficiente: 3 candidatas, mínimo 5")
    );
}

#[test]
fn las_contradicciones_reproducen_el_fallo_f10_de_node() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    // Memorias casi idénticas (no exactamente: así los empates de DA-1 no entran en juego) del
    // MISMO topic. Con `k = tamaño del grupo - 1 = 1` la búsqueda solo devuelve a la propia
    // memoria, que se descarta después, y no sale ningún par (F-10, DA-8: se reproduce mientras
    // dure la paridad; filtrar antes lo arreglaría).
    let cercana = |a: &mut Almacen, trigger: &str, desvio: f32| {
        let mut m = memoria(trigger, 5);
        m.topic = Some("riego".into());
        m.vector[0] += desvio;
        a.escribir(|t| alta(t, &m)).unwrap();
    };
    cercana(&mut a, "uno", 0.0);
    cercana(&mut a, "dos", 0.01);
    let r = a
        .leer(|l| buscar_contradicciones(l, &OpcionesContradicciones::default()))
        .unwrap();
    assert_eq!((r.topics_con_varias, r.total_escaneadas), (1, 2));
    assert!(r.pares.is_empty());
    // Con tres, `k = 2` llega a un vecino distinto del propio y salen los pares.
    cercana(&mut a, "tres", 0.02);
    let r = a
        .leer(|l| buscar_contradicciones(l, &OpcionesContradicciones::default()))
        .unwrap();
    assert!(
        r.total_pares_detectados >= 2,
        "{}",
        r.total_pares_detectados
    );
}

/// Causa raíz del rojo intermitente del REST diferencial: los listados ordenaban solo por
/// `updated_at` y dos altas del mismo milisegundo (aquí, el reloj fijo) empataban con orden
/// indefinido. El desempate `id ASC` fija el orden de Node en el empate (rowid ascendente).
#[test]
fn los_listados_por_fecha_desempatan_por_id_ascendente() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let ids: Vec<IdMemoria> = (1..=3)
        .map(|n| {
            a.escribir(|t| alta(t, &memoria(&format!("empate {n}"), n)))
                .unwrap()
                .id
        })
        .collect();
    let listados: Vec<IdMemoria> = a
        .leer(|l| listar_por_tipo(l, "memory"))
        .unwrap()
        .iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(listados, ids);
}

/// DA-8 (5.1.0, F-10): las supersedidas se excluyen ANTES del corte de los `k` vecinos globales.
/// Una gemela supersedida casi idéntica ocupaba el puesto de la vecina viva del mismo topic y el par
/// no se detectaba aunque hubiera cupo. Lo demás de F-10 (el topic cae DESPUÉS) no cambia.
#[test]
fn las_contradicciones_no_pierden_pares_vivos_por_gemelas_supersedidas() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let cercana = |a: &mut Almacen, trigger: &str, topic: &str, desvio: f32| {
        let mut m = memoria(trigger, 5);
        m.topic = Some(topic.into());
        m.vector[0] += desvio;
        a.escribir(|t| alta(t, &m)).unwrap().id
    };
    // Tres vivas del mismo topic (k = 2: el propio y UN vecino) y una gemela más cercana a las dos
    // primeras que cualquiera de las vivas entre sí, que acabará supersedida.
    cercana(&mut a, "uno", "riego", 0.0);
    cercana(&mut a, "dos", "riego", 0.1);
    cercana(&mut a, "tres", "riego", 0.2);
    let gemela = cercana(&mut a, "gemela", "riego", 0.01);
    let lejana = a.escribir(|t| alta(t, &memoria("lejana", 99))).unwrap().id;
    a.escribir(|t| {
        superseder(
            t,
            gemela.valor() as f64,
            lejana.valor() as f64,
            None,
            "manual",
        )
    })
    .unwrap();
    let r = a
        .leer(|l| buscar_contradicciones(l, &OpcionesContradicciones::default()))
        .unwrap();
    assert_eq!((r.topics_con_varias, r.total_escaneadas), (1, 3));
    // uno-dos y dos-tres: con la gemela en el corte solo salía dos-tres.
    assert_eq!(r.total_pares_detectados, 2, "{:?}", r.pares.len());
}

/// DA-8 (5.1.0): las supersedidas se excluyen ANTES del corte de los `neighbors_per_node` vecinos
/// de la reflexión. Una gemela supersedida casi idéntica ocupaba el puesto de la vecina viva y el
/// cluster de las tres vivas no se formaba aunque hubiera cupo.
#[test]
fn la_reflexion_no_pierde_clusters_vivos_por_gemelas_supersedidas() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let cercana = |a: &mut Almacen, trigger: &str, desvio: f32| {
        let mut m = memoria(trigger, 5);
        m.vector[0] += desvio;
        a.escribir(|t| alta(t, &m)).unwrap().id
    };
    let vivas = [
        cercana(&mut a, "uno", 0.0),
        cercana(&mut a, "dos", 0.1),
        cercana(&mut a, "tres", 0.2),
    ];
    let gemela = cercana(&mut a, "gemela", 0.01);
    let lejana = a.escribir(|t| alta(t, &memoria("lejana", 99))).unwrap().id;
    a.escribir(|t| {
        superseder(
            t,
            gemela.valor() as f64,
            lejana.valor() as f64,
            None,
            "manual",
        )
    })
    .unwrap();
    // `vecinos_por_nodo = 2`: el propio nodo y UN vecino. Con la gemela en el corte, `uno` y `dos`
    // solo veían a la supersedida y `uno` quedaba aislado: no había cluster de tres.
    let o = OpcionesReflexion {
        umbral: 0.9,
        vecinos_por_nodo: 2,
        ..OpcionesReflexion::default()
    };
    let r = a.leer(|l| reflexionar(l, &o)).unwrap();
    assert_eq!(r.clusters.len(), 1, "{:?}", r.clusters.len());
    let mut ids = r.clusters[0].ids.clone();
    ids.sort_unstable();
    assert_eq!(ids, vivas.to_vec());
}
