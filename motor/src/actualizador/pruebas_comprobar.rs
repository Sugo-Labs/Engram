//! Pruebas de la comprobación de versión: veredicto, qué se anota en la caché (un fallo conserva la
//! última versión conocida), llavero vacío cerrado, servidor caído, exclusión de dos consultas a la
//! vez y el interruptor. Todo contra un servidor local con llavero de prueba.

use super::cache::{self, Comprobacion};
use super::canal::Canal;
use super::comprobar::*;
use super::llavero::Llavero;
use super::pruebas_canal::{canal_en, llavero, opciones, puerto_caido, release, servir, Temporal};
use super::version::Version;
use crate::config::Config;
use crate::red::descarga::pruebas::{respuesta, servidor};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

const AHORA: i64 = 1_796_551_200_000;

fn v(t: &str) -> Version {
    Version::leer(t).unwrap()
}

fn ruta_cache(t: &Temporal) -> PathBuf {
    t.0.join("data").join("update-check.json")
}

fn comprobar_en(
    canal: &Canal,
    llavero: &Llavero,
    ruta: &Path,
    actual: &str,
    exclusion: &Exclusion,
) -> Resultado {
    comprobar_con(
        exclusion,
        canal,
        llavero,
        &opciones(),
        ruta,
        v(actual),
        AHORA,
    )
}

/// Deja en la caché una versión conocida y vigente, como si una comprobación anterior hubiera ido
/// bien: lo que un fallo posterior NO debe borrar.
fn sembrar_ultima(ruta: &Path, ultima: &str) {
    cache::registrar_exito(ruta, AHORA - 1000, Some(v("5.0.0")), v(ultima)).unwrap();
}

fn leida(ruta: &Path) -> Comprobacion {
    cache::leer(ruta).unwrap()
}

#[test]
fn hay_nueva_solo_si_la_publicada_es_estrictamente_mayor() {
    for (publicada, actual, esperado) in [
        ("5.1.0", "5.0.0", Resultado::HayNueva(v("5.1.0"))),
        ("5.1.0", "5.1.0", Resultado::AlDia),
        // Publicada menor que la instalada (build propia más nueva): al día, no «retroceso».
        ("5.1.0", "5.2.0", Resultado::AlDia),
        // Se comparan números, no texto: 5.10.0 > 5.9.0.
        ("5.10.0", "5.9.0", Resultado::HayNueva(v("5.10.0"))),
    ] {
        let t = Temporal::nueva("veredicto");
        let (p, h) = servir(&release(publicada, 64), 2);
        let r = comprobar_en(
            &canal_en(p),
            &llavero(1),
            &ruta_cache(&t),
            actual,
            &Exclusion::nueva(),
        );
        h.join().unwrap();
        assert_eq!(r, esperado, "{publicada} vs {actual}");
        // Éxito: se anota la publicada, la instalada y se limpia el error.
        let c = leida(&ruta_cache(&t));
        assert_eq!(c.ultima, Some(v(publicada)));
        assert_eq!(c.actual, Some(v(actual)));
        assert_eq!(c.error, None);
        assert_eq!(c.comprobada_ms, AHORA as f64);
    }
}

/// Caza: un fallo que borra `latest` (R-1). Firma mala = fallo de confianza, no de red.
#[test]
fn un_fallo_de_firma_se_anota_y_conserva_la_ultima_conocida() {
    let t = Temporal::nueva("fallo-firma");
    sembrar_ultima(&ruta_cache(&t), "9.0.0");
    let (p, h) = servir(&release("5.1.0", 64), 2);
    let r = comprobar_en(
        &canal_en(p),
        &llavero(2), // la release está firmada con la clave 1: no se reconoce
        &ruta_cache(&t),
        "5.0.0",
        &Exclusion::nueva(),
    );
    h.join().unwrap();
    let Resultado::NoSePudo(motivo) = r else {
        panic!("se esperaba NoSePudo, llegó {r:?}")
    };
    assert!(motivo.contains("no es de confianza"), "{motivo}");
    let c = leida(&ruta_cache(&t));
    assert_eq!(c.ultima, Some(v("9.0.0")), "el fallo no borra la última");
    assert_eq!(c.error.as_deref(), Some(motivo.as_str()));
    assert_eq!(
        c.comprobada_ms, AHORA as f64,
        "y renueva la hora (sin martillear)"
    );
}

/// Caza: lo mismo con el servidor caído, y que sin caché previa el fallo la crea sin `latest`.
#[test]
fn con_el_servidor_caido_se_anota_el_fallo_y_se_conserva_la_ultima() {
    let t = Temporal::nueva("fallo-red");
    let ruta = ruta_cache(&t);
    let r = comprobar_en(
        &canal_en(puerto_caido()),
        &llavero(1),
        &ruta,
        "5.0.0",
        &Exclusion::nueva(),
    );
    assert!(matches!(r, Resultado::NoSePudo(_)), "{r:?}");
    let c = leida(&ruta);
    assert_eq!((c.ultima, c.error.is_some()), (None, true));
    sembrar_ultima(&ruta, "9.0.0");
    comprobar_en(
        &canal_en(puerto_caido()),
        &llavero(1),
        &ruta,
        "5.0.0",
        &Exclusion::nueva(),
    );
    assert_eq!(leida(&ruta).ultima, Some(v("9.0.0")));
}

