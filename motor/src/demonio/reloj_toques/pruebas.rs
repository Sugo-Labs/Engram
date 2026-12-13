//! Pruebas del reloj de toques con una base temporal y un doble de los oídos (tiempo fijado: el
//! reloj no lee la hora, la recibe).

use super::*;
use crate::almacen::pendientes::{insertar_pendiente, NuevaPendiente};
use crate::almacen::pruebas_comunes::{vector_de_semilla, Carpeta};
use crate::almacen::{Almacen, ModoAlmacen, Opciones, Sincronizacion, PERFIL_POR_DEFECTO};
use std::cell::{Cell, RefCell};

const T: i64 = 1_780_000_000_000;
const MIN: i64 = 60_000;

fn reloj_fijo() -> i64 {
    T
}

fn base(c: &Carpeta) -> Mutex<Almacen> {
    let (a, _) = Almacen::abrir(Opciones {
        ruta: c.fichero("m.db"),
        perfil: PERFIL_POR_DEFECTO,
        estricto: false,
        sincronizacion: Sincronizacion::Normal,
        modo: ModoAlmacen::Demonio,
        reloj: reloj_fijo,
    })
    .unwrap();
    Mutex::new(a)
}

/// Inserta una pendiente con hora que despierta; devuelve su id.
fn despertar(
    b: &Mutex<Almacen>,
    accion: &str,
    due_at: i64,
    origen: &str,
    sesion: Option<&str>,
    scope: Option<&str>,
) -> IdMemoria {
    let v = vector_de_semilla(due_at, PERFIL_POR_DEFECTO.dimension);
    b.con(|a| {
        a.escribir(|t| {
            insertar_pendiente(
                t,
                &NuevaPendiente {
                    trigger: accion,
                    cue_kind: "time",
                    due_at: Some(due_at),
                    project_scope: scope,
                    wake_origin: Some(origen),
                    wake_session: sesion,
                    vector: &v,
                    ..Default::default()
                },
            )
        })
    })
    .unwrap()
    .id
}

/// Doble de los oídos: sesiones vivas `(sesión, scope)`, si aceptan la escritura y lo entregado.
#[derive(Default)]
struct Oidos {
    vivos: Vec<(String, Option<String>)>,
    rotos: Cell<bool>,
    entregados: RefCell<Vec<(String, String, IdMemoria)>>,
}

impl Destinos for Oidos {
    type Destino = String;
    fn buscar(&self, session_id: Option<&str>, scope: Option<&str>) -> Option<String> {
        self.vivos
            .iter()
            .find(|(s, _)| Some(s.as_str()) == session_id)
            .or_else(|| self.vivos.iter().find(|(_, p)| p.as_deref() == scope))
            .map(|(s, _)| s.clone())
    }
    fn sesion<'d>(&self, d: &'d String) -> &'d str {
        d
    }
    fn entregar(&self, d: &String, texto: &str, id: IdMemoria) -> bool {
        if self.rotos.get() {
            return false;
        }
        self.entregados
            .borrow_mut()
            .push((d.clone(), texto.to_string(), id));
        true
    }
}

fn existe(b: &Mutex<Almacen>, id: IdMemoria) -> bool {
    b.con(|a| a.leer(|l| crate::almacen::memorias::por_id(l, id)))
        .unwrap()
        .is_some()
}

#[test]
fn retardo_a_la_proxima_hora_acotado_y_sin_aparcadas() {
    let c = Carpeta::nueva();
    let b = base(&c);
    let r = Reloj::new();
    assert_eq!(r.retardo(&b, T).unwrap(), None, "sin despertares");
    despertar(&b, "lejos", T + 40 * 24 * 60 * MIN, "usuario", None, None);
    assert_eq!(
        r.retardo(&b, T).unwrap(),
        Some(MAX_RETARDO_MS),
        "acotado como setTimeout"
    );
    despertar(&b, "pronto", T + 5 * MIN, "usuario", None, None);
    assert_eq!(r.retardo(&b, T).unwrap(), Some(5 * MIN));
    let vencida = despertar(&b, "vencida", T - MIN, "usuario", None, Some("Mi-Web"));
    assert_eq!(r.retardo(&b, T).unwrap(), Some(0), "vencida sin intentar");
    // Sin oído se aparca, y una aparcada ya no adelanta el reloj (sin bucle caliente).
    let entrega = Entrega {
        temporal: &c.fichero(""),
        zona: ZonaHoraria::Fija { minutos: 120 },
    };
    let d = r.disparar(&b, &Oidos::default(), T, &entrega).unwrap();
    assert_eq!(
        d,
        Disparo {
            aparcadas: 1,
            ..Disparo::default()
        }
    );
    assert!(existe(&b, vencida));
    assert_eq!(r.retardo(&b, T).unwrap(), Some(5 * MIN));
}

