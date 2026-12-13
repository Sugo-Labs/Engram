//! Corte en cada paso: para colocar y para volver, con las dos estrategias (las dos se ejecutan
//! en cualquier sistema: el enlace duro y el renombrado encima de un fichero que nadie usa
//! funcionan también en Windows), se ejecuta cada prefijo de los pasos sobre una carpeta real, se
//! pierde la memoria (solo queda el disco) y se recupera. Tras cada recuperación:
//!
//! 1. `bin/engram` existe y arranca;
//! 2. no se ha perdido ningún conservado (ni el anterior, ni uno previo, ni uno desconocido);
//! 3. el diario queda en una fase estable (`preparando`, `colocado` o `reposo`);
//! 4. una segunda recuperación no cambia nada;
//! 5. un corte DURANTE la recuperación también se recupera.

use super::pruebas_comunes::*;
use super::*;

const ESTRATEGIAS: [Estrategia; 2] = [Estrategia::Apartar, Estrategia::Enlazar];

/// Recupera tras un corte y comprueba las cinco propiedades de la cabecera. Devuelve el plan.
fn recuperar_y_comprobar(b: &Banco, estrategia: Estrategia, que: &str) -> Plan {
    let antes = b.foto();
    let mut lectura = Diario::abrir(&b.ruta_diario);
    let plan = recuperar_con(
        &b.testigo,
        &b.bin,
        &mut lectura,
        &b.ruta_diario,
        &falsa,
        estrategia,
    )
    .unwrap_or_else(|e| panic!("{que}: {e}"));
    assert!(
        falsa(b.bin.ejecutable()).is_some(),
        "{que}: sin ejecutable que arranque tras {plan:?}\n{:#?}",
        b.foto()
    );
    for conservado in [ANTERIOR, DESCONOCIDO] {
        assert!(b.hay(conservado), "{que}: se perdió «{conservado}»");
    }
    if antes.values().any(|c| c == PREVIO) {
        assert!(b.hay(PREVIO), "{que}: se perdió el conservado previo");
    }
    assert!(
        matches!(
            b.diario().fase(),
            Fase::Preparando(_) | Fase::Colocado(_) | Fase::Reposo
        ),
        "{que}: fase {:?}",
        b.diario().fase()
    );
    let despues = b.foto();
    let mut lectura = Diario::abrir(&b.ruta_diario);
    let otra = recuperar_con(
        &b.testigo,
        &b.bin,
        &mut lectura,
        &b.ruta_diario,
        &falsa,
        estrategia,
    )
    .unwrap();
    assert!(
        !matches!(otra, Plan::Reparar { .. }),
        "{que}: la segunda recuperación aún repara: {otra:?}"
    );
    assert_eq!(
        b.foto(),
        despues,
        "{que}: la segunda recuperación cambió algo"
    );
    plan
}

/// Ejecuta `pasos[..k]` sobre el banco recién hecho por `hacer` y recupera; después, para el
/// plan de recuperación de ese corte, repite cortándolo a él en cada paso.
fn cortar_en_cada_paso(
    hacer: &dyn Fn() -> Banco,
    pasos: &[Paso],
    estrategia: Estrategia,
    que: &str,
) {
    for k in 0..=pasos.len() {
        let b = hacer();
        let mut d = b.diario();
        ejecutar(&b.bin, Some((&mut d, &b.ruta_diario)), &pasos[..k]).unwrap();
        let que_k = format!("{que}, corte tras {k} de {}", pasos.len());
        let plan = recuperar_y_comprobar(&b, estrategia, &que_k);
        let Plan::Reparar {
            pasos: reparacion, ..
        } = plan
        else {
            continue;
        };
        // Corte durante la recuperación: se rehace el mismo estado y se corta el plan.
        for j in 0..reparacion.len() {
            let b = hacer();
            let mut d = b.diario();
            ejecutar(&b.bin, Some((&mut d, &b.ruta_diario)), &pasos[..k]).unwrap();
            let mut d = b.diario();
            ejecutar(&b.bin, Some((&mut d, &b.ruta_diario)), &reparacion[..j]).unwrap();
            recuperar_y_comprobar(
                &b,
                estrategia,
                &format!("{que_k}, recuperación cortada tras {j}"),
            );
        }
    }
}

