//! Lado del PUBLICADOR (emisión): de una carpeta con los ficheros de una release construidos a un
//! [`Manifiesto`] válido. Recorre la carpeta, calcula tamaño y huella de cada fichero (la huella la
//! calcula [`Huella`]; aquí no se recalcula), exige que cada nombre sea el que fija
//! [`Objetivo`] y deja la construcción y todas sus reglas a [`Manifiesto::con_extensiones`]. Lo usa
//! la herramienta interna `emitir_manifiesto` (ejemplo del motor), que solo pone entrada y salida;
//! el producto no lo llama. Firmar lo emitido es de [`super::publicacion`].
//!
//! Qué admite la carpeta, todo con error y SIN escribir nada (esta función no escribe: devuelve el
//! manifiesto y quien llama decide dónde ponerlo):
//! - Solo ficheros regulares cuyo nombre sea el canónico de un objetivo conocido para la versión
//!   dada: `Objetivo::artefacto` (el ejecutable) o `Objetivo::vsix` (la extensión). Cualquier otra
//!   cosa (un fichero de otra versión, un subdirectorio, un nombre mal escrito) es un error: se
//!   publicaría un manifiesto que no cubre lo que hay en la release, o un fichero se quedaría fuera
//!   sin que nadie lo notara. Se exceptúan el manifiesto y su firma de una emisión anterior, que se
//!   vuelven a escribir.
//! - Un objetivo «declarado» es el que trae al menos uno de sus dos ficheros. Si le falta el otro
//!   es un error: la VSIX de un objetivo lleva dentro el ejecutable de ese objetivo (una release
//!   con una sin el otro dejaría a esa plataforma sin camino de instalación o de actualización).
//! - Una carpeta sin ningún fichero de objetivo no emite nada (`SinActivos`, del manifiesto).
//!
//! Puerta pública: [`DatosDeRelease`], [`emitir`], [`ErrorEmision`].

use super::manifiesto::{Activo, ErrorManifiesto, Manifiesto, NOMBRE_FIRMA, NOMBRE_MANIFIESTO};
use super::objetivo::{NombreArtefacto, Objetivo};
use super::version::Version;
use crate::cifra::Huella;
use std::collections::HashSet;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

/// Lo que el manifiesto dice de la release y que NO sale de los ficheros. Datos planos: cada campo
/// lo valida [`Manifiesto::con_extensiones`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DatosDeRelease {
    /// Versión de la release: la del motor y la de la extensión (una sola para todo).
    pub version: Version,
    /// `user_version` de la base con la que trabaja esta release.
    pub esquema: u32,
    /// Número de protocolo del demonio de esta release.
    pub proto: u32,
    /// Instante de emisión, en milisegundos de época UTC.
    pub emitido_ms: i64,
}

/// Por qué no se puede emitir el manifiesto de una carpeta.
#[derive(Debug)]
pub enum ErrorEmision {
    /// No se pudo leer la carpeta.
    Carpeta {
        /// La carpeta.
        ruta: PathBuf,
        /// Causa.
        causa: io::Error,
    },
    /// Hay en la carpeta algo que no es un fichero regular con un nombre de la tabla.
    FueraDeLaTabla {
        /// Nombre encontrado (con los caracteres no UTF-8 sustituidos).
        nombre: String,
    },
    /// Un objetivo declarado por uno de sus ficheros no trae el otro.
    Falta {
        /// Nombre del fichero que falta.
        nombre: String,
    },
    /// No se pudo leer un fichero para medirlo.
    Fichero {
        /// El fichero.
        ruta: PathBuf,
        /// Causa.
        causa: io::Error,
    },
    /// Los ficheros no forman un manifiesto válido (sin ejecutables, tamaño 0, fecha...).
    Manifiesto(ErrorManifiesto),
}

impl fmt::Display for ErrorEmision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Carpeta { ruta, causa } => {
                write!(f, "no se pudo leer la carpeta {}: {causa}", ruta.display())
            }
            Self::FueraDeLaTabla { nombre } => write!(
                f,
                "«{nombre}» no es un fichero de esta release: solo se admiten los ejecutables y las \
                 VSIX con su nombre canónico"
            ),
            Self::Falta { nombre } => write!(
                f,
                "falta «{nombre}»: cada objetivo publicado lleva su ejecutable y su VSIX"
            ),
            Self::Fichero { ruta, causa } => {
                write!(f, "no se pudo leer {}: {causa}", ruta.display())
            }
            Self::Manifiesto(e) => write!(f, "los ficheros no forman un manifiesto válido: {e}"),
        }
    }
}

