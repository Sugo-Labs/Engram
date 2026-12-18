//! El lector de producción del sello del traslado para la salud: barato en el caso normal.
//!
//! Por qué: la salud se pide a menudo (cada `engram doctor`, el demonio, el refresco de la
//! extensión) y contar las memorias de la 4.x que faltan abre o copia su base, que puede pesar
//! cientos de MB. Así que:
//! 1. Si el origen está como al sellar ([`sello::origen_como_al_sellar`]: solo `stat`, sin abrir
//!    nada), nadie ha guardado en la 4.x desde el traslado: no se cuenta.
//! 2. Si cambió, se cuenta ([`sello::memorias_sin_trasladar`]) y el resultado se recuerda mientras
//!    viva el proceso con la foto del origen como clave: no se repite hasta que el origen vuelva a
//!    cambiar. El `-shm` no cuenta en esa clave: lo toca la propia lectura de la cuenta.
//!
//! Aquí no se escribe nada propio en disco: lo recordado vive en memoria. (La cuenta, cuando toca,
//! es la del sello, con su copia temporal del origen; ver `relevo::base::leer_origen`.)
//!
//! Puerta pública (del módulo padre): ninguna; `mundo` lo usa como lector de producción.

use super::mundo::Traslado;
use crate::relevo::base::Foto;
use crate::relevo::sello;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// La última cuenta hecha: de qué instalación, con qué foto del origen y qué dio.
pub(super) struct Recordado {
    raiz: PathBuf,
    foto: Foto,
    faltan: Result<Option<u64>, String>,
}

/// La cuenta cara (en producción, la del sello): raíz de la instalación y su base, y lo que falta.
type Contar<'a> = dyn Fn(&Path, &Path) -> Result<Option<u64>, String> + 'a;

/// Lo recordado en este proceso (una instalación por proceso: basta con la última).
static RECORDADO: Mutex<Option<Recordado>> = Mutex::new(None);

/// El lector de producción sobre la base `base` de la instalación `raiz`.
pub(super) fn leer(raiz: &Path, base: &Path) -> Traslado {
    leer_con(raiz, base, &sello::memorias_sin_trasladar, &RECORDADO)
}

