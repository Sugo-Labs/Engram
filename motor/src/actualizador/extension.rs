//! `engram actualizar --extension`: bajar la VSIX de la extensión de VS Code de la release que
//! corresponde al motor, verificada. La extensión del editor no verifica nada: recibe de aquí una
//! ruta ya comprobada (firma Ed25519 del manifiesto, huella y longitud del fichero).
//!
//! Ni un camino de descarga ni uno de verificación nuevos: consulta con [`Canal::consultar_version`]
//! (la única puerta de red; verifica la firma y la forma canónica) y baja con
//! [`Canal::bajar_extension`] (la misma secuencia que el ejecutable). Esto solo decide QUÉ versión
//! se pide, QUÉ activo es el de esta plataforma y cómo se clasifica el desenlace.
//!
//! Siempre se pide una versión CONCRETA, nunca «la última»: por defecto la del propio ejecutable en
//! marcha (la extensión debe quedar igual que el motor aunque ya haya una release más nueva; para
//! esa, primero se actualiza el motor), o la que pida `--version`. El manifiesto firmado tiene que
//! declarar exactamente esa versión.
//!
//! No toma el cerrojo de la instalación ni escribe la caché de comprobación: no muta nada del
//! producto, solo deja un fichero en una carpeta de descargas (con parcial y renombrado atómico).
//!
//! Clasificación del desenlace ([`DesenlaceExtension::codigo`]): 0 descargada (también si ya
//! estaba y casa con la huella) · 3 no se tocó nada porque no hay VSIX que bajar (la release no la
//! trae para esta plataforma, la release pedida no existe o este ejecutable es de una plataforma
//! sin objetivo) · 5 no se pudo (red, firma, huella, longitud o cualquier otro fallo).
//!
//! Puerta pública: [`bajar`], [`bajar_del_proceso`], [`DesenlaceExtension`], [`Descargada`].

use super::canal::{Canal, ErrorCanal};
use super::llavero::Llavero;
use super::manifiesto::NOMBRE_MANIFIESTO;
use super::objetivo::Objetivo;
use super::version::Version;
use crate::cifra::Huella;
use crate::config::Config;
use crate::red::http::Opciones;
use std::path::{Path, PathBuf};

/// Código de salida de «no se tocó nada».
const SIN_TOCAR: i32 = 3;
/// Código de salida de «no se pudo».
const NO_SE_PUDO: i32 = 5;

/// La VSIX ya en disco y verificada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Descargada {
    /// Versión de la release (la de la VSIX).
    pub version: Version,
    /// Ruta ABSOLUTA del fichero.
    pub ruta: PathBuf,
    /// SHA-256 que declara el manifiesto firmado (y que el fichero cumple).
    pub sha256: Huella,
    /// Tamaño que declara el manifiesto firmado (y que el fichero cumple).
    pub bytes: u64,
}

/// Cómo terminó una descarga de la VSIX. Cada desenlace tiene un código de salida fijo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DesenlaceExtension {
    /// La VSIX está en `ruta`, verificada.
    Descargada(Descargada),
    /// No hay VSIX que bajar para esta petición; nada se ha descargado.
    SinTocar(String),
    /// Falló algo (red, firma, huella, longitud...); no queda un fichero dudoso en su sitio.
    NoSePudo(String),
}

impl DesenlaceExtension {
    /// Código de salida: 0 descargada · 3 sin tocar · 5 no se pudo.
    pub fn codigo(&self) -> i32 {
        match self {
            Self::Descargada(_) => 0,
            Self::SinTocar(_) => SIN_TOCAR,
            Self::NoSePudo(_) => NO_SE_PUDO,
        }
    }
}

/// Baja a `carpeta` la VSIX de `objetivo` de la release `version`, verificada contra `llavero`.
/// `objetivo` es `None` si este ejecutable es de una plataforma sin tabla ([`Objetivo::actual`]).
pub fn bajar(
    canal: &Canal,
    llavero: &Llavero,
    opciones: &Opciones,
    version: Version,
    objetivo: Option<Objetivo>,
    carpeta: &Path,
) -> DesenlaceExtension {
    let Some(objetivo) = objetivo else {
        return DesenlaceExtension::SinTocar(
            "este ejecutable es de una plataforma para la que no se publica extensión".to_string(),
        );
    };
    let verificado = match canal.consultar_version(version, llavero, opciones) {
        Ok(v) => v,
        Err(e) => return clasificar(e, version),
    };
    let activo = match verificado.manifiesto().extension_para(objetivo) {
        Ok(a) => a,
        Err(e) => return DesenlaceExtension::SinTocar(e.to_string()),
    };
    // La ruta se da ABSOLUTA: quien la recibe (la extensión del editor) la usa desde otro
    // directorio de trabajo. Si el sistema no puede absolutizarla se deja como vino.
    let carpeta = std::path::absolute(carpeta).unwrap_or_else(|_| carpeta.to_path_buf());
    let ruta = carpeta.join(activo.nombre.como_texto());
    match canal.bajar_extension(&verificado, objetivo, &ruta, &mut |_| {}, opciones) {
        Ok(_) => DesenlaceExtension::Descargada(Descargada {
            version: verificado.manifiesto().version(),
            ruta,
            sha256: activo.sha256,
            bytes: activo.bytes,
        }),
        Err(e) => clasificar(e, version),
    }
}

