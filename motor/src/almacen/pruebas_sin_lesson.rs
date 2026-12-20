//! Pruebas de la regla «qué espacio de vectores lleva cada tipo» (`modelo::lleva_vector`): las
//! pendientes llevan vector de trigger pero NO de lesson, y todo lo que escribe, carga, cuenta,
//! repara o reindexa vectores la respeta. Sobre una base nueva, con el reloj congelado.

use std::cell::Cell;
use std::path::PathBuf;

use super::consola::reindexar::reindexar_corpus;
use super::memorias::{alta, cobertura_leccion, NuevaMemoria};
use super::pendientes::handoff::guardar_handoff;
use super::pendientes::{insertar_pendiente, NuevaPendiente};
use super::preferencias::guardar_preferencia;
use super::pruebas_comunes::Carpeta;
use super::pruebas_dominio::{abrir, memoria, v, T0};
use super::{Almacen, Espacio, ModoAlmacen, Opciones, Sincronizacion, PERFIL_POR_DEFECTO};
use crate::error::{ErrorAlmacen, ErrorEmbeddings, MotivoVector};
use crate::herramientas::FuenteDeDocumento;

/// Inserta una pendiente con su vector de trigger y devuelve su id.
fn pendiente(a: &mut Almacen, trigger: &str, semilla: i64) -> super::IdMemoria {
    let vector = v(semilla);
    a.escribir(|t| {
        insertar_pendiente(
            t,
            &NuevaPendiente {
                trigger,
                cue_kind: "event",
                vector: &vector,
                ..NuevaPendiente::default()
            },
        )
    })
    .unwrap()
    .id
}

/// Escribe a mano, saltándose la regla, el vector de lesson que dejaría un reindexado anterior o un
/// `vec0` de Node en una pendiente.
fn lesson_heredada(a: &mut Almacen, id: super::IdMemoria) {
    let bytes: Vec<u8> = v(99).iter().flat_map(|x| x.to_le_bytes()).collect();
    a.escribir(|t| {
        t.conexion()
            .preparar("INSERT INTO memory_vectors_lesson(memory_id, embedding) VALUES (?1, ?2)")?
            .ejecutar(&[&id, &bytes])?;
        Ok(())
    })
    .unwrap();
}

fn vectores_lesson(a: &mut Almacen, sql: &'static str) -> i64 {
    a.leer(|l| {
        Ok(l.conexion()
            .preparar(sql)?
            .una(&[], |f| f.entero(0))?
            .unwrap_or(0))
    })
    .unwrap()
}

const LESSON_DE_PENDIENTES: &str = concat!(
    "SELECT COUNT(*) FROM memory_vectors_lesson v JOIN memories m ON m.id = v.memory_id WHERE m.type = '",
    crate::almacen::modelo::tipo_pendiente!(),
    "'"
);
const LESSON_TOTAL: &str = "SELECT COUNT(*) FROM memory_vectors_lesson";

/// Base de disco con `con_lesson` memorias normales completas, `sin_lesson` normales a las que les
/// falta el vector de lesson, dos preferencias, un relevo y dos pendientes. Es la base que el
/// doctor debe leer como «N/N» (o «N-k/N») sin que los otros tipos cuenten.
pub(crate) fn base_con_todos_los_tipos(
    dir: &Carpeta,
    con_lesson: usize,
    sin_lesson: usize,
) -> PathBuf {
    let mut a = abrir(dir);
    for i in 0..con_lesson {
        let mut m = memoria(&format!("completa {i}"), i as i64 + 1);
        m.vector_leccion = Some(v(i as i64 + 500));
        a.escribir(|t| alta(t, &m)).unwrap();
    }
    for i in 0..sin_lesson {
        let m = memoria(&format!("sin lesson {i}"), i as i64 + 200);
        a.escribir(|t| alta(t, &m)).unwrap();
    }
    a.escribir(|t| guardar_preferencia(t, "Preferencia A", "Frases cortas."))
        .unwrap();
    a.escribir(|t| guardar_preferencia(t, "Preferencia B", "Sin adornos."))
        .unwrap();
    a.escribir(|t| guardar_handoff(t, "relevo de sesión", None, Some("p1")))
        .unwrap();
    pendiente(&mut a, "pendiente uno", 300);
    pendiente(&mut a, "pendiente dos", 301);
    dir.fichero("d.db")
}

/// El `total` de `almacen estadisticas` sobre la base de [`base_con_todos_los_tipos`].
pub(crate) fn total_de_estadisticas(dir: &Carpeta) -> i64 {
    abrir(dir)
        .leer(super::estadisticas::contar_memorias)
        .unwrap()
}