/// [`leer`] con la cuenta y la memoria inyectadas (las pruebas cuentan las llamadas).
pub(super) fn leer_con(
    raiz: &Path,
    base: &Path,
    contar: &Contar<'_>,
    memoria: &Mutex<Option<Recordado>>,
) -> Traslado {
    let s = match sello::leer(raiz) {
        Ok(None) => return Traslado::SinSello,
        Ok(Some(s)) => s,
        Err(e) => return Traslado::Ilegible(e),
    };
    let sellado = |faltan, sin_cambios| Traslado::Sellado {
        raiz_origen: s.raiz_origen.clone(),
        base_origen: s.base_origen.clone(),
        faltan,
        sin_cambios,
    };
    if sello::origen_como_al_sellar(&s) {
        return sellado(Ok(Some(0)), true);
    }
    let ahora = Foto::de(&s.base_origen);
    // Un cerrojo envenenado (un pánico en otro hilo a mitad) no impide contar: solo no se recuerda.
    let mut guarda = memoria.lock().ok();
    if let Some(r) = guarda.as_deref().and_then(Option::as_ref) {
        if r.raiz == raiz && !r.foto.escrita_desde(&ahora) {
            return sellado(r.faltan.clone(), false);
        }
    }
    let faltan = contar(raiz, base);
    if let Some(g) = guarda.as_deref_mut() {
        *g = Some(Recordado {
            raiz: raiz.to_path_buf(),
            foto: ahora,
            faltan: faltan.clone(),
        });
    }
    sellado(faltan, false)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;
    use crate::relevo::sello::Sello;
    use std::cell::Cell;

    /// Instalación sellada desde una 4.x cuya base es un fichero cualquiera (aquí no se abre).
    fn sellada(c: &Carpeta) -> (PathBuf, PathBuf) {
        let (raiz, origen) = (c.fichero("raiz"), c.fichero("n").join("memories.db"));
        std::fs::create_dir_all(origen.parent().unwrap()).unwrap();
        std::fs::write(&origen, b"base de la 4.x").unwrap();
        sello::escribir(
            &raiz,
            &Sello {
                raiz_origen: c.fichero("n"),
                base_origen: origen.clone(),
                copiada_ms: 1,
                foto: Some(Foto::de(&origen)),
                huella_destino: None,
            },
        )
        .unwrap();
        (raiz, origen)
    }

    #[test]
    fn con_el_origen_intacto_no_se_cuenta() {
        let c = Carpeta::nueva();
        let (raiz, _) = sellada(&c);
        let llamadas = Cell::new(0);
        let contar = |_: &Path, _: &Path| {
            llamadas.set(llamadas.get() + 1);
            Ok(Some(9))
        };
        let memoria = Mutex::new(None);
        for _ in 0..3 {
            let t = leer_con(&raiz, Path::new("base"), &contar, &memoria);
            assert!(
                matches!(
                    t,
                    Traslado::Sellado {
                        sin_cambios: true,
                        faltan: Ok(Some(0)),
                        ..
                    }
                ),
                "{t:?}"
            );
        }
        assert_eq!(llamadas.get(), 0, "ni una cuenta");
    }

    #[test]
    fn con_el_origen_cambiado_se_cuenta_una_vez_por_foto() {
        let c = Carpeta::nueva();
        let (raiz, origen) = sellada(&c);
        let llamadas = Cell::new(0);
        let contar = |_: &Path, _: &Path| {
            llamadas.set(llamadas.get() + 1);
            Ok(Some(3))
        };
        let memoria = Mutex::new(None);
        std::fs::write(&origen, b"base de la 4.x con una memoria mas").unwrap();
        for _ in 0..3 {
            let t = leer_con(&raiz, Path::new("base"), &contar, &memoria);
            assert!(
                matches!(
                    t,
                    Traslado::Sellado {
                        sin_cambios: false,
                        faltan: Ok(Some(3)),
                        ..
                    }
                ),
                "{t:?}"
            );
        }
        assert_eq!(llamadas.get(), 1, "misma foto, una sola cuenta");
        // Un `-shm` que aparece (lo deja una lectura) no es un cambio.
        std::fs::write(format!("{}-shm", origen.display()), b"indice").unwrap();
        leer_con(&raiz, Path::new("base"), &contar, &memoria);
        assert_eq!(llamadas.get(), 1);
        // Vuelve a cambiar: se cuenta otra vez.
        std::fs::write(&origen, b"base de la 4.x con dos memorias mas, y mas larga").unwrap();
        leer_con(&raiz, Path::new("base"), &contar, &memoria);
        assert_eq!(llamadas.get(), 2);
    }

    #[test]
    fn un_sello_sin_foto_se_cuenta_y_sin_sello_no_hay_nada() {
        let c = Carpeta::nueva();
        let (raiz, origen) = sellada(&c);
        sello::escribir(
            &raiz,
            &Sello {
                raiz_origen: c.fichero("n"),
                base_origen: origen,
                copiada_ms: 1,
                foto: None,
                huella_destino: None,
            },
        )
        .unwrap();
        let llamadas = Cell::new(0);
        let contar = |_: &Path, _: &Path| {
            llamadas.set(llamadas.get() + 1);
            Ok(Some(0))
        };
        let memoria = Mutex::new(None);
        let t = leer_con(&raiz, Path::new("base"), &contar, &memoria);
        assert!(
            matches!(
                t,
                Traslado::Sellado {
                    sin_cambios: false,
                    ..
                }
            ),
            "{t:?}"
        );
        assert_eq!(llamadas.get(), 1);
        assert_eq!(
            leer_con(&c.fichero("otra"), Path::new("base"), &contar, &memoria),
            Traslado::SinSello
        );
    }
}
