//! Pruebas de la descarga de ficheros contra un servidor HTTP LOCAL (sin internet): entero, con
//! redirección, cortado y reanudado, con huella equivocada, fichero ya presente y verificación de
//! huella de un fichero en disco.

use super::*;
use crate::red::conexion::Plazos;
use std::io::Write;
use std::net::TcpListener;
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// Carpeta temporal que se borra al pasar y se conserva al fallar.
struct Carpeta(PathBuf);

impl Carpeta {
    fn nueva(nombre: &str) -> Carpeta {
        let d = std::env::temp_dir().join(format!(
            "engram-red-descarga-{nombre}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        Carpeta(d)
    }
}

impl Drop for Carpeta {
    fn drop(&mut self) {
        if !thread::panicking() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

/// Servidor que atiende `conexiones` peticiones en orden: a cada una le contesta lo que devuelva
/// `guion(n, cabeza)` y cierra. Devuelve el puerto y las cabezas recibidas.
pub(crate) fn servidor(
    conexiones: usize,
    guion: impl Fn(usize, &str) -> Vec<u8> + Send + 'static,
) -> (u16, JoinHandle<Vec<String>>) {
    let oyente = TcpListener::bind("127.0.0.1:0").unwrap();
    let puerto = oyente.local_addr().unwrap().port();
    let hilo = thread::spawn(move || {
        let mut cabezas = Vec::new();
        for n in 0..conexiones {
            let (mut s, _) = oyente.accept().unwrap();
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut datos = Vec::new();
            let mut b = [0u8; 1];
            while !datos.ends_with(b"\r\n\r\n") {
                if std::io::Read::read(&mut s, &mut b).unwrap_or(0) == 0 {
                    break;
                }
                datos.push(b[0]);
            }
            let cabeza = String::from_utf8_lossy(&datos).into_owned();
            let _ = s.write_all(&guion(n, &cabeza));
            let _ = s.flush();
            cabezas.push(cabeza);
        }
        cabezas
    });
    (puerto, hilo)
}

fn opciones() -> Opciones {
    Opciones {
        plazos: Plazos {
            conexion: Duration::from_secs(5),
            inactividad: Duration::from_secs(2),
        },
        plazo_total: None,
        max_redirecciones: 3,
        tope_respuesta: 1024,
        agente: "prueba/1".to_string(),
    }
}

/// Cuerpo de prueba reconocible (sin patrones repetidos que enmascaren un desplazamiento).
pub(crate) fn cuerpo(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 7 % 251) as u8).collect()
}

pub(crate) fn respuesta(estado: &str, cabeceras: &str, cuerpo: &[u8]) -> Vec<u8> {
    let mut v = format!("HTTP/1.1 {estado}\r\n{cabeceras}\r\n").into_bytes();
    v.extend_from_slice(cuerpo);
    v
}

fn bajar(destino: &Path, puerto: u16, huella: Option<&Huella>) -> Result<Resultado, ErrorDescarga> {
    asegurar_fichero(
        destino,
        &format!("http://127.0.0.1:{puerto}/modelo.gguf"),
        huella,
        &mut |_| {},
        &opciones(),
        None,
    )
}

#[test]
fn fichero_servido_entero() {
    let c = Carpeta::nueva("entero");
    let datos = cuerpo(5000);
    let d = datos.clone();
    let (p, h) = servidor(1, move |_, _| {
        respuesta("200 OK", &format!("Content-Length: {}\r\n", d.len()), &d)
    });
    let destino = c.0.join("modelos").join("m.gguf");
    let r = bajar(&destino, p, Some(&Huella::de_contenido(&datos))).unwrap();
    assert_eq!(
        r,
        Resultado::Descargado {
            bytes: 5000,
            reanudados: 0
        }
    );
    assert_eq!(fs::read(&destino).unwrap(), datos);
    assert!(!ruta_parcial(&destino).exists(), "el parcial se renombra");
    h.join().unwrap();
}

#[test]
fn sigue_la_redireccion_a_otro_servidor() {
    let c = Carpeta::nueva("redir");
    let datos = cuerpo(300);
    let d = datos.clone();
    let (p2, h2) = servidor(1, move |_, _| {
        respuesta("200 OK", &format!("Content-Length: {}\r\n", d.len()), &d)
    });
    let (p1, h1) = servidor(1, move |_, _| {
        respuesta(
            "302 Found",
            &format!("Location: http://127.0.0.1:{p2}/real\r\nContent-Length: 0\r\n"),
            b"",
        )
    });
    let destino = c.0.join("m.gguf");
    bajar(&destino, p1, None).unwrap();
    assert_eq!(fs::read(&destino).unwrap(), datos);
    h1.join().unwrap();
    assert!(h2.join().unwrap()[0].starts_with("GET /real"));
}

#[test]
fn cortado_a_medias_y_reanudado_por_rango() {
    let c = Carpeta::nueva("reanuda");
    let datos = cuerpo(100);
    let d = datos.clone();
    let (p, h) = servidor(2, move |n, cabeza| {
        if n == 0 {
            // Anuncia 100 bytes y manda 40: el cliente ve un corte.
            respuesta("200 OK", "Content-Length: 100\r\n", &d[..40])
        } else {
            assert!(cabeza.contains("Range: bytes=40-"), "{cabeza}");
            respuesta(
                "206 Partial Content",
                "Content-Range: bytes 40-99/100\r\nContent-Length: 60\r\n",
                &d[40..],
            )
        }
    });
    let destino = c.0.join("m.gguf");
    let e = bajar(&destino, p, None).unwrap_err();
    assert!(
        matches!(e, ErrorDescarga::Red(ErrorHttp::CuerpoCortado { .. })),
        "{e}"
    );
    assert!(!destino.exists(), "el destino no queda a medias");
    assert_eq!(fs::metadata(ruta_parcial(&destino)).unwrap().len(), 40);
    let r = bajar(&destino, p, Some(&Huella::de_contenido(&datos))).unwrap();
    assert_eq!(
        r,
        Resultado::Descargado {
            bytes: 100,
            reanudados: 40
        }
    );
    assert_eq!(fs::read(&destino).unwrap(), datos);
    assert_eq!(h.join().unwrap().len(), 2);
}

#[test]
fn huella_equivocada_se_rechaza_y_no_deja_nada() {
    let c = Carpeta::nueva("huella");
    let datos = cuerpo(2000);
    let d = datos.clone();
    let (p, h) = servidor(1, move |_, _| {
        respuesta("200 OK", &format!("Content-Length: {}\r\n", d.len()), &d)
    });
    let destino = c.0.join("m.gguf");
    let e = bajar(&destino, p, Some(&Huella::de_contenido(b"otra cosa"))).unwrap_err();
    assert!(matches!(e, ErrorDescarga::HuellaDistinta { .. }), "{e}");
    assert!(!destino.exists());
    assert!(
        !ruta_parcial(&destino).exists(),
        "un parcial corrupto no se conserva"
    );
    h.join().unwrap();
}

#[test]
fn fichero_ya_presente_no_abre_la_red() {
    let c = Carpeta::nueva("presente");
    let destino = c.0.join("m.gguf");
    fs::write(&destino, b"ya esta").unwrap();
    // Puerto sin nadie escuchando: si intentara descargar, fallaría.
    let libre = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    assert_eq!(bajar(&destino, libre, None).unwrap(), Resultado::YaPresente);
    assert_eq!(fs::read(&destino).unwrap(), b"ya esta");
}

#[test]
fn error_http_no_deja_parcial_vacio() {
    let c = Carpeta::nueva("e404");
    let (p, h) = servidor(1, |_, _| {
        respuesta("404 Not Found", "Content-Length: 0\r\n", b"")
    });
    let destino = c.0.join("m.gguf");
    let e = bajar(&destino, p, None).unwrap_err();
    assert!(
        matches!(
            e,
            ErrorDescarga::Red(ErrorHttp::EstadoNoExitoso { estado: 404 })
        ),
        "{e}"
    );
    assert!(!ruta_parcial(&destino).exists());
    h.join().unwrap();
}

#[test]
fn verificar_huella_de_un_fichero_presente() {
    let c = Carpeta::nueva("verifica");
    let datos = cuerpo(3000);
    let ruta = c.0.join("f.bin");
    fs::write(&ruta, &datos).unwrap();
    let buena = Huella::de_contenido(&datos);
    verificar_huella(&ruta, Some(&buena)).unwrap();
    // Un byte cambiado.
    let mut otro = datos.clone();
    otro[10] ^= 1;
    let e = verificar_huella(&ruta, Some(&Huella::de_contenido(&otro))).unwrap_err();
    assert!(
        matches!(&e, ErrorDescarga::HuellaDistinta { esperada, obtenida }
            if *esperada == Huella::de_contenido(&otro) && *obtenida == buena),
        "{e}"
    );
    assert_eq!(
        fs::read(&ruta).unwrap(),
        datos,
        "verificar no toca el fichero"
    );
}

#[test]
fn verificar_huella_de_un_fichero_truncado_falla() {
    let c = Carpeta::nueva("truncado");
    let datos = cuerpo(3000);
    let ruta = c.0.join("f.bin");
    fs::write(&ruta, &datos[..2999]).unwrap();
    let e = verificar_huella(&ruta, Some(&Huella::de_contenido(&datos))).unwrap_err();
    assert!(matches!(e, ErrorDescarga::HuellaDistinta { .. }), "{e}");
}

#[test]
fn verificar_sin_huella_esperada_no_abre_el_fichero() {
    // Sin huella no hay nada que comprobar, ni siquiera que el fichero exista.
    let c = Carpeta::nueva("sin-huella");
    verificar_huella(&c.0.join("no-existe"), None).unwrap();
}

#[test]
fn verificar_un_fichero_ausente_es_error_de_disco() {
    let c = Carpeta::nueva("ausente");
    let e =
        verificar_huella(&c.0.join("no-existe"), Some(&Huella::de_contenido(b"x"))).unwrap_err();
    assert!(matches!(e, ErrorDescarga::Disco { .. }), "{e}");
}

fn bajar_con_tope(destino: &Path, puerto: u16, tope: u64) -> Result<Resultado, ErrorDescarga> {
    asegurar_fichero(
        destino,
        &format!("http://127.0.0.1:{puerto}/activo"),
        None,
        &mut |_| {},
        &opciones(),
        Some(tope),
    )
}

fn es_demasiado_grande(r: &Result<Resultado, ErrorDescarga>) -> bool {
    matches!(
        r,
        Err(ErrorDescarga::Red(
            ErrorHttp::DescargaDemasiadoGrande { .. }
        ))
    )
}

/// Causa raíz: la descarga no tenía tope y el tamaño firmado del manifiesto solo se comparaba al
/// final; un canal hostil podía llenar el disco y el parcial se conservaba para reanudar.
#[test]
fn un_cuerpo_declarado_mayor_que_el_tope_no_escribe_nada() {
    let c = Carpeta::nueva("tope-declarado");
    let (p, h) = servidor(1, |_, _| {
        respuesta("200 OK", "Content-Length: 5000\r\n", &cuerpo(5000))
    });
    let destino = c.0.join("activo");
    let r = bajar_con_tope(&destino, p, 1000);
    assert!(es_demasiado_grande(&r), "{r:?}");
    assert!(!destino.exists() && !ruta_parcial(&destino).exists());
    h.join().unwrap();
}

#[test]
fn un_flujo_que_pasa_del_tope_se_corta_y_borra_el_parcial() {
    let c = Carpeta::nueva("tope-flujo");
    // Sin `Content-Length`: el cuerpo llega hasta el cierre y no hay tamaño que mirar antes.
    let (p, h) = servidor(1, |_, _| {
        respuesta("200 OK", "Connection: close\r\n", &cuerpo(5000))
    });
    let destino = c.0.join("activo");
    let r = bajar_con_tope(&destino, p, 1000);
    assert!(es_demasiado_grande(&r), "{r:?}");
    assert!(!destino.exists() && !ruta_parcial(&destino).exists());
    h.join().unwrap();
}

#[test]
fn un_parcial_ya_mayor_que_el_tope_se_borra_sin_abrir_la_red() {
    let c = Carpeta::nueva("tope-parcial");
    let destino = c.0.join("activo");
    fs::write(ruta_parcial(&destino), cuerpo(2000)).unwrap();
    // Puerto sin servidor: si intentara la red, el error sería de conexión y no de tope.
    let r = bajar_con_tope(&destino, 9, 1000);
    assert!(es_demasiado_grande(&r), "{r:?}");
    assert!(!ruta_parcial(&destino).exists());
}

#[test]
fn con_el_tope_exacto_la_descarga_se_completa() {
    let c = Carpeta::nueva("tope-exacto");
    let datos = cuerpo(1000);
    let d = datos.clone();
    let (p, h) = servidor(1, move |_, _| {
        respuesta("200 OK", "Content-Length: 1000\r\n", &d)
    });
    let destino = c.0.join("activo");
    bajar_con_tope(&destino, p, 1000).unwrap();
    assert_eq!(fs::read(&destino).unwrap(), datos);
    h.join().unwrap();
}
