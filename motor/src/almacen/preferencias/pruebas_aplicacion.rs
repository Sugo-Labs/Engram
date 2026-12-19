//! Pruebas de la aplicación contra un almacén temporal: todo o nada (criterio 2), restaurar
//! (criterio 4), revisión antigua (criterio 5), choques con el resto del corpus e historial
//! corrupto.

use super::pruebas::{
    aplicar_json, capa, conjunto, huellas, motivo, plan, resumen, sembrar, sin_olvidos,
};
use super::*;
use crate::almacen::capas::leer_capa;
use crate::almacen::memorias::hash_de_contenido;
use crate::almacen::pruebas_comunes::Carpeta;
use crate::almacen::pruebas_dominio::abrir;
use crate::almacen::Almacen;
use crate::error::MotivoPreferencias;

/// Almacén con tres preferencias en la base y una primera revisión aplicada (capa `rust` con
/// una de ellas). Devuelve los ids sembrados.
fn preparado(a: &mut Almacen) -> Vec<IdMemoria> {
    let ids = sembrar(a, &[("a", "la a"), ("b", "la b"), ("c", "la c")]);
    aplicar_json(
        a,
        &format!(
            r#"[{{"op":"crear_capa","nombre":"rust","cuando":"vas a tocar Rust","ficheros":["*.rs"]}},{{"op":"mover","id":{},"capa":"rust"}}]"#,
            ids[2]
        ),
    )
    .unwrap();
    ids
}

#[test]
fn criterio_2_un_error_en_la_ultima_operacion_no_cambia_nada() {
    for con_historial in [false, true] {
        let dir = Carpeta::nueva();
        let mut a = abrir(&dir);
        let ids = if con_historial {
            preparado(&mut a)
        } else {
            sembrar(&mut a, &[("a", "la a"), ("b", "la b"), ("c", "la c")])
        };
        let antes = huellas(&mut a);
        let e = aplicar_json(
            &mut a,
            &format!(
                r#"[
                {{"op":"crear_capa","nombre":"php","cuando":"PHP","ficheros":["*.php"]}},
                {{"op":"retocar","id":{a},"lesson":"otra a","motivo":"m"}},
                {{"op":"mover","id":{b},"capa":"php"}},
                {{"op":"crear","capa":"php","trigger":"n","lesson":"nueva"}},
                {{"op":"retirar","id":999,"motivo":"no existe"}}
                ]"#,
                a = ids[0],
                b = ids[1]
            ),
        )
        .unwrap_err();
        assert_eq!(
            motivo(e),
            MotivoPreferencias::NoEsPreferencia {
                operacion: 5,
                id: 999
            }
        );
        assert_eq!(huellas(&mut a), antes, "historial: {con_historial}");
    }
}

/// Un fallo de la BASE a mitad de la escritura (no de la validación): ni el llamador que confirma
/// su transacción deja nada del plan, tampoco la revisión 0.
#[test]
fn criterio_2_un_fallo_a_mitad_de_aplicar_no_deja_nada_aunque_el_llamador_confirme() {
    let disparadores = [
        "CREATE TRIGGER fallo BEFORE INSERT ON memories WHEN NEW.trigger = 'explota' BEGIN SELECT RAISE(ABORT, 'fallo provocado'); END",
        "CREATE TRIGGER fallo BEFORE INSERT ON preferencias_revisiones WHEN NEW.revision > 0 BEGIN SELECT RAISE(ABORT, 'fallo provocado'); END",
    ];
    for disparador in disparadores {
        let dir = Carpeta::nueva();
        let mut a = abrir(&dir);
        let ids = sembrar(&mut a, &[("a", "la a"), ("b", "la b"), ("c", "la c")]);
        a.escribir(|t| {
            t.conexion()
                .ejecutar(disparador)
                .map_err(ErrorAlmacen::from)
        })
        .unwrap();
        let antes = huellas(&mut a);
        let p = plan(&format!(
            r#"[
            {{"op":"retirar","id":{a},"motivo":"m"}},
            {{"op":"retocar","id":{b},"trigger":"c","lesson":"la c","motivo":"m"}},
            {{"op":"retocar","id":{c},"trigger":"b","lesson":"la b","motivo":"m"}},
            {{"op":"crear_capa","nombre":"rust","cuando":"Rust","ficheros":[]}},
            {{"op":"crear","capa":"rust","trigger":"explota","lesson":"x"}}
            ]"#,
            a = ids[0],
            b = ids[1],
            c = ids[2]
        ));
        a.escribir(|t| {
            let r = aplicar(t, &p, Revision::CERO, Origen::Modelo, &resumen("r"));
            assert!(
                matches!(r, Err(ErrorAlmacen::Sqlite(_))),
                "{disparador}: {r:?}"
            );
            Ok(())
        })
        .unwrap();
        assert_eq!(huellas(&mut a), antes, "{disparador}");
        assert_eq!(a.leer(revision_vigente).unwrap(), Revision::CERO);
    }
}

