//! Pruebas de lo que el almacén da al actualizador (pieza P6) sin que este abra la base: la copia
//! previa por versión (`pre-<versión>/`) y la lectura del esquema sin migrar. La copia de la
//! migración 2 (`pre-5.0.0/`) tiene sus propias pruebas en `pruebas_vectores.rs`, intactas.

use super::copia_previa::carpeta_previa;
use super::*;
use crate::actualizador::cerrojo::{self, Testigo};
use crate::actualizador::version::Version;
use crate::almacen::pruebas_comunes::Carpeta;
use crate::almacen::{Almacen, ModoAlmacen, Opciones};

const ALTA: &str = "INSERT INTO memories(id, trigger, lesson, content_hash, created_at, updated_at, type) VALUES (?1, 'disparador', 'leccion', ?2, 0, 0, NULL)";
const CONTAR: &str = "SELECT COUNT(*) FROM memories";

pub(crate) fn v(t: &str) -> Version {
    Version::leer(t).unwrap()
}

/// Una instalación de prueba: carpeta, base `data/memories.db` y el cerrojo tomado.
pub(crate) struct Banco {
    /// Se declara antes que la carpeta para soltarse antes de borrarla.
    pub(crate) testigo: Testigo,
    pub(crate) carpeta: Carpeta,
}

impl Banco {
    pub(crate) fn nuevo() -> Banco {
        let carpeta = Carpeta::nueva();
        let testigo = cerrojo::tomar(&carpeta.fichero("data")).unwrap();
        Banco { testigo, carpeta }
    }

    pub(crate) fn base(&self) -> std::path::PathBuf {
        self.carpeta.fichero("data").join("memories.db")
    }

    /// Abre (y crea o migra) la base con el almacén de verdad, en modo mantenimiento.
    pub(crate) fn abrir(&self) -> Almacen {
        let mut o = Opciones::nuevas(self.base());
        o.modo = ModoAlmacen::Mantenimiento;
        Almacen::abrir(o).unwrap().0
    }
}

/// Da de alta las memorias `ids` (sin vectores) en una transacción del almacén.
pub(crate) fn alta(a: &mut Almacen, ids: std::ops::RangeInclusive<i64>) {
    a.escribir(|tx| {
        for id in ids.clone() {
            tx.conexion()
                .preparar(ALTA)?
                .ejecutar(&[&id, &format!("h{id}")])?;
        }
        Ok(())
    })
    .unwrap();
}

/// Memorias de la base de `ruta`, leídas con una conexión propia de solo lectura.
pub(crate) fn memorias(ruta: &std::path::Path) -> i64 {
    let c = Conexion::abrir(
        ruta,
        crate::almacen::sqlite::ModoApertura::SoloLectura,
        crate::almacen::sqlite::Sincronizacion::Normal,
    )
    .unwrap();
    let n = c
        .preparar(CONTAR)
        .unwrap()
        .una(&[], |f| f.entero(0))
        .unwrap()
        .unwrap();
    n
}

#[test]
fn copia_previa_por_version_con_lo_que_aun_esta_en_el_wal() {
    let b = Banco::nuevo();
    let mut a = b.abrir();
    alta(&mut a, 1..=7);
    // Con el almacén abierto, lo recién escrito sigue en el `-wal` sin volcar.
    let wal = copia_previa::lateral(&b.base(), "-wal");
    assert!(
        std::fs::metadata(&wal).unwrap().len() > 0,
        "las escrituras recientes debían estar en el WAL"
    );

    let copia = hacer_copia_previa(&b.testigo, &b.base(), v("5.1.0")).unwrap();
    let carpeta = b.carpeta.fichero("data").join("pre-5.1.0");
    assert_eq!(copia.ruta, carpeta.join("memories.db"));
    assert_eq!(
        copia.sha256,
        crate::cifra::Huella::de_fichero(&copia.ruta)
            .unwrap()
            .to_string()
    );
    // Sin restos: ni `.tmp` ni laterales de la copia (queda un único fichero que restaurar).
    let mut nombres: Vec<String> = std::fs::read_dir(&carpeta)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    nombres.sort();
    assert_eq!(nombres, ["memories.db"]);
    // (Se mira antes de abrirla: una conexión de solo lectura deja sus laterales vacíos.)
    assert_eq!(memorias(&copia.ruta), 7, "la copia contiene lo del WAL");

    // Una segunda copia de la misma versión no pisa la primera.
    alta(&mut a, 8..=9);
    let otra = hacer_copia_previa(&b.testigo, &b.base(), v("5.1.0")).unwrap();
    assert_ne!(otra.ruta, copia.ruta);
    assert_eq!(otra.ruta.parent(), Some(carpeta.as_path()));
    assert_eq!(memorias(&copia.ruta), 7, "la primera sigue intacta");
    assert_eq!(memorias(&otra.ruta), 9);
    drop(a);
}

