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
//! Las copias llevan la memoria entera, así que van a una carpeta privada (`data/tmp` de la
//! instalación) y no a la temporal del sistema. Una orden que muere a mitad deja la suya: la borra
//! la siguiente que copie. Para no borrar la de una orden en marcha, cada copia tiene junto a su
//! carpeta un cerrojo del sistema que vive lo que su proceso, y solo se borra lo que se consigue
//! bloquear.
//!
//! Puerta pública: [`BaseTemporal`] y [`carpeta_de_copias`].

use crate::almacen::esquema::lateral;
use crate::almacen::mantenimiento::copiar_fichero;
use crate::carpeta_privada;
use crate::rutas::copias_de;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// Evita que dos copias del mismo proceso en el mismo instante compartan carpeta.
static CONTADOR: AtomicU32 = AtomicU32::new(0);

/// Nombres que se prueban antes de rendirse: otro barrido puede quitarle el cerrojo a una copia
/// entre que nace y se bloquea.
const INTENTOS: u32 = 16;

/// Extensión del cerrojo de una copia, hermano de su carpeta.
const EXTENSION_CERROJO: &str = "lock";

/// Una base copiada a una carpeta propia, que se borra al soltar el valor.
#[derive(Debug)]
pub struct BaseTemporal {
    carpeta: PathBuf,
    ruta: PathBuf,
    /// Tomado mientras vive el valor; `None` solo durante su `Drop`.
    cerrojo: Option<File>,
}

impl BaseTemporal {
    /// Copia en caliente `origen`, una base que puede estar viva, a una carpeta nueva de
    /// `copias` ([`carpeta_de_copias`]) cuyo nombre lleva `etiqueta`. El origen se abre en solo lectura sin cargar el almacén (no
    /// migra ni sella nada en la base real y sirve aunque esté sin migrar; puede dejar
    /// `-wal`/`-shm` junto a ella).
    ///
    /// # Errors
    /// El mensaje del fallo al crear la carpeta, abrir el origen o copiarlo (la carpeta a medias
    /// se borra).
    pub fn copiar(copias: &Path, origen: &Path, etiqueta: &str) -> Result<BaseTemporal, String> {
        let base = BaseTemporal::reservar(copias, origen, etiqueta)?;
        // Sin limpiar laterales del origen: ver la cabecera (el borrado competía con un escritor
        // que abriera la base a la vez; el residuo es inofensivo, la corrupción no).
        copiar_fichero(origen, &base.ruta).map_err(|e| e.mensaje_cliente())?;
        Ok(base)
    }

    /// Copia los bytes de `origen`, un fichero congelado que ningún proceso sirve, a una carpeta
    /// nueva de `copias` cuyo nombre lleva `etiqueta`, sin abrirlo (ver la cabecera). Si junto al
    /// origen hay un `-wal`, se copia con él: puede llevar transacciones confirmadas sin volcar y
    /// sin él la copia las perdería. El `-shm` no se copia: SQLite lo reconstruye desde el `-wal`.
    ///
    /// # Errors
    /// El mensaje del fallo al crear la carpeta o copiar los ficheros (la carpeta a medias se
    /// borra).
    pub fn copiar_congelada(
        copias: &Path,
        origen: &Path,
        etiqueta: &str,
    ) -> Result<BaseTemporal, String> {
        let base = BaseTemporal::reservar(copias, origen, etiqueta)?;
        let copiar = |de: &Path, a: &Path| {
            crate::escritura_atomica::copiar_privada(de, a)
                .map_err(|e| format!("no se pudo copiar {}: {e}", de.display()))
        };
        copiar(origen, &base.ruta)?;
        let wal = lateral(origen, "-wal");
        if wal.is_file() {
            copiar(&wal, &lateral(&base.ruta, "-wal"))?;
        }
        Ok(base)
    }

    /// Crea la carpeta de la copia y devuelve el valor que la borra al soltarse: desde aquí, si la
    /// copia falla, `Drop` retira la carpeta a medias.
    fn reservar(copias: &Path, origen: &Path, etiqueta: &str) -> Result<BaseTemporal, String> {
        let nombre = origen
            .file_name()
            .ok_or_else(|| format!("la ruta {} no es un fichero", origen.display()))?;
        let fallo = |e: io::Error| {
            format!(
                "no se pudo preparar la carpeta de copias {}: {e}",
                copias.display()
            )
        };
        carpeta_privada::crear(copias).map_err(fallo)?;
        barrer(copias);
        for _ in 0..INTENTOS {
            let carpeta = copias.join(format!(
                "{etiqueta}-{}-{}",
                std::process::id(),
                CONTADOR.fetch_add(1, Ordering::Relaxed)
            ));
            // El cerrojo va antes que la carpeta: una carpeta que se ve siempre tiene el suyo.
            let Some(cerrojo) = estrenar_cerrojo(&cerrojo_de(&carpeta)).map_err(fallo)? else {
                continue;
            };
            let base = BaseTemporal {
                ruta: carpeta.join(nombre),
                carpeta,
                cerrojo: Some(cerrojo),
            };
            if carpeta_privada::crear(&base.carpeta).map_err(fallo)? {
                return Ok(base);
            }
        }
        Err(fallo(io::Error::other("no hay un nombre libre")))
    }

    /// Ruta de la copia.
    pub fn ruta(&self) -> &Path {
        &self.ruta
    }
}

impl Drop for BaseTemporal {
    fn drop(&mut self) {
        // Mejor esfuerzo: lo que no se pueda borrar lo retira el barrido de la siguiente copia.
        let _ = std::fs::remove_dir_all(&self.carpeta);
        if !self.carpeta.exists() {
            drop(self.cerrojo.take());
            let _ = std::fs::remove_file(cerrojo_de(&self.carpeta));
        }
    }
}

