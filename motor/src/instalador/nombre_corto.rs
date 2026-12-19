//! Nombre corto 8.3 de una ruta de Windows, inyectable en el [`Entorno`](super::entorno::Entorno).
//!
//! Dueño ÚNICO de «¿qué nombre sin espacios tiene esta ruta ante el sistema?». Lo pide
//! `hooks_antigravity` (el host de Antigravity no admite espacios ni comillas en la orden de un
//! hook) y `orden_en_path` (la orden que se sugiere teclear); el resto del instalador no lo
//! necesita. Va detrás de una costura del entorno para que la
//! lógica pura se pruebe con un doble y la API real solo se llame en producción.
//!
//! Fuera de Windows no existe el concepto: siempre `None`.
//!
//! Puerta pública: [`NombreCorto`], [`del_sistema`], [`sin_espacios`], [`ruta_admite_cableado`].

use super::entorno::Entorno;
use crate::compat_js::es_espacio_js;
use crate::tuberia::Plataforma;

/// ¿Admite una orden cableada esta ruta? No si lleva espacios: el host de Antigravity tokeniza por
/// espacios y pasa las comillas literales al programa, y una orden con comillas pegada en
/// PowerShell no se ejecuta sin `&`. Dueño ÚNICO de la regla «ruta sin espacios»: el que escribe el
/// bloque de hooks, el que lo verifica y [`sin_espacios`] se la preguntan aquí. Vive en este módulo
/// (y no en `hooks_antigravity`) para que la dependencia vaya en un solo sentido.
pub fn ruta_admite_cableado(ruta: &str) -> bool {
    !ruta.chars().any(es_espacio_js)
}

/// Resuelve el nombre corto de una ruta existente; `None` si no hay (volumen sin nombres cortos,
/// ruta inexistente, fallo de la llamada). Sin la causa a propósito: quien llama solo decide entre
/// «uso la corta» y «dejo la ruta como está».
pub type NombreCorto = Box<dyn Fn(&str) -> Option<String>>;

/// La resolución real del sistema operativo.
pub fn del_sistema() -> NombreCorto {
    Box::new(resolver)
}

/// La ruta `ruta` sin espacios tal como la da el sistema, o `None` si no hace falta o no la hay.
///
/// Dueño ÚNICO de «ruta sin espacios si el sistema la da»: lo piden `hooks_antigravity` (el host no
/// admite espacios ni comillas) y `orden_en_path` (una orden con comillas pegada en PowerShell no
/// se ejecuta sin `&`). Solo en Windows; la corta cuenta únicamente si es OTRA ruta y ya no lleva
/// espacios: el sistema puede devolver la misma (volumen sin nombres 8.3) y entonces no se ha
/// ganado nada. Una ruta que ya no lleva espacios devuelve `None`: quien llama la usa tal cual.
pub fn sin_espacios(entorno: &Entorno, ruta: &str) -> Option<String> {
    if entorno.plataforma != Plataforma::Windows || ruta_admite_cableado(ruta) {
        return None;
    }
    (entorno.nombre_corto)(ruta).filter(|c| c != ruta && ruta_admite_cableado(c))
}

#[cfg(windows)]
fn resolver(ruta: &str) -> Option<String> {
    super::nombre_corto_windows::nombre_corto(ruta)
}

#[cfg(not(windows))]
fn resolver(_ruta: &str) -> Option<String> {
    None
}

#[cfg(all(test, windows))]
mod pruebas {
    use super::*;

    /// La llamada REAL sobre un fichero en una carpeta con espacios. Un volumen sin nombres 8.3
    /// (NTFS puede tenerlos desactivados) devuelve `None` sin fallar; si los hay, la corta no lleva
    /// espacios y designa el mismo fichero.
    #[test]
    fn la_ruta_corta_real_designa_el_mismo_fichero_o_no_esta_disponible() {
        let carpeta =
            std::env::temp_dir().join(format!("engram prueba nombre corto {}", std::process::id()));
        let fichero = carpeta.join("un fichero con espacios.txt");
        std::fs::create_dir_all(&carpeta).expect("crear carpeta");
        std::fs::write(&fichero, b"x").expect("crear fichero");
        let corta = del_sistema()(&fichero.to_string_lossy());
        if let Some(c) = &corta {
            assert!(!c.contains(' '), "{c}");
            assert!(std::fs::metadata(c).is_ok(), "{c}");
            assert_eq!(std::fs::read(c).expect("leer por la corta"), b"x");
        }
        // Una ruta que no existe nunca tiene nombre corto.
        assert_eq!(
            del_sistema()(&carpeta.join("no existe").to_string_lossy()),
            None
        );
        let _ = std::fs::remove_dir_all(&carpeta);
    }
}