/// El llavero vacío de hoy: cerrado, con su motivo, anotado como fallo y sin borrar `latest`.
#[test]
fn el_llavero_vacio_da_no_se_pudo_cerrado_y_anota_el_fallo() {
    let t = Temporal::nueva("llavero-vacio");
    let ruta = ruta_cache(&t);
    sembrar_ultima(&ruta, "9.0.0");
    let vacio = Llavero::de_prueba(None, None).unwrap();
    let r = comprobar_en(
        &canal_en(puerto_caido()),
        &vacio,
        &ruta,
        "5.0.0",
        &Exclusion::nueva(),
    );
    let Resultado::NoSePudo(motivo) = r else {
        panic!("se esperaba NoSePudo, llegó {r:?}")
    };
    assert!(motivo.contains("ninguna clave"), "{motivo}");
    let c = leida(&ruta);
    assert_eq!(c.ultima, Some(v("9.0.0")));
    assert_eq!(c.error.as_deref(), Some(motivo.as_str()));
}

/// Caza: dos comprobaciones a la vez abren dos consultas. La segunda no consulta ni anota; el
/// servidor ve solo las dos peticiones (manifiesto y firma) de la primera.
#[test]
fn dos_comprobaciones_a_la_vez_hacen_una_sola_consulta() {
    let t = Temporal::nueva("exclusion");
    let ruta = ruta_cache(&t);
    let rel = release("5.1.0", 64);
    let (llega, espera) = mpsc::channel();
    let m = rel.manifiesto.clone();
    let f = rel.firma.clone();
    // El servidor retiene la primera respuesta hasta que la prueba lanza la segunda comprobación.
    let (p, h) = servidor(2, move |n, _| {
        if n == 0 {
            llega.send(()).unwrap();
            thread::sleep(Duration::from_millis(400));
        }
        let cuerpo = if n == 0 { &m } else { &f };
        respuesta(
            "200 OK",
            &format!("Content-Length: {}\r\n", cuerpo.len()),
            cuerpo.as_bytes(),
        )
    });
    let exclusion = std::sync::Arc::new(Exclusion::nueva());
    let primera = {
        let (exclusion, ruta) = (exclusion.clone(), ruta.clone());
        thread::spawn(move || comprobar_en(&canal_en(p), &llavero(1), &ruta, "5.0.0", &exclusion))
    };
    espera.recv_timeout(Duration::from_secs(5)).unwrap();
    // La primera está en vuelo: la segunda ni abre la red (el puerto sigue siendo el mismo, pero
    // si consultara, el servidor recibiría una conexión más y la cuenta final no sería 2).
    let segunda = comprobar_en(&canal_en(p), &llavero(1), &ruta, "5.0.0", &exclusion);
    assert_eq!(segunda, Resultado::EnCurso);
    assert!(
        !ruta.exists(),
        "la segunda no anota nada mientras la primera no termina"
    );
    assert_eq!(primera.join().unwrap(), Resultado::HayNueva(v("5.1.0")));
    assert_eq!(
        h.join().unwrap().len(),
        2,
        "una sola consulta: manifiesto y firma"
    );
    // Y la bandera se suelta al terminar: una tercera ya consulta.
    let (p2, h2) = servir(&rel, 2);
    assert_eq!(
        comprobar_en(&canal_en(p2), &llavero(1), &ruta, "5.0.0", &exclusion),
        Resultado::HayNueva(v("5.1.0"))
    );
    h2.join().unwrap();
}

/// Caza: una bandera que se queda tomada si la consulta entra en pánico (el guardián la suelta al
/// caer, también deshaciendo la pila).
#[test]
fn la_bandera_se_suelta_aunque_la_consulta_entre_en_panico() {
    let e = Exclusion::nueva();
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _turno = e.tomar().unwrap();
        assert!(e.tomar().is_none(), "mientras está tomada, nadie más");
        panic!("fallo simulado");
    }));
    assert!(r.is_err());
    assert!(e.tomar().is_some(), "soltada al deshacer la pila");
}

/// El interruptor apaga la comprobación del proceso sin abrir la red ni tocar la caché: se prueba
/// con el valor apagado; la rama «encendida» abriría la red real y no se ejecuta en pruebas.
#[test]
fn el_interruptor_apaga_la_comprobacion_sin_tocar_la_cache() {
    for valor in ["1", "true", "TRUE", " 1 "] {
        let t = Temporal::nueva("interruptor");
        let config = Config::desde_pares([(INTERRUPTOR, valor)]);
        let r = comprobar_del_proceso(&config, &ruta_cache(&t));
        let Resultado::NoSePudo(m) = r else {
            panic!("se esperaba NoSePudo, llegó {r:?}")
        };
        assert!(m.contains(INTERRUPTOR), "{m}");
        assert!(!ruta_cache(&t).exists());
    }
}