#[test]
fn colocar_cortado_en_cada_paso() {
    for estrategia in ESTRATEGIAS {
        for nuevo in [NUEVO, NUEVO_ROTO] {
            for con_previo in [false, true] {
                let hacer = || Banco::preparado(nuevo, con_previo);
                let pasos = {
                    let b = hacer();
                    planificar_colocar(&b.bin, &b.diario(), estrategia).unwrap()
                };
                let que = format!("colocar {estrategia:?} «{nuevo}» previo={con_previo}");
                cortar_en_cada_paso(&hacer, &pasos, estrategia, &que);
            }
        }
    }
}

#[test]
fn volver_cortado_en_cada_paso() {
    for estrategia in ESTRATEGIAS {
        for nuevo in [NUEVO, NUEVO_ROTO] {
            let hacer = || Banco::colocado(nuevo, estrategia);
            let pasos = {
                let b = hacer();
                planificar_volver(&b.bin, &b.diario(), Vuelta::DeLaColocada, estrategia).unwrap()
            };
            let que = format!("volver {estrategia:?} «{nuevo}»");
            cortar_en_cada_paso(&hacer, &pasos, estrategia, &que);
        }
    }
}

/// El corte más delicado (Windows, entre apartar y colocar: `bin/engram` NO existe) con el diario
/// ausente, corrupto o de otra forma: «no sé», se informa y no se toca NADA.
#[test]
fn sin_diario_fiable_no_se_toca_nada() {
    let preparar = || {
        let b = Banco::preparado(NUEVO, false);
        let mut d = b.diario();
        let pasos = planificar_colocar(&b.bin, &d, Estrategia::Apartar).unwrap();
        // Anotar `colocando` y apartar el actual: el hueco.
        ejecutar(&b.bin, Some((&mut d, &b.ruta_diario)), &pasos[..2]).unwrap();
        assert!(b.ejecutable().is_none(), "debía quedar el hueco");
        b
    };
    let casos: [(&str, Option<&[u8]>); 4] = [
        ("ausente", None),
        ("corrupto", Some(b"{\"formato\": 1, \"fase\": ")),
        (
            "de otra forma",
            Some(br#"{"formato":2,"fase":"colocando"}"#),
        ),
        ("vacío", Some(b"")),
    ];
    for (nombre, contenido) in casos {
        let b = preparar();
        match contenido {
            None => std::fs::remove_file(&b.ruta_diario).unwrap(),
            Some(c) => std::fs::write(&b.ruta_diario, c).unwrap(),
        }
        let antes = b.foto();
        let mut lectura = Diario::abrir(&b.ruta_diario);
        let plan = recuperar_con(
            &b.testigo,
            &b.bin,
            &mut lectura,
            &b.ruta_diario,
            &falsa,
            Estrategia::Apartar,
        )
        .unwrap();
        let esperado = match contenido {
            None => Anomalia::SinEjecutable,
            Some(_) => match &lectura {
                Lectura::Ilegible(e) => Anomalia::DiarioIlegible(e.clone()),
                otra => panic!("{nombre}: {otra:?}"),
            },
        };
        assert_eq!(plan, Plan::Informar(esperado), "{nombre}");
        assert_eq!(b.foto(), antes, "{nombre}: no debía tocar nada");
        // Tampoco la limpieza: lo apartado es el único ejecutable.
        let l = limpiar(
            &b.testigo,
            &b.bin,
            &mut lectura,
            &b.ruta_diario,
            Politica::ConservarUltimos(1),
            &falsa,
        );
        assert_eq!(l.bloqueo, Some(Bloqueo::SinEjecutableSano), "{nombre}");
        assert_eq!(b.foto(), antes, "{nombre}: la limpieza no debía tocar nada");
    }
}
