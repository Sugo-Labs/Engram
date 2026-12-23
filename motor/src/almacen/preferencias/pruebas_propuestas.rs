//! Pruebas de las propuestas: proponer no modifica (criterio 8), confirmar aplica y borra, token
//! inexistente, vigencia de 24 h, una propuesta por sesión que pisa a la anterior y confirmar tras
//! cambiar la revisión (criterio 5 por la puerta).

use std::cell::Cell;

use super::propuestas::{confirmar, proponer, VIGENCIA_MS};
use super::pruebas::{aplicar_json, conjunto, huellas, motivo, plan, resumen, sembrar};
use super::*;
use crate::almacen::pruebas_comunes::Carpeta;
use crate::almacen::{Almacen, ModoAlmacen, Opciones, Sincronizacion, PERFIL_POR_DEFECTO};
use crate::error::MotivoPreferencias;

thread_local! {
    static AHORA: Cell<i64> = const { Cell::new(1_780_000_000_000) };
}

fn reloj() -> i64 {
    AHORA.with(Cell::get)
}

fn fijar(ms: i64) {
    AHORA.with(|a| a.set(ms));
}

/// Almacén con el reloj de este hilo (las pruebas de caducidad lo mueven) y tres preferencias.
fn con_reloj(dir: &Carpeta) -> (Almacen, Vec<IdMemoria>) {
    fijar(1_780_000_000_000);
    let mut a = Almacen::abrir(Opciones {
        ruta: dir.fichero("propuestas.db"),
        perfil: PERFIL_POR_DEFECTO,
        estricto: false,
        sincronizacion: Sincronizacion::Normal,
        modo: ModoAlmacen::Demonio,
        reloj,
    })
    .unwrap()
    .0;
    let ids = sembrar(&mut a, &[("a", "la a"), ("b", "la b"), ("c", "la c")]);
    (a, ids)
}

fn nada_que_exigir(_: &Conjunto) -> Result<(), ErrorAlmacen> {
    Ok(())
}

/// Propone `texto` en la sesión `sesion` sobre la revisión vigente y devuelve el token.
fn proponer_json(a: &mut Almacen, sesion: &str, texto: &str) -> Result<String, ErrorAlmacen> {
    let p = plan(texto);
    let r = conjunto(a).revision;
    a.escribir(|t| {
        proponer(t, sesion, r, &p, &resumen("prueba"), nada_que_exigir).map(|x| x.propuesta.token)
    })
}

fn filas_de_propuestas(a: &mut Almacen) -> i64 {
    a.leer(|l| {
        Ok(l.conexion()
            .preparar("SELECT COUNT(*) FROM preferencias_propuestas")?
            .una(&[], |f| f.entero(0))?
            .unwrap_or(0))
    })
    .unwrap()
}

