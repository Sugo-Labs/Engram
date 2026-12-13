//! Pruebas de la parte de mantenimiento de la puerta ([`Almacen::copia`], [`Almacen::reparar`]) y
//! de la negativa a tocar un fichero ajeno al abrir en escritura (DA-10). Las de la orden de
//! consola, de extremo a extremo, están en `consola/pruebas.rs`.

use super::pruebas_comunes::{abrir as abrir_con, Carpeta};
use super::sqlite::{Conexion, ModoApertura, Sincronizacion};
use super::{Almacen, ModoAlmacen, Opciones};
use crate::cifra::{hex_codificar, sha256};
use crate::error::ErrorAlmacen;

fn en_modo(ruta: &std::path::Path, modo: ModoAlmacen) -> Result<Almacen, ErrorAlmacen> {
    let mut o = Opciones::nuevas(ruta);
    o.modo = modo;
    Almacen::abrir(o).map(|(a, _)| a)
}

#[test]
fn copia_no_pisa_un_destino_existente_ni_deja_temporales() {
    let dir = Carpeta::nueva();
    let ruta = dir.fichero("t.db");
    let mut almacen = en_modo(&ruta, ModoAlmacen::Mantenimiento).unwrap();
    let destino = dir.fichero("sub").join("copia.db");
    let informe = almacen.copia(&destino).unwrap();
    assert_eq!(informe.ruta, destino);
    assert!(!dir.fichero("sub").join("copia.db.tmp").exists());
    let antes = std::fs::read(&destino).unwrap();
    assert!(matches!(
        almacen.copia(&destino),
        Err(ErrorAlmacen::Io { .. })
    ));
    assert_eq!(std::fs::read(&destino).unwrap(), antes);
}

#[test]
fn reparar_exige_el_modo_de_mantenimiento_para_escribir_y_el_esquema_2() {
    let dir = Carpeta::nueva();
    let ruta = dir.fichero("t.db");
    drop(en_modo(&ruta, ModoAlmacen::Mantenimiento).unwrap());
    // Solo lectura: simular sí, escribir no.
    let mut lectura = en_modo(&ruta, ModoAlmacen::SoloLectura).unwrap();
    assert!(lectura.reparar(true).unwrap().simulado);
    assert!(matches!(
        lectura.reparar(false),
        Err(ErrorAlmacen::Regla { .. })
    ));
    // Base vacía de esquema 1 hecha a mano: se niega a reparar.
    let vieja = dir.fichero("vieja.db");
    let c = abrir_con(&vieja);
    c.ejecutar("CREATE TABLE memories (id INTEGER PRIMARY KEY)")
        .unwrap();
    drop(c);
    let mut vieja_ro = en_modo(&vieja, ModoAlmacen::SoloLectura);
    // Abrir en solo lectura una `memories` mínima puede fallar al cargar vectores: lo que importa
    // es que ninguna ruta migra ni escribe; si abre, `reparar` se niega por el esquema.
    if let Ok(a) = vieja_ro.as_mut() {
        assert!(matches!(a.reparar(true), Err(ErrorAlmacen::Regla { .. })));
    }
}

#[test]
fn abrir_en_escritura_un_fichero_ajeno_se_niega_sin_tocarlo_en_ningun_modo() {
    let dir = Carpeta::nueva();
    let ruta = dir.fichero("ajena.db");
    let c = Conexion::abrir(
        &ruta,
        ModoApertura::LecturaEscritura,
        Sincronizacion::Normal,
    )
    .unwrap();
    c.ejecutar("CREATE TABLE otra_cosa (id INTEGER)").unwrap();
    // Una base ajena de verdad usa el diario por defecto (no WAL): leerla no crea laterales.
    c.ejecutar("PRAGMA journal_mode = DELETE").unwrap();
    drop(c);
    let hash = |p: &std::path::Path| hex_codificar(&sha256(&std::fs::read(p).unwrap()));
    let antes = hash(&ruta);
    for modo in [ModoAlmacen::Demonio, ModoAlmacen::Mantenimiento] {
        let r = en_modo(&ruta, modo);
        assert!(
            matches!(r, Err(ErrorAlmacen::NoEsEngram { .. })),
            "{modo:?}"
        );
    }
    assert_eq!(hash(&ruta), antes);
    assert!(!dir.fichero("ajena.db-wal").exists());
    assert!(!dir.fichero("ajena.db-shm").exists());
}

/// `verificar` sobre un almacén abierto en solo lectura hace la comprobación de FTS5 (necesita
/// escribir) con su conexión aparte y NO fija WAL: el modo del diario es del fichero y una
/// comprobación no lo cambia (auditoría M4-11).
#[test]
fn verificar_en_solo_lectura_comprueba_fts_sin_cambiar_el_modo_del_diario() {
    let dir = Carpeta::nueva();
    let ruta = dir.fichero("t.db");
    drop(en_modo(&ruta, ModoAlmacen::Mantenimiento).unwrap());
    let c = abrir_con(&ruta);
    c.ejecutar("PRAGMA journal_mode = DELETE").unwrap();
    drop(c);
    // Bytes 18 y 19 de la cabecera: 1 = diario clásico, 2 = WAL.
    let cabecera = |p: &std::path::Path| std::fs::read(p).unwrap()[18..20].to_vec();
    assert_eq!(cabecera(&ruta), vec![1, 1]);
    let mut lectura = en_modo(&ruta, ModoAlmacen::SoloLectura).unwrap();
    let informe = lectura.verificar().unwrap();
    assert!(informe.fts.correcta, "{:?}", informe.fts.detalle);
    drop(lectura);
    assert_eq!(cabecera(&ruta), vec![1, 1]);
}
