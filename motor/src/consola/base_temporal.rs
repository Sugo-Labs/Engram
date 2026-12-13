//! Copia temporal de una base para medirla sin tocarla: una orden que mide (`evaluar`,
//! `metamorficas`) abre el almacén en modo de mantenimiento (las migraciones de esquema y el
//! sellado del perfil del embebedor escriben al abrir) y muta el corpus al medir (inserta
//! distractores, refresca exposiciones), así que trabaja sobre una COPIA que se borra al soltarla.
//! La copia se migra después por el camino normal del almacén, al abrirla quien la pidió.
//!
//! Dos maneras de copiar, según qué sea el origen:
//!
//! - [`BaseTemporal::copiar`], una base que puede estar VIVA (`--db`, el corpus de la máquina): la
//!   copia la hace [`crate::almacen::mantenimiento::copiar_fichero`] (la API de copia en caliente
//!   de SQLite), coherente con el WAL abierto y con el demonio escribiendo. Copiar `.db`, `-wal` y
//!   `-shm` por separado con `fs::copy` no es atómico: si el demonio escribe entre un fichero y
//!   otro, la copia mezcla páginas de instantes distintos y puede salir corrupta. Abrir el origen en
//!   WAL, aunque sea de solo lectura, puede crear sus `-wal` y `-shm`, y NUNCA se borran: si otro
//!   proceso abre esa base a la vez, esos laterales pasan a ser suyos (el `-wal` puede llevar
//!   transacciones confirmadas sin volcar y el `-shm` está mapeado), y borrarlos perdería datos o
//!   corrompería la base real. Unos laterales sobrantes junto a una base cerrada son inofensivos.
//! - [`BaseTemporal::copiar_congelada`], un fichero CONGELADO que nadie sirve (el corpus del banco
//!   de `tests/fixtures`, versionado en git): se copian sus bytes sin abrirlo, como hacía Node
//!   (`copyFileSync`). Abrirlo en sitio dejaría `-wal`/`-shm` junto a un fichero versionado y
//!   ensuciaría el árbol de trabajo de cada clon.
//!
//! Puerta pública: [`BaseTemporal`].

use crate::almacen::esquema::lateral;
use crate::almacen::mantenimiento::copiar_fichero;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// Evita que dos copias del mismo proceso en el mismo instante compartan carpeta.
static CONTADOR: AtomicU32 = AtomicU32::new(0);

/// Una base copiada a una carpeta propia, que se borra al soltar el valor.
#[derive(Debug)]
pub struct BaseTemporal {
    carpeta: PathBuf,
    ruta: PathBuf,
}

impl BaseTemporal {
    /// Copia en caliente `origen`, una base que puede estar viva, a una carpeta temporal nueva
    /// cuyo nombre lleva `etiqueta`. El origen se abre en solo lectura sin cargar el almacén (no
    /// migra ni sella nada en la base real y sirve aunque esté sin migrar; puede dejar
    /// `-wal`/`-shm` junto a ella).
    ///
    /// # Errors
    /// El mensaje del fallo al crear la carpeta, abrir el origen o copiarlo (la carpeta a medias
    /// se borra).
    pub fn copiar(origen: &Path, etiqueta: &str) -> Result<BaseTemporal, String> {
        let base = BaseTemporal::reservar(origen, etiqueta)?;
        // Sin limpiar laterales del origen: ver la cabecera (el borrado competía con un escritor
        // que abriera la base a la vez; el residuo es inofensivo, la corrupción no).
        copiar_fichero(origen, &base.ruta).map_err(|e| e.mensaje_cliente())?;
        Ok(base)
    }

    /// Copia los bytes de `origen`, un fichero congelado que ningún proceso sirve, a una carpeta
    /// temporal nueva cuyo nombre lleva `etiqueta`, sin abrirlo (ver la cabecera). Si junto al
    /// origen hay un `-wal`, se copia con él: puede llevar transacciones confirmadas sin volcar y
    /// sin él la copia las perdería. El `-shm` no se copia: SQLite lo reconstruye desde el `-wal`.
    ///
    /// # Errors
    /// El mensaje del fallo al crear la carpeta o copiar los ficheros (la carpeta a medias se
    /// borra).
    pub fn copiar_congelada(origen: &Path, etiqueta: &str) -> Result<BaseTemporal, String> {
        let base = BaseTemporal::reservar(origen, etiqueta)?;
        let copiar = |de: &Path, a: &Path| {
            std::fs::copy(de, a)
                .map(|_| ())
                .map_err(|e| format!("no se pudo copiar {}: {e}", de.display()))
        };
        copiar(origen, &base.ruta)?;
        let wal = lateral(origen, "-wal");
        if wal.is_file() {
            copiar(&wal, &lateral(&base.ruta, "-wal"))?;
        }
        Ok(base)
    }