#[test]
fn entrega_candado_y_limites() {
    let c = Carpeta::nueva();
    let tmp = c.fichero("tmp");
    std::fs::create_dir_all(&tmp).unwrap();
    let b = base(&c);
    let r = Reloj::new();
    let usuario = despertar(
        &b,
        "Revisar el informe",
        T - 2 * MIN,
        "usuario",
        None,
        Some("Mi-Web"),
    );
    let limite = despertar(&b, "Retomar", T - MIN, "limite", Some("S2"), None);
    let caducado = despertar(
        &b,
        "Ayer",
        T - HORIZONTE_LIMITE_MS - 1,
        "limite",
        Some("S3"),
        None,
    );
    let oidos = Oidos {
        vivos: vec![
            ("S1".to_string(), Some("Mi-Web".to_string())),
            ("S2".to_string(), None),
        ],
        ..Oidos::default()
    };
    let entrega = Entrega {
        temporal: &tmp,
        zona: ZonaHoraria::Fija { minutos: 120 },
    };
    // Candado previo de S1 para la de usuario: ya avisada por el latido → no se repite.
    sellar_cerrojo(&ruta_aviso_de_pendiente("S1", usuario.valor(), &tmp), T);
    let d = r.disparar(&b, &oidos, T, &entrega).unwrap();
    assert_eq!(
        d,
        Disparo {
            entregadas: 1,
            caducadas: 1,
            aparcadas: 1
        }
    );
    assert!(
        !existe(&b, caducado),
        "límite caducado: borrado sin entregar"
    );
    assert!(!existe(&b, limite), "límite entregado: efímero, se borra");
    let entregados = oidos.entregados.borrow().clone();
    assert_eq!(entregados.len(), 1);
    assert_eq!(entregados[0].0, "S2");
    assert_eq!(entregados[0].2, limite);
    // El aviso del límite da la hora de reposición (due_at - margen) en la zona dada.
    assert!(
        entregados[0].1.contains("se repuso a las"),
        "{entregados:?}"
    );
    assert!(ruta_aviso_de_pendiente("S2", limite.valor(), &tmp).exists());

    // Sin el candado, la de usuario se entrega UNA vez y deja de despertar, pero sigue viva.
    std::fs::remove_file(ruta_aviso_de_pendiente("S1", usuario.valor(), &tmp)).unwrap();
    let d = r.disparar(&b, &oidos, T, &entrega).unwrap();
    assert_eq!(d.entregadas, 1);
    assert!(existe(&b, usuario));
    assert_eq!(r.retardo(&b, T).unwrap(), None, "ya no despierta");
    let d = r.disparar(&b, &oidos, T, &entrega).unwrap();
    assert_eq!(d, Disparo::default());
}

#[test]
fn una_conexion_rota_aparca_y_el_alta_la_reintenta() {
    let c = Carpeta::nueva();
    let tmp = c.fichero("tmp");
    std::fs::create_dir_all(&tmp).unwrap();
    let b = base(&c);
    let r = Reloj::new();
    let id = despertar(&b, "Llamar", T - MIN, "usuario", Some("S1"), None);
    let oidos = Oidos {
        vivos: vec![("S1".to_string(), None)],
        rotos: Cell::new(true),
        ..Oidos::default()
    };
    let entrega = Entrega {
        temporal: &tmp,
        zona: ZonaHoraria::Fija { minutos: 0 },
    };
    assert_eq!(r.disparar(&b, &oidos, T, &entrega).unwrap().aparcadas, 1);
    assert!(
        !ruta_aviso_de_pendiente("S1", id.valor(), &tmp).exists(),
        "sin entrega no hay candado"
    );
    assert_eq!(r.retardo(&b, T).unwrap(), None, "aparcada: no adelanta");
    // El reintento (alta de un oído) intenta también las aparcadas.
    oidos.rotos.set(false);
    assert_eq!(r.disparar(&b, &oidos, T, &entrega).unwrap().entregadas, 1);
    assert!(
        bloquear(&r.aparcadas).is_empty(),
        "entregada: sale de aparcadas"
    );
}
