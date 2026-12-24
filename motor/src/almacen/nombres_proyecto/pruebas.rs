//! Las reglas de unir y separar nombres, sobre un almacén real.

mod puertas;

use super::*;
use crate::almacen::memorias::{alta, migrar_hashes_legacy};
use crate::almacen::pendientes::cierre::{cerrar, Cierre};
use crate::almacen::pendientes::handoff::{guardar_handoff, leer_handoff};
use crate::almacen::pendientes::{insertar_pendiente, NuevaPendiente};
use crate::almacen::pruebas_comunes::{almacen_vacio, vector_de_semilla, Carpeta};
use crate::almacen::{Almacen, PERFIL_POR_DEFECTO};

fn v(semilla: i64) -> Vec<f32> {
    vector_de_semilla(semilla, PERFIL_POR_DEFECTO.dimension)
}

fn memoria(a: &mut Almacen, trigger: &str, ambito: &str) -> IdMemoria {
    let m = crate::almacen::memorias::NuevaMemoria {
        trigger: trigger.to_owned(),
        lesson: format!("Lección de {trigger}"),
        project_scope: Some(ambito.to_owned()),
        vector: v(trigger.len() as i64),
        ..Default::default()
    };
    a.escribir(|t| alta(t, &m)).unwrap().id
}

fn nueva<'a>(trigger: &'a str, ambito: &'a str, vector: &'a [f32]) -> NuevaPendiente<'a> {
    NuevaPendiente {
        trigger,
        cue_kind: "event",
        project_scope: Some(ambito),
        vector,
        ..NuevaPendiente::default()
    }
}

fn pendiente(a: &mut Almacen, trigger: &str, ambito: &str) -> IdMemoria {
    let vector = v(trigger.len() as i64 + 100);
    a.escribir(|t| insertar_pendiente(t, &nueva(trigger, ambito, &vector)))
        .unwrap()
        .id
}

fn cerrado(a: &mut Almacen, trigger: &str, ambito: &str) -> IdMemoria {
    let id = pendiente(a, trigger, ambito);
    a.escribir(|t| cerrar(t, id, Cierre::Hecho, None, None))
        .unwrap();
    id
}

fn sql(a: &mut Almacen, sentencia: &'static str) {
    a.escribir(|t| {
        t.conexion().preparar(sentencia)?.ejecutar(&[])?;
        Ok(())
    })
    .unwrap();
}

/// (id, proyecto, fecha de cambio, huella) de cada fila de las dos tablas.
fn foto(a: &mut Almacen) -> Vec<(i64, Option<String>, i64, String)> {
    const TODO: &str = "SELECT id, project_scope, updated_at, content_hash FROM memories UNION ALL SELECT id, project_scope, updated_at, 'cerrado' FROM pendientes_cerradas ORDER BY 1";
    a.leer(|l| {
        Ok(l.conexion().preparar(TODO)?.filas(&[], |f| {
            Ok((
                f.entero(0)?,
                Option::<String>::leer(f, 1)?,
                f.entero(2)?,
                String::leer(f, 3)?,
            ))
        })?)
    })
    .unwrap()
}

fn ambito_de(a: &mut Almacen, id: IdMemoria) -> String {
    foto(a)
        .into_iter()
        .find(|f| f.0 == id.valor())
        .and_then(|f| f.1)
        .unwrap()
}

fn unidos(a: &mut Almacen, viejo: &str, nuevo: &str) -> ResumenDeUnion {
    a.escribir(|t| unir(t, viejo, nuevo)).unwrap()
}

fn separados(a: &mut Almacen, viejo: &str) -> ResumenDeSeparacion {
    a.escribir(|t| separar(t, viejo)).unwrap()
}

fn mensaje_de_union(a: &mut Almacen, viejo: &str, nuevo: &str) -> String {
    a.escribir(|t| unir(t, viejo, nuevo))
        .unwrap_err()
        .mensaje_cliente()
}

