//! Pruebas del conjunto de preferencias: lectura y orden, medida, revisión 0, cada operación
//! aplicada con sus cuentas (criterio 3) y la puerta antigua tras la mudanza. Aquí viven también
//! los ayudantes que comparten las demás pruebas del módulo.

use super::*;
use crate::almacen::esquema::huella::{huella_tabla, HuellaTabla};
use crate::almacen::pruebas_comunes::Carpeta;
use crate::almacen::pruebas_dominio::abrir;
use crate::almacen::Almacen;
use crate::error::{MotivoCapas, MotivoPreferencias};
use crate::json;

// ── Ayudantes comunes ─────────────────────────────────────────────────────────────────────────

pub(super) fn motivo(e: ErrorAlmacen) -> MotivoPreferencias {
    match e {
        ErrorAlmacen::Preferencias { motivo } => motivo,
        otro => panic!("se esperaba un error de preferencias y fue {otro:?}"),
    }
}

pub(super) fn plan(texto: &str) -> Plan {
    Plan::desde_json(&json::leer(texto).unwrap()).unwrap()
}

pub(super) fn plan_err(texto: &str) -> MotivoPreferencias {
    motivo(Plan::desde_json(&json::leer(texto).unwrap()).unwrap_err())
}

pub(super) fn resumen(t: &str) -> Resumen {
    Resumen::nuevo(t).unwrap()
}

pub(super) fn conjunto(a: &mut Almacen) -> Conjunto {
    a.leer(leer_conjunto).unwrap()
}

/// Aplica `texto` sobre la revisión vigente, con origen panel.
pub(super) fn aplicar_json(a: &mut Almacen, texto: &str) -> Result<Aplicado, ErrorAlmacen> {
    let p = plan(texto);
    let vigente = conjunto(a).revision;
    a.escribir(|t| aplicar(t, &p, vigente, Origen::Panel, &resumen("prueba")))
}

/// Siembra preferencias en la base (por la puerta antigua) y devuelve sus ids.
pub(super) fn sembrar(a: &mut Almacen, textos: &[(&str, &str)]) -> Vec<IdMemoria> {
    a.escribir(|t| {
        textos
            .iter()
            .map(|(tr, l)| guardar_preferencia(t, tr, l).map(|r| r.id))
            .collect()
    })
    .unwrap()
}

/// Huellas de las tres tablas que el conjunto puede tocar.
pub(super) fn huellas(a: &mut Almacen) -> Vec<HuellaTabla> {
    a.leer(|l| {
        ["memories", "capas", "preferencias_revisiones"]
            .iter()
            .map(|t| huella_tabla(l.conexion(), t))
            .collect()
    })
    .unwrap()
}

pub(super) fn capa(n: &str) -> NombreDeCapa {
    NombreDeCapa::nuevo(n).unwrap()
}

/// Criterio 3 contra lo GUARDADO: toda entrada de `antes` sigue en el conjunto de la revisión o
/// consta en sus cuentas con destino y motivo, y los destinos existen.
pub(super) fn sin_olvidos(a: &mut Almacen, antes: &Conjunto, revision: Revision) {
    let guardada = a.leer(|l| leer_revision(l, revision)).unwrap().unwrap();
    let ahora: Vec<IdMemoria> = guardada
        .instantanea
        .entradas()
        .iter()
        .map(|e| e.id)
        .collect();
    for e in &antes.entradas {
        if ahora.contains(&e.id) {
            continue;
        }
        let c = guardada
            .cuentas
            .iter()
            .find(|c| c.id == e.id)
            .unwrap_or_else(|| panic!("#{} desapareció sin cuenta", e.id));
        assert!(
            !c.motivo.trim().is_empty(),
            "cuenta de #{} sin motivo",
            e.id
        );
        assert_eq!((&c.trigger, &c.lesson), (&e.trigger, &e.lesson));
        for d in c.destino.destinos() {
            assert!(ahora.contains(d), "destino #{d} inexistente");
        }
    }
}

// ── Lectura, orden y medida ───────────────────────────────────────────────────────────────────