impl std::error::Error for ErrorEmision {}

/// Los ficheros que un objetivo puede traer en una release de `version`, con su nombre.
struct Esperados {
    objetivo: Objetivo,
    ejecutable: NombreArtefacto,
    vsix: NombreArtefacto,
}

/// Construye el manifiesto de la release cuyos ficheros están en `carpeta`.
///
/// # Errors
/// [`ErrorEmision`]; ninguno deja nada escrito (esta función no escribe).
pub fn emitir(carpeta: &Path, datos: &DatosDeRelease) -> Result<Manifiesto, ErrorEmision> {
    let esperados: Vec<Esperados> = Objetivo::TODOS
        .iter()
        .map(|o| Esperados {
            objetivo: *o,
            ejecutable: o.artefacto(&datos.version),
            vsix: o.vsix(&datos.version),
        })
        .collect();
    let presentes = nombres_de(carpeta)?;
    // Cada nombre presente tiene que ser de la tabla ANTES de medir nada: un fichero ajeno no debe
    // costar el cálculo de la huella de uno grande.
    let de_la_tabla: HashSet<&str> = esperados
        .iter()
        .flat_map(|e| [e.ejecutable.como_texto(), e.vsix.como_texto()])
        .collect();
    if let Some(ajeno) = presentes.iter().find(|n| !de_la_tabla.contains(n.as_str())) {
        return Err(ErrorEmision::FueraDeLaTabla {
            nombre: ajeno.clone(),
        });
    }
    let mut ejecutables = Vec::new();
    let mut extensiones = Vec::new();
    for e in &esperados {
        let (hay_ejecutable, hay_vsix) = (
            presentes.contains(e.ejecutable.como_texto()),
            presentes.contains(e.vsix.como_texto()),
        );
        let falta = |nombre: &NombreArtefacto| ErrorEmision::Falta {
            nombre: nombre.to_string(),
        };
        match (hay_ejecutable, hay_vsix) {
            (false, false) => continue,
            (true, false) => return Err(falta(&e.vsix)),
            (false, true) => return Err(falta(&e.ejecutable)),
            (true, true) => {}
        }
        ejecutables.push(medir(carpeta, e.objetivo, &e.ejecutable)?);
        extensiones.push(medir(carpeta, e.objetivo, &e.vsix)?);
    }
    Manifiesto::con_extensiones(
        datos.version,
        datos.esquema,
        datos.proto,
        datos.emitido_ms,
        ejecutables,
        extensiones,
    )
    .map_err(ErrorEmision::Manifiesto)
}

/// Los nombres de los ficheros de la carpeta, sin el manifiesto ni la firma de una emisión previa.
/// Un subdirectorio o un enlace es un error.
fn nombres_de(carpeta: &Path) -> Result<HashSet<String>, ErrorEmision> {
    let error = |causa| ErrorEmision::Carpeta {
        ruta: carpeta.to_path_buf(),
        causa,
    };
    let mut nombres = HashSet::new();
    for entrada in std::fs::read_dir(carpeta).map_err(error)? {
        let entrada = entrada.map_err(error)?;
        let nombre = entrada.file_name().to_string_lossy().into_owned();
        if nombre == NOMBRE_MANIFIESTO || nombre == NOMBRE_FIRMA {
            continue;
        }
        // Un subdirectorio o un enlace con un nombre de la tabla no es el fichero que el nombre
        // promete: se rechaza ya, antes de que `medir` lo siga. Un nombre no UTF-8 queda con
        // caracteres sustituidos, que nunca casan con la tabla (ASCII).
        if !entrada.file_type().map_err(error)?.is_file() {
            return Err(ErrorEmision::FueraDeLaTabla { nombre });
        }
        nombres.insert(nombre);
    }
    Ok(nombres)
}

