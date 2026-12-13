// Código de prueba: un pánico ES el fallo del test. clippy.toml solo exime a las `#[test]`, no a sus ayudantes.
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]

//! `engram actualizar --extension` como PROCESO aislado: una instalación fabricada en un cajón
//! temporal (`<raíz>/bin/engram` = copia del ejecutable de la prueba, con su marcador), un canal
//! de releases servido por un servidor HTTP LOCAL y una release FIRMADA de verdad con una clave de
//! pruebas que el proceso acepta por la característica `canal-de-pruebas` (el producto no la
//! activa y su llavero no cambia). Ninguna prueba sale a la red real.
//!
//! Cubre el contrato de la orden: código 0 con la VSIX verificada en disco (y el JSON de la
//! extensión), 3 si no hay VSIX que bajar (release sin ella o versión inexistente) y 5 si no se
//! pudo (VSIX alterada, firma ajena, llavero vacío); y que no toma cerrojo, no escribe la caché de
//! comprobación ni deja un fichero dudoso.

#[path = "../../motor/tests/comun/mod.rs"]
mod comun;

use comun::cajon::Cajon;
use comun::canal_local::Servidor;
use engram_motor::actualizador::manifiesto::{Activo, Manifiesto, NOMBRE_FIRMA, NOMBRE_MANIFIESTO};
use engram_motor::actualizador::{FirmaPublicada, Objetivo, Version};
use engram_motor::cifra::{hex_codificar, ClavePrivadaEd25519, Huella};
use engram_motor::json::{leer, Valor};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Output;

const EXE: &str = env!("CARGO_BIN_EXE_engram");
/// Semilla de la clave de pruebas que el proceso acepta.
const SEMILLA: [u8; 32] = [7; 32];
/// Semilla de una clave que el proceso NO conoce.
const SEMILLA_AJENA: [u8; 32] = [9; 32];

/// Cómo se publica la release de la prueba.
struct Release<'a> {
    version: &'a str,
    /// Contenido de la VSIX que figura en el manifiesto (su huella y su tamaño).
    vsix: &'a [u8],
    /// Contenido que SIRVE el servidor para la VSIX (distinto del anterior = alterada).
    servida: &'a [u8],
    /// ¿El manifiesto trae VSIX para este objetivo?
    con_vsix: bool,
    semilla: [u8; 32],
}

impl<'a> Release<'a> {
    fn buena(version: &'a str, vsix: &'a [u8]) -> Release<'a> {
        Release {
            version,
            vsix,
            servida: vsix,
            con_vsix: true,
            semilla: SEMILLA,
        }
    }

    /// Las rutas de la release en SU carpeta de versión (la que pide `consultar_version`).
    fn rutas(&self) -> HashMap<String, Vec<u8>> {
        let v = Version::leer(self.version).unwrap();
        let objetivo = Objetivo::actual().unwrap();
        let ejecutable = Activo {
            objetivo,
            nombre: objetivo.artefacto(&v),
            bytes: 10,
            sha256: Huella::de_contenido(b"ejecutable"),
        };
        let extensiones = if self.con_vsix {
            vec![Activo {
                objetivo,
                nombre: objetivo.vsix(&v),
                bytes: self.vsix.len() as u64,
                sha256: Huella::de_contenido(self.vsix),
            }]
        } else {
            Vec::new()
        };
        let manifiesto = Manifiesto::con_extensiones(
            v,
            2,
            1,
            engram_motor::compat_js::ahora_ms(),
            vec![ejecutable],
            extensiones,
        )
        .unwrap()
        .a_texto()
        .unwrap();
        let clave = ClavePrivadaEd25519::desde_semilla(self.semilla);
        let firma = FirmaPublicada::firmar(manifiesto.as_bytes(), &clave).a_texto();
        let carpeta = format!("/download/v{v}");
        let mut rutas = HashMap::new();
        rutas.insert(
            format!("{carpeta}/{NOMBRE_MANIFIESTO}"),
            manifiesto.into_bytes(),
        );
        rutas.insert(format!("{carpeta}/{NOMBRE_FIRMA}"), firma.into_bytes());
        rutas.insert(
            format!("{carpeta}/{}", objetivo.vsix(&v)),
            self.servida.to_vec(),
        );
        rutas
    }
}

/// Una instalación en un cajón y su canal local.
struct Banco {
    cajon: Cajon,
    exe: PathBuf,
    servidor: Servidor,
}