const ALTA_CRUDA: &str = "INSERT INTO memories (trigger, lesson, content_hash, created_at, updated_at, type, capa, orden) VALUES (?1, ?1, ?1, 1, 1, 'preference', ?2, ?3)";
const CAPA_CRUDA: &str = "INSERT INTO capas (nombre, cuando, ficheros, creada_en, actualizada_en) VALUES (?1, 'cuando toque', '[]', 1, 1)";

#[test]
fn leer_conjunto_ordena_base_primero_luego_capas_y_orden_con_nulos_al_final() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    a.escribir(|t| {
        let c = t.conexion();
        c.preparar(CAPA_CRUDA)?.ejecutar(&[&"rust"])?;
        c.preparar(CAPA_CRUDA)?.ejecutar(&[&"php"])?;
        let filas: [(&str, Option<&str>, Option<i64>); 6] = [
            ("r-sin", Some("rust"), None),
            ("b-2", None, Some(2)),
            ("p-1", Some("php"), Some(1)),
            ("b-sin", None, None),
            ("b-1", None, Some(1)),
            ("r-1", Some("rust"), Some(1)),
        ];
        for (t_, capa, orden) in filas {
            c.preparar(ALTA_CRUDA)?.ejecutar(&[&t_, &capa, &orden])?;
        }
        Ok(())
    })
    .unwrap();
    let c = conjunto(&mut a);
    let orden: Vec<&str> = c.entradas.iter().map(|e| e.trigger.as_str()).collect();
    assert_eq!(orden, ["b-1", "b-2", "b-sin", "p-1", "r-1", "r-sin"]);
    assert_eq!(c.revision, Revision::CERO);
    assert_eq!(c.capas.len(), 2);
}

#[test]
fn una_preferencia_con_capa_fuera_del_registro_o_invalida_es_fila_corrupta() {
    for capa_mala in ["fantasma", "base", "MAL"] {
        let dir = Carpeta::nueva();
        let mut a = abrir(&dir);
        a.escribir(|t| {
            t.conexion()
                .preparar(ALTA_CRUDA)?
                .ejecutar(&[&"x", &capa_mala, &None::<i64>])?;
            Ok(())
        })
        .unwrap();
        let e = a.leer(leer_conjunto).unwrap_err();
        assert!(
            matches!(motivo(e), MotivoPreferencias::FilaCorrupta { .. }),
            "{capa_mala}"
        );
    }
}

#[test]
fn la_medida_cuenta_caracteres_y_el_sobrecoste_por_entrada() {
    let e = |capa: Option<&str>, t: &str, l: &str| Entrada {
        id: IdEntrada::Provisional(1),
        capa: capa.map(super::pruebas::capa),
        orden: None,
        trigger: t.into(),
        lesson: l.into(),
    };
    let entradas = [
        e(None, "ñañá", "ü"),
        e(None, "a", "b"),
        e(Some("rust"), "x", "y"),
    ];
    assert_eq!(
        medida_de_capa(&entradas, None),
        4 + 1 + 1 + 1 + 2 * SOBRECOSTE_POR_ENTRADA
    );
    assert_eq!(
        medida_de_capa(&entradas, Some(&capa("rust"))),
        2 + SOBRECOSTE_POR_ENTRADA
    );
    assert_eq!(medida_de_capa(&entradas, Some(&capa("otra"))), 0);
}

#[test]
fn el_origen_va_y_vuelve_por_su_unico_texto() {
    for o in Origen::TODOS {
        assert_eq!(Origen::desde_texto(o.como_texto()), Some(o));
    }
    assert_eq!(Origen::desde_texto("humano"), None);
    assert!(Revision::nueva(-1).is_err());
}

// ── Revisión 0 y operaciones aplicadas ────────────────────────────────────────────────────────