#[test]
fn unir_mueve_las_filas_sin_tocar_fechas_ni_huellas_y_deja_el_traspaso() {
    let c = Carpeta::nueva();
    let mut a = almacen_vacio(&c);
    let memo = memoria(&mut a, "una memoria", "Cajón");
    let pref = memoria(&mut a, "una preferencia", "cajon");
    sql(
        &mut a,
        "UPDATE memories SET type = 'preference' WHERE trigger = 'una preferencia'",
    );
    let vivo = pendiente(&mut a, "un pendiente", "Cajón");
    let hecho = cerrado(&mut a, "otro pendiente", "Cajón");
    let traspaso = a
        .escribir(|t| guardar_handoff(t, "a medias", None, Some("Cajón")))
        .unwrap()
        .id;
    // Otra fecha que la del reloj de las pruebas, que está parado: si unir pusiera la suya, se vería.
    sql(&mut a, "UPDATE memories SET updated_at = 1000 + id");
    sql(
        &mut a,
        "UPDATE pendientes_cerradas SET updated_at = 2000 + id",
    );
    let antes = foto(&mut a);

    let previsto = a.leer(|l| prever_union(l, "Cajón", "Suite")).unwrap();
    assert_eq!(foto(&mut a), antes, "prever no escribe");
    let hecho_r = unidos(&mut a, " Cajón ", "Suite");
    assert_eq!(previsto, hecho_r);
    assert_eq!(
        (hecho_r.memorias, hecho_r.pendientes, hecho_r.cerrados),
        (2, 1, 1)
    );
    assert!(hecho_r.nuevo_sin_usar);

    for id in [memo, pref, vivo, hecho] {
        assert_eq!(ambito_de(&mut a, id), "Suite", "{id}");
    }
    assert_eq!(ambito_de(&mut a, traspaso), "Cajón");
    let sin_nombre = |f: Vec<(i64, Option<String>, i64, String)>| -> Vec<(i64, i64, String)> {
        f.into_iter().map(|f| (f.0, f.2, f.3)).collect()
    };
    assert_eq!(sin_nombre(foto(&mut a)), sin_nombre(antes));
    let rancias = a.escribir(|t| migrar_hashes_legacy(t, true)).unwrap();
    assert_eq!(rancias.detectados, 0);
    // El traspaso se sigue buscando por el nombre con el que se guardó.
    assert!(a
        .leer(|l| leer_handoff(l, Some("Cajón")))
        .unwrap()
        .is_some());

    // Repetir la unión recoge lo que hubiera quedado con el viejo.
    sql(
        &mut a,
        "UPDATE memories SET project_scope = 'CAJÓN' WHERE trigger = 'una memoria'",
    );
    let otra = unidos(&mut a, "cajon", "SUITE");
    assert_eq!((otra.memorias, otra.nuevo.as_str()), (1, "Suite"));
    assert_eq!(separados(&mut a, "Cajón").memorias, 2);
}

#[test]
fn las_uniones_encadenadas_quedan_a_un_paso_y_cada_una_devuelve_lo_suyo() {
    let c = Carpeta::nueva();
    let mut a = almacen_vacio(&c);
    let de_a = memoria(&mut a, "de a", "A");
    let de_b = cerrado(&mut a, "de b", "B");
    unidos(&mut a, "A", "B");
    unidos(&mut a, "B", "C");
    let nombres = a.leer(leer_nombres).unwrap();
    for viejo in ["A", "B"] {
        assert_eq!(nombres.vigente(Some(viejo)).as_deref(), Some("C"));
    }
    separados(&mut a, "B");
    assert_eq!(ambito_de(&mut a, de_b), "B");
    assert_eq!(ambito_de(&mut a, de_a), "C");
    let r = separados(&mut a, "A");
    assert_eq!((r.memorias, r.pendientes, r.cerrados), (1, 0, 0));
    assert_eq!(ambito_de(&mut a, de_a), "A");
    assert_eq!(ambito_de(&mut a, de_b), "B");
}

#[test]
fn una_fila_cambiada_a_mano_no_vuelve_al_separar() {
    let c = Carpeta::nueva();
    let mut a = almacen_vacio(&c);
    let se_queda = memoria(&mut a, "movida a mano", "A");
    let vuelve = memoria(&mut a, "la otra", "A");
    unidos(&mut a, "A", "B");
    sql(
        &mut a,
        "UPDATE memories SET project_scope = 'Z' WHERE trigger = 'movida a mano'",
    );
    assert_eq!(separados(&mut a, "a").memorias, 1);
    assert_eq!(ambito_de(&mut a, se_queda), "Z");
    assert_eq!(ambito_de(&mut a, vuelve), "A");
}

#[test]
fn una_fila_cambiada_a_mano_es_de_la_union_que_la_mueve_despues() {
    let c = Carpeta::nueva();
    let mut a = almacen_vacio(&c);
    let fila = memoria(&mut a, "movida a mano", "A");
    unidos(&mut a, "A", "B");
    sql(
        &mut a,
        "UPDATE memories SET project_scope = 'D' WHERE trigger = 'movida a mano'",
    );
    unidos(&mut a, "D", "E");
    assert_eq!(separados(&mut a, "D").memorias, 1);
    assert_eq!(ambito_de(&mut a, fila), "D");
    assert_eq!(separados(&mut a, "A").memorias, 0);
    assert_eq!(ambito_de(&mut a, fila), "D");
}

/// La fila movida a mano acaba otra vez en el nombre de la primera unión: es de la segunda y vuelve
/// al nombre que se le puso, se separe antes la que se separe.
#[test]
fn una_fila_esta_en_la_lista_de_una_sola_union() {
    for primero in ["A", "Z"] {
        let c = Carpeta::nueva();
        let mut a = almacen_vacio(&c);
        let fila = memoria(&mut a, "movida a mano", "A");
        let otra = memoria(&mut a, "la otra", "A");
        unidos(&mut a, "A", "B");
        sql(
            &mut a,
            "UPDATE memories SET project_scope = 'Z' WHERE trigger = 'movida a mano'",
        );
        unidos(&mut a, "Z", "B");
        assert_eq!(separados(&mut a, primero).memorias, 1, "{primero}");
        separados(&mut a, if primero == "A" { "Z" } else { "A" });
        assert_eq!(ambito_de(&mut a, fila), "Z", "{primero}");
        assert_eq!(ambito_de(&mut a, otra), "A", "{primero}");
    }
}

