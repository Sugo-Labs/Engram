//! Pruebas del canal contra un servidor HTTP LOCAL (sin Internet) con un llavero de PRUEBA
//! construido aquí: release buena, firma mala, manifiesto que no cabe en su tope, activo con otra
//! huella, más largo, más corto o que contradice su longitud, base no admisible y llavero vacío.
//! Cada prueba dice el fallo que caza. Las piezas de la release de prueba (`Release`, `servir`)
//! las comparten las pruebas de la comprobación y las de la orden de consola.

use super::canal::*;
use super::firma::{ErrorFirmaPublicada, FirmaPublicada, LONGITUD_FICHERO_FIRMA};
use super::llavero::{ErrorLlavero, Llavero};
use super::manifiesto::{
    Activo, ErrorManifiesto, ErrorVerificacion, Manifiesto, NOMBRE_FIRMA, NOMBRE_MANIFIESTO,
    TOPE_MANIFIESTO,
};
use super::objetivo::Objetivo;
use super::version::Version;
use crate::cifra::{ClavePrivadaEd25519, Huella};
use crate::red::conexion::Plazos;
use crate::red::descarga::pruebas::{cuerpo, respuesta, servidor};
use crate::red::descarga::{ErrorDescarga, Resultado};
use crate::red::http::{ErrorHttp, Opciones};
use std::path::{Path, PathBuf};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const EMITIDO_MS: i64 = 1_796_551_200_000; // 2026-12-06T10:00:00.000Z

/// El objetivo de las releases de prueba: fijo, no depende de la máquina que corre la prueba.
pub(crate) const OBJETIVO: Objetivo = Objetivo::WindowsX86_64;

/// Carpeta temporal que se borra al pasar y se conserva al fallar.
pub(crate) struct Temporal(pub PathBuf);