#[test]
fn el_primer_cambio_crea_la_revision_cero_con_el_estado_previo() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    sembrar(&mut a, &[("uno", "regla uno"), ("dos", "regla dos")]);
    let antes = conjunto(&mut a);
    let r = aplicar_json(
        &mut a,
        r#"[{"op":"crear","capa":"base","trigger":"tres","lesson":"regla tres"}]"#,
    )
    .unwrap();
    assert_eq!(r.revision.valor(), 1);
    assert_eq!(r.conjunto.revision.valor(), 1);
    let cero = a
        .leer(|l| leer_revision(l, Revision::CERO))
        .unwrap()
        .unwrap();
    assert_eq!(cero.instantanea, antes.instantanea());
    assert!(cero.cuentas.is_empty());
    assert_eq!(cero.resumen.origen, Origen::Panel);
    assert_eq!(cero.resumen.resumen, "estado previo al primer cambio");
    let lista = a.leer(|l| listar_revisiones(l, 10)).unwrap();
    let numeros: Vec<i64> = lista.iter().map(|r| r.revision.valor()).collect();
    assert_eq!(numeros, [1, 0]);
    assert_eq!(lista[0].resumen, "prueba");
    assert_eq!(a.leer(|l| listar_revisiones(l, 1)).unwrap().len(), 1);
    assert_eq!(a.leer(revision_vigente).unwrap().valor(), 1);
}

#[test]
fn retocar_cambia_el_texto_en_su_sitio_sin_cambiar_el_id() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    let ids = sembrar(&mut a, &[("uno", "regla uno")]);
    let r = aplicar_json(
        &mut a,
        &format!(
            r#"[{{"op":"retocar","id":{},"lesson":"regla uno, mejor","motivo":"más clara"}}]"#,
            ids[0]
        ),
    )
    .unwrap();
    assert_eq!(r.conjunto.entradas.len(), 1);
    let e = &r.conjunto.entradas[0];
    assert_eq!(
        (e.id, e.trigger.as_str(), e.lesson.as_str()),
        (ids[0], "uno", "regla uno, mejor")
    );
    // El hash queda el canónico: la puerta antigua reconoce la idéntica y no la duplica.
    let g = a
        .escribir(|t| guardar_preferencia(t, "uno", "regla uno, mejor"))
        .unwrap();
    assert_eq!((g.id, g.creada), (ids[0], false));
    let revision = a.leer(|l| leer_revision(l, r.revision)).unwrap().unwrap();
    assert!(
        revision.cuentas.is_empty(),
        "retocar no hace desaparecer nada"
    );
}

#[test]
fn fundir_partir_y_retirar_dejan_sus_cuentas_con_destino_y_motivo() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    let ids = sembrar(
        &mut a,
        &[("a", "la a"), ("b", "la b"), ("c", "la c"), ("d", "la d")],
    );
    let antes = conjunto(&mut a);
    let r = aplicar_json(
        &mut a,
        &format!(
            r#"[
            {{"op":"fundir","ids":[{a},{b}],"en":{{"capa":"base","trigger":"ab","lesson":"la a y la b"}},"motivo":"misma regla"}},
            {{"op":"partir","id":{c},"en":[{{"capa":"base","trigger":"c1","lesson":"media c"}},{{"capa":"base","trigger":"c2","lesson":"otra media c"}}],"motivo":"eran dos"}},
            {{"op":"retirar","id":{d},"motivo":"ya no aplica"}}
            ]"#,
            a = ids[0],
            b = ids[1],
            c = ids[2],
            d = ids[3]
        ),
    )
    .unwrap();
    sin_olvidos(&mut a, &antes, r.revision);
    let textos: Vec<&str> = r
        .conjunto
        .entradas
        .iter()
        .map(|e| e.trigger.as_str())
        .collect();
    assert_eq!(textos, ["ab", "c1", "c2"]);
    let id_de = |t: &str| {
        r.conjunto
            .entradas
            .iter()
            .find(|e| e.trigger == t)
            .unwrap()
            .id
    };
    let cuentas = a
        .leer(|l| leer_revision(l, r.revision))
        .unwrap()
        .unwrap()
        .cuentas;
    let destino = |id: IdMemoria| cuentas.iter().find(|c| c.id == id).unwrap();
    assert_eq!(
        destino(ids[0]).destino,
        Destino::Fundida { en: id_de("ab") }
    );
    assert_eq!(
        destino(ids[1]).destino,
        Destino::Fundida { en: id_de("ab") }
    );
    assert_eq!(destino(ids[0]).motivo, "misma regla");
    assert_eq!(
        destino(ids[2]).destino,
        Destino::Partida {
            en: vec![id_de("c1"), id_de("c2")]
        }
    );
    assert_eq!(destino(ids[3]).destino, Destino::Retirada);
    assert_eq!(destino(ids[3]).lesson, "la d");
    // Las nuevas tienen ids nuevos, mayores que todos los anteriores.
    assert!(r.conjunto.entradas.iter().all(|e| e.id > ids[3]));
}