#[test]
fn se_recoge_lo_que_escribe_con_el_nombre_viejo_un_programa_anterior() {
    let c = Carpeta::nueva();
    let mut a = almacen_vacio(&c);
    let vieja = memoria(&mut a, "de siempre", "A");
    assert_eq!(recoger_rezagadas(&mut a).unwrap(), 0);
    unidos(&mut a, "A", "B");
    assert_eq!(recoger_rezagadas(&mut a).unwrap(), 0);

    let nueva = memoria(&mut a, "del programa anterior", "B");
    let hecho = cerrado(&mut a, "cerrado con él", "B");
    sql(
        &mut a,
        "UPDATE memories SET project_scope = 'a' WHERE trigger = 'del programa anterior'",
    );
    sql(&mut a, "UPDATE pendientes_cerradas SET project_scope = 'A'");
    assert_eq!(recoger_rezagadas(&mut a).unwrap(), 2);
    for id in [vieja, nueva, hecho] {
        assert_eq!(ambito_de(&mut a, id), "B");
    }
    assert_eq!(recoger_rezagadas(&mut a).unwrap(), 0);
    let r = separados(&mut a, "A");
    assert_eq!((r.memorias, r.cerrados), (2, 1));
}

#[test]
fn unir_al_reves_da_la_vuelta() {
    let c = Carpeta::nueva();
    let mut a = almacen_vacio(&c);
    let de_a = memoria(&mut a, "de a", "A");
    let de_b = memoria(&mut a, "de b", "B");
    let de_c = memoria(&mut a, "de c", "C");
    unidos(&mut a, "C", "B");
    unidos(&mut a, "A", "B");
    let r = unidos(&mut a, "B", "A");
    assert_eq!(r.memorias, 3);
    for id in [de_a, de_b, de_c] {
        assert_eq!(ambito_de(&mut a, id), "A");
    }
    let nombres = a.leer(leer_nombres).unwrap();
    assert_eq!(nombres.vigente(Some("A")).as_deref(), Some("A"));
    for viejo in ["B", "C"] {
        assert_eq!(nombres.vigente(Some(viejo)).as_deref(), Some("A"));
    }
    // Lo que era de A no vuelve a B; lo de C sigue siendo suyo.
    assert_eq!(separados(&mut a, "B").memorias, 1);
    assert_eq!(ambito_de(&mut a, de_b), "B");
    assert_eq!(ambito_de(&mut a, de_a), "A");
    assert_eq!(separados(&mut a, "C").memorias, 1);
    assert_eq!(ambito_de(&mut a, de_c), "C");
}

#[test]
fn las_uniones_imposibles_se_explican_y_no_escriben() {
    let c = Carpeta::nueva();
    let mut a = almacen_vacio(&c);
    memoria(&mut a, "de a", "A");
    memoria(&mut a, "de d", "D");
    unidos(&mut a, "A", "B");
    let antes = foto(&mut a);
    let registro = a.leer(leer_nombres).unwrap();
    for (viejo, nuevo, parte) in [
        ("", "X", "vacío"),
        ("X", "   ", "vacío"),
        ("Cajón", "CAJON", "ya son el mismo nombre"),
        ("A", "C", "ya está unido a «B»"),
        ("D", "A", "es un nombre antiguo de «B»"),
    ] {
        let m = mensaje_de_union(&mut a, viejo, nuevo);
        assert!(m.contains(parte), "{viejo:?} {nuevo:?}: {m}");
    }
    let m = a
        .escribir(|t| separar(t, "D"))
        .unwrap_err()
        .mensaje_cliente();
    assert!(m.contains("no está unido"), "{m}");
    assert_eq!(foto(&mut a), antes);
    assert_eq!(a.leer(leer_nombres).unwrap(), registro);
}

#[test]
fn unir_y_separar_deja_la_base_como_estaba() {
    let c = Carpeta::nueva();
    let mut a = almacen_vacio(&c);
    memoria(&mut a, "de a", "A");
    memoria(&mut a, "de b", "B");
    pendiente(&mut a, "vivo de a", "A");
    cerrado(&mut a, "hecho de a", "A");
    a.escribir(|t| guardar_handoff(t, "a medias", None, Some("A")))
        .unwrap();
    let antes = foto(&mut a);
    unidos(&mut a, "A", "B");
    assert_ne!(foto(&mut a), antes);
    separados(&mut a, "A");
    assert_eq!(foto(&mut a), antes);
    let quedan = a
        .leer(|l| {
            Ok((
                meta::leer(l, REGISTRO)?,
                meta::leer(l, &clave_de_lista("a"))?,
            ))
        })
        .unwrap();
    assert_eq!(quedan, (None, None));
}