impl Banco {
    fn nuevo(nombre: &str) -> Banco {
        let cajon = Cajon::nuevo(nombre);
        let exe = cajon.instalar(EXE);
        Banco {
            cajon,
            exe,
            servidor: Servidor::nuevo(),
        }
    }

    /// La versión del ejecutable de la prueba: la que pide `--extension` si no se le dice otra.
    fn version(&self) -> String {
        Version::del_ejecutable().unwrap().to_string()
    }

    fn publicar(&self, r: &Release<'_>) {
        self.servidor.publicar(r.rutas());
    }

    /// `bin/engram actualizar --extension <args>`. `con_llavero` pone la clave de pruebas; sin ella
    /// manda el llavero de producción.
    fn extension(&self, args: &[&str], con_llavero: bool) -> Output {
        let base = self.servidor.base();
        let clave = ClavePrivadaEd25519::desde_semilla(SEMILLA);
        let llavero = hex_codificar(clave.publica().bytes());
        let mut extra = vec![("ENGRAM_CANAL_PRUEBAS", base.as_str())];
        if con_llavero {
            extra.push(("ENGRAM_LLAVERO_PRUEBAS", llavero.as_str()));
        }
        let mut todos = vec!["actualizar", "--extension"];
        todos.extend_from_slice(args);
        self.cajon.lanzar_con(&self.exe, &todos, &extra, None)
    }

    fn datos(&self) -> PathBuf {
        self.cajon.raiz().join("data")
    }

    /// Lo que hay en `data/`: tras `--extension` solo puede estar el marcador y la carpeta de
    /// descargas (ni cerrojo, ni diario, ni caché de comprobación).
    fn nombres_en_datos(&self) -> Vec<String> {
        comun::proceso::nombres_en(&self.datos())
    }
}

fn json(o: &Output) -> Valor {
    let s = String::from_utf8_lossy(&o.stdout);
    assert_eq!(s.lines().count(), 1, "una sola línea: {s:?}");
    leer(s.trim_end()).unwrap()
}

fn texto<'a>(v: &'a Valor, campo: &str) -> &'a str {
    v.como_objeto()
        .and_then(|o| o.obtener(campo))
        .and_then(Valor::como_texto)
        .unwrap_or_else(|| panic!("falta el campo {campo} en {v:?}"))
}

fn contenido() -> Vec<u8> {
    (0..4000u32).map(|i| (i % 251) as u8).collect()
}

/// Caso feliz con los valores por defecto: la versión del ejecutable y `<raíz>/data/extension/`.
/// Caza: no verificar, escribir fuera de la carpeta, tomar cerrojo o tocar la caché.
#[test]
fn release_buena_deja_la_vsix_verificada_en_la_carpeta_de_la_instalacion() {
    let b = Banco::nuevo("ext-proceso-buena");
    let c = contenido();
    let version = b.version();
    b.publicar(&Release::buena(&version, &c));
    let o = b.extension(&["--json"], true);
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let j = json(&o);
    assert_eq!(texto(&j, "estado"), "descargada");
    assert_eq!(texto(&j, "version"), version);
    assert_eq!(texto(&j, "sha256"), Huella::de_contenido(&c).to_string());
    assert_eq!(
        j.como_objeto()
            .and_then(|o| o.obtener("bytes"))
            .and_then(Valor::como_numero),
        Some(c.len() as f64)
    );
    let ruta = PathBuf::from(texto(&j, "ruta"));
    assert!(ruta.is_absolute(), "{ruta:?}");
    assert_eq!(
        ruta,
        b.datos().join("extension").join(format!(
            "sugo-engram-{}-{version}.vsix",
            Objetivo::actual().unwrap().destino_vsix()
        ))
    );
    assert_eq!(std::fs::read(&ruta).unwrap(), c);
    // Ni cerrojo, ni diario, ni caché de comprobación: solo el marcador y la carpeta nueva.
    assert_eq!(b.nombres_en_datos(), ["engram-raiz.json", "extension"]);
    // Repetirla con la VSIX ya en su sitio vuelve a dar 0.
    let o = b.extension(&["--json"], true);
    assert_eq!(o.status.code(), Some(0));
}

