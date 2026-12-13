#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Caída del demonio de Rust (el ejecutable REAL) con el almacén abierto: un `kill` en seco, sin
//! cierre ordenado, no corrompe el fichero ni pierde lo confirmado, y el siguiente demonio arranca
//! sobre él. Base y carpeta temporales propias (ver `demonio_proceso`): nada del demonio ni del
//! corpus de la instalación se toca.

mod demonio_proceso;

use demonio_proceso::comun::dir_temporal;
use demonio_proceso::{orden, Proceso};
use engram_motor::almacen::esquema::VERSION_MAXIMA;
use engram_motor::almacen::memorias::{alta, NuevaMemoria};
use engram_motor::almacen::{Almacen, ModoAlmacen, Opciones, PERFIL_POR_DEFECTO};
use std::path::Path;

/// Deja `n` memorias confirmadas en `ruta` y cierra el almacén.
fn sembrar(ruta: &Path, n: usize) {
    let (mut a, _) = Almacen::abrir(Opciones::nuevas(ruta)).unwrap();
    for i in 0..n {
        let vector = (0..PERFIL_POR_DEFECTO.dimension)
            .map(|k| ((k * (i + 2)) % 11) as f32 + 1.0)
            .collect();
        a.escribir(|t| {
            alta(
                t,
                &NuevaMemoria {
                    trigger: format!("situación {i}"),
                    lesson: format!("lección {i}"),
                    vector,
                    ..NuevaMemoria::default()
                },
            )
        })
        .unwrap();
    }
    a.cerrar().unwrap();
}

#[test]
fn un_kill_en_seco_no_corrompe_el_almacen_y_el_siguiente_demonio_arranca() {
    let dir = dir_temporal("da-kill");
    let bd = dir.join("memorias.db");
    sembrar(&bd, 5);
    let hijo = orden(&dir, &bd, &[]).spawn().unwrap();
    let mut p = Proceso::adoptar(Some(hijo), dir.clone(), bd.clone());
    p.esperar_listo();
    assert!(
        p.log().contains(&format!(
            "almacén abierto · esquema {VERSION_MAXIMA} · 5 memorias"
        )),
        "{}",
        p.log()
    );

    // Muerte súbita: sin `admin.shutdown`, sin cierre del almacén, con el WAL tal como esté.
    let mut h = p.hijo.take().unwrap();
    h.kill().unwrap();
    h.wait().unwrap();

    let mut o = Opciones::nuevas(&bd);
    o.modo = ModoAlmacen::Mantenimiento;
    let (mut a, _) = Almacen::abrir(o).unwrap();
    assert_eq!(a.salud().unwrap().memorias, 5);
    assert!(a.verificar().unwrap().es_correcto());
    a.cerrar().unwrap();

    // Un demonio nuevo sobre el mismo fichero (y el testigo y el extremo que dejó el muerto).
    p.hijo = Some(orden(&dir, &bd, &[]).spawn().unwrap());
    p.esperar_listo();
    let salida = p
        .apagar()
        .expect("el demonio nuevo debía salir tras apagarse");
    assert_eq!(salida.code(), Some(0));
    assert!(p.log().contains("[engramd] almacén cerrado"), "{}", p.log());
}