    /// Crea la carpeta temporal y devuelve el valor que la borra al soltarse: desde aquí, si la
    /// copia falla, `Drop` retira la carpeta a medias.
    fn reservar(origen: &Path, etiqueta: &str) -> Result<BaseTemporal, String> {
        let nombre = origen
            .file_name()
            .ok_or_else(|| format!("la ruta {} no es un fichero", origen.display()))?;
        let carpeta = std::env::temp_dir().join(format!(
            "engram-{etiqueta}-{}-{}",
            std::process::id(),
            CONTADOR.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&carpeta).map_err(|e| e.to_string())?;
        Ok(BaseTemporal {
            ruta: carpeta.join(nombre),
            carpeta,
        })
    }

    /// Ruta de la copia.
    pub fn ruta(&self) -> &Path {
        &self.ruta
    }
}

impl Drop for BaseTemporal {
    fn drop(&mut self) {
        // Mejor esfuerzo: un residuo en la carpeta temporal del sistema no debe tumbar la orden.
        let _ = std::fs::remove_dir_all(&self.carpeta);
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::ModoAlmacen;

    /// Crea una base de Engram vacía en `ruta` (en WAL, como toda base del motor).
    fn base_nueva(ruta: &Path) {
        let mut o = crate::almacen::Opciones::nuevas(ruta);
        o.modo = ModoAlmacen::Mantenimiento;
        drop(crate::almacen::Almacen::abrir(o).unwrap());
    }

    fn borrar_con_laterales(ruta: &Path) {
        for sufijo in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(lateral(ruta, sufijo));
        }
    }

    #[test]
    fn copia_una_base_real_y_se_borra_al_soltar() {
        let origen =
            std::env::temp_dir().join(format!("engram-bt-origen-{}.db", std::process::id()));
        base_nueva(&origen);
        let carpeta;
        {
            let b = BaseTemporal::copiar(&origen, "prueba").unwrap();
            carpeta = b.ruta().parent().unwrap().to_path_buf();
            assert!(b.ruta().is_file());
            assert_ne!(b.ruta(), origen.as_path());
        }
        assert!(!carpeta.exists());
        assert!(origen.exists());
        // Los laterales que haya junto al origen (los deja su apertura) se respetan: se retiran
        // aquí, no en `copiar`.
        borrar_con_laterales(&origen);
        assert!(BaseTemporal::copiar(&origen, "prueba").is_err());
    }

    #[test]
    fn la_copia_congelada_no_abre_el_origen_ni_deja_laterales() {
        let carpeta =
            std::env::temp_dir().join(format!("engram-bt-congelada-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&carpeta);
        std::fs::create_dir_all(&carpeta).unwrap();
        let origen = carpeta.join("congelada.db");
        base_nueva(&origen);
        // Un fichero congelado viaja solo, sin laterales (como el del banco en git).
        for sufijo in ["-wal", "-shm"] {
            let _ = std::fs::remove_file(lateral(&origen, sufijo));
        }
        let antes = std::fs::read(&origen).unwrap();
        {
            let b = BaseTemporal::copiar_congelada(&origen, "prueba").unwrap();
            assert_eq!(std::fs::read(b.ruta()).unwrap(), antes);
            // La copia se abre y se migra como cualquier base.
            let mut o = crate::almacen::Opciones::nuevas(b.ruta());
            o.modo = ModoAlmacen::Mantenimiento;
            drop(crate::almacen::Almacen::abrir(o).unwrap());
        }
        let mut quedan: Vec<String> = std::fs::read_dir(&carpeta)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        quedan.sort();
        assert_eq!(quedan, ["congelada.db"]);
        assert_eq!(std::fs::read(&origen).unwrap(), antes);
        std::fs::remove_dir_all(&carpeta).unwrap();
    }
}
