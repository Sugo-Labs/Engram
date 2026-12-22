//! Prueba DIFERENCIAL de `admin.snapshot`, `admin.list`, `admin.share` y `admin.serves` contra los
//! `_snapshotAdmin`/`_listAdmin`/`_shareAdmin`/`_servesAdmin` REALES de Node
//! (`tests/datos/gen_admin_panel.mjs`).
//!
//! Oráculo CONGELADO: `tests/datos/admin_panel_node.json`, grabado el 2026-12-10 con
//! `congelar_oraculo.mjs` a partir de `gen_admin_panel.mjs` y ya sin Node en la prueba. Tras borrar Node se
//! mantiene como los vectores del instalador (D-369): se edita a propósito revisando el diff.
//!
//! DIFERENCIA DELIBERADA CON NODE desde la 5.1.0 (spec de las capas, apartado 2): las preferencias salen en orden estable (por «orden» y, a igualdad, por id ascendente) y cada una lleva el campo nuevo «capa»; Node ni ordena así ni conoce ese campo. El oráculo se
//! editó a propósito en el commit de la fase 4; regenerarlo desde Node perdería ese cambio, así que
//! NO se regenera: si hay que tocarlo, se edita a mano revisando el diff.
//!
//! DIFERENCIA DELIBERADA CON NODE, las capas en las interfaces: el snapshot añade la lista `capas`
//! junto a las preferencias. El oráculo se editó a propósito en el mismo commit.
//!
//! DIFERENCIA DELIBERADA CON NODE, la vida de los pendientes: el snapshot los da con su estado (quién
//! los apuntó, a qué esperan). Se quita del lado de Rust, sin tocar el oráculo; ver
//! [`sin_la_vida_de_los_pendientes`].
//!
//! El oráculo ejecutó cada método sobre una base con datos de todas las clases (topics, sin topic
//! nulo y vacío, compartidos, supersedidos, preferencias, pendientes de dos proyectos, handoff y
//! traza de la colmena) a reloj congelado, y guarda el resultado ENTERO (o el error con el código
//! del router) y lo que cambió en las tablas. Aquí se repite cada paso sobre la copia inicial con
//! los mismos núcleos que despacha el demonio y se exige igualdad de resultado, de error y de estado.

use super::panel::{compartir, entregas, foto, listar};
use crate::almacen::diferencial::estado::{diferencias, Diferencia, Estado};
use crate::almacen::diferencial::jugador::{fijar_reloj, reloj_del_arnes};
use crate::almacen::modelo::Pendiente;
use crate::almacen::pruebas_comunes::Carpeta;
use crate::almacen::{Almacen, ModoAlmacen, Opciones, Sincronizacion, PERFIL_POR_DEFECTO};
use crate::config::Config;
use crate::demonio::reparto::Resultado;
use crate::error::ErrorTuberia;
use crate::herramientas::diferencial::congelado::cargar;
use crate::herramientas::diferencial::texto;
use crate::json::{escribir, Objeto, Valor};
use crate::sincro::bloquear;
use std::sync::Mutex;

/// Igualdad de JSON que, al fallar, enseña el entorno de la primera diferencia (los snapshots miden
/// miles de caracteres y un volcado entero oculta dónde divergen).
fn igual(real: &Valor, esperado: &Valor, lugar: &str) {
    let (r, e) = (escribir(real).unwrap(), escribir(esperado).unwrap());
    if r == e {
        return;
    }
    let i = r.chars().zip(e.chars()).take_while(|(a, b)| a == b).count();
    let trozo = |t: &str| {
        t.chars()
            .skip(i.saturating_sub(80))
            .take(260)
            .collect::<String>()
    };
    panic!(
        "{lugar}: primera diferencia en el carácter {i}\n  Rust: {:?}\n  Node: {:?}",
        trozo(&r),
        trozo(&e)
    );
}

/// El snapshot con los pendientes como los daba Node: sus claves, sin las del estado.
fn sin_la_vida_de_los_pendientes(foto: Valor) -> Valor {
    let Valor::Objeto(mut o) = foto else {
        return foto;
    };
    if let Some(Valor::Lista(filas)) = o.obtener("pendientes").cloned() {
        let como_node = |f: Valor| match f {
            Valor::Objeto(p) => Valor::Objeto(p.iter().fold(Objeto::new(), |mut n, (k, v)| {
                if Pendiente::CLAVES_DE_NODE.contains(&k) {
                    n.insertar(k, v.clone());
                }
                n
            })),
            otro => otro,
        };
        o.insertar(
            "pendientes",
            Valor::Lista(filas.into_iter().map(como_node).collect()),
        );
    }
    Valor::Objeto(o)
}