#[test]
fn la_copia_de_la_migracion_2_sigue_en_pre_5_0_0() {
    let b = Banco::nuevo();
    assert_eq!(
        carpeta_previa(&b.base(), v("5.0.0")),
        b.carpeta.fichero("data").join("pre-5.0.0")
    );
    assert_eq!(
        carpeta_previa(std::path::Path::new("memories.db"), v("4.22.1")),
        std::path::Path::new(".").join("pre-4.22.1")
    );
}

#[test]
fn sin_base_o_con_una_ajena_no_copia() {
    let b = Banco::nuevo();
    assert!(matches!(
        hacer_copia_previa(&b.testigo, &b.base(), v("5.1.0")),
        Err(ErrorAlmacen::Io { .. })
    ));
    std::fs::create_dir_all(b.base().parent().unwrap()).unwrap();
    std::fs::write(b.base(), b"").unwrap();
    assert!(matches!(
        hacer_copia_previa(&b.testigo, &b.base(), v("5.1.0")),
        Err(ErrorAlmacen::Io { .. })
    ));
    // Una SQLite que no es de Engram.
    std::fs::remove_file(b.base()).unwrap();
    {
        let c = crate::almacen::pruebas_comunes::abrir(&b.base());
        c.ejecutar("CREATE TABLE ajena(x)").unwrap();
    }
    assert!(matches!(
        hacer_copia_previa(&b.testigo, &b.base(), v("5.1.0")),
        Err(ErrorAlmacen::NoEsEngram { .. })
    ));
    assert!(!b.carpeta.fichero("data").join("pre-5.1.0").exists());
}

#[test]
fn esquema_de_fichero_sin_migrar_y_tambien_futuro() {
    let b = Banco::nuevo();
    assert_eq!(esquema_de_fichero(&b.base()).unwrap(), None);
    drop(b.abrir());
    assert_eq!(esquema_de_fichero(&b.base()).unwrap(), Some(VERSION_MAXIMA));
    // Un esquema futuro (lo dejaría un ejecutable posterior) se lee igual, y leerlo no lo cambia.
    {
        let c = crate::almacen::pruebas_comunes::abrir(&b.base());
        fijar_version(&c, VERSION_MAXIMA + 1).unwrap();
    }
    let antes = crate::cifra::Huella::de_fichero(&b.base()).unwrap();
    assert_eq!(
        esquema_de_fichero(&b.base()).unwrap(),
        Some(VERSION_MAXIMA + 1)
    );
    assert_eq!(
        crate::cifra::Huella::de_fichero(&b.base()).unwrap(),
        antes,
        "leer el esquema no escribe en la base"
    );
}

/// M4-04: un fallo tras empezar a escribir la copia (aquí, un corte forzado justo después de la
/// copia en caliente) no deja ni el `.tmp` ni sus laterales, ni nada con el nombre bueno; y la
/// siguiente copia al mismo destino sale bien y con las huellas del origen.
#[test]
fn una_copia_que_falla_no_deja_el_temporal_y_la_siguiente_sale_bien() {
    let b = Banco::nuevo();
    let mut a = b.abrir();
    alta(&mut a, 1..=5);
    let c = Conexion::abrir(
        &b.base(),
        crate::almacen::sqlite::ModoApertura::SoloLectura,
        crate::almacen::sqlite::Sincronizacion::Normal,
    )
    .unwrap();
    let destino = b.carpeta.fichero("copia.db");
    let tmp = lateral(&destino, ".tmp");
    super::vectores::CORTE.with(|k| k.set(Some("copia-verificada")));
    let fallo = copia_verificada(&c, &destino);
    super::vectores::CORTE.with(|k| k.set(None));
    assert!(fallo.is_err());
    assert!(
        !c.en_transaccion(),
        "la instantánea de la copia quedó abierta"
    );
    for sufijo in ["", "-wal", "-shm"] {
        assert!(!lateral(&tmp, sufijo).exists(), "queda {sufijo:?} del .tmp");
    }
    assert!(!destino.exists());
    let copia = copia_verificada(&c, &destino).unwrap();
    assert_eq!(memorias(&destino), 5);
    assert_eq!(copia.huellas, super::huella::huellas_de_tablas(&c).unwrap());
    assert!(!tmp.exists());
}
