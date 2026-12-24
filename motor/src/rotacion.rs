//! Rotación por tamaño de un registro de solo añadir, con UNA generación anterior (`<registro>.1`,
//! que se sobrescribe): sin tope, un registro crece hasta llenar el disco de un equipo que lleva
//! años en marcha. Dueño único del nombre de esa generación y de cómo se rota.
//!
//! Rotar es mejor esfuerzo: si no se puede, quien escribe sigue en el fichero vigente.
//!
//! Puerta pública: [`generacion_anterior`], [`rotar`] (registro de un solo escritor) y
//! [`anadir`] (registro en el que escriben varios procesos).

use crate::escritura_atomica::abrir_para_anadir;
use crate::reintento::con_reintento;
use std::fs::{metadata, rename, File};
use std::io::Write;
use std::path::{Path, PathBuf};

/// `registro.log` -> `registro.log.1`.
pub(crate) fn generacion_anterior(ruta: &Path) -> PathBuf {
    let mut nombre = ruta.as_os_str().to_os_string();
    nombre.push(".1");
    PathBuf::from(nombre)
}

/// Pasa el fichero vigente a generación anterior. `false` si no se pudo (un antivirus lo retiene).
/// Con varios escritores se usa [`anadir`].
pub(crate) fn rotar(ruta: &Path) -> bool {
    rename(ruta, generacion_anterior(ruta)).is_ok()
}

/// Añade `bytes` al registro, rotándolo antes si con ellos pasaría de `umbral`. Se reintenta porque
/// en Windows el cerrojo de quien rota rechaza la escritura de los demás mientras dura.
///
/// # Errors
/// El del sistema al abrir o escribir.
pub(crate) fn anadir(ruta: &Path, bytes: &[u8], umbral: u64) -> std::io::Result<()> {
    rotar_si_pasa(ruta, bytes.len() as u64, umbral);
    con_reintento(|| abrir_para_anadir(ruta)?.write_all(bytes))
}

fn rotar_si_pasa(ruta: &Path, ancho: u64, umbral: u64) {
    if pasa(ruta, ancho, umbral) {
        rotar_si_sigue_pasando(ruta, ancho, umbral);
    }
}

fn pasa(ruta: &Path, ancho: u64, umbral: u64) -> bool {
    metadata(ruta).is_ok_and(|m| m.len().saturating_add(ancho) > umbral)
}

/// Se vuelve a medir con el cerrojo tomado: quien midió justo antes de que otro proceso rotara
/// pondría el fichero recién estrenado encima de la generación anterior y la perdería entera. El que
/// no consigue el cerrojo no espera: otro ya está rotando.
fn rotar_si_sigue_pasando(ruta: &Path, ancho: u64, umbral: u64) {
    let Ok(vigente) = File::open(ruta) else {
        return;
    };
    if vigente.try_lock().is_ok() && pasa(ruta, ancho, umbral) {
        rotar(ruta);
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;
    use std::sync::Barrier;

    /// Varios escritores a la vez sobre un registro que ya pasa del tope: rota UNO, lo que había
    /// queda entero en la generación anterior y no se pierde ninguna línea nueva. Alguna puede acabar
    /// detrás de lo viejo: la de quien abrió el fichero justo antes de que otro lo rotara.
    #[test]
    fn varios_a_la_vez_no_pisan_la_generacion_anterior() {
        const HILOS: usize = 8;
        let c = Carpeta::nueva();
        for vuelta in 0..100 {
            let ruta = c.ruta().join(format!("r{vuelta}.log"));
            let viejo = format!("{vuelta}-").repeat(200);
            std::fs::write(&ruta, &viejo).unwrap();
            let salida = Barrier::new(HILOS);
            std::thread::scope(|s| {
                for _ in 0..HILOS {
                    s.spawn(|| {
                        salida.wait();
                        anadir(&ruta, b"x\n", 100).unwrap();
                    });
                }
            });
            let anterior = std::fs::read_to_string(generacion_anterior(&ruta)).unwrap();
            let rezagadas = anterior.strip_prefix(&viejo).expect("lo viejo, entero");
            let nuevas = std::fs::read_to_string(&ruta).unwrap_or_default();
            assert_eq!(
                format!("{rezagadas}{nuevas}"),
                "x\n".repeat(HILOS),
                "vuelta {vuelta}"
            );
        }
    }

    /// Quien midió antes de que otro rotara llega aquí con el vigente recién estrenado.
    #[test]
    fn quien_midio_antes_de_que_otro_rotara_no_pisa_la_generacion_anterior() {
        let c = Carpeta::nueva();
        let ruta = c.ruta().join("r.log");
        std::fs::write(generacion_anterior(&ruta), "lo de antes").unwrap();
        std::fs::write(&ruta, "x\n").unwrap();
        rotar_si_sigue_pasando(&ruta, 10, 100);
        assert_eq!(
            std::fs::read_to_string(generacion_anterior(&ruta)).unwrap(),
            "lo de antes"
        );
    }

    /// Justo en el tope no se rota; un fichero que aún no existe tampoco crea nada.
    #[test]
    fn solo_rota_al_pasar_del_tope() {
        let c = Carpeta::nueva();
        let ruta = c.ruta().join("r.log");
        rotar_si_pasa(&ruta, 10, 5);
        assert!(!generacion_anterior(&ruta).exists());
        std::fs::write(&ruta, [b'x'; 90]).unwrap();
        rotar_si_pasa(&ruta, 10, 100);
        assert!(ruta.exists() && !generacion_anterior(&ruta).exists());
        rotar_si_pasa(&ruta, 11, 100);
        assert!(!ruta.exists() && generacion_anterior(&ruta).exists());
    }
}
