//! Pruebas de lo que la sesión recuerda, contra un almacén real y con el reloj movido a mano.

use super::*;
use crate::almacen::id::idm;
use crate::almacen::pendientes::estado::{anotar_comprobadas, anotar_dichas};
use crate::almacen::pendientes::{insertar_pendiente, listar_pendientes, NuevaPendiente};
use crate::almacen::pruebas_comunes::{vector_de_semilla, Carpeta};
use crate::almacen::{Almacen, ModoAlmacen, Opciones, Sincronizacion, PERFIL_POR_DEFECTO};
use std::cell::Cell;

const T0: i64 = 1_780_000_000_000;
const HORA: i64 = 3_600_000;

thread_local!(static RELOJ: Cell<i64> = const { Cell::new(T0) });

fn abrir(c: &Carpeta) -> Almacen {
    RELOJ.set(T0);
    Almacen::abrir(Opciones {
        ruta: c.fichero("s.db"),
        perfil: PERFIL_POR_DEFECTO,
        estricto: false,
        sincronizacion: Sincronizacion::Normal,
        modo: ModoAlmacen::Demonio,
        reloj: || RELOJ.get(),
    })
    .unwrap()
    .0
}

fn recuerdo(a: &mut Almacen, c: &ContextoDeMarcas) -> Recuerdo {
    a.leer(|l| leer(l, c)).unwrap()
}

#[test]
fn se_recuerda_lo_entregado_lo_que_falta_y_lo_preguntado() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    let c = contexto("s1").unwrap();
    assert_eq!(recuerdo(&mut a, &c), Recuerdo::default());
    a.escribir(|t| {
        entregar(t, &c, &[idm(4), idm(7)], true)?;
        anotar_vistos(t, &c, &[idm(9)])
    })
    .unwrap();
    let r = recuerdo(&mut a, &c);
    let dichas = r.dichas.clone().unwrap();
    assert_eq!(dichas.entrega, Entrega::Entregada);
    assert_eq!(dichas.ids, [idm(4), idm(7)]);
    assert!(r.falta_parecido && !r.falta_contexto);
    assert_eq!(r.vistos, HashMap::from([(idm(9), T0)]));

    a.escribir(|t| {
        marcar(t, &c, &dichas, Entrega::Repetida)?;
        parecido_mirado(t, &c)
    })
    .unwrap();
    let r = recuerdo(&mut a, &c);
    let dichas = r.dichas.unwrap();
    assert_eq!(dichas.entrega, Entrega::Repetida);
    assert_eq!(dichas.ids, [idm(4), idm(7)]);
    assert!(!r.falta_parecido);
    // Otra sesión no hereda nada.
    let otra = contexto("s2").unwrap();
    assert_eq!(recuerdo(&mut a, &otra), Recuerdo::default());
}

#[test]
fn sin_nada_que_decir_no_queda_nada_que_comprobar() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    let c = contexto("s1").unwrap();
    a.escribir(|t| entregar(t, &c, &[], false)).unwrap();
    let dichas = recuerdo(&mut a, &c).dichas.unwrap();
    assert_eq!(dichas.entrega, Entrega::Confirmada);
}

#[test]
fn cada_origen_olvida_lo_que_toca() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    let c = contexto("s1").unwrap();
    // Tras `origen`, ¿sigue constando que se dijeron? ¿y hay que devolverle la lista al modelo?
    let mut tras = |origen: Option<&str>, pasan: i64| {
        RELOJ.set(T0);
        a.escribir(|t| {
            al_empezar(t, &c, Some("startup"))?;
            entregar(t, &c, &[idm(1)], true)
        })
        .unwrap();
        RELOJ.set(T0 + pasan);
        a.escribir(|t| al_empezar(t, &c, origen)).unwrap();
        let r = recuerdo(&mut a, &c);
        (r.dichas.is_some(), r.falta_contexto)
    };
    assert_eq!(tras(Some("startup"), 0), (false, false));
    assert_eq!(tras(Some("clear"), 0), (false, false));
    assert_eq!(tras(Some("compact"), 9 * HORA), (true, true));
    assert_eq!(tras(Some("resume"), 4 * HORA), (true, false));
    assert_eq!(tras(Some("resume"), 4 * HORA + 1), (false, false));
    assert_eq!(tras(Some("fork"), 9 * HORA), (true, false));
    assert_eq!(tras(None, 9 * HORA), (true, false));
}

#[test]
fn compactar_antes_de_haberlos_dicho_no_los_da_por_dichos() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    let c = contexto("s1").unwrap();
    a.escribir(|t| al_empezar(t, &c, Some("compact"))).unwrap();
    assert_eq!(recuerdo(&mut a, &c), Recuerdo::default());
}

#[test]
fn dos_veces_el_mismo_dia_cuentan_una_pero_la_fecha_se_mueve() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    let vector = vector_de_semilla(1, PERFIL_POR_DEFECTO.dimension);
    let nueva = NuevaPendiente {
        trigger: "Encargo",
        cue_kind: "event",
        vector: &vector,
        ..NuevaPendiente::default()
    };
    let id = a.escribir(|t| insertar_pendiente(t, &nueva)).unwrap().id;
    let mut decir = |cuando: i64| {
        RELOJ.set(cuando);
        a.escribir(|t| anotar_dichas(t, &[id])).unwrap();
        let fila = a.leer(|l| listar_pendientes(l, None, cuando)).unwrap();
        (fila[0].veces_dicha, fila[0].dicha_en)
    };
    assert_eq!(decir(T0), (1, Some(T0)));
    assert_eq!(decir(T0 + 11 * HORA), (1, Some(T0 + 11 * HORA)));
    assert_eq!(decir(T0 + 23 * HORA), (2, Some(T0 + 23 * HORA)));
}

#[test]
fn comprobar_una_nota_mueve_la_fecha_y_no_cuenta_como_dicha() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    let vector = vector_de_semilla(1, PERFIL_POR_DEFECTO.dimension);
    let nueva = NuevaPendiente {
        trigger: "Encargo",
        cue_kind: "event",
        vector: &vector,
        ..NuevaPendiente::default()
    };
    let id = a.escribir(|t| insertar_pendiente(t, &nueva)).unwrap().id;
    for cuando in [T0, T0 + 24 * HORA] {
        RELOJ.set(cuando);
        a.escribir(|t| anotar_comprobadas(t, &[id])).unwrap();
        let fila = a.leer(|l| listar_pendientes(l, None, cuando)).unwrap();
        assert_eq!((fila[0].veces_dicha, fila[0].dicha_en), (0, Some(cuando)));
    }
}