/// Como [`bajar`] con el canal, el llavero y las opciones de red DEL PROCESO (en un ejecutable de
/// producto, siempre los de producción) y el objetivo de este ejecutable.
pub fn bajar_del_proceso(config: &Config, version: Version, carpeta: &Path) -> DesenlaceExtension {
    let canal = match Canal::del_proceso(config) {
        Ok(c) => c,
        Err(e) => return DesenlaceExtension::NoSePudo(e.to_string()),
    };
    let llavero = match Llavero::del_proceso(config) {
        Ok(l) => l,
        Err(e) => return DesenlaceExtension::NoSePudo(e.to_string()),
    };
    bajar(
        &canal,
        &llavero,
        &Opciones::default(),
        version,
        Objetivo::actual(),
        carpeta,
    )
}

/// Un fallo del canal a su desenlace. `match` exhaustivo: una variante nueva de [`ErrorCanal`]
/// obliga a decidir aquí si es «no hay nada que bajar» (3) o «no se pudo» (5).
///
/// Solo son 3 las ausencias que no son un fallo: que el manifiesto de la release pedida no exista
/// (404: esa versión no está publicada) y que la release no traiga VSIX para este objetivo. Un 404
/// de cualquier otro fichero (la firma, la VSIX) es una release a medio publicar: 5.
fn clasificar(e: ErrorCanal, version: Version) -> DesenlaceExtension {
    let texto = e.to_string();
    match e {
        ErrorCanal::Estado {
            fichero: NOMBRE_MANIFIESTO,
            estado: 404,
        } => DesenlaceExtension::SinTocar(format!(
            "la release v{version} no está publicada ({texto})"
        )),
        ErrorCanal::SinActivo(_) => DesenlaceExtension::SinTocar(texto),
        ErrorCanal::BaseNoAdmisible { .. }
        | ErrorCanal::Url(_)
        | ErrorCanal::Red { .. }
        | ErrorCanal::Estado { .. }
        | ErrorCanal::Verificacion(_)
        | ErrorCanal::Descarga(_)
        | ErrorCanal::VersionDistinta { .. }
        | ErrorCanal::LongitudDistinta { .. } => DesenlaceExtension::NoSePudo(texto),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::actualizador::pruebas_canal::{
        canal_en, llavero, opciones, puerto_caido, release, release_con_vsix, servir, Temporal,
        OBJETIVO,
    };
    use crate::red::descarga::pruebas::{respuesta, servidor};

    fn v(t: &str) -> Version {
        Version::leer(t).unwrap()
    }

    fn pedir(
        puerto: u16,
        version: &str,
        objetivo: Option<Objetivo>,
        carpeta: &Path,
    ) -> DesenlaceExtension {
        bajar(
            &canal_en(puerto),
            &llavero(1),
            &opciones(),
            v(version),
            objetivo,
            carpeta,
        )
    }

    #[test]
    fn release_buena_descarga_y_cuenta_lo_que_declara_el_manifiesto() {
        let t = Temporal::nueva("ext-buena");
        let contenido = vec![7u8; 2500];
        let r = release_con_vsix("5.1.0", 64, &contenido);
        let (p, h) = servir(&r, 2 + 1);
        let carpeta = t.0.join("descargas");
        let d = pedir(p, "5.1.0", Some(OBJETIVO), &carpeta);
        h.join().unwrap();
        let DesenlaceExtension::Descargada(bajada) = &d else {
            panic!("{d:?}")
        };
        assert_eq!(d.codigo(), 0);
        assert_eq!(bajada.version, v("5.1.0"));
        assert_eq!(bajada.bytes, 2500);
        assert_eq!(bajada.sha256, Huella::de_contenido(&contenido));
        assert!(bajada.ruta.is_absolute(), "{:?}", bajada.ruta);
        assert!(bajada.ruta.ends_with(r.nombre_vsix()));
        assert_eq!(std::fs::read(&bajada.ruta).unwrap(), contenido);
        // Ya presente y con su huella: de nuevo 0 y sin abrir la red (el manifiesto sí se pide,
        // de modo que se sirve en otro servidor que solo contesta a eso).
        let (p, h) = servir(&r, 2);
        let d = pedir(p, "5.1.0", Some(OBJETIVO), &carpeta);
        h.join().unwrap();
        assert!(matches!(d, DesenlaceExtension::Descargada(_)), "{d:?}");
    }

    #[test]
    fn vsix_alterada_es_5_y_no_deja_fichero() {
        let t = Temporal::nueva("ext-alterada");
        let contenido = vec![7u8; 2500];
        let r = release_con_vsix("5.1.0", 64, &contenido);
        let mut falsa = r.clone();
        if let Some(c) = falsa.vsix.as_mut() {
            c[100] ^= 1;
        }
        let (p, h) = servir(&falsa, 3);
        let carpeta = t.0.join("descargas");
        let d = pedir(p, "5.1.0", Some(OBJETIVO), &carpeta);
        h.join().unwrap();
        assert!(matches!(d, DesenlaceExtension::NoSePudo(_)), "{d:?}");
        assert_eq!(d.codigo(), 5);
        assert!(!carpeta.join(r.nombre_vsix()).exists());
    }

    #[test]
    fn release_sin_vsix_para_la_plataforma_es_3() {
        let t = Temporal::nueva("ext-sin");
        // La release trae ejecutable pero ninguna VSIX.
        let r = release("5.1.0", 64);
        let (p, h) = servir(&r, 2);
        let d = pedir(p, "5.1.0", Some(OBJETIVO), &t.0);
        h.join().unwrap();
        let DesenlaceExtension::SinTocar(m) = &d else {
            panic!("{d:?}")
        };
        assert_eq!(d.codigo(), 3);
        assert!(m.contains("win32-x64"), "{m}");
        // Una VSIX de OTRO objetivo no sirve a este.
        let r = release_con_vsix("5.1.0", 64, b"vsix");
        let (p, h) = servir(&r, 2);
        let d = pedir(p, "5.1.0", Some(Objetivo::MacosX86_64), &t.0);
        h.join().unwrap();
        assert_eq!(d.codigo(), 3, "{d:?}");
        // Y un ejecutable de plataforma sin objetivo ni abre la red (puerto caído).
        let d = pedir(puerto_caido(), "5.1.0", None, &t.0);
        assert_eq!(d.codigo(), 3, "{d:?}");
    }

    #[test]
    fn firma_ajena_es_5_sin_bajar_la_vsix() {
        let t = Temporal::nueva("ext-ajena");
        let r = release_con_vsix("5.1.0", 64, b"vsix");
        let (p, h) = servir(&r, 2);
        let d = bajar(
            &canal_en(p),
            &llavero(2),
            &opciones(),
            v("5.1.0"),
            Some(OBJETIVO),
            &t.0,
        );
        h.join().unwrap();
        assert!(matches!(d, DesenlaceExtension::NoSePudo(_)), "{d:?}");
        assert!(!t.0.join(r.nombre_vsix()).exists());
    }

    #[test]
    fn version_inexistente_es_3_y_version_declarada_distinta_es_5() {
        let t = Temporal::nueva("ext-version");
        // 404 del manifiesto: esa release no existe.
        let (p, h) = servidor(1, |_, _| {
            respuesta("404 Not Found", "Content-Length: 0\r\n", b"")
        });
        let d = pedir(p, "9.9.9", Some(OBJETIVO), &t.0);
        h.join().unwrap();
        let DesenlaceExtension::SinTocar(m) = &d else {
            panic!("{d:?}")
        };
        assert!(m.contains("9.9.9"), "{m}");
        // Un 404 de la firma o un fallo de red son una release rota, no una ausencia.
        let r = release_con_vsix("5.1.0", 64, b"vsix");
        let (p, h) = servidor(2, move |n, _| {
            if n == 0 {
                respuesta(
                    "200 OK",
                    &format!("Content-Length: {}\r\n", r.manifiesto.len()),
                    r.manifiesto.as_bytes(),
                )
            } else {
                respuesta("404 Not Found", "Content-Length: 0\r\n", b"")
            }
        });
        let d = pedir(p, "5.1.0", Some(OBJETIVO), &t.0);
        h.join().unwrap();
        assert_eq!(d.codigo(), 5, "{d:?}");
        let d = pedir(puerto_caido(), "5.1.0", Some(OBJETIVO), &t.0);
        assert_eq!(d.codigo(), 5, "{d:?}");
        // Pedir 5.2.0 y recibir un manifiesto firmado que declara 5.1.0 no se acepta.
        let r = release_con_vsix("5.1.0", 64, b"vsix");
        let (p, h) = servidor(2, move |_, cabeza| {
            let ruta = cabeza.split_whitespace().nth(1).unwrap_or("");
            let cuerpo = if ruta.ends_with("manifiesto.json") {
                r.manifiesto.clone()
            } else {
                r.firma.clone()
            };
            respuesta(
                "200 OK",
                &format!("Content-Length: {}\r\n", cuerpo.len()),
                cuerpo.as_bytes(),
            )
        });
        let d = pedir(p, "5.2.0", Some(OBJETIVO), &t.0);
        h.join().unwrap();
        let DesenlaceExtension::NoSePudo(m) = &d else {
            panic!("{d:?}")
        };
        assert!(m.contains("5.2.0") && m.contains("5.1.0"), "{m}");
    }

    #[test]
    fn llavero_vacio_es_5_y_sin_abrir_la_red() {
        let t = Temporal::nueva("ext-vacio");
        let vacio = Llavero::de_prueba(None, None).unwrap();
        let d = bajar(
            &canal_en(puerto_caido()),
            &vacio,
            &opciones(),
            v("5.1.0"),
            Some(OBJETIVO),
            &t.0,
        );
        assert_eq!(d.codigo(), 5, "{d:?}");
    }
}