/// `--destino` y `--version` mandan sobre los valores por defecto, y la salida en texto lleva la
/// ruta. Aquí además NO hay carpeta `data/extension` en la instalación.
#[test]
fn destino_y_version_pedidos_y_salida_en_texto() {
    let b = Banco::nuevo("ext-proceso-destino");
    let c = contenido();
    b.publicar(&Release::buena("4.99.0", &c));
    let destino = b.cajon.ws().join("bajadas");
    let o = b.extension(
        &[
            "--version",
            "4.99.0",
            "--destino",
            destino.to_str().unwrap(),
        ],
        true,
    );
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let salida = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(
        salida.contains("v4.99.0") && salida.contains(".vsix"),
        "{salida}"
    );
    let vsix = destino.join(format!(
        "sugo-engram-{}-4.99.0.vsix",
        Objetivo::actual().unwrap().destino_vsix()
    ));
    assert_eq!(std::fs::read(vsix).unwrap(), c);
    assert!(!b.datos().join("extension").exists());
}

/// Caza: instalar una VSIX que no es la firmada. Con una VSIX alterada (misma longitud) la orden
/// da 5 y no deja nada en disco, ni el parcial.
#[test]
fn vsix_alterada_da_5_y_no_deja_fichero() {
    let b = Banco::nuevo("ext-proceso-alterada");
    let c = contenido();
    let mut falsa = c.clone();
    falsa[2000] ^= 1;
    let version = b.version();
    b.publicar(&Release {
        servida: &falsa,
        ..Release::buena(&version, &c)
    });
    let o = b.extension(&["--json"], true);
    assert_eq!(o.status.code(), Some(5));
    assert_eq!(texto(&json(&o), "estado"), "no_se_pudo");
    let dir = b.datos().join("extension");
    let restos: Vec<_> = std::fs::read_dir(&dir)
        .map(|r| r.flatten().map(|e| e.file_name()).collect())
        .unwrap_or_default();
    assert!(restos.is_empty(), "restos: {restos:?}");
}

/// Release sin VSIX para esta plataforma y versión inexistente: 3, sin tocar nada.
#[test]
fn sin_vsix_o_version_inexistente_da_3() {
    let b = Banco::nuevo("ext-proceso-sin");
    let c = contenido();
    let version = b.version();
    b.publicar(&Release {
        con_vsix: false,
        ..Release::buena(&version, &c)
    });
    let o = b.extension(&["--json"], true);
    assert_eq!(o.status.code(), Some(3));
    let j = json(&o);
    assert_eq!(texto(&j, "estado"), "sin_tocar");
    assert!(texto(&j, "motivo").contains("extensión"), "{j:?}");
    // Una versión que no está publicada: 404 del manifiesto.
    let o = b.extension(&["--json", "--version", "9.9.9"], true);
    assert_eq!(o.status.code(), Some(3));
    assert!(texto(&json(&o), "motivo").contains("9.9.9"));
    assert!(!b.datos().join("extension").exists());
}

/// Caza: aceptar un manifiesto firmado por una clave que el llavero no lista, o aceptar la release con un
/// llavero que no es el de la prueba (el de producción: ninguna prueba tiene su privada).
#[test]
fn firma_ajena_y_llavero_de_produccion_dan_5() {
    let b = Banco::nuevo("ext-proceso-firma");
    let c = contenido();
    let version = b.version();
    b.publicar(&Release {
        semilla: SEMILLA_AJENA,
        ..Release::buena(&version, &c)
    });
    let o = b.extension(&["--json"], true);
    assert_eq!(o.status.code(), Some(5));
    assert_eq!(texto(&json(&o), "estado"), "no_se_pudo");
    assert!(!b.datos().join("extension").exists());
    // Sin la clave de pruebas manda el llavero de producción, que no lista la de la prueba: falla
    // cerrado y lo dice.
    b.publicar(&Release::buena(&version, &c));
    let o = b.extension(&["--json"], false);
    assert_eq!(o.status.code(), Some(5));
    assert!(texto(&json(&o), "motivo").contains("no reconoce"));
}

/// Los errores de uso salen con 4, sin tocar nada y con el prefijo de la orden.
#[test]
fn errores_de_uso_dan_4() {
    let b = Banco::nuevo("ext-proceso-uso");
    for mal in [&["--comprobar"][..], &["--si"], &["--volver"]] {
        let o = b.extension(mal, true);
        assert_eq!(o.status.code(), Some(4), "{mal:?}");
        assert!(String::from_utf8_lossy(&o.stderr).starts_with("engram actualizar: "));
    }
}
