//! La caché de la comprobación de versión (`data/update-check.json`): único dueño del fichero, de
//! su formato, de su vigencia y de la regla de qué se conserva cuando una consulta falla.
//!
//! El formato es CONTRATO con Node: los mismos cuatro campos (`checked_at` en milisegundos,
//! `current`, `latest` con prefijo `v`, `error`), la misma sangría de dos espacios y el salto de
//! línea final, para que una instalación que pase de Node a Rust conserve su caché y siga
//! leyéndola quien aún sea Node. El lector es tan tolerante como el de Node y no más: un fichero
//! ausente, ilegible, que no sea un objeto o cuyo `checked_at` no sea un número es «nunca se ha
//! comprobado»; lo demás se acepta (campos de más, tipos raros en los otros tres) porque ahí Node
//! también lo hacía. Un valor que no es una versión se queda en `None`: no se puede avisar con él.
//!
//! Dos correcciones frente a Node, declaradas en `MIGRACION.md` (D-450 y D-451):
//! - un fallo de consulta NO borra la última versión conocida, solo anota `error` y `checked_at`
//!   (Node escribía `latest: null` y un aviso ya visible desaparecía 24 h por un fallo de red);
//! - la escritura es atómica ([`crate::escritura_atomica`]): un lector concurrente jamás ve el
//!   fichero a medias y lo toma por «nunca comprobado» (Node: `writeFileSync` directo).
//!
//! No hay cerrojo entre procesos: escriben el hilo del demonio que refresca la caché, la orden
//! `actualizar --comprobar` y el flujo de actualizar (`registrar_instalada`); como cada escritura
//! es un reemplazo atómico del fichero entero, el peor caso entre dos escritores simultáneos es
//! que gane el último, y la lectura de más de un proceso es inocua.
//!
//! Puerta pública: [`Comprobacion`], [`leer`], [`esta_rancia`], [`registrar_exito`],
//! [`registrar_fallo`], [`registrar_instalada`] y [`TTL_MS`]. La ruta del fichero la da
//! [`Rutas::cache_de_actualizacion`](crate::rutas::Rutas::cache_de_actualizacion).

use super::version::Version;
use crate::compat_js::{a_cadena_js, es_verdadero_js};
use crate::escritura_atomica;
use crate::json::{self, Valor};
use std::io;
use std::path::Path;

/// Vigencia de la caché: 24 h, un intento de red por máquina y día como mucho
/// (`UPDATE_CHECK_TTL_MS` de Node). Los intentos FALLIDOS también renuevan `checked_at`, así que
/// una máquina sin red no martillea la red en cada arranque.
pub const TTL_MS: i64 = 24 * 60 * 60 * 1000;

/// Tope de lectura: el fichero real mide unos 150 bytes. La caché es entrada no fiable (otro
/// proceso o el usuario pueden escribirla) y no debe poder agotar la memoria del arranque.
const TOPE_FICHERO: u64 = 64 * 1024;

/// Caracteres que se guardan de un texto de error: viene de la red y la caché es de una línea.
/// Cabe entero el aviso de «no verificada» (causa + qué hacer a mano + enlace, ~330): con menos, la
/// caché guardaría el motivo cortado a media frase y distinto del que ve el usuario.
pub const TOPE_ERROR: usize = 500;

/// Lo que la caché sabe de la última comprobación. Datos planos: no hay invariante que proteger,
/// la validación está en [`leer`].
#[derive(Debug, Clone, PartialEq)]
pub struct Comprobacion {
    /// Cuándo se comprobó, en milisegundos desde la época (`checked_at`). `f64` porque Node
    /// acepta cualquier número JSON y la vigencia se calcula sobre el mismo valor.
    pub comprobada_ms: f64,
    /// Versión del ejecutable cuando se comprobó (`current`); informativa.
    pub actual: Option<Version>,
    /// Última versión publicada que se conoció (`latest`); `None` si nunca hubo una o lo escrito
    /// no es una versión.
    pub ultima: Option<Version>,
    /// Por qué falló la última consulta (`error`), recortado; `None` si salió bien.
    pub error: Option<String>,
}

/// Lee la caché. `None` equivale a «nunca se ha comprobado» (ausente, ilegible, demasiado grande,
/// JSON inválido, no es un objeto o sin `checked_at` numérico); nunca falla ni entra en pánico.
pub fn leer(ruta: &Path) -> Option<Comprobacion> {
    let bytes = crate::lectura_acotada::leer_acotado(ruta, TOPE_FICHERO).ok()?;
    // Lossy como el `readFileSync(..., 'utf8')` de Node: un byte suelto no invalida el resto.
    desde_texto(&String::from_utf8_lossy(&bytes))
}

