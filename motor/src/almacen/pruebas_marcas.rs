//! Pruebas de las marcas de hook: poner y pisar, aislamiento entre sesiones y entre el principal y
//! un peón de la MISMA sesión (un peón comparte `session_id` con la sesión principal, dato
//! confirmado con entradas reales en la fase 0), los tres borrados y las cotas de tamaño.

use super::marcas::*;
use super::pruebas_comunes::Carpeta;
use super::pruebas_dominio::{abrir, T0};
use crate::error::{ErrorAlmacen, MotivoMarcas};

fn principal(sesion: &str) -> ContextoDeMarcas {
    ContextoDeMarcas::nuevo(sesion, Agente::Principal).unwrap()
}

fn peon(sesion: &str, id: &str) -> ContextoDeMarcas {
    ContextoDeMarcas::nuevo(sesion, Agente::Peon(IdDePeon::nuevo(id).unwrap())).unwrap()
}

fn motivo(e: ErrorAlmacen) -> MotivoMarcas {
    match e {
        ErrorAlmacen::Marcas { motivo } => motivo,
        otro => panic!("se esperaba un error de marcas y fue {otro:?}"),
    }
}

#[test]
fn poner_leer_y_pisar() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    let ctx = principal("s1");
    assert_eq!(a.leer(|l| leer(l, &ctx, "capas")).unwrap(), None);
    a.escribir(|t| poner(t, &ctx, "capas", "rust")).unwrap();
    assert_eq!(
        a.leer(|l| leer(l, &ctx, "capas")).unwrap().as_deref(),
        Some("rust")
    );

    // Pisar cambia el valor y la fecha, y no crea una segunda fila.
    a.escribir(|t| {
        t.conexion()
            .ejecutar("UPDATE marcas_de_hook SET creada_en = 1")?;
        poner(t, &ctx, "capas", "rust,php")
    })
    .unwrap();
    assert_eq!(
        a.leer(|l| leer(l, &ctx, "capas")).unwrap().as_deref(),
        Some("rust,php")
    );
    let filas = a
        .leer(|l| {
            Ok(l.conexion()
                .preparar("SELECT creada_en FROM marcas_de_hook")?
                .filas(&[], |f| f.entero(0))?)
        })
        .unwrap();
    assert_eq!(filas, [T0]);
}

#[test]
fn un_valor_vacio_es_valido_y_se_distingue_de_no_haber_marca() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    let ctx = principal("s1");
    a.escribir(|t| poner(t, &ctx, "turno", "")).unwrap();
    assert_eq!(
        a.leer(|l| leer(l, &ctx, "turno")).unwrap().as_deref(),
        Some("")
    );
}

#[test]
fn aislamiento_entre_sesiones_y_entre_principal_y_peon_de_la_misma_sesion() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    let (p1, w1, w2, p2) = (
        principal("s1"),
        peon("s1", "agente-1"),
        peon("s1", "agente-2"),
        principal("s2"),
    );
    a.escribir(|t| {
        poner(t, &p1, "capas", "principal de s1")?;
        poner(t, &w1, "capas", "peón 1")?;
        poner(t, &w2, "capas", "peón 2")?;
        poner(t, &p2, "capas", "principal de s2")
    })
    .unwrap();
    for (ctx, esperado) in [
        (&p1, "principal de s1"),
        (&w1, "peón 1"),
        (&w2, "peón 2"),
        (&p2, "principal de s2"),
    ] {
        assert_eq!(
            a.leer(|l| leer(l, ctx, "capas")).unwrap().as_deref(),
            Some(esperado)
        );
    }
    // Un peón sin marcas propias no hereda las del principal.
    let w3 = peon("s1", "agente-3");
    assert_eq!(a.leer(|l| leer(l, &w3, "capas")).unwrap(), None);
    assert!(a.leer(|l| listar(l, &w3)).unwrap().is_empty());
}

#[test]
fn listar_devuelve_las_del_contexto_por_orden_de_marca() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    let ctx = principal("s1");
    a.escribir(|t| {
        poner(t, &ctx, "zeta", "3")?;
        poner(t, &ctx, "alfa", "1")?;
        poner(t, &ctx, "mu", "2")?;
        poner(t, &peon("s1", "x"), "alfa", "ajena")
    })
    .unwrap();
    let marcas = a.leer(|l| listar(l, &ctx)).unwrap();
    assert_eq!(
        marcas,
        [
            ("alfa".to_owned(), "1".to_owned()),
            ("mu".to_owned(), "2".to_owned()),
            ("zeta".to_owned(), "3".to_owned())
        ]
    );
}

