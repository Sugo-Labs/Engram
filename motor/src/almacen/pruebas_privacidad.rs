//! Lo privado se hereda: ninguna operación que pone una memoria en el sitio de otra oculta deja la
//! nueva a la vista de la Colmena. Se comprueba con lo que se SIRVE, no con la columna.

use super::ciclo::{deshacer_supersesion, superseder};
use super::colmena::{compartidos_que_sustituyen_a_uno_privado, fijar_visibilidad};
use super::estadisticas::conteo_de_compartidas;
use super::memorias::alta;
use super::pruebas_comunes::Carpeta;
use super::pruebas_dominio::{abrir, memoria, v};
use super::recuperacion::vecinos_compartibles;
use super::{Almacen, IdMemoria};

/// Tres memorias (compartidas, como nacen).
fn con_tres(c: &Carpeta) -> (Almacen, [IdMemoria; 3]) {
    let mut a = abrir(c);
    let mut nueva = |t: &str, s| a.escribir(|x| alta(x, &memoria(t, s))).unwrap().id;
    let ids = [nueva("uno", 1), nueva("dos", 2), nueva("tres", 3)];
    (a, ids)
}

fn servidos(a: &mut Almacen) -> Vec<i64> {
    let mut ids: Vec<i64> = a
        .leer(|l| vecinos_compartibles(l, &v(1), 50))
        .unwrap()
        .into_iter()
        .map(|(f, _)| f.id.valor())
        .collect();
    ids.sort_unstable();
    let contados = a.leer(conteo_de_compartidas).unwrap().team;
    assert_eq!(
        contados,
        ids.len() as i64,
        "el recuento y lo servido discrepan"
    );
    ids
}

fn sustituir(a: &mut Almacen, viejo: IdMemoria, nuevo: IdMemoria) {
    a.escribir(|t| {
        superseder(
            t,
            viejo.valor() as f64,
            nuevo.valor() as f64,
            None,
            "auto-ship",
        )
    })
    .unwrap();
}

fn ocultar(a: &mut Almacen, id: IdMemoria) {
    a.escribir(|t| fijar_visibilidad(t, &[id.valor() as f64], "private"))
        .unwrap();
}

#[test]
fn la_que_sustituye_a_una_privada_no_se_sirve() {
    let c = Carpeta::nueva();
    let (mut a, [uno, dos, tres]) = con_tres(&c);
    assert_eq!(servidos(&mut a).len(), 3);
    ocultar(&mut a, uno);
    sustituir(&mut a, uno, dos);
    assert_eq!(servidos(&mut a), [tres.valor()]);
    // Sustituir una compartida no oculta nada.
    let c = Carpeta::nueva();
    let (mut a, [uno, dos, tres]) = con_tres(&c);
    sustituir(&mut a, uno, dos);
    assert_eq!(servidos(&mut a), [dos.valor(), tres.valor()]);
}

#[test]
fn al_fusionar_varias_basta_una_privada() {
    let c = Carpeta::nueva();
    let (mut a, [uno, dos, tres]) = con_tres(&c);
    ocultar(&mut a, dos);
    sustituir(&mut a, uno, tres);
    sustituir(&mut a, dos, tres);
    assert!(servidos(&mut a).is_empty());
}

#[test]
fn se_hereda_hasta_el_final_de_una_cadena_ya_hecha() {
    let c = Carpeta::nueva();
    let (mut a, [uno, dos, tres]) = con_tres(&c);
    sustituir(&mut a, dos, tres);
    ocultar(&mut a, uno);
    sustituir(&mut a, uno, dos);
    assert!(servidos(&mut a).is_empty());
}

#[test]
fn al_deshacer_la_vieja_vuelve_oculta_si_lo_estaba_la_nueva() {
    let c = Carpeta::nueva();
    let (mut a, [uno, dos, tres]) = con_tres(&c);
    sustituir(&mut a, uno, dos);
    ocultar(&mut a, dos);
    a.escribir(|t| deshacer_supersesion(t, uno.valor() as f64))
        .unwrap();
    assert_eq!(servidos(&mut a), [tres.valor()]);
}

#[test]
fn se_listan_las_compartidas_que_sustituyen_a_una_privada_sin_cambiarlas() {
    let c = Carpeta::nueva();
    let (mut a, [uno, dos, tres]) = con_tres(&c);
    sustituir(&mut a, uno, dos);
    sustituir(&mut a, dos, tres);
    let lista = |a: &mut Almacen| a.leer(compartidos_que_sustituyen_a_uno_privado).unwrap();
    assert!(lista(&mut a).is_empty());
    // Un corpus anterior a la herencia: la primera de la cadena está oculta y la última no.
    ocultar(&mut a, uno);
    assert_eq!(lista(&mut a), [tres]);
    assert_eq!(servidos(&mut a), [tres.valor()]);
    ocultar(&mut a, tres);
    assert!(lista(&mut a).is_empty());
}
