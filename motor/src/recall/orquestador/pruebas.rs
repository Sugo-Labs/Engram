//! Degradaciones del recall que el oráculo de Node no puede provocar sin sabotear su base: el
//! canal léxico que falla (RRF y profundidad automática) y el dial persistido ilegible. Node las
//! traga en silencio; el motor sigue igual que Node y las cuenta en [`AvisosRecall`].

use super::{recuperar, VectorFijo};
use crate::almacen::memorias::{alta, NuevaMemoria};
use crate::almacen::{Almacen, Opciones};
use crate::config::Config;
use crate::recall::opciones::{EntornoRecall, OpcionesRecall};
use crate::recall::respuesta::{AvisosRecall, RespuestaRecall};
use crate::recall::OpcionesProfundidad;
use std::path::PathBuf;

const DIMENSION: usize = 1024;
const AHORA: i64 = 1_780_000_000_000;

/// Carpeta temporal propia que se borra al soltarse.
struct Carpeta(PathBuf);

impl Drop for Carpeta {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Vector determinista de la semilla `s`.
fn vector(s: usize) -> Vec<f32> {
    (0..DIMENSION)
        .map(|i| ((i * (s + 3) + s) % 29) as f32 / 29.0 - 0.5)
        .collect()
}

/// Base con seis memorias con texto para el FTS.
fn base(nombre: &str) -> (Carpeta, Almacen) {
    let dir = std::env::temp_dir().join(format!(
        "engram-orquestador-{nombre}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut almacen = Almacen::abrir(Opciones::nuevas(dir.join("d.db")))
        .unwrap()
        .0;
    almacen
        .escribir(|t| {
            for s in 0..6 {
                alta(
                    t,
                    &NuevaMemoria {
                        trigger: format!("regar tomate {s}"),
                        lesson: format!("semilla compost {s}."),
                        vector: vector(s),
                        ..NuevaMemoria::default()
                    },
                )?;
            }
            Ok(())
        })
        .unwrap();
    (Carpeta(dir), almacen)
}

/// Rompe una tabla que el recall lee (sin tocar las que escribe: van sin refresco).
fn sabotear(almacen: &mut Almacen, sql: &'static str) {
    almacen
        .escribir(|t| Ok(t.conexion().ejecutar(sql)?))
        .unwrap();
}

/// Recall con la consulta `vector(semilla)` y el entorno vacío.
fn recall_de(almacen: &mut Almacen, semilla: usize, o: &OpcionesRecall) -> RespuestaRecall {
    let entorno = EntornoRecall::nuevo(Config::desde_pares(Vec::<(String, String)>::new()), None);
    recuperar(
        almacen,
        &VectorFijo(&vector(semilla)),
        "",
        o,
        &entorno,
        AHORA,
    )
    .unwrap()
}

fn recall(almacen: &mut Almacen, o: &OpcionesRecall) -> RespuestaRecall {
    recall_de(almacen, 0, o)
}

fn ids(r: &RespuestaRecall) -> Vec<i64> {
    r.filas.iter().map(|f| f.memoria.id.valor()).collect()
}

fn rrf_con(texto: &str) -> OpcionesRecall {
    OpcionesRecall {
        rrf: true,
        texto: Some(texto.to_string()),
        umbral: Some(-2.0),
        refresco: Some(false),
        ..OpcionesRecall::default()
    }
}

#[test]
fn el_lexico_que_falla_degrada_a_solo_coseno_y_se_cuenta() {
    let (_c, mut almacen) = base("lexico");
    // Sin coincidencias léxicas, el RRF es solo coseno: lo mismo que debe quedar con el FTS roto.
    let sin_coincidencias = recall(&mut almacen, &rrf_con("palabraausente"));
    let con_coincidencias = recall(&mut almacen, &rrf_con("regar"));
    assert_eq!(sin_coincidencias.avisos, AvisosRecall::default());
    assert!(con_coincidencias
        .filas
        .iter()
        .any(|f| f.rango_lexico.is_some()));

    sabotear(&mut almacen, "DROP TABLE memories_fts");
    let roto = recall(&mut almacen, &rrf_con("regar"));
    assert!(roto.avisos.lexico_rrf_fallido && roto.avisos.alguno());
    assert_eq!(
        roto.avisos.to_string(),
        "léxico del RRF fallido (solo coseno)"
    );
    assert_eq!(sin_coincidencias.avisos.to_string(), "");
    assert_eq!(ids(&roto), ids(&sin_coincidencias));
    let puntuaciones = |r: &RespuestaRecall| -> Vec<Option<f64>> {
        r.filas.iter().map(|f| f.puntuacion).collect()
    };
    assert_eq!(puntuaciones(&roto), puntuaciones(&sin_coincidencias));

    // La profundidad automática (que dispara: la consulta no está en la base y el corte de
    // similitud es alto) pierde su confirmación léxica y lo cuenta aparte.
    let profundo = recall_de(
        &mut almacen,
        7,
        &OpcionesRecall {
            texto: Some("regar".to_string()),
            umbral: Some(0.05),
            refresco: Some(false),
            profundidad: OpcionesProfundidad {
                activa: Some(true),
                sim: Some(0.99),
                ..OpcionesProfundidad::default()
            },
            ..OpcionesRecall::default()
        },
    );
    assert!(profundo.profundidad.is_some());
    assert!(profundo.avisos.lexico_profundidad_fallido);
    assert!(!profundo.avisos.lexico_rrf_fallido);
}

#[test]
fn el_dial_ilegible_se_ignora_y_se_cuenta() {
    let (_c, mut almacen) = base("dial");
    let o = OpcionesRecall {
        umbral: Some(-2.0),
        refresco: Some(false),
        ..OpcionesRecall::default()
    };
    let sano = recall(&mut almacen, &o);
    sabotear(&mut almacen, "DROP TABLE corpus_meta");
    let roto = recall(&mut almacen, &o);
    assert!(roto.avisos.alfa_persistido_ilegible);
    assert_eq!(ids(&roto), ids(&sano));
}