#[test]
fn capas_mover_y_ordenar_aplicados() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    let ids = sembrar(&mut a, &[("a", "la a"), ("b", "la b"), ("c", "la c")]);
    let antes = conjunto(&mut a);
    let r = aplicar_json(
        &mut a,
        &format!(
            r#"[
            {{"op":"crear_capa","nombre":"rust","cuando":"vas a tocar Rust","ficheros":["*.rs","Cargo.toml"]}},
            {{"op":"ordenar","capa":"rust","ids":[{c},{b}]}},
            {{"op":"mover","id":{b},"capa":"rust"}},
            {{"op":"mover","id":{c},"capa":"rust"}},
            {{"op":"crear","capa":"rust","trigger":"n","lesson":"nueva","orden":1}}
            ]"#,
            b = ids[1],
            c = ids[2]
        ),
    )
    .unwrap();
    sin_olvidos(&mut a, &antes, r.revision);
    let vista: Vec<(&str, &str, Option<i64>)> = r
        .conjunto
        .entradas
        .iter()
        .map(|e| (nombre_visible(e.capa.as_ref()), e.trigger.as_str(), e.orden))
        .collect();
    // `ordenar` se aplica al final aunque vaya antes de los `mover`; la nueva con orden 1 empata
    // con la primera y va detrás por id.
    assert_eq!(
        vista,
        [
            ("base", "a", None),
            ("rust", "c", Some(1)),
            ("rust", "n", Some(1)),
            ("rust", "b", Some(2)),
        ]
    );
    let rust = a
        .leer(|l| crate::almacen::capas::leer_capa(l, &capa("rust")))
        .unwrap()
        .unwrap();
    assert_eq!(rust.ficheros.como_lista().len(), 2);

    // Retocar y retirar la capa: retirar solo si se vacía antes en el mismo plan.
    let r2 = aplicar_json(
        &mut a,
        &format!(
            r#"[
            {{"op":"retocar_capa","nombre":"rust","ficheros":[]}},
            {{"op":"mover","id":{b},"capa":"base"}},
            {{"op":"mover","id":{c},"capa":"base"}},
            {{"op":"retirar","id":{n},"motivo":"sobra"}},
            {{"op":"retirar_capa","nombre":"rust"}}
            ]"#,
            b = ids[1],
            c = ids[2],
            n = r.conjunto.entradas[2].id
        ),
    )
    .unwrap();
    assert!(r2.conjunto.capas.is_empty());
    assert!(r2
        .conjunto
        .entradas
        .iter()
        .all(|e| e.capa.is_none() && e.orden.is_none()));
}

#[test]
fn la_puerta_antigua_sigue_creando_y_tocando_igual_tras_la_mudanza() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    let r1 = a.escribir(|t| guardar_preferencia(t, "t", "l")).unwrap();
    let r2 = a.escribir(|t| guardar_preferencia(t, "t", "l")).unwrap();
    assert!(r1.creada && !r2.creada && r1.id == r2.id);
    let e = &conjunto(&mut a).entradas[0];
    assert_eq!((e.capa.as_ref(), e.orden), (None, None));
    let err = a.escribir(|t| guardar_preferencia(t, "", "l")).unwrap_err();
    assert!(matches!(err, ErrorAlmacen::Regla { .. }));
    // Y no escribe revisiones: eso llega con la fase 3.
    assert_eq!(a.leer(revision_vigente).unwrap(), Revision::CERO);
}

#[test]
fn un_plan_contra_una_capa_inexistente_se_rechaza_con_su_posicion() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    let e = aplicar_json(
        &mut a,
        r#"[{"op":"crear","capa":"base","trigger":"x","lesson":"y"},{"op":"crear","capa":"rust","trigger":"x2","lesson":"y"}]"#,
    )
    .unwrap_err();
    assert_eq!(
        motivo(e),
        MotivoPreferencias::Capa {
            operacion: 2,
            motivo: MotivoCapas::NoExiste {
                nombre: "rust".into()
            }
        }
    );
}