impl Temporal {
    pub(crate) fn nueva(nombre: &str) -> Temporal {
        let d = std::env::temp_dir().join(format!("engram-canal-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Temporal(d)
    }
}

impl Drop for Temporal {
    fn drop(&mut self) {
        if !thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

/// Clave de prueba derivada de una constante evidente; ninguna es real.
pub(crate) fn clave(n: u8) -> ClavePrivadaEd25519 {
    ClavePrivadaEd25519::desde_semilla([n; 32])
}

/// Llavero de prueba con la clave `n` como vigente.
pub(crate) fn llavero(n: u8) -> Llavero {
    Llavero::de_prueba(Some(*clave(n).publica()), None).unwrap()
}

/// Opciones de red rápidas para pruebas locales.
pub(crate) fn opciones() -> Opciones {
    Opciones {
        plazos: Plazos {
            conexion: Duration::from_secs(5),
            inactividad: Duration::from_secs(2),
        },
        plazo_total: Some(Duration::from_secs(10)),
        max_redirecciones: 3,
        tope_respuesta: 8 * 1024 * 1024,
        agente: "prueba/1".to_string(),
    }
}

/// Una release de prueba completa: manifiesto, firma y el activo que se sirve.
#[derive(Clone)]
pub(crate) struct Release {
    pub manifiesto: String,
    pub firma: String,
    pub activo: Vec<u8>,
    /// La VSIX de `OBJETIVO` que sirve la release, si la lleva.
    pub vsix: Option<Vec<u8>>,
    pub version: Version,
}

impl Release {
    pub(crate) fn nombre(&self) -> String {
        OBJETIVO.artefacto(&self.version).to_string()
    }

    pub(crate) fn nombre_vsix(&self) -> String {
        OBJETIVO.vsix(&self.version).to_string()
    }
}

/// Release de `version` firmada con la clave 1 cuyo manifiesto declara el activo `contenido` con
/// `declarados` bytes (lo normal es `contenido.len()`).
pub(crate) fn release_declarando(version: &str, contenido: &[u8], declarados: u64) -> Release {
    release_completa(version, contenido, declarados, None)
}

/// Release de `version` con un ejecutable de `n` bytes y la VSIX `vsix` (la del manifiesto
/// declara exactamente su contenido).
pub(crate) fn release_con_vsix(version: &str, n: usize, vsix: &[u8]) -> Release {
    let c = cuerpo(n);
    release_completa(version, &c, n as u64, Some((vsix, vsix.len() as u64)))
}

/// Lo común de las releases de prueba: manifiesto firmado con la clave 1 que declara el ejecutable
/// `contenido` con `declarados` bytes y, si se da, la VSIX con su contenido y tamaño declarado.
pub(crate) fn release_completa(
    version: &str,
    contenido: &[u8],
    declarados: u64,
    vsix: Option<(&[u8], u64)>,
) -> Release {
    let v = Version::leer(version).unwrap();
    let extensiones = vsix
        .map(|(c, declarados)| Activo {
            objetivo: OBJETIVO,
            nombre: OBJETIVO.vsix(&v),
            bytes: declarados,
            sha256: Huella::de_contenido(c),
        })
        .into_iter()
        .collect();
    let manifiesto = Manifiesto::con_extensiones(
        v,
        2,
        1,
        EMITIDO_MS,
        vec![Activo {
            objetivo: OBJETIVO,
            nombre: OBJETIVO.artefacto(&v),
            bytes: declarados,
            sha256: Huella::de_contenido(contenido),
        }],
        extensiones,
    )
    .unwrap()
    .a_texto()
    .unwrap();
    let firma = FirmaPublicada::firmar(manifiesto.as_bytes(), &clave(1)).a_texto();
    Release {
        manifiesto,
        firma,
        activo: contenido.to_vec(),
        vsix: vsix.map(|(c, _)| c.to_vec()),
        version: v,
    }
}

/// Release coherente de `version` con un activo de `n` bytes.
pub(crate) fn release(version: &str, n: usize) -> Release {
    let c = cuerpo(n);
    release_declarando(version, &c, n as u64)
}

fn ok(cuerpo: &[u8]) -> Vec<u8> {
    respuesta(
        "200 OK",
        &format!("Content-Length: {}\r\n", cuerpo.len()),
        cuerpo,
    )
}

/// Primera línea de una petición `GET <ruta> HTTP/1.1`: la ruta.
fn ruta_de(cabeza: &str) -> &str {
    cabeza.split_whitespace().nth(1).unwrap_or("")
}

/// Sirve `r` en las rutas del canal (`/latest/download/...` y `/download/v<versión>/...`, esta
/// con el manifiesto, la firma y el activo) y un 404 en cualquier otra. Atiende `conexiones`
/// peticiones; devuelve el puerto y las cabezas recibidas (para comprobar qué se pidió y qué NO
/// viajó).
pub(crate) fn servir(r: &Release, conexiones: usize) -> (u16, JoinHandle<Vec<String>>) {
    let carpeta = format!("/download/v{}", r.version);
    servir_en(r, &carpeta, conexiones)
}

/// Como [`servir`], pero la carpeta de versión es `carpeta` (para servir una release en la carpeta
/// de OTRA versión).
fn servir_en(r: &Release, carpeta: &str, conexiones: usize) -> (u16, JoinHandle<Vec<String>>) {
    let r = r.clone();
    let carpeta = carpeta.to_string();
    servidor(conexiones, move |_, cabeza| {
        let ruta = ruta_de(cabeza);
        let es = |dir: &str, fichero: &str| ruta == format!("{dir}/{fichero}");
        if es("/latest/download", NOMBRE_MANIFIESTO) || es(&carpeta, NOMBRE_MANIFIESTO) {
            ok(r.manifiesto.as_bytes())
        } else if es("/latest/download", NOMBRE_FIRMA) || es(&carpeta, NOMBRE_FIRMA) {
            ok(r.firma.as_bytes())
        } else if ruta == format!("/download/v{}/{}", r.version, r.nombre()) {
            ok(&r.activo)
        } else if let (true, Some(vsix)) = (
            ruta == format!("/download/v{}/{}", r.version, r.nombre_vsix()),
            &r.vsix,
        ) {
            ok(vsix)
        } else {
            respuesta("404 Not Found", "Content-Length: 0\r\n", b"")
        }
    })
}

/// Un puerto del bucle local en el que NADIE escucha: pedir ahí es un fallo de conexión.
pub(crate) fn puerto_caido() -> u16 {
    let oyente = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    oyente.local_addr().unwrap().port()
}

pub(crate) fn canal_en(puerto: u16) -> Canal {
    Canal::de_prueba(&format!("http://127.0.0.1:{puerto}")).unwrap()
}

#[test]
fn release_buena_se_consulta_y_no_viaja_nada_mas_que_un_get() {
    let r = release("5.1.0", 64);
    let (p, h) = servir(&r, 2);
    let v = canal_en(p).consultar(&llavero(1), &opciones()).unwrap();
    assert_eq!(v.manifiesto().version(), r.version);
    let cabezas = h.join().unwrap();
    assert_eq!(cabezas.len(), 2);
    assert!(cabezas[0].starts_with("GET /latest/download/manifiesto.json HTTP/1.1"));
    assert!(cabezas[1].starts_with("GET /latest/download/manifiesto.sig HTTP/1.1"));
    // Privacidad: sin cookies, sin credenciales, sin cuerpo, sin identificador. Lo único propio es
    // el agente que pone el cliente.
    for c in &cabezas {
        let minusculas = c.to_ascii_lowercase();
        for prohibida in ["cookie", "authorization", "content-length", "x-"] {
            assert!(!minusculas.contains(prohibida), "{prohibida} en {c}");
        }
    }
}

/// Una versión pedida se consulta en SU carpeta y su manifiesto tiene que declararla: una release
/// buena y firmada puesta en la carpeta de otra versión no se instala por esa otra.
#[test]
fn version_pedida_en_su_carpeta_y_declarada() {
    let r = release("5.1.0", 64);
    let (p, h) = servir(&r, 2);
    let v = canal_en(p)
        .consultar_version(r.version, &llavero(1), &opciones())
        .unwrap();
    assert_eq!(v.manifiesto().version(), r.version);
    let cabezas = h.join().unwrap();
    assert!(cabezas[0].starts_with("GET /download/v5.1.0/manifiesto.json HTTP/1.1"));
    assert!(cabezas[1].starts_with("GET /download/v5.1.0/manifiesto.sig HTTP/1.1"));

    let pedida = Version::leer("5.2.0").unwrap();
    let (p, h) = servir_en(&r, "/download/v5.2.0", 2);
    let e = canal_en(p)
        .consultar_version(pedida, &llavero(1), &opciones())
        .unwrap_err();
    h.join().unwrap();
    assert!(
        matches!(e, ErrorCanal::VersionDistinta { pedida: p, declarada } if p == pedida && declarada == r.version),
        "{e}"
    );
}

/// Caza: aceptar un manifiesto cuya firma es de una clave que el llavero no lista, o cuya firma
/// no corresponde a esos bytes.
#[test]
fn firma_mala_se_rechaza() {
    // Firmada con otra clave: el llavero no la lista.
    let r = release("5.1.0", 64);
    let (p, h) = servir(&r, 2);
    let e = canal_en(p).consultar(&llavero(2), &opciones()).unwrap_err();
    h.join().unwrap();
    assert!(
        matches!(
            e,
            ErrorCanal::Verificacion(ErrorVerificacion::Firma(ErrorFirmaPublicada::Llavero(
                ErrorLlavero::ClaveNoListada { .. }
            )))
        ),
        "{e}"
    );
    // Firma de OTRO manifiesto (misma clave): no vale para estos bytes.
    let mut r = release("5.1.0", 64);
    r.firma = release("5.2.0", 64).firma;
    let (p, h) = servir(&r, 2);
    let e = canal_en(p).consultar(&llavero(1), &opciones()).unwrap_err();
    h.join().unwrap();
    assert!(
        matches!(
            e,
            ErrorCanal::Verificacion(ErrorVerificacion::Firma(ErrorFirmaPublicada::NoValida(_)))
        ),
        "{e}"
    );
}

/// Caza: leer la release sin verificar (la verificación es la única salida de `consultar`).
#[test]
fn un_manifiesto_alterado_tras_la_firma_se_rechaza() {
    let mut r = release("5.1.0", 64);
    r.manifiesto = r.manifiesto.replace("5.1.0", "5.9.9");
    let (p, h) = servir(&r, 2);
    let e = canal_en(p).consultar(&llavero(1), &opciones()).unwrap_err();
    h.join().unwrap();
    assert!(matches!(e, ErrorCanal::Verificacion(_)), "{e}");
}

/// Caza: un manifiesto sin tope que agote la memoria; el tope es el de `TOPE_MANIFIESTO`.
#[test]
fn un_manifiesto_que_no_cabe_en_su_tope_se_corta() {
    let (p, h) = servidor(1, |_, _| ok(&vec![b' '; TOPE_MANIFIESTO + 1]));
    let e = canal_en(p).consultar(&llavero(1), &opciones()).unwrap_err();
    h.join().unwrap();
    assert!(
        matches!(
            e,
            ErrorCanal::Red {
                fichero: "manifiesto.json",
                causa: ErrorHttp::RespuestaDemasiadoGrande { .. }
            }
        ),
        "{e}"
    );
}

/// Caza: una firma con un byte de más (el tope es su longitud exacta).
#[test]
fn una_firma_con_un_byte_de_mas_no_cabe() {
    let r = release("5.1.0", 64);
    assert_eq!(r.firma.len(), LONGITUD_FICHERO_FIRMA);
    let m = r.manifiesto.clone();
    let f = format!("{}x", r.firma);
    let (p, h) = servidor(2, move |n, _| {
        if n == 0 {
            ok(m.as_bytes())
        } else {
            ok(f.as_bytes())
        }
    });
    let e = canal_en(p).consultar(&llavero(1), &opciones()).unwrap_err();
    h.join().unwrap();
    assert!(
        matches!(
            e,
            ErrorCanal::Red {
                fichero: "manifiesto.sig",
                causa: ErrorHttp::RespuestaDemasiadoGrande { .. }
            }
        ),
        "{e}"
    );
}

#[test]
fn una_release_sin_manifiesto_da_su_estado() {
    let (p, h) = servidor(1, |_, _| {
        respuesta("404 Not Found", "Content-Length: 0\r\n", b"")
    });
    let e = canal_en(p).consultar(&llavero(1), &opciones()).unwrap_err();
    h.join().unwrap();
    assert!(
        matches!(
            e,
            ErrorCanal::Estado {
                fichero: "manifiesto.json",
                estado: 404
            }
        ),
        "{e}"
    );
}

#[test]
fn el_servidor_caido_es_un_fallo_de_red() {
    let e = canal_en(puerto_caido())
        .consultar(&llavero(1), &opciones())
        .unwrap_err();
    assert!(matches!(e, ErrorCanal::Red { .. }), "{e}");
}

/// Caza: abrir la red con un llavero que no puede aceptar nada. Con el llavero vacío el error es el
/// de siempre (dice qué falta) y sale sin conectar: aquí el puerto está caído, y si se intentara
/// conectar el error sería de red.
#[test]
fn con_el_llavero_vacio_falla_cerrado_sin_abrir_la_red() {
    let vacio = Llavero::de_prueba(None, None).unwrap();
    let e = canal_en(puerto_caido())
        .consultar(&vacio, &opciones())
        .unwrap_err();
    assert!(
        matches!(
            e,
            ErrorCanal::Verificacion(ErrorVerificacion::Firma(ErrorFirmaPublicada::Llavero(
                ErrorLlavero::Vacio
            )))
        ),
        "{e}"
    );
    assert!(e.to_string().contains("ninguna clave"), "{e}");
}

/// Lo que ve el usuario cuando no se puede verificar: que no se verificó, que no se tocó nada y
/// dónde bajar la última versión a mano.
#[test]
fn el_texto_de_no_verificada_dice_que_no_se_toco_nada_y_donde_bajarla_a_mano() {
    let vacio = Llavero::de_prueba(None, None).unwrap();
    let e = canal_en(puerto_caido())
        .consultar(&vacio, &opciones())
        .unwrap_err();
    let texto = e.to_string();
    assert!(texto.contains("no se ha podido verificar"), "{texto}");
    assert!(texto.contains("no se ha cambiado nada"), "{texto}");
    assert!(
        texto.contains("https://github.com/Sugo-Labs/Engram/releases"),
        "{texto}"
    );
}

#[test]
fn consulta_a_traves_de_una_redireccion() {
    let r = release("5.1.0", 64);
    let (destino, h2) = servir(&r, 2);
    let (origen, h1) = servidor(2, move |_, cabeza| {
        let ruta = ruta_de(cabeza).to_string();
        respuesta(
            "302 Found",
            &format!("Location: http://127.0.0.1:{destino}{ruta}\r\nContent-Length: 0\r\n"),
            b"",
        )
    });
    canal_en(origen)
        .consultar(&llavero(1), &opciones())
        .unwrap();
    h1.join().unwrap();
    h2.join().unwrap();
}

fn bajar(canal: &Canal, r: &Release, destino: &Path) -> Result<Resultado, ErrorCanal> {
    let v =
        Manifiesto::verificar(r.manifiesto.as_bytes(), r.firma.as_bytes(), &llavero(1)).unwrap();
    canal.bajar_activo(&v, OBJETIVO, destino, &mut |_| {}, &opciones())
}

#[test]
fn el_activo_bueno_se_baja_de_su_release_concreta() {
    let t = Temporal::nueva("activo-bueno");
    let r = release("5.1.0", 5000);
    let (p, h) = servir(&r, 1);
    let destino = t.0.join("bin").join(r.nombre());
    let res = bajar(&canal_en(p), &r, &destino).unwrap();
    assert_eq!(
        res,
        Resultado::Descargado {
            bytes: 5000,
            reanudados: 0
        }
    );
    assert_eq!(std::fs::read(&destino).unwrap(), r.activo);
    // Se pide la release del manifiesto, no «la última»: si se publica otra a mitad, el nombre
    // seguiría siendo el de ESTA.
    let cabezas = h.join().unwrap();
    assert!(
        cabezas[0].starts_with(&format!("GET /download/v5.1.0/{} HTTP/1.1", r.nombre())),
        "{}",
        cabezas[0]
    );
}

/// Caza: no comprobar la huella del manifiesto (aquí el servidor manda otro contenido de la MISMA
/// longitud: solo la huella lo distingue). No debe quedar nada en el destino ni parcial.
#[test]
fn un_activo_con_otra_huella_se_rechaza_y_no_deja_rastro() {
    let t = Temporal::nueva("activo-huella");
    let r = release("5.1.0", 3000);
    let mut falso = r.clone();
    falso.activo[1500] ^= 1;
    let (p, h) = servir(&falso, 1);
    let destino = t.0.join(r.nombre());
    let e = bajar(&canal_en(p), &r, &destino).unwrap_err();
    h.join().unwrap();
    assert!(
        matches!(
            e,
            ErrorCanal::Descarga(ErrorDescarga::HuellaDistinta { .. })
        ),
        "{e}"
    );
    assert!(!destino.exists());
    assert!(!crate::red::descarga::ruta_parcial(&destino).exists());
}

/// Caza: dar por bueno un activo más largo o más corto que el firmado. Con la huella de por medio
/// ambos se rechazan; el destino no se crea.
#[test]
fn un_activo_mas_largo_o_mas_corto_que_lo_declarado_se_rechaza() {
    for (nombre, servido) in [("largo", 4100usize), ("corto", 3900usize)] {
        let t = Temporal::nueva(&format!("activo-{nombre}"));
        let r = release("5.1.0", 4000);
        let mut raro = r.clone();
        raro.activo = cuerpo(servido);
        let (p, h) = servir(&raro, 1);
        let destino = t.0.join(r.nombre());
        let e = bajar(&canal_en(p), &r, &destino).unwrap_err();
        h.join().unwrap();
        // Más largo que lo firmado: lo corta el tope de la descarga (antes de escribir de más);
        // más corto: solo lo delata la huella.
        assert!(
            if nombre == "largo" {
                matches!(
                    e,
                    ErrorCanal::Descarga(ErrorDescarga::Red(
                        ErrorHttp::DescargaDemasiadoGrande { .. }
                    ))
                )
            } else {
                matches!(
                    e,
                    ErrorCanal::Descarga(ErrorDescarga::HuellaDistinta { .. })
                )
            },
            "{nombre}: {e}"
        );
        assert!(!destino.exists(), "{nombre}");
    }
}

/// Caza: confiar solo en la huella. Un manifiesto firmado que declara una longitud distinta de la
/// del contenido cuya huella lleva se contradice: se rechaza y el fichero recién bajado se borra.
#[test]
fn un_manifiesto_que_se_contradice_en_la_longitud_se_rechaza() {
    let t = Temporal::nueva("activo-contradice");
    let c = cuerpo(2000);
    let r = release_declarando("5.1.0", &c, 2001);
    let (p, h) = servir(&r, 1);
    let destino = t.0.join(r.nombre());
    let e = bajar(&canal_en(p), &r, &destino).unwrap_err();
    h.join().unwrap();
    assert!(
        matches!(
            e,
            ErrorCanal::LongitudDistinta {
                declarada: 2001,
                obtenida: 2000
            }
        ),
        "{e}"
    );
    assert!(!destino.exists());
}

/// Caza: dar por bueno un destino que ya estaba (`asegurar_fichero` no lo comprueba). Con el puerto
/// caído también se demuestra que no se abre la red: o está bien y se acepta, o está mal y se dice.
#[test]
fn un_destino_ya_presente_se_comprueba_y_no_se_toca() {
    let t = Temporal::nueva("activo-presente");
    let r = release("5.1.0", 1000);
    let destino = t.0.join(r.nombre());
    std::fs::write(&destino, &r.activo).unwrap();
    assert_eq!(
        bajar(&canal_en(puerto_caido()), &r, &destino).unwrap(),
        Resultado::YaPresente
    );
    let mut malo = r.activo.clone();
    malo[0] ^= 1;
    std::fs::write(&destino, &malo).unwrap();
    let e = bajar(&canal_en(puerto_caido()), &r, &destino).unwrap_err();
    assert!(
        matches!(
            e,
            ErrorCanal::Descarga(ErrorDescarga::HuellaDistinta { .. })
        ),
        "{e}"
    );
    assert_eq!(std::fs::read(&destino).unwrap(), malo, "no se toca");
}

#[test]
fn una_release_sin_ejecutable_para_el_objetivo_no_baja_nada() {
    let t = Temporal::nueva("activo-sin");
    let r = release("5.1.0", 100);
    let v =
        Manifiesto::verificar(r.manifiesto.as_bytes(), r.firma.as_bytes(), &llavero(1)).unwrap();
    let e = canal_en(puerto_caido())
        .bajar_activo(
            &v,
            Objetivo::MacosX86_64,
            &t.0.join("x"),
            &mut |_| {},
            &opciones(),
        )
        .unwrap_err();
    assert!(matches!(e, ErrorCanal::SinActivo(_)), "{e}");
}

/// Caza: aceptar `http` en producto, o una base con consulta o fragmento. La excepción de las
/// pruebas (`http` en bucle local) no se extiende a otros destinos.
#[test]
fn la_base_solo_admite_https_y_http_en_bucle_local_solo_para_pruebas() {
    // Producto: la constante es https y el canal de producción la usa tal cual.
    assert_eq!(
        Canal::produccion(),
        Canal::con_base(BASE_PRODUCCION, false).unwrap()
    );
    assert!(BASE_PRODUCCION.starts_with("https://"));
    // En producto no cabe ni http local.
    for base in [
        "http://127.0.0.1:8080/x",
        "http://localhost/x",
        "http://github.com/Sugo-Labs/Engram/releases",
        "ws://127.0.0.1/x",
    ] {
        assert!(
            matches!(
                Canal::con_base(base, false),
                Err(ErrorCanal::BaseNoAdmisible { .. })
            ),
            "{base}"
        );
    }
    // Pruebas: http solo hacia la propia máquina.
    assert!(Canal::de_prueba("http://127.0.0.1:8080/x").is_ok());
    assert!(Canal::de_prueba("http://localhost:1").is_ok());
    for base in [
        "http://example.com/x",
        "http://192.0.2.1/x",
        "https://127.0.0.1/x?a=1",
        "https://127.0.0.1/x#f",
        "no es una url",
        "wss://127.0.0.1/x",
        "",
    ] {
        assert!(
            matches!(
                Canal::de_prueba(base),
                Err(ErrorCanal::BaseNoAdmisible { .. })
            ),
            "{base:?}"
        );
    }
    // La barra final no cambia la URL de los ficheros.
    assert_eq!(
        Canal::de_prueba("http://127.0.0.1:9/r/").unwrap(),
        Canal::de_prueba("http://127.0.0.1:9/r").unwrap()
    );
}

fn bajar_vsix(canal: &Canal, r: &Release, destino: &Path) -> Result<Resultado, ErrorCanal> {
    let v =
        Manifiesto::verificar(r.manifiesto.as_bytes(), r.firma.as_bytes(), &llavero(1)).unwrap();
    canal.bajar_extension(&v, OBJETIVO, destino, &mut |_| {}, &opciones())
}

/// La VSIX se baja de la release concreta con el mismo camino que el ejecutable, y una segunda
/// vez, ya presente y con su huella, no abre la red.
#[test]
fn la_vsix_buena_se_baja_de_su_release_concreta() {
    let t = Temporal::nueva("vsix-buena");
    let contenido = cuerpo(3000);
    let r = release_con_vsix("5.1.0", 64, &contenido);
    let (p, h) = servir(&r, 1);
    let destino = t.0.join("extension").join(r.nombre_vsix());
    let res = bajar_vsix(&canal_en(p), &r, &destino).unwrap();
    assert_eq!(
        res,
        Resultado::Descargado {
            bytes: 3000,
            reanudados: 0
        }
    );
    assert_eq!(std::fs::read(&destino).unwrap(), contenido);
    let cabezas = h.join().unwrap();
    assert!(
        cabezas[0].starts_with(&format!(
            "GET /download/v5.1.0/{} HTTP/1.1",
            r.nombre_vsix()
        )),
        "{}",
        cabezas[0]
    );
    assert_eq!(
        bajar_vsix(&canal_en(puerto_caido()), &r, &destino).unwrap(),
        Resultado::YaPresente
    );
}

/// Caza: dar por buena una VSIX alterada (misma longitud: solo la huella la distingue) o de otra
/// longitud. No queda nada en el destino ni parcial.
#[test]
fn una_vsix_alterada_se_rechaza_y_no_deja_rastro() {
    for (nombre, servida) in [("huella", None), ("largo", Some(3100usize))] {
        let t = Temporal::nueva(&format!("vsix-alterada-{nombre}"));
        let contenido = cuerpo(3000);
        let r = release_con_vsix("5.1.0", 64, &contenido);
        let mut falsa = r.clone();
        falsa.vsix = Some(match servida {
            Some(n) => cuerpo(n),
            None => {
                let mut c = contenido.clone();
                c[1500] ^= 1;
                c
            }
        });
        let (p, h) = servir(&falsa, 1);
        let destino = t.0.join(r.nombre_vsix());
        let e = bajar_vsix(&canal_en(p), &r, &destino).unwrap_err();
        h.join().unwrap();
        assert!(
            if nombre == "largo" {
                matches!(
                    e,
                    ErrorCanal::Descarga(ErrorDescarga::Red(
                        ErrorHttp::DescargaDemasiadoGrande { .. }
                    ))
                )
            } else {
                matches!(
                    e,
                    ErrorCanal::Descarga(ErrorDescarga::HuellaDistinta { .. })
                )
            },
            "{nombre}: {e}"
        );
        assert!(!destino.exists(), "{nombre}");
        assert!(
            !crate::red::descarga::ruta_parcial(&destino).exists(),
            "{nombre}"
        );
    }
}

/// Caza: la VSIX que se contradice en la longitud (huella buena, tamaño declarado otro) se rechaza
/// y el fichero recién bajado se borra.
#[test]
fn una_vsix_que_se_contradice_en_la_longitud_se_rechaza() {
    let t = Temporal::nueva("vsix-contradice");
    let c = cuerpo(2000);
    let c64 = cuerpo(64);
    let r = release_completa("5.1.0", &c64, 64, Some((&c, 2001)));
    let (p, h) = servir(&r, 1);
    let destino = t.0.join(r.nombre_vsix());
    let e = bajar_vsix(&canal_en(p), &r, &destino).unwrap_err();
    h.join().unwrap();
    assert!(
        matches!(
            e,
            ErrorCanal::LongitudDistinta {
                declarada: 2001,
                obtenida: 2000
            }
        ),
        "{e}"
    );
    assert!(!destino.exists());
}

/// Caso opuesto al del ejecutable: una VSIX previa que no cumple se BORRA y se vuelve a bajar
/// (la carpeta es nuestra); si no, cada reintento fallaría igual para siempre.
#[test]
fn una_vsix_previa_que_no_cumple_se_reemplaza() {
    let t = Temporal::nueva("vsix-previa");
    let contenido = cuerpo(1000);
    let r = release_con_vsix("5.1.0", 64, &contenido);
    let destino = t.0.join(r.nombre_vsix());
    std::fs::write(&destino, b"resto de otra descarga").unwrap();
    let (p, h) = servir(&r, 1);
    let res = bajar_vsix(&canal_en(p), &r, &destino).unwrap();
    h.join().unwrap();
    assert!(matches!(res, Resultado::Descargado { .. }), "{res:?}");
    assert_eq!(std::fs::read(&destino).unwrap(), contenido);
}

#[test]
fn una_release_sin_vsix_para_el_objetivo_no_baja_nada() {
    let t = Temporal::nueva("vsix-sin");
    let sin = release("5.1.0", 100);
    let v = Manifiesto::verificar(sin.manifiesto.as_bytes(), sin.firma.as_bytes(), &llavero(1))
        .unwrap();
    let e = canal_en(puerto_caido())
        .bajar_extension(&v, OBJETIVO, &t.0.join("x"), &mut |_| {}, &opciones())
        .unwrap_err();
    assert!(
        matches!(
            e,
            ErrorCanal::SinActivo(ErrorManifiesto::SinExtensionParaObjetivo { .. })
        ),
        "{e}"
    );
    // Y con una VSIX de OTRO objetivo en la release, la de este tampoco aparece.
    let con = release_con_vsix("5.1.0", 100, b"v");
    let v = Manifiesto::verificar(con.manifiesto.as_bytes(), con.firma.as_bytes(), &llavero(1))
        .unwrap();
    let e = canal_en(puerto_caido())
        .bajar_extension(
            &v,
            Objetivo::MacosX86_64,
            &t.0.join("x"),
            &mut |_| {},
            &opciones(),
        )
        .unwrap_err();
    assert!(matches!(e, ErrorCanal::SinActivo(_)), "{e}");
}
