//! Borrado de carpetas propias para la desinstalación: sin seguir enlaces y sin detenerse en el
//! primer fallo.
//!
//! Por qué no `remove_dir_all`: aborta al primer error y, en Windows, un ejecutable en marcha no se
//! puede borrar (ni el que ejecuta la propia desinstalación). Aquí se borra todo lo que se pueda y
//! se devuelve lo que queda, para que el mensaje final diga qué borrar a mano. Un enlace (junction o
//! enlace simbólico) se quita como enlace: lo que señala no es nuestro y no se recorre.
//!
//! Puerta pública: [`borrar_arbol`].

use std::path::{Path, PathBuf};

/// Profundidad máxima que se recorre. Una cadena de carpetas más honda que esto (un bucle con
/// enlaces de otro sistema, o un árbol patológico) desbordaría la pila del hilo al recursar sin
/// cota (M8b-19): lo que la pase se devuelve como resto para borrarlo a mano.
const PROFUNDIDAD_MAXIMA: usize = 128;

/// Borra `ruta` (fichero, enlace o carpeta con todo lo que contiene) y devuelve lo que NO se pudo
/// borrar, sin repetir las carpetas que lo contienen. Vacío si no existía o se borró entero.
pub fn borrar_arbol(ruta: &Path) -> Vec<PathBuf> {
    borrar_hasta(ruta, 0)
}

/// Cuerpo de [`borrar_arbol`] con la profundidad ya recorrida.
fn borrar_hasta(ruta: &Path, profundidad: usize) -> Vec<PathBuf> {
    let Ok(meta) = std::fs::symlink_metadata(ruta) else {
        return Vec::new();
    };
    if meta.is_dir() && !meta.file_type().is_symlink() {
        if profundidad >= PROFUNDIDAD_MAXIMA {
            return vec![ruta.to_path_buf()];
        }
        let Ok(entradas) = std::fs::read_dir(ruta) else {
            return vec![ruta.to_path_buf()];
        };
        let mut restos: Vec<PathBuf> = entradas
            .flatten()
            .flat_map(|e| borrar_hasta(&e.path(), profundidad + 1))
            .collect();
        if restos.is_empty() && std::fs::remove_dir(ruta).is_err() {
            restos.push(ruta.to_path_buf());
        }
        return restos;
    }
    // Fichero o enlace; un enlace a carpeta se quita con `remove_dir` en Windows.
    match std::fs::remove_file(ruta).or_else(|_| std::fs::remove_dir(ruta)) {
        Ok(()) => Vec::new(),
        Err(_) => vec![ruta.to_path_buf()],
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn carpeta(nombre: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("engram-borrado-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn borra_el_arbol_entero_y_lo_ausente_no_es_nada() {
        let d = carpeta("arbol");
        std::fs::create_dir_all(d.join("a").join("b")).unwrap();
        std::fs::write(d.join("a").join("b").join("f.txt"), "x").unwrap();
        std::fs::write(d.join("g.txt"), "x").unwrap();
        assert!(borrar_arbol(&d).is_empty());
        assert!(!d.exists());
        assert!(
            borrar_arbol(&d).is_empty(),
            "lo que no existe no es un resto"
        );
    }

    #[test]
    fn un_arbol_demasiado_hondo_no_recursa_sin_cota_y_queda_como_resto() {
        let d = carpeta("hondo");
        // Más niveles que la cota, creados de uno en uno para no toparse con el límite de ruta.
        let mut actual = d.clone();
        for _ in 0..(PROFUNDIDAD_MAXIMA + 3) {
            actual = actual.join("n");
            if std::fs::create_dir(&actual).is_err() {
                // Sin ruta tan larga (límite del sistema) la cota no se puede ejercitar aquí.
                let _ = std::fs::remove_dir_all(&d);
                return;
            }
        }
        let restos = borrar_arbol(&d);
        assert!(!restos.is_empty(), "lo que pasa de la cota se devuelve");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn un_enlace_se_quita_sin_tocar_lo_que_senala() {
        let d = carpeta("enlace");
        let real = d.join("real");
        std::fs::create_dir_all(&real).unwrap();
        std::fs::write(real.join("suyo.txt"), "x").unwrap();
        let enlace = d.join("enlace");
        crate::instalador::enlace::crear_enlace_de_carpeta(
            &real.to_string_lossy(),
            &enlace.to_string_lossy(),
        )
        .unwrap();
        assert!(borrar_arbol(&enlace).is_empty());
        assert!(!enlace.exists());
        assert!(
            real.join("suyo.txt").is_file(),
            "el destino del enlace no es nuestro"
        );
        let _ = std::fs::remove_dir_all(&d);
    }
}