fn desde_texto(texto: &str) -> Option<Comprobacion> {
    let doc = json::leer(texto).ok()?;
    let comprobada_ms = doc.campo("checked_at").and_then(Valor::como_numero)?;
    let version = |campo: &str| {
        doc.campo(campo)
            .and_then(Valor::como_texto)
            .and_then(|t| Version::leer(t).ok())
    };
    Some(Comprobacion {
        comprobada_ms,
        actual: version("current"),
        ultima: version("latest"),
        // Veracidad de JavaScript, como el `cache.error ||` de Node: `""`, `0` o `false` no son
        // un error.
        error: doc
            .campo("error")
            .filter(|v| es_verdadero_js(v))
            .map(|v| acotar(&a_cadena_js(v))),
    })
}

/// ¿Toca refrescar? Sin caché, con `checked_at` no finito o futuro, o con más de [`TTL_MS`] de
/// antigüedad.
/// `ahora_ms` lo da quien llama (la única fuente de tiempo del motor): aquí no se lee ningún reloj.
pub fn esta_rancia(cache: Option<&Comprobacion>, ahora_ms: i64) -> bool {
    match cache {
        None => true,
        // Una fecha FUTURA (reloj mal puesto al comprobar, fichero editado) da edad negativa: sin
        // esta rama no caducaría nunca y el aviso no se refrescaría hasta que el reloj la alcance
        // (auditoría 09/12, M3-07). Se trata como rancia.
        Some(c) => {
            let edad = ahora_ms as f64 - c.comprobada_ms;
            !c.comprobada_ms.is_finite() || !(0.0..=TTL_MS as f64).contains(&edad)
        }
    }
}

/// Anota que el flujo de actualizar acaba de dejar instalada `instalada`: `current` pasa a ser
/// ella y `latest` se queda con la mayor entre la conocida y la instalada. Sin esto la caché
/// seguiría diciendo la versión vieja como instalada hasta la próxima consulta, y una instalación
/// pedida con `--version` de una versión que no es la última borraría el aviso de la última.
///
/// # Errors
/// Los de [`registrar_exito`].
pub fn registrar_instalada(ruta: &Path, ahora_ms: i64, instalada: Version) -> io::Result<()> {
    let ultima = leer(ruta)
        .and_then(|c| c.ultima)
        .map_or(instalada, |u| u.max(instalada));
    registrar_exito(ruta, ahora_ms, Some(instalada), ultima)
}

/// Anota una consulta con éxito: `ultima` es la versión publicada y se borra cualquier error.
///
/// # Errors
/// El `io::Error` de crear la carpeta o de la escritura atómica; la caché anterior queda intacta.
pub fn registrar_exito(
    ruta: &Path,
    ahora_ms: i64,
    actual: Option<Version>,
    ultima: Version,
) -> io::Result<()> {
    guardar(
        ruta,
        &Comprobacion {
            comprobada_ms: ahora_ms as f64,
            actual,
            ultima: Some(ultima),
            error: None,
        },
    )
}

/// Anota una consulta fallida: renueva `checked_at` y `error` y CONSERVA la última versión
/// conocida. Causa raíz que corrige (R-1): borrarla hacía desaparecer un aviso ya visible durante
/// 24 h por un fallo transitorio; una versión nueva sigue siéndolo aunque hoy no haya red.
///
/// # Errors
/// Los mismos que [`registrar_exito`].
pub fn registrar_fallo(
    ruta: &Path,
    ahora_ms: i64,
    actual: Option<Version>,
    error: &str,
) -> io::Result<()> {
    let ultima = leer(ruta).and_then(|previa| previa.ultima);
    guardar(
        ruta,
        &Comprobacion {
            comprobada_ms: ahora_ms as f64,
            actual,
            ultima,
            error: Some(acotar(error)),
        },
    )
}

/// Recorta un texto de error a [`TOPE_ERROR`] caracteres.
fn acotar(texto: &str) -> String {
    texto.chars().take(TOPE_ERROR).collect()
}

/// El fichero tal como lo escribe Node: `JSON.stringify(datos, null, 2) + '\n'` con los campos en
/// el orden `checked_at`, `current`, `latest`, `error`.
fn a_texto(c: &Comprobacion) -> io::Result<String> {
    let version = |v: Option<Version>, prefijo: &str| {
        v.map_or(Valor::Nulo, |v| Valor::Texto(format!("{prefijo}{v}")))
    };
    let raiz = json::objeto([
        ("checked_at", Valor::Numero(c.comprobada_ms)),
        ("current", version(c.actual, "")),
        ("latest", version(c.ultima, "v")),
        ("error", c.error.clone().map_or(Valor::Nulo, Valor::Texto)),
    ]);
    let mut texto = json::escribir_sangrado(&raiz).map_err(io::Error::other)?;
    texto.push('\n');
    Ok(texto)
}

