//! `engram almacen proyectos`: lista, simula sin escribir, aplica con `--aplicar` y los errores de
//! uso.

use std::path::Path;

use super::banco::con_raiz_de_prueba;
use super::ejecutar_con;
use crate::almacen::memorias::{alta, NuevaMemoria};
use crate::almacen::pendientes::{insertar_pendiente, NuevaPendiente};
use crate::almacen::pruebas_comunes::{almacen_vacio, vector_de_semilla, Carpeta};
use crate::almacen::PERFIL_POR_DEFECTO;
use crate::config::Config;
use crate::json::{self, Valor};

struct Banco {
    carpeta: Carpeta,
}

impl Banco {
    /// Dos memorias y un pendiente de «Cajón», y una memoria de «Suite».
    fn nuevo() -> Banco {
        let carpeta = Carpeta::nueva();
        let mut a = almacen_vacio(&carpeta);
        let v = vector_de_semilla(1, PERFIL_POR_DEFECTO.dimension);
        for (trigger, ambito) in [("uno", "Cajón"), ("dos", "cajon"), ("tres", "Suite")] {
            let m = NuevaMemoria {
                trigger: trigger.to_owned(),
                lesson: "l".to_owned(),
                project_scope: Some(ambito.to_owned()),
                vector: v.clone(),
                ..Default::default()
            };
            a.escribir(|t| alta(t, &m)).unwrap();
        }
        let p = NuevaPendiente {
            trigger: "cuatro",
            cue_kind: "event",
            project_scope: Some("Cajón"),
            vector: &v,
            ..NuevaPendiente::default()
        };
        a.escribir(|t| insertar_pendiente(t, &p)).unwrap();
        drop(a);
        Banco { carpeta }
    }

    fn correr(&self, args: &[&str]) -> (i32, String, String) {
        let ruta = self.carpeta.fichero("prueba.db");
        let mut v = vec!["proyectos", "--db", ruta.to_str().unwrap()];
        v.extend(args);
        let v: Vec<String> = v.into_iter().map(str::to_owned).collect();
        con_raiz_de_prueba(
            &Config::default(),
            self.carpeta.ruta(),
            1_780_000_000_000,
            &crate::herramientas::SinEmbebedor,
            &crate::herramientas::SinEmbebedor,
            |entorno, out, err| ejecutar_con(&v, entorno, out, err),
        )
    }

    fn bien(&self, args: &[&str]) -> String {
        let (codigo, out, err) = self.correr(args);
        assert_eq!(codigo, 0, "{args:?}: {err}");
        out
    }

    /// `(nombre, memorias, pendientes)` del listado y cuántas uniones hay.
    fn listado(&self) -> (Vec<(String, f64, f64)>, usize) {
        let j = json::leer(&self.bien(&["--json"])).unwrap();
        let lista = |c: &str| j.campo(c).and_then(Valor::como_lista).unwrap().to_vec();
        let filas = lista("proyectos")
            .iter()
            .map(|p| {
                let n = |c: &str| p.campo(c).and_then(Valor::como_numero).unwrap();
                (
                    p.campo("nombre")
                        .and_then(Valor::como_texto)
                        .unwrap()
                        .to_owned(),
                    n("memorias"),
                    n("pendientes"),
                )
            })
            .collect();
        (filas, lista("uniones").len())
    }
}

#[test]
fn simula_sin_escribir_y_solo_cambia_con_aplicar() {
    let banco = Banco::nuevo();
    let antes = banco.listado();
    assert_eq!(antes.0.len(), 2);
    assert_eq!((antes.0[0].1, antes.0[0].2, antes.1), (2.0, 1.0, 0));

    let t = banco.bien(&["--unir", "Cajón", "Suit"]);
    for parte in [
        "Simulación",
        "memorias: 2 · pendientes: 1 · cerrados: 0",
        "errata",
        "--aplicar",
    ] {
        assert!(t.contains(parte), "{parte}: {t}");
    }
    assert_eq!(banco.listado(), antes);

    let t = banco.bien(&["--unir", "Cajón", "Suite", "--aplicar"]);
    assert!(t.contains('✅') && !t.contains("errata"), "{t}");
    let (filas, uniones) = banco.listado();
    assert_eq!(filas, [("Suite".to_owned(), 3.0, 1.0)]);
    assert_eq!(uniones, 1);
    let t = banco.bien(&[]);
    assert!(t.contains("«Cajón» → «Suite»"), "{t}");

    let t = banco.bien(&["--separar", "cajon"]);
    assert!(t.contains("Simulación"), "{t}");
    assert_eq!(banco.listado().1, 1);
    let t = banco.bien(&["--separar", "cajon", "--aplicar", "--json"]);
    let j = json::leer(&t).unwrap();
    assert_eq!(j.campo("aplicado"), Some(&Valor::Booleano(true)));
    let (filas, uniones) = banco.listado();
    assert_eq!((filas.len(), uniones), (2, 0));
}

#[test]
fn los_errores_de_uso_salen_con_2_y_los_de_ejecucion_con_3() {
    let banco = Banco::nuevo();
    let antes = banco.listado();
    for args in [
        &["--unir", "a", "b", "--separar", "a"][..],
        &["--aplicar"],
        &["--unir", "a"],
        &["--unir", "a", "--aplicar"],
        &["--separar"],
    ] {
        let (codigo, _, err) = banco.correr(args);
        assert_eq!(codigo, 2, "{args:?}: {err}");
    }
    for args in [
        &["--unir", "Suite", "suite", "--aplicar"][..],
        &["--separar", "Suite"],
    ] {
        let (codigo, _, err) = banco.correr(args);
        assert_eq!(codigo, 3, "{args:?}: {err}");
        assert!(!err.is_empty());
    }
    assert_eq!(banco.listado(), antes);
    let (codigo, _, _) = banco.correr(&["--db", "no/existe.db"]);
    assert_eq!(codigo, 3);
    assert!(!Path::new("no/existe.db").exists());
}