#[test]
fn criterio_8_proponer_no_modifica_el_conjunto_y_solo_confirmar_lo_hace() {
    let dir = Carpeta::nueva();
    let (mut a, ids) = con_reloj(&dir);
    let antes = huellas(&mut a);
    let antes_c = conjunto(&mut a);
    let token = proponer_json(
        &mut a,
        "S1",
        &format!(r#"[{{"op":"retirar","id":{},"motivo":"sobra"}}]"#, ids[0]),
    )
    .unwrap();
    assert_eq!(conjunto(&mut a), antes_c, "proponer no toca el conjunto");
    assert_eq!(
        huellas(&mut a),
        antes,
        "ni memories, ni capas, ni historial"
    );
    assert_eq!(filas_de_propuestas(&mut a), 1);

    let aplicado = a.escribir(|t| confirmar(t, &token)).unwrap();
    assert_eq!(aplicado.revision, Revision::nueva(1).unwrap());
    let despues = conjunto(&mut a);
    assert!(despues.entradas.iter().all(|e| e.id != ids[0]));
    // La propuesta confirmada se consume: no se puede aplicar dos veces.
    assert_eq!(filas_de_propuestas(&mut a), 0);
    let e = a.escribir(|t| confirmar(t, &token)).unwrap_err();
    assert_eq!(motivo(e), MotivoPreferencias::PropuestaNoExiste);
}

#[test]
fn el_origen_de_lo_confirmado_es_el_modelo_y_el_resumen_el_propuesto() {
    let dir = Carpeta::nueva();
    let (mut a, ids) = con_reloj(&dir);
    let p = plan(&format!(
        r#"[{{"op":"retirar","id":{},"motivo":"sobra"}}]"#,
        ids[0]
    ));
    let token = a
        .escribir(|t| {
            proponer(
                t,
                "S1",
                Revision::CERO,
                &p,
                &resumen("quito la a"),
                nada_que_exigir,
            )
            .map(|x| x.propuesta.token)
        })
        .unwrap();
    a.escribir(|t| confirmar(t, &token)).unwrap();
    let rev = a
        .leer(|l| leer_revision(l, Revision::nueva(1).unwrap()))
        .unwrap()
        .unwrap();
    assert_eq!(rev.resumen.origen, Origen::Modelo);
    assert_eq!(rev.resumen.resumen, "quito la a");
}

#[test]
fn un_token_inexistente_o_fuera_de_medida_no_confirma_nada() {
    let dir = Carpeta::nueva();
    let (mut a, _) = con_reloj(&dir);
    let antes = huellas(&mut a);
    for token in ["", "no-existe", &"x".repeat(500)] {
        let e = a.escribir(|t| confirmar(t, token)).unwrap_err();
        assert_eq!(motivo(e), MotivoPreferencias::PropuestaNoExiste, "{token}");
    }
    assert_eq!(huellas(&mut a), antes);
}

#[test]
fn una_propuesta_caduca_a_las_24_horas_y_justo_en_el_limite_aun_vale() {
    let dir = Carpeta::nueva();
    let (mut a, ids) = con_reloj(&dir);
    let texto = format!(r#"[{{"op":"retirar","id":{},"motivo":"sobra"}}]"#, ids[0]);
    let token = proponer_json(&mut a, "S1", &texto).unwrap();
    fijar(1_780_000_000_000 + VIGENCIA_MS + 1);
    let e = a.escribir(|t| confirmar(t, &token)).unwrap_err();
    assert_eq!(
        motivo(e),
        MotivoPreferencias::PropuestaCaducada { horas: 24 }
    );
    assert_eq!(conjunto(&mut a).revision, Revision::CERO, "no se aplicó");
    // Justo en el límite todavía vale (`>` y no `>=`).
    fijar(1_780_000_000_000 + VIGENCIA_MS);
    a.escribir(|t| confirmar(t, &token)).unwrap();
}

#[test]
fn guardar_la_siguiente_poda_las_caducadas_de_otras_sesiones() {
    let dir = Carpeta::nueva();
    let (mut a, ids) = con_reloj(&dir);
    let vieja = proponer_json(
        &mut a,
        "S-vieja",
        &format!(r#"[{{"op":"retirar","id":{},"motivo":"m"}}]"#, ids[0]),
    )
    .unwrap();
    fijar(1_780_000_000_000 + VIGENCIA_MS + 1);
    proponer_json(
        &mut a,
        "S-nueva",
        &format!(r#"[{{"op":"retirar","id":{},"motivo":"m"}}]"#, ids[1]),
    )
    .unwrap();
    assert_eq!(filas_de_propuestas(&mut a), 1, "la caducada se podó");
    let e = a.escribir(|t| confirmar(t, &vieja)).unwrap_err();
    assert_eq!(motivo(e), MotivoPreferencias::PropuestaNoExiste);
}

#[test]
fn la_segunda_propuesta_de_la_misma_sesion_pisa_la_primera_y_no_toca_a_otras_sesiones() {
    let dir = Carpeta::nueva();
    let (mut a, ids) = con_reloj(&dir);
    let t1 = proponer_json(
        &mut a,
        "S1",
        &format!(r#"[{{"op":"retirar","id":{},"motivo":"m"}}]"#, ids[0]),
    )
    .unwrap();
    let otra = proponer_json(
        &mut a,
        "S2",
        &format!(r#"[{{"op":"retirar","id":{},"motivo":"m"}}]"#, ids[1]),
    )
    .unwrap();
    let t2 = proponer_json(
        &mut a,
        "S1",
        &format!(r#"[{{"op":"retirar","id":{},"motivo":"m"}}]"#, ids[2]),
    )
    .unwrap();
    assert_ne!(t1, t2);
    assert_eq!(filas_de_propuestas(&mut a), 2, "una viva por sesión");
    let e = a.escribir(|t| confirmar(t, &t1)).unwrap_err();
    assert_eq!(motivo(e), MotivoPreferencias::PropuestaNoExiste);
    // La de S2 sigue viva y la nueva de S1 aplica lo suyo (retira la c, no la a).
    a.escribir(|t| confirmar(t, &t2)).unwrap();
    let c = conjunto(&mut a);
    assert!(c.entradas.iter().any(|e| e.id == ids[0]));
    assert!(c.entradas.iter().all(|e| e.id != ids[2]));
    // Y la de S2 ahora es de una revisión antigua.
    let e = a.escribir(|t| confirmar(t, &otra)).unwrap_err();
    assert!(matches!(
        motivo(e),
        MotivoPreferencias::RevisionAntigua {
            esperada: 0,
            vigente: 1
        }
    ));
}

#[test]
fn criterio_5_por_la_puerta_la_segunda_en_confirmar_se_rechaza_y_pide_volver_a_leer() {
    let dir = Carpeta::nueva();
    let (mut a, ids) = con_reloj(&dir);
    let t1 = proponer_json(
        &mut a,
        "S1",
        &format!(
            r#"[{{"op":"retocar","id":{},"lesson":"la a, mejor","motivo":"m"}}]"#,
            ids[0]
        ),
    )
    .unwrap();
    let t2 = proponer_json(
        &mut a,
        "S2",
        &format!(
            r#"[{{"op":"retocar","id":{},"lesson":"la b, mejor","motivo":"m"}}]"#,
            ids[1]
        ),
    )
    .unwrap();
    a.escribir(|t| confirmar(t, &t1)).unwrap();
    let antes = huellas(&mut a);
    let e = a.escribir(|t| confirmar(t, &t2)).unwrap_err();
    let m = motivo(e);
    assert!(
        matches!(m, MotivoPreferencias::RevisionAntigua { .. }),
        "{m:?}"
    );
    assert!(m.to_string().contains("vuelve a leer"), "{m}");
    assert_eq!(huellas(&mut a), antes, "la rechazada no cambió nada");
    // El rechazo no consume la propuesta: sigue ahí hasta que su sesión proponga otra.
    assert_eq!(filas_de_propuestas(&mut a), 1);
}

#[test]
fn proponer_con_otra_revision_o_sin_repaso_o_con_un_plan_malo_no_guarda_nada() {
    let dir = Carpeta::nueva();
    let (mut a, ids) = con_reloj(&dir);
    aplicar_json(
        &mut a,
        &format!(
            r#"[{{"op":"retocar","id":{},"lesson":"la a, v2","motivo":"m"}}]"#,
            ids[0]
        ),
    )
    .unwrap();
    let vigente = conjunto(&mut a).revision;
    let bueno = plan(&format!(
        r#"[{{"op":"retirar","id":{},"motivo":"m"}}]"#,
        ids[1]
    ));

    // Revisión que ya no es la vigente.
    let e = a
        .escribir(|t| {
            proponer(
                t,
                "S1",
                Revision::CERO,
                &bueno,
                &resumen("x"),
                nada_que_exigir,
            )
            .map(|_| ())
        })
        .unwrap_err();
    assert!(matches!(
        motivo(e),
        MotivoPreferencias::RevisionAntigua {
            esperada: 0,
            vigente: 1
        }
    ));
    // Sin repaso: lo decide quien guarda el estado de la sesión y el error llega tal cual.
    let e = a
        .escribir(|t| {
            proponer(t, "S1", vigente, &bueno, &resumen("x"), |c| {
                Repaso::nuevo().exigir(c)
            })
            .map(|_| ())
        })
        .unwrap_err();
    assert!(matches!(
        motivo(e),
        MotivoPreferencias::CapasSinRepasar { revision: 1, .. }
    ),);
    // Plan que no pasa la simulación (id inexistente).
    let malo = plan(r#"[{"op":"retirar","id":999,"motivo":"m"}]"#);
    let e = a
        .escribir(|t| proponer(t, "S1", vigente, &malo, &resumen("x"), nada_que_exigir).map(|_| ()))
        .unwrap_err();
    assert!(matches!(
        motivo(e),
        MotivoPreferencias::NoEsPreferencia { .. }
    ));
    assert_eq!(filas_de_propuestas(&mut a), 0);
}

#[test]
fn proponer_con_el_repaso_completo_pasa() {
    let dir = Carpeta::nueva();
    let (mut a, ids) = con_reloj(&dir);
    let c = conjunto(&mut a);
    let mut repaso = Repaso::nuevo();
    repaso.anotar("base", c.revision, Parte::nueva(1, 1).unwrap());
    let p = plan(&format!(
        r#"[{{"op":"retirar","id":{},"motivo":"m"}}]"#,
        ids[0]
    ));
    let propuesto = a
        .escribir(|t| proponer(t, "S1", c.revision, &p, &resumen("x"), |c| repaso.exigir(c)))
        .unwrap();
    assert_eq!(propuesto.antes, c);
    assert_eq!(propuesto.simulacion.cuentas.len(), 1);
    assert_eq!(propuesto.propuesta.revision_base, c.revision);
}