/// Escritura atómica, creando la carpeta `data/` si falta (Node hacía `mkdir -p`).
fn guardar(ruta: &Path, c: &Comprobacion) -> io::Result<()> {
    if let Some(carpeta) = ruta.parent() {
        std::fs::create_dir_all(carpeta)?;
    }
    escritura_atomica::escribir(ruta, a_texto(c)?.as_bytes())
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::compat_js::ahora_ms;

    fn carpeta(nombre: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("engram-cache-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn v(t: &str) -> Version {
        Version::leer(t).unwrap()
    }

    /// Tras instalar, `current` es la instalada y `latest` no baja: una instalación con
    /// `--version` de una versión que no es la última conserva el aviso de la última.
    #[test]
    fn registrar_instalada_conserva_la_mayor() {
        let d = carpeta("instalada");
        let ruta = d.join("update-check.json");
        registrar_instalada(&ruta, 5, v("5.1.0")).unwrap();
        let c = leer(&ruta).unwrap();
        assert_eq!(
            (c.actual, c.ultima, c.error),
            (Some(v("5.1.0")), Some(v("5.1.0")), None)
        );
        registrar_exito(&ruta, 6, Some(v("5.1.0")), v("5.3.0")).unwrap();
        registrar_instalada(&ruta, 7, v("5.2.0")).unwrap();
        let c = leer(&ruta).unwrap();
        assert_eq!((c.actual, c.ultima), (Some(v("5.2.0")), Some(v("5.3.0"))));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn ida_y_vuelta_con_el_formato_de_node() {
        let d = carpeta("ida");
        let f = d.join("data").join("update-check.json");
        registrar_exito(&f, 1_700_000_000_000, Some(v("4.22.1")), v("4.23.0")).unwrap();
        assert_eq!(
            std::fs::read_to_string(&f).unwrap(),
            "{\n  \"checked_at\": 1700000000000,\n  \"current\": \"4.22.1\",\n  \"latest\": \"v4.23.0\",\n  \"error\": null\n}\n"
        );
        let c = leer(&f).unwrap();
        assert_eq!(c.ultima, Some(v("4.23.0")));
        assert_eq!(c.actual, Some(v("4.22.1")));
        assert_eq!(c.error, None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn un_fallo_conserva_la_ultima_version_y_anota_el_error() {
        let d = carpeta("fallo");
        let f = d.join("update-check.json");
        registrar_exito(&f, 1000, Some(v("4.22.1")), v("4.23.0")).unwrap();
        registrar_fallo(&f, 2000, Some(v("4.22.1")), "sin red").unwrap();
        let c = leer(&f).unwrap();
        assert_eq!(c.ultima, Some(v("4.23.0")), "el fallo no borra latest");
        assert_eq!(c.error.as_deref(), Some("sin red"));
        assert_eq!(c.comprobada_ms, 2000.0);
        // Y un éxito posterior limpia el error.
        registrar_exito(&f, 3000, None, v("4.24.0")).unwrap();
        assert_eq!(leer(&f).unwrap().error, None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn fallo_sin_caja_previa_deja_latest_nulo_y_el_error_se_acota() {
        let d = carpeta("sinprevia");
        let f = d.join("u.json");
        registrar_fallo(&f, 5, None, &"é".repeat(500)).unwrap();
        let c = leer(&f).unwrap();
        assert_eq!(c.ultima, None);
        assert_eq!(c.error.unwrap().chars().count(), TOPE_ERROR);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn la_vigencia_es_de_24_horas_estricta() {
        let c = |ms: f64| Comprobacion {
            comprobada_ms: ms,
            actual: None,
            ultima: None,
            error: None,
        };
        let ahora = 10 * TTL_MS;
        assert!(esta_rancia(None, ahora));
        assert!(!esta_rancia(Some(&c((ahora - TTL_MS) as f64)), ahora));
        assert!(esta_rancia(Some(&c((ahora - TTL_MS - 1) as f64)), ahora));
        assert!(esta_rancia(Some(&c(f64::INFINITY)), ahora));
        // Fecha futura: caducada (auditoría 09/12, M3-07).
        assert!(esta_rancia(Some(&c((ahora + 1) as f64)), ahora));
        assert!(!esta_rancia(Some(&c(ahora_ms() as f64)), ahora_ms()));
    }

    #[test]
    fn el_lector_trata_como_nunca_comprobada_lo_que_node_tambien() {
        for t in [
            "",
            "no es json",
            "[]",
            "null",
            "5",
            "{}",
            "{\"checked_at\":\"1\"}",
            "{\"checked_at\":null}",
        ] {
            assert_eq!(desde_texto(t), None, "{t:?}");
        }
        assert!(leer(Path::new("no-existe/update-check.json")).is_none());
    }

    #[test]
    fn un_fichero_enorme_no_se_lee() {
        let d = carpeta("enorme");
        let f = d.join("u.json");
        let relleno = " ".repeat(TOPE_FICHERO as usize);
        std::fs::write(&f, format!("{{\"checked_at\":1}}{relleno}")).unwrap();
        assert!(leer(&f).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }
}