#[test]
fn borrar_por_sesion_por_agente_y_por_antiguedad() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    let (p1, w1, w2, p2) = (
        principal("s1"),
        peon("s1", "a1"),
        peon("s1", "a2"),
        principal("s2"),
    );
    let poblar = |a: &mut crate::almacen::Almacen| {
        a.escribir(|t| {
            t.conexion().ejecutar("DELETE FROM marcas_de_hook")?;
            for ctx in [&p1, &w1, &w2, &p2] {
                poner(t, ctx, "m", "v")?;
            }
            Ok(())
        })
        .unwrap();
    };
    let quedan = |a: &mut crate::almacen::Almacen| -> Vec<bool> {
        [&p1, &w1, &w2, &p2]
            .iter()
            .map(|c| a.leer(|l| leer(l, c, "m")).unwrap().is_some())
            .collect()
    };

    // Por sesión: se van el principal y todos los peones de s1, s2 se queda.
    poblar(&mut a);
    assert_eq!(
        a.escribir(|t| borrar_sesion(t, "s1", "pendientes."))
            .unwrap(),
        3
    );
    assert_eq!(quedan(&mut a), [false, false, false, true]);
    // Lo que el usuario ya oyó de sus pendientes sobrevive a la compactación.
    a.escribir(|t| {
        poner(t, &p1, "m", "v")?;
        poner(t, &p1, "pendientes.visto.7", "v")
    })
    .unwrap();
    assert_eq!(
        a.escribir(|t| borrar_sesion(t, "s1", "pendientes."))
            .unwrap(),
        1
    );
    let queda = a.leer(|l| listar(l, &p1)).unwrap();
    assert_eq!(queda.len(), 1);
    assert_eq!(queda[0].0, "pendientes.visto.7");

    // Por agente: solo ese peón.
    poblar(&mut a);
    assert_eq!(a.escribir(|t| borrar_agente(t, &w1)).unwrap(), 1);
    assert_eq!(quedan(&mut a), [true, false, true, true]);

    // Por antigüedad: estrictamente anteriores al instante.
    poblar(&mut a);
    a.escribir(|t| {
        t.conexion()
            .ejecutar("UPDATE marcas_de_hook SET creada_en = 100 WHERE sesion = 's1' AND agente = 'principal'")?;
        Ok(())
    })
    .unwrap();
    assert_eq!(
        a.escribir(|t| podar_anteriores_a(t, 100)).unwrap(),
        0,
        "estricto"
    );
    assert_eq!(a.escribir(|t| podar_anteriores_a(t, 101)).unwrap(), 1);
    assert_eq!(quedan(&mut a), [false, true, true, true]);
    assert_eq!(a.escribir(|t| podar_anteriores_a(t, T0 + 1)).unwrap(), 3);
    assert_eq!(quedan(&mut a), [false; 4]);
}

#[test]
fn si_la_transaccion_se_deshace_no_queda_ninguna_marca() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    let ctx = principal("s1");
    let r: Result<(), ErrorAlmacen> = a.escribir(|t| {
        poner(t, &ctx, "m", "v")?;
        Err(ErrorAlmacen::regla("fallo forzado"))
    });
    assert!(r.is_err());
    assert_eq!(a.leer(|l| leer(l, &ctx, "m")).unwrap(), None);
}

#[test]
fn cotas_de_tamano_y_agente_reservado() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    let largo = |n: usize| "é".repeat(n);

    // Límites exactos (en caracteres, no bytes).
    let ctx = ContextoDeMarcas::nuevo(&largo(128), Agente::Principal).unwrap();
    assert!(ContextoDeMarcas::nuevo(&largo(129), Agente::Principal).is_err());
    assert!(ContextoDeMarcas::nuevo("", Agente::Principal).is_err());
    assert!(IdDePeon::nuevo(&largo(128)).is_ok());
    assert!(IdDePeon::nuevo(&largo(129)).is_err());
    assert!(IdDePeon::nuevo("").is_err());
    a.escribir(|t| poner(t, &ctx, &largo(64), &largo(512)))
        .unwrap();
    assert_eq!(
        a.leer(|l| leer(l, &ctx, &largo(64))).unwrap().as_deref(),
        Some(largo(512).as_str())
    );

    let e = a.escribir(|t| poner(t, &ctx, &largo(65), "v")).unwrap_err();
    assert_eq!(
        motivo(e),
        MotivoMarcas::CampoFueraDeRango {
            campo: "marca",
            minimo: 1,
            maximo: 64,
            longitud: 65
        }
    );
    let e = a.escribir(|t| poner(t, &ctx, "", "v")).unwrap_err();
    assert!(matches!(
        motivo(e),
        MotivoMarcas::CampoFueraDeRango { campo: "marca", .. }
    ));
    let e = a
        .escribir(|t| poner(t, &ctx, "m", &largo(513)))
        .unwrap_err();
    assert!(matches!(
        motivo(e),
        MotivoMarcas::CampoFueraDeRango { campo: "valor", .. }
    ));
    let e = a.leer(|l| leer(l, &ctx, "")).unwrap_err();
    assert!(matches!(
        motivo(e),
        MotivoMarcas::CampoFueraDeRango { campo: "marca", .. }
    ));
    let e = a
        .escribir(|t| borrar_sesion(t, "", "pendientes."))
        .unwrap_err();
    assert!(matches!(
        motivo(e),
        MotivoMarcas::CampoFueraDeRango {
            campo: "sesion",
            ..
        }
    ));

    // La palabra reservada del principal no puede ser un peón.
    assert_eq!(
        motivo(IdDePeon::nuevo("principal").unwrap_err()),
        MotivoMarcas::AgenteReservado
    );
    assert!(IdDePeon::nuevo("principal2").is_ok());
}