/// El `code` que el router de Node asigna a un error del demonio.
fn codigo(e: &ErrorTuberia) -> (&'static str, String) {
    match e {
        ErrorTuberia::Internal(m) => ("internal", m.clone()),
        ErrorTuberia::BadRequest(m) => ("bad_request", m.clone()),
        otro => panic!("error inesperado: {otro:?}"),
    }
}

#[test]
fn los_metodos_del_panel_son_los_de_node() {
    let carpeta = Carpeta::nueva();
    let dir = carpeta.fichero("panel");
    std::fs::create_dir_all(&dir).unwrap();
    let referencia = cargar("admin_panel_node.json", &dir);
    let caso = &referencia
        .campo("casos")
        .and_then(Valor::como_lista)
        .unwrap()[0];
    fijar_reloj(1_780_000_000_000);
    let (almacen, _) = Almacen::abrir(Opciones {
        ruta: dir.join("panel-inicial.db"),
        perfil: PERFIL_POR_DEFECTO,
        estricto: false,
        sincronizacion: Sincronizacion::Normal,
        modo: ModoAlmacen::Demonio,
        reloj: reloj_del_arnes,
    })
    .unwrap();
    let base = Mutex::new(almacen);
    let estado_rust = |b: &Mutex<Almacen>| Estado::de_almacen(&bloquear(b)).unwrap();
    let mut node = Estado::de_json(caso.campo("inicial").unwrap()).unwrap();
    let config = Config::desde_pares(std::iter::empty::<(String, String)>());
    let (mut con_error, mut con_cambio, mut por_metodo) = (0, 0, [0usize; 4]);
    for (i, paso) in caso
        .campo("pasos")
        .and_then(Valor::como_lista)
        .unwrap()
        .iter()
        .enumerate()
    {
        let metodo = texto(paso, "metodo");
        let lugar = format!("paso {} ({metodo} {:?})", i + 1, paso.campo("params"));
        let ahora = paso.campo("reloj").and_then(Valor::como_numero).unwrap() as i64;
        fijar_reloj(ahora);
        let params = paso.campo("params").unwrap();
        let (r, indice): (Resultado, usize) = match metodo {
            "admin.snapshot" => (
                foto(&base, params, &config, ahora).map(sin_la_vida_de_los_pendientes),
                0,
            ),
            "admin.list" => (listar(&base, params), 1),
            "admin.serves" => (entregas(&base, params), 2),
            "admin.share" => (compartir(&base, params), 3),
            otro => panic!("método desconocido en la referencia: {otro}"),
        };
        por_metodo[indice] += 1;
        match (r, paso.campo("error").filter(|e| !e.es_nulo())) {
            (Ok(v), None) => igual(&v, paso.campo("resultado").unwrap(), &lugar),
            (Err(e), Some(esperado)) => {
                let (code, mensaje) = codigo(&e);
                assert_eq!(code, texto(esperado, "code"), "{lugar}");
                assert_eq!(mensaje, texto(esperado, "message"), "{lugar}");
                con_error += 1;
            }
            (Ok(v), Some(e)) => panic!("{lugar}: Rust respondió {v:?} y Node falló con {e:?}"),
            (Err(e), None) => panic!("{lugar}: Rust falló con {e:?} y Node respondió"),
        }
        let delta = paso.campo("estado").unwrap();
        if indice == 3 && !matches!(delta, Valor::Objeto(o) if o.is_empty()) {
            con_cambio += 1;
        }
        node.aplicar_delta(delta).unwrap();
        let resto: Vec<Diferencia> = diferencias(&node, &estado_rust(&base));
        assert!(
            resto.is_empty(),
            "estado tras {lugar}:\n{}",
            resto
                .iter()
                .map(Diferencia::describir)
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
    assert!(
        con_error >= 19 && con_cambio >= 2 && por_metodo.iter().all(|n| *n >= 10),
        "cobertura: errores {con_error}, shares que escriben {con_cambio}, por método {por_metodo:?}"
    );
}
