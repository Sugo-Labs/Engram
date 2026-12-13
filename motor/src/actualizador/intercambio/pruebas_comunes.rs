//! Banco de pruebas del intercambio: una instalación falsa en una carpeta temporal real, con
//! «ejecutables» de texto y una comprobación inyectada que no lanza procesos.

use super::*;
use crate::almacen::pruebas_comunes::Carpeta;
use std::collections::BTreeMap;

/// El ejecutable instalado antes de actualizar.
pub(super) const ANTERIOR: &str = "exe 5.0.0";
/// El nuevo que arranca.
pub(super) const NUEVO: &str = "exe 5.1.0";
/// Un nuevo que no arranca (huella distinta de todos, comprobación negativa).
pub(super) const NUEVO_ROTO: &str = "roto 5.1.0";
/// Un conservado de otra versión que el diario no conoce: nada debe borrarlo.
pub(super) const DESCONOCIDO: &str = "exe 4.9.0";
/// Un conservado previo de la MISMA versión que el anterior, con otro contenido.
pub(super) const PREVIO: &str = "exe 5.0.0 (otra compilación)";

pub(super) fn v(t: &str) -> Version {
    Version::leer(t).unwrap()
}

pub(super) fn huella(contenido: &str) -> Huella {
    Huella::de_contenido(contenido.as_bytes())
}

/// La comprobación de las pruebas: «arranca» el fichero cuyo contenido es `exe <versión>`.
pub(crate) fn falsa(ruta: &Path) -> Option<Version> {
    let texto = std::fs::read_to_string(ruta).ok()?;
    Version::leer(texto.strip_prefix("exe ")?).ok()
}

/// La operación de las pruebas: de 5.0.0 a 5.1.0 con el contenido `nuevo`.
pub(super) fn op(nuevo: &str) -> Operacion {
    Operacion::nueva(v("5.0.0"), huella(ANTERIOR), v("5.1.0"), huella(nuevo)).unwrap()
}

pub(super) struct Banco {
    /// El cerrojo de la instalación de prueba (las operaciones que mutan lo exigen). Se declara
    /// antes que la carpeta para soltarse antes de borrarla.
    pub(super) testigo: Testigo,
    // Se guarda para que la carpeta viva (y se borre) con el banco.
    _carpeta: Carpeta,
    pub(super) bin: Bin,
    pub(super) ruta_diario: PathBuf,
}

impl Banco {
    /// `bin/engram.exe` = [`ANTERIOR`], el nuevo `nuevo` en su sitio, el desconocido 4.9.0, el
    /// previo si se pide, y el diario en `preparando`.
    pub(super) fn preparado(nuevo: &str, con_previo: bool) -> Banco {
        let carpeta = Carpeta::nueva();
        let bin = Bin::de_ejecutable(&carpeta.fichero("bin").join("engram.exe")).unwrap();
        std::fs::create_dir_all(bin.carpeta()).unwrap();
        std::fs::create_dir_all(carpeta.fichero("data")).unwrap();
        let ruta_diario = diario_ruta(carpeta.ruta());
        let b = Banco {
            testigo: crate::actualizador::cerrojo::tomar(&carpeta.fichero("data")).unwrap(),
            _carpeta: carpeta,
            bin,
            ruta_diario,
        };
        b.poner(Fichero::Ejecutable, ANTERIOR);
        b.poner(Fichero::Nuevo(v("5.1.0")), nuevo);
        b.poner(Fichero::Conservado(v("4.9.0")), DESCONOCIDO);
        if con_previo {
            b.poner(Fichero::Conservado(v("5.0.0")), PREVIO);
        }
        let mut d = Diario::vacio();
        d.anotar(&b.ruta_diario, Fase::Preparando(op(nuevo)))
            .unwrap();
        b
    }

    /// Como [`Banco::preparado`] y con la colocación ya hecha (diario en `colocado`).
    pub(super) fn colocado(nuevo: &str, estrategia: Estrategia) -> Banco {
        let b = Banco::preparado(nuevo, false);
        let mut d = b.diario();
        let pasos = planificar_colocar(&b.bin, &d, estrategia).unwrap();
        ejecutar(&b.bin, Some((&mut d, &b.ruta_diario)), &pasos).unwrap();
        b
    }

    pub(super) fn poner(&self, f: Fichero, contenido: &str) {
        std::fs::write(self.bin.ruta(f), contenido).unwrap();
    }

    /// El diario en disco (debe ser válido).
    pub(super) fn diario(&self) -> Diario {
        match Diario::abrir(&self.ruta_diario) {
            Lectura::Valido(d) => d,
            otra => panic!("diario no válido: {otra:?}"),
        }
    }

    /// Nombre → contenido de todo `bin/`, más el diario.
    pub(super) fn foto(&self) -> BTreeMap<String, String> {
        let mut foto: BTreeMap<String, String> = std::fs::read_dir(self.bin.carpeta())
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                (
                    e.file_name().to_string_lossy().into_owned(),
                    std::fs::read_to_string(e.path()).unwrap(),
                )
            })
            .collect();
        foto.insert(
            "<diario>".into(),
            std::fs::read_to_string(&self.ruta_diario).unwrap_or_default(),
        );
        foto
    }

    /// Contenido de `bin/engram`, si existe.
    pub(super) fn ejecutable(&self) -> Option<String> {
        std::fs::read_to_string(self.bin.ejecutable()).ok()
    }

    /// ¿Hay algún fichero en `bin/` con este contenido?
    pub(super) fn hay(&self, contenido: &str) -> bool {
        self.foto().values().any(|c| c == contenido)
    }
}

fn diario_ruta(raiz: &Path) -> PathBuf {
    crate::actualizador::diario::ruta_en(&raiz.join("data"))
}