#[test]
fn poner_vector_rechaza_la_lesson_de_una_pendiente_pero_no_su_trigger() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let id = pendiente(&mut a, "cuando llegue X", 1);
    let motivo = |a: &mut Almacen, e: Espacio| match a.escribir(|t| t.poner_vector(e, id, &v(2))) {
        Err(ErrorAlmacen::Vector { motivo, .. }) => Some(motivo),
        Ok(()) => None,
        Err(otro) => panic!("error inesperado: {otro}"),
    };
    assert_eq!(
        motivo(&mut a, Espacio::Lesson),
        Some(MotivoVector::NoEmbebible)
    );
    assert_eq!(motivo(&mut a, Espacio::Trigger), None);
    assert_eq!(vectores_lesson(&mut a, LESSON_TOTAL), 0);
}

/// Embebedor de pruebas que cuenta cuántos textos pidió: la inferencia que se gasta.
struct Cuenta(Cell<usize>);

impl FuenteDeDocumento for Cuenta {
    fn vector_de_documento(&self, _texto: &str) -> Result<Vec<f32>, ErrorEmbeddings> {
        self.0.set(self.0.get() + 1);
        Ok(v(7))
    }
}

#[test]
fn reindexar_deja_a_la_pendiente_solo_con_trigger_y_no_gasta_inferencia_en_su_lesson() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let normal = a.escribir(|t| alta(t, &memoria("normal", 1))).unwrap().id;
    let id = pendiente(&mut a, "pendiente", 2);
    // Lo que arrastraría de un reindexado anterior: el reindexado debe retirarlo.
    lesson_heredada(&mut a, id);
    assert_eq!(vectores_lesson(&mut a, LESSON_DE_PENDIENTES), 1);

    let fuente = Cuenta(Cell::new(0));
    let hechas = reindexar_corpus(&mut a, &fuente, &mut |_, _| {}).unwrap();

    assert_eq!(hechas, 2, "se reindexan la normal y la pendiente");
    // Normal: trigger + lesson (2 textos). Pendiente: solo trigger (1 texto).
    assert_eq!(fuente.0.get(), 3);
    assert_eq!(vectores_lesson(&mut a, LESSON_DE_PENDIENTES), 0);
    assert_eq!(vectores_lesson(&mut a, LESSON_TOTAL), 1);
    assert!(a.indice().vector(Espacio::Trigger, id, &[]).is_some());
    assert!(a.indice().vector(Espacio::Lesson, id, &[]).is_none());
    assert!(a.indice().vector(Espacio::Lesson, normal, &[]).is_some());
}

#[test]
fn reparar_retira_la_lesson_heredada_de_una_pendiente() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let id = pendiente(&mut a, "pendiente", 1);
    lesson_heredada(&mut a, id);
    drop(a);
    // `reparar` escribe solo en modo de mantenimiento.
    let (mut a, _) = Almacen::abrir(Opciones {
        ruta: c.fichero("d.db"),
        perfil: PERFIL_POR_DEFECTO,
        estricto: false,
        sincronizacion: Sincronizacion::Normal,
        modo: ModoAlmacen::Mantenimiento,
        reloj: || T0,
    })
    .unwrap();

    let simulada = a.reparar(true).unwrap();
    assert_eq!(simulada.espacios[1].ajenos, 1);
    assert_eq!(
        vectores_lesson(&mut a, LESSON_DE_PENDIENTES),
        1,
        "simular no escribe"
    );

    let real = a.reparar(false).unwrap();
    assert_eq!(real.espacios[1].ajenos, 1);
    assert_eq!(real.espacios[0].ajenos, 0, "su trigger es legítimo");
    assert_eq!(vectores_lesson(&mut a, LESSON_DE_PENDIENTES), 0);
    assert!(a.indice().vector(Espacio::Trigger, id, &[]).is_some());
    assert_eq!(a.reparar(false).unwrap().total_retirado(), 0, "idempotente");
}

#[test]
fn la_cobertura_con_lesson_cuenta_solo_las_filas_que_deben_llevarla() {
    let c = Carpeta::nueva();
    drop(base_con_todos_los_tipos(&c, 3, 0));
    let mut a = abrir(&c);
    let k = a.leer(cobertura_leccion).unwrap();
    assert_eq!((k.vectores_con_lesson, k.total_con_lesson), (3, 3));
    assert_eq!(k.porcentaje_con_lesson, 100.0);
    // `total_memorias` y `porcentaje` siguen siendo los de Node: todas las filas.
    assert_eq!(k.total_memorias, 3 + 2 + 1 + 2);

    let c2 = Carpeta::nueva();
    drop(base_con_todos_los_tipos(&c2, 2, 1));
    let mut a2 = abrir(&c2);
    let k2 = a2.leer(cobertura_leccion).unwrap();
    assert_eq!((k2.vectores_con_lesson, k2.total_con_lesson), (2, 3));
}

#[test]
fn una_alta_con_lesson_a_una_normal_sigue_funcionando() {
    let c = Carpeta::nueva();
    let mut a = abrir(&c);
    let mut m: NuevaMemoria = memoria("normal", 1);
    m.vector_leccion = Some(v(2));
    let id = a.escribir(|t| alta(t, &m)).unwrap().id;
    assert!(a.indice().vector(Espacio::Lesson, id, &[]).is_some());
}