/// Tamaño y huella de un fichero ya validado por nombre.
fn medir(
    carpeta: &Path,
    objetivo: Objetivo,
    nombre: &NombreArtefacto,
) -> Result<Activo, ErrorEmision> {
    let ruta = carpeta.join(nombre.como_texto());
    let error = |causa| ErrorEmision::Fichero {
        ruta: ruta.clone(),
        causa,
    };
    let bytes = std::fs::metadata(&ruta).map_err(error)?.len();
    let sha256 = Huella::de_fichero(&ruta).map_err(error)?;
    Ok(Activo {
        objetivo,
        nombre: nombre.clone(),
        bytes,
        sha256,
    })
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::actualizador::manifiesto::Manifiesto;
    use crate::actualizador::pruebas_canal::{clave, llavero, Temporal};
    use crate::actualizador::publicacion::firmar_manifiesto;

    const V: Version = Version::nueva(5, 0, 0);

    fn datos() -> DatosDeRelease {
        DatosDeRelease {
            version: V,
            esquema: 2,
            proto: 1,
            emitido_ms: 1_796_551_200_000,
        }
    }

    /// Escribe el ejecutable y la VSIX de `o`, con contenidos que dependen del objetivo.
    fn poner_objetivo(t: &Temporal, o: Objetivo) {
        std::fs::write(
            t.0.join(o.artefacto(&V).to_string()),
            format!("exe {}", o.tripleta()),
        )
        .unwrap();
        std::fs::write(
            t.0.join(o.vsix(&V).to_string()),
            format!("vsix {}", o.destino_vsix()),
        )
        .unwrap();
    }

    fn carpeta_con(nombre: &str, objetivos: &[Objetivo]) -> Temporal {
        let t = Temporal::nueva(nombre);
        for o in objetivos {
            poner_objetivo(&t, *o);
        }
        t
    }

    /// Lo emitido lo firma `firmar_manifiesto` y lo acepta `verificar` con el llavero de prueba:
    /// el emisor y el firmador hablan el mismo formato, y los bytes y huellas son los de los ficheros.
    #[test]
    fn ida_y_vuelta_con_firma_y_verificacion() {
        let t = carpeta_con(
            "emision-buena",
            &[Objetivo::WindowsX86_64, Objetivo::LinuxX86_64],
        );
        // Las huellas de un fichero y de un contenido coinciden: no hay otro calculador.
        let m = emitir(&t.0, &datos()).unwrap();
        assert_eq!((m.activos().len(), m.extensiones().len()), (2, 2));
        let w = m.activo_para(Objetivo::WindowsX86_64).unwrap();
        assert_eq!(w.bytes, "exe x86_64-pc-windows-msvc".len() as u64);
        assert_eq!(
            w.sha256,
            Huella::de_contenido(b"exe x86_64-pc-windows-msvc")
        );
        let x = m.extension_para(Objetivo::LinuxX86_64).unwrap();
        assert_eq!(x.sha256, Huella::de_contenido(b"vsix linux-x64"));
        // El manifiesto es el que se escribe, se firma y se verifica.
        let texto = m.a_texto().unwrap();
        let firma = firmar_manifiesto(texto.as_bytes(), &clave(1), &llavero(1)).unwrap();
        let verificado =
            Manifiesto::verificar(texto.as_bytes(), firma.as_bytes(), &llavero(1)).unwrap();
        assert_eq!(verificado.manifiesto(), &m);
        // Y no se ha escrito nada en la carpeta.
        assert!(!t.0.join(NOMBRE_MANIFIESTO).exists());
    }

    #[test]
    fn los_cinco_objetivos_y_el_orden_de_la_tabla() {
        let t = carpeta_con("emision-cinco", &Objetivo::TODOS);
        let m = emitir(&t.0, &datos()).unwrap();
        let objetivos: Vec<Objetivo> = m.activos().iter().map(|a| a.objetivo).collect();
        assert_eq!(objetivos, Objetivo::TODOS);
        let objetivos: Vec<Objetivo> = m.extensiones().iter().map(|a| a.objetivo).collect();
        assert_eq!(objetivos, Objetivo::TODOS);
    }

    /// Re-emitir sobre una carpeta que ya lleva el manifiesto y la firma de antes los ignora.
    #[test]
    fn el_manifiesto_y_la_firma_previos_no_estorban() {
        let t = carpeta_con("emision-reemitir", &[Objetivo::LinuxX86_64]);
        std::fs::write(t.0.join(NOMBRE_MANIFIESTO), b"viejo").unwrap();
        std::fs::write(t.0.join(NOMBRE_FIRMA), b"vieja").unwrap();
        assert!(emitir(&t.0, &datos()).is_ok());
    }

    #[test]
    fn falta_el_otro_fichero_de_un_objetivo_declarado() {
        let t = carpeta_con("emision-falta", &[Objetivo::WindowsX86_64]);
        std::fs::remove_file(t.0.join(Objetivo::WindowsX86_64.vsix(&V).to_string())).unwrap();
        match emitir(&t.0, &datos()) {
            Err(ErrorEmision::Falta { nombre }) => {
                assert_eq!(nombre, "sugo-engram-win32-x64-5.0.0.vsix");
            }
            otro => panic!("{otro:?}"),
        }
        poner_objetivo(&t, Objetivo::WindowsX86_64);
        std::fs::remove_file(t.0.join(Objetivo::WindowsX86_64.artefacto(&V).to_string())).unwrap();
        match emitir(&t.0, &datos()) {
            Err(ErrorEmision::Falta { nombre }) => {
                assert_eq!(nombre, "engram-5.0.0-x86_64-pc-windows-msvc.exe");
            }
            otro => panic!("{otro:?}"),
        }
    }

    #[test]
    fn un_nombre_fuera_de_la_tabla_se_rechaza() {
        for ajeno in [
            // Otra versión, otro destino, una errata y un fichero cualquiera.
            "sugo-engram-linux-x64-4.9.0.vsix",
            "sugo-engram-linux-riscv-5.0.0.vsix",
            "engram-5.0.0-x86_64-unknown-linux-gnu.exe",
            "LEEME.txt",
        ] {
            let t = carpeta_con("emision-ajeno", &[Objetivo::LinuxX86_64]);
            std::fs::write(t.0.join(ajeno), b"x").unwrap();
            match emitir(&t.0, &datos()) {
                Err(ErrorEmision::FueraDeLaTabla { nombre }) => assert_eq!(nombre, ajeno),
                otro => panic!("{ajeno}: {otro:?}"),
            }
        }
        // Un subdirectorio tampoco es un fichero de la release, ni siquiera con un nombre bueno.
        let t = carpeta_con("emision-subcarpeta", &[Objetivo::LinuxX86_64]);
        std::fs::create_dir(t.0.join("engram-5.0.0-aarch64-apple-darwin")).unwrap();
        assert!(matches!(
            emitir(&t.0, &datos()),
            Err(ErrorEmision::FueraDeLaTabla { .. })
        ));
    }

    #[test]
    fn carpeta_vacia_inexistente_y_fichero_vacio() {
        let t = Temporal::nueva("emision-vacia");
        assert!(matches!(
            emitir(&t.0, &datos()),
            Err(ErrorEmision::Manifiesto(ErrorManifiesto::SinActivos))
        ));
        assert!(matches!(
            emitir(&t.0.join("no-existe"), &datos()),
            Err(ErrorEmision::Carpeta { .. })
        ));
        // Un fichero de 0 bytes no es un artefacto: lo dice el manifiesto, no se re-implementa.
        let t = carpeta_con("emision-cero", &[Objetivo::LinuxX86_64]);
        std::fs::write(t.0.join(Objetivo::LinuxX86_64.vsix(&V).to_string()), b"").unwrap();
        assert!(matches!(
            emitir(&t.0, &datos()),
            Err(ErrorEmision::Manifiesto(
                ErrorManifiesto::TamanoFueraDeTope { bytes: 0, .. }
            ))
        ));
    }

    /// La fecha no representable la rechaza el manifiesto (un solo dueño de esa regla).
    #[test]
    fn la_fecha_la_valida_el_manifiesto() {
        let t = carpeta_con("emision-fecha", &[Objetivo::LinuxX86_64]);
        let d = DatosDeRelease {
            emitido_ms: i64::MAX,
            ..datos()
        };
        assert!(matches!(
            emitir(&t.0, &d),
            Err(ErrorEmision::Manifiesto(ErrorManifiesto::FechaInvalida))
        ));
    }
}
