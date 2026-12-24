//! Las puertas del almacén, tras unir: lo que llega con el nombre viejo va al nuevo.

use super::*;
use crate::almacen::memorias::{cambiar, CamposEditables};
use crate::almacen::pendientes::cierre::{leer_cerrada, reabrir};
use crate::almacen::pendientes::{
    fijar_limite, insertar_si_no_hay_parecida, listar_pendientes, FijarLimite, Parecido,
    ResultadoAlta,
};
use crate::almacen::recuperacion::{filas_que_pasan, FiltrosRecall};

#[test]
fn las_puertas_del_almacen_traducen_el_nombre_viejo() {
    let c = Carpeta::nueva();
    let mut a = almacen_vacio(&c);
    let antiguo = cerrado(&mut a, "cerrado antes", "Taller");
    unidos(&mut a, "Motor Viejo", "Motor");
    // Un cerrado con un nombre que se unió después de cerrarlo.
    sql(
        &mut a,
        "UPDATE pendientes_cerradas SET project_scope = 'motor viejo'",
    );
    let fila = a.leer(|l| leer_cerrada(l, antiguo)).unwrap().unwrap();
    a.escribir(|t| reabrir(t, &fila, &v(5), None)).unwrap();
    assert_eq!(ambito_de(&mut a, antiguo), "Motor");

    let memo = memoria(&mut a, "memoria nueva", "MOTOR VIEJO");
    assert_eq!(ambito_de(&mut a, memo), "Motor");
    let otra = memoria(&mut a, "memoria de otro", "Panel");
    a.escribir(|t| {
        cambiar(
            t,
            otra,
            &CamposEditables {
                project_scope: Some(Some("Motor Viejo".into())),
                ..Default::default()
            },
            None,
            None,
        )
    })
    .unwrap();
    assert_eq!(ambito_de(&mut a, otra), "Motor");

    let filtro = FiltrosRecall {
        project_scope: Some("Motor Viejo"),
        ..FiltrosRecall::default()
    };
    let pasan = a
        .leer(|l| filas_que_pasan(l, &[memo, otra], &filtro))
        .unwrap();
    assert_eq!(pasan.len(), 2);

    let vivo = pendiente(&mut a, "pendiente nuevo", "motor viejo");
    assert_eq!(ambito_de(&mut a, vivo), "Motor");
    let vector = v(7);
    let limite = a
        .escribir(|t| {
            fijar_limite(
                t,
                &FijarLimite {
                    sesion: "s",
                    due_at: 2_000_000_000_000,
                    project_scope: Some("Motor Viejo"),
                    accion: "retomar",
                    detalle: None,
                },
                Some(&vector),
            )
        })
        .unwrap()
        .id;
    assert_eq!(ambito_de(&mut a, limite), "Motor");
    let listados = a
        .leer(|l| listar_pendientes(l, Some("Motor Viejo"), 1))
        .unwrap();
    assert_eq!(listados.len(), 3);

    // El traspaso no se traduce, tampoco al editarlo.
    let traspaso = a
        .escribir(|t| guardar_handoff(t, "a medias", None, Some("Motor Viejo")))
        .unwrap()
        .id;
    assert_eq!(ambito_de(&mut a, traspaso), "Motor Viejo");
    a.escribir(|t| {
        cambiar(
            t,
            traspaso,
            &CamposEditables {
                project_scope: Some(Some("motor viejo".into())),
                ..Default::default()
            },
            None,
            None,
        )
    })
    .unwrap();
    assert_eq!(ambito_de(&mut a, traspaso), "motor viejo");
}

#[test]
fn casa_mayusculas_y_acentos_pero_no_otros_nombres() {
    let c = Carpeta::nueva();
    let mut a = almacen_vacio(&c);
    unidos(&mut a, "xark trak", "Suite");
    for (dado, esperado) in [
        ("xárktrak", "xárktrak"),
        ("XARK TRAK", "Suite"),
        ("  Xárk   Trák ", "Suite"),
        ("XARKTRAK", "XARKTRAK"),
    ] {
        let id = memoria(&mut a, dado, dado);
        assert_eq!(ambito_de(&mut a, id), esperado, "{dado:?}");
    }
}

#[test]
fn un_pendiente_repetido_con_el_nombre_viejo_se_reconoce() {
    let c = Carpeta::nueva();
    let mut a = almacen_vacio(&c);
    let primero = pendiente(&mut a, "Revisar el panel", "Suite");
    unidos(&mut a, "Cajón", "Suite");
    let vector = v(999);
    let mut repetido = nueva("revisar el PANEL", "Cajón", &vector);
    repetido.lesson = Some("con otro detalle");
    let r = a
        .escribir(|t| {
            insertar_si_no_hay_parecida(
                t,
                &repetido,
                Some(Parecido {
                    titulo: &vector,
                    umbral: 0.99,
                }),
            )
        })
        .unwrap();
    assert!(
        matches!(&r, ResultadoAlta::Parecida(c) if c.id == primero),
        "{r:?}"
    );
}

#[test]
fn un_registro_danado_es_un_error_claro() {
    let c = Carpeta::nueva();
    let mut a = almacen_vacio(&c);
    let id = memoria(&mut a, "de a", "A");
    for roto in [
        "esto no es JSON",
        "[]",
        r#"{"a":{"viejo":"A"}}"#,
        r#"{"a":{"viejo":"Z","nuevo":"B","en":1}}"#,
    ] {
        a.escribir(|t| meta::fijar(t, REGISTRO, roto)).unwrap();
        let antes = foto(&mut a);
        for m in [
            a.leer(leer_nombres).unwrap_err().mensaje_cliente(),
            mensaje_de_union(&mut a, "A", "B"),
            a.leer(|l| listar_pendientes(l, Some("A"), 1))
                .unwrap_err()
                .mensaje_cliente(),
        ] {
            assert!(m.contains("está dañado"), "{roto}: {m}");
        }
        assert_eq!(foto(&mut a), antes);
    }
    a.escribir(|t| meta::borrar(t, REGISTRO)).unwrap();
    unidos(&mut a, "A", "B");
    a.escribir(|t| meta::fijar(t, &clave_de_lista("a"), r#"{"memorias":["x"]}"#))
        .unwrap();
    let m = a
        .escribir(|t| separar(t, "A"))
        .unwrap_err()
        .mensaje_cliente();
    assert!(m.contains("está dañado"), "{m}");
    assert_eq!(ambito_de(&mut a, id), "B");
}