/// Dónde van las copias de `base`: los datos de la instalación o, con un ejecutable suelto que no
/// tiene ninguna, la carpeta de la propia base.
pub fn carpeta_de_copias(datos: Option<&Path>, base: &Path) -> PathBuf {
    let junto_a_la_base = || base.parent().unwrap_or(Path::new("."));
    copias_de(datos.unwrap_or_else(junto_a_la_base))
}

fn cerrojo_de(carpeta: &Path) -> PathBuf {
    carpeta.with_extension(EXTENSION_CERROJO)
}

/// Crea y toma el cerrojo de una copia nueva; `None` si ese nombre ya no vale (existía, o un
/// barrido se lo llevó antes de bloquearlo).
fn estrenar_cerrojo(ruta: &Path) -> io::Result<Option<File>> {
    let fichero = match OpenOptions::new().write(true).create_new(true).open(ruta) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Ok(None),
        Err(e) => return Err(e),
    };
    match fichero.try_lock() {
        Ok(()) => Ok(ruta.exists().then_some(fichero)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

/// Borra las copias que dejó una orden que murió: las que consigue bloquear. Mejor esfuerzo.
fn barrer(copias: &Path) {
    let Ok(entradas) = std::fs::read_dir(copias) else {
        return;
    };
    for entrada in entradas.flatten() {
        let ruta = entrada.path();
        if ruta.extension().is_none_or(|e| e != EXTENSION_CERROJO) {
            continue;
        }
        let Ok(fichero) = OpenOptions::new().write(true).open(&ruta) else {
            continue;
        };
        if fichero.try_lock().is_err() {
            continue;
        }
        let carpeta = ruta.with_extension("");
        let _ = std::fs::remove_dir_all(&carpeta);
        if !carpeta.exists() {
            // Antes de soltarlo: quien lo estuviera estrenando ve que ya no está y prueba otro.
            let _ = std::fs::remove_file(&ruta);
        }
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

    fn copias(nombre: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("engram-bt-copias-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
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
        let copias = copias("caliente");
        let carpeta;
        {
            let b = BaseTemporal::copiar(&copias, &origen, "prueba").unwrap();
            assert!(b.ruta().starts_with(&copias));
            assert!(carpeta_privada::Ambito::de_la_carpeta(&copias)
                .examinar(false)
                .de_fiar());
            carpeta = b.ruta().parent().unwrap().to_path_buf();
            assert!(b.ruta().is_file());
            assert_ne!(b.ruta(), origen.as_path());
        }
        assert!(!carpeta.exists());
        assert!(origen.exists());
        // Los laterales que haya junto al origen (los deja su apertura) se respetan: se retiran
        // aquí, no en `copiar`.
        borrar_con_laterales(&origen);
        assert!(BaseTemporal::copiar(&copias, &origen, "prueba").is_err());
        assert_eq!(
            std::fs::read_dir(&copias).unwrap().count(),
            0,
            "la copia fallida no deja nada"
        );
        std::fs::remove_dir_all(&copias).unwrap();
    }

    /// Lo de una orden muerta se borra; lo de una en marcha, no.
    #[test]
    fn el_barrido_solo_se_lleva_lo_que_nadie_tiene_bloqueado() {
        let copias = copias("barrido");
        let origen = copias.with_extension("db");
        std::fs::write(&origen, "bytes").unwrap();
        let viva = BaseTemporal::copiar_congelada(&copias, &origen, "viva").unwrap();
        let muerta = copias.join("muerta-1-0");
        std::fs::create_dir(&muerta).unwrap();
        std::fs::write(muerta.join("m.db"), "memoria").unwrap();
        std::fs::write(cerrojo_de(&muerta), "").unwrap();
        // Sin cerrojo no se sabe de quién es: no se toca.
        std::fs::create_dir(copias.join("ajena")).unwrap();
        let otra = BaseTemporal::copiar_congelada(&copias, &origen, "otra").unwrap();
        assert!(!muerta.exists() && !cerrojo_de(&muerta).exists());
        assert!(viva.ruta().is_file() && otra.ruta().is_file());
        assert!(copias.join("ajena").exists());
        drop((viva, otra));
        assert_eq!(std::fs::read_dir(&copias).unwrap().count(), 1);
        std::fs::remove_dir_all(&copias).unwrap();
        std::fs::remove_file(&origen).unwrap();
    }

    /// Muchas órdenes a la vez, cada una barriendo mientras las demás copian: ninguna pierde la
    /// suya y al acabar no queda nada.
    #[test]
    fn las_copias_en_paralelo_no_se_borran_entre_si() {
        let copias = copias("paralelo");
        let origen = copias.with_extension("db");
        std::fs::write(&origen, "bytes").unwrap();
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    for _ in 0..20 {
                        let b = BaseTemporal::copiar_congelada(&copias, &origen, "hilo").unwrap();
                        assert_eq!(std::fs::read(b.ruta()).unwrap(), b"bytes");
                        std::thread::yield_now();
                        assert!(b.ruta().is_file(), "otra orden se llevó la copia");
                    }
                });
            }
        });
        assert_eq!(std::fs::read_dir(&copias).unwrap().count(), 0);
        std::fs::remove_dir_all(&copias).unwrap();
        std::fs::remove_file(&origen).unwrap();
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
            let copias = carpeta.join("copias");
            let b = BaseTemporal::copiar_congelada(&copias, &origen, "prueba").unwrap();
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
        assert_eq!(quedan, ["congelada.db", "copias"]);
        assert_eq!(std::fs::read(&origen).unwrap(), antes);
        std::fs::remove_dir_all(&carpeta).unwrap();
    }
}