#[test]
fn criterio_4_restaurar_devuelve_el_conjunto_exacto_como_revision_nueva() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    let ids = preparado(&mut a); // revisiones 0 y 1
    let r2 = aplicar_json(
        &mut a,
        &format!(
            r#"[
            {{"op":"fundir","ids":[{a},{b}],"en":{{"capa":"base","trigger":"ab","lesson":"a y b"}},"motivo":"una"}},
            {{"op":"retocar_capa","nombre":"rust","cuando":"Rust, otra vez","ficheros":["*.rs","Cargo.toml"]}},
            {{"op":"crear_capa","nombre":"php","cuando":"PHP","ficheros":["*.php"]}},
            {{"op":"crear","capa":"php","trigger":"p","lesson":"la p","orden":4}},
            {{"op":"retocar","id":{c},"lesson":"la c retocada","motivo":"m"}}
            ]"#,
            a = ids[0],
            b = ids[1],
            c = ids[2]
        ),
    )
    .unwrap();
    assert_eq!(r2.revision.valor(), 2);
    let ab = r2
        .conjunto
        .entradas
        .iter()
        .find(|e| e.trigger == "ab")
        .unwrap()
        .id;
    let r3 = aplicar_json(
        &mut a,
        &format!(
            r#"[{{"op":"partir","id":{ab},"en":[{{"capa":"base","trigger":"a2","lesson":"a"}},{{"capa":"rust","trigger":"b2","lesson":"b"}}],"motivo":"mejor separadas"}}]"#
        ),
    )
    .unwrap();
    assert_eq!(r3.revision.valor(), 3);

    let guardada = |a: &mut Almacen, n: i64| {
        a.leer(|l| leer_revision(l, Revision::nueva(n).unwrap()))
            .unwrap()
            .unwrap()
            .instantanea
    };
    let restaurar = |a: &mut Almacen, n: i64| {
        let antes = conjunto(a);
        let r = aplicar_json(a, &format!(r#"[{{"op":"restaurar","revision":{n}}}]"#)).unwrap();
        sin_olvidos(a, &antes, r.revision);
        r
    };

    // A una intermedia: ids (los reinsertados con su id original), capas con su cuándo y sus
    // patrones, orden y textos, idénticos.
    let r4 = restaurar(&mut a, 1);
    assert_eq!(r4.revision.valor(), 4);
    assert_eq!(conjunto(&mut a).instantanea(), guardada(&mut a, 1));
    assert!(a.leer(|l| leer_capa(l, &capa("php"))).unwrap().is_none());
    let rust = a.leer(|l| leer_capa(l, &capa("rust"))).unwrap().unwrap();
    assert_eq!(rust.cuando.como_texto(), "vas a tocar Rust");
    let ids_ahora: Vec<IdMemoria> = conjunto(&mut a).entradas.iter().map(|e| e.id).collect();
    for id in &ids {
        assert!(ids_ahora.contains(id), "#{id} vuelve con su id");
    }
    let cuentas = a
        .leer(|l| leer_revision(l, r4.revision))
        .unwrap()
        .unwrap()
        .cuentas;
    assert!(!cuentas.is_empty());
    assert!(cuentas.iter().all(|c| c.destino
        == Destino::RetiradaPorRestauracion {
            revision: Revision::nueva(1).unwrap()
        }));

    // Dos veces seguidas, a revisiones distintas.
    let r5 = restaurar(&mut a, 2);
    assert_eq!(r5.revision.valor(), 5);
    assert_eq!(conjunto(&mut a).instantanea(), guardada(&mut a, 2));
    restaurar(&mut a, 0);
    assert_eq!(conjunto(&mut a).instantanea(), guardada(&mut a, 0));

    // Restaurar la vigente no tiene efecto.
    assert_eq!(
        motivo(aplicar_json(&mut a, r#"[{"op":"restaurar","revision":6}]"#).unwrap_err()),
        MotivoPreferencias::SinEfecto
    );
    // Una revisión que no existe.
    assert_eq!(
        motivo(aplicar_json(&mut a, r#"[{"op":"restaurar","revision":60}]"#).unwrap_err()),
        MotivoPreferencias::RevisionNoExiste {
            operacion: 1,
            revision: 60
        }
    );
    // Tras reinsertar ids antiguos, una entrada nueva sigue recibiendo un id mayor que todos los
    // usados (`AUTOINCREMENT` no reutiliza los borrados).
    let r = aplicar_json(
        &mut a,
        r#"[{"op":"crear","capa":"base","trigger":"z","lesson":"z"}]"#,
    )
    .unwrap();
    let z = r
        .conjunto
        .entradas
        .iter()
        .find(|e| e.trigger == "z")
        .unwrap()
        .id;
    let maximo = r3.conjunto.entradas.iter().map(|e| e.id).max().unwrap();
    assert!(z > maximo);
}

#[test]
fn criterio_5_dos_planes_sobre_la_misma_revision_el_segundo_se_rechaza() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    let ids = preparado(&mut a);
    let base = conjunto(&mut a).revision;
    let p1 = plan(&format!(
        r#"[{{"op":"retirar","id":{},"motivo":"m"}}]"#,
        ids[0]
    ));
    let p2 = plan(&format!(
        r#"[{{"op":"retocar","id":{},"lesson":"otra","motivo":"m"}}]"#,
        ids[1]
    ));
    // Los dos se preparan (simulan) sobre la misma revisión.
    a.leer(|l| preparar(l, &p1)).unwrap();
    a.leer(|l| preparar(l, &p2)).unwrap();
    a.escribir(|t| aplicar(t, &p1, base, Origen::Modelo, &resumen("uno")))
        .unwrap();
    let antes = huellas(&mut a);
    let e = a
        .escribir(|t| aplicar(t, &p2, base, Origen::Modelo, &resumen("dos")))
        .unwrap_err();
    assert_eq!(
        motivo(e),
        MotivoPreferencias::RevisionAntigua {
            esperada: base.valor(),
            vigente: base.valor() + 1
        }
    );
    assert_eq!(huellas(&mut a), antes);
}

#[test]
fn intercambiar_el_texto_de_dos_entradas_pasa_por_el_hash_de_paso() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    let ids = sembrar(&mut a, &[("a", "la a"), ("b", "la b")]);
    let r = aplicar_json(
        &mut a,
        &format!(
            r#"[{{"op":"retocar","id":{a},"trigger":"b","lesson":"la b","motivo":"m"}},{{"op":"retocar","id":{b},"trigger":"a","lesson":"la a","motivo":"m"}}]"#,
            a = ids[0],
            b = ids[1]
        ),
    )
    .unwrap();
    let por_id: Vec<(IdMemoria, &str)> = r
        .conjunto
        .entradas
        .iter()
        .map(|e| (e.id, e.trigger.as_str()))
        .collect();
    assert_eq!(por_id, [(ids[0], "b"), (ids[1], "a")]);
    // El hash definitivo quedó escrito: la puerta antigua reconoce cada una.
    let g = a.escribir(|t| guardar_preferencia(t, "a", "la a")).unwrap();
    assert_eq!((g.id, g.creada), (ids[1], false));
}

#[test]
fn un_texto_que_ya_tiene_otra_memoria_del_corpus_se_rechaza_antes_de_escribir() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    sembrar(&mut a, &[("a", "la a")]);
    let otra = a
        .escribir(|t| {
            t.conexion()
                .preparar("INSERT INTO memories (trigger, lesson, content_hash, created_at, updated_at, type) VALUES ('t', 'l', ?1, 1, 1, 'memory')")?
                .ejecutar(&[&hash_de_contenido("t", "l")])?;
            Ok(t.conexion().ultimo_id())
        })
        .unwrap();
    let antes = huellas(&mut a);
    let e = aplicar_json(
        &mut a,
        r#"[{"op":"crear","capa":"base","trigger":"x","lesson":"y"},{"op":"crear","capa":"base","trigger":"t","lesson":"l"}]"#,
    )
    .unwrap_err();
    assert_eq!(
        motivo(e),
        MotivoPreferencias::ColisionConMemoria {
            operacion: 2,
            id: otra
        }
    );
    assert_eq!(huellas(&mut a), antes);
}

#[test]
fn una_revision_corrupta_da_error_con_tipo_al_restaurar_y_no_cambia_nada() {
    let rotas = [
        "{roto",
        r#"{"capas":[],"entradas":[{"id":1,"capa":"MAL","orden":null,"trigger":"t","lesson":"l"}]}"#,
        r#"{"capas":[],"entradas":[{"id":1,"capa":"rust","orden":null,"trigger":"t","lesson":"l"}]}"#,
        r#"{"capas":[],"entradas":[{"id":0,"capa":"base","orden":null,"trigger":"t","lesson":"l"}]}"#,
        r#"{"capas":[],"entradas":[{"id":1,"capa":"base","orden":1.5,"trigger":"t","lesson":"l"}]}"#,
        r#"{"capas":[],"entradas":[],"extra":1}"#,
        r#"[]"#,
    ];
    for rota in rotas {
        let dir = Carpeta::nueva();
        let mut a = abrir(&dir);
        preparado(&mut a);
        a.escribir(|t| {
            t.conexion()
                .preparar("UPDATE preferencias_revisiones SET instantanea = ?1 WHERE revision = 0")?
                .ejecutar(&[&rota])?;
            Ok(())
        })
        .unwrap();
        let antes = huellas(&mut a);
        let e = aplicar_json(&mut a, r#"[{"op":"restaurar","revision":0}]"#).unwrap_err();
        assert!(
            matches!(
                motivo(e),
                MotivoPreferencias::RevisionCorrupta { revision: 0, .. }
            ),
            "{rota}"
        );
        assert!(a.leer(|l| leer_revision(l, Revision::CERO)).is_err());
        assert_eq!(huellas(&mut a), antes, "{rota}");
    }

    // Cuentas ilegibles y origen desconocido también son revisiones corruptas al leerlas.
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    preparado(&mut a);
    a.escribir(|t| {
        t.conexion().ejecutar(
            "UPDATE preferencias_revisiones SET cuentas = '[{\"id\":1}]' WHERE revision = 1",
        )?;
        t.conexion()
            .ejecutar("UPDATE preferencias_revisiones SET origen = 'humano' WHERE revision = 0")?;
        Ok(())
    })
    .unwrap();
    assert!(matches!(
        motivo(
            a.leer(|l| leer_revision(l, Revision::nueva(1).unwrap()))
                .unwrap_err()
        ),
        MotivoPreferencias::RevisionCorrupta { revision: 1, .. }
    ));
    assert!(matches!(
        motivo(a.leer(|l| listar_revisiones(l, 5)).unwrap_err()),
        MotivoPreferencias::RevisionCorrupta { revision: 0, .. }
    ));
    assert!(a
        .leer(|l| leer_revision(l, Revision::nueva(7).unwrap()))
        .unwrap()
        .is_none());
}
