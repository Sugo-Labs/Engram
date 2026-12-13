// Código de prueba: un pánico ES el fallo del test. clippy.toml solo exime a las `#[test]`, no a sus ayudantes.
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]

//! La guarda del diario del actualizador, de punta a punta como PROCESO: el demonio de una raíz 5.0
//! fabricada en un cajón temporal se NIEGA a arrancar (sin enlazar, sin testigo y sin crear la
//! base) cuando el diario dice que una sustitución quedó a medias o no se entiende, nombrando
//! `engram actualizar --recuperar`; y arranca con normalidad en `reposo`, `preparando` y
//! `colocado` (esta última es la fase en la que el propio flujo prueba al nuevo).
//!
//! Aislamiento: hogar, temporal, base y tubería del cajón; nunca se toca el demonio real.

mod demonio_proceso;

use demonio_proceso::comun::cajon::Cajon;
use demonio_proceso::comun::entorno;
use demonio_proceso::{entorno_aislado, Proceso};
use engram_motor::actualizador::diario::{
    ruta_en, CopiaBase, Diario, Fase, Operacion, Origen, PasoRestauracion, Restauracion,
};
use engram_motor::actualizador::Version;
use engram_motor::cifra::Huella;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::Duration;

const EXE: &str = env!("CARGO_BIN_EXE_engram");
const TOPE: Duration = Duration::from_secs(20);

fn op() -> Operacion {
    let v = |t: &str| Version::leer(t).unwrap();
    Operacion::nueva(
        v("5.0.0"),
        Huella::desde_bytes([1; 32]),
        v("5.1.0"),
        Huella::desde_bytes([2; 32]),
    )
    .unwrap()
}

/// Deja en `datos` el diario que describe `nombre` recorriendo SOLO transiciones legales: una fase
/// del flujo (`preparando`, `colocando`, `colocado`, `volviendo`, `restaurando`) o uno de los dos
/// casos aparte, `reposo` (sin diario) e `ilegible` (fichero que no se entiende).
fn diario_en(datos: &Path, nombre: &str) {
    let ruta = ruta_en(datos);
    let mut d = Diario::vacio();
    let copia = || {
        CopiaBase::nueva(
            datos.join("memories.db"),
            datos.join("pre-5.0.0").join("memories.db"),
            Huella::desde_bytes([9; 32]),
        )
        .unwrap()
    };
    match nombre {
        "reposo" => return,
        "ilegible" => {
            std::fs::write(&ruta, b"{ no es un diario").unwrap();
            return;
        }
        _ => {}
    }
    d.anotar(&ruta, Fase::Preparando(op())).unwrap();
    if nombre == "preparando" {
        return;
    }
    d.anotar_base(&ruta, 2, 3, Some(copia())).unwrap();
    d.anotar(&ruta, Fase::Colocando(op())).unwrap();
    if nombre == "colocando" {
        return;
    }
    d.anotar(&ruta, Fase::Colocado(op())).unwrap();
    match nombre {
        "colocado" => {}
        "volviendo" => d.anotar(&ruta, Fase::Volviendo(op())).unwrap(),
        "restaurando" => d
            .anotar(
                &ruta,
                Fase::Restaurando(Restauracion {
                    op: op(),
                    origen: Origen::Colocada,
                    paso: PasoRestauracion::Copiar,
                    apartado: 0,
                }),
            )
            .unwrap(),
        otro => panic!("fase desconocida: {otro}"),
    }
}

/// Un cajón con una raíz 5.0 (ejecutable copiado a `bin/`, marcador) y el diario pedido; lanza
/// `bin/engram demonio` sin esperar.
struct Montaje {
    cajon: PathBuf,
    bd: PathBuf,
    hijo: Child,
    _limpieza: Cajon,
}

fn lanzar(prueba: &str, fase: &str) -> Montaje {
    let limpieza = Cajon::nuevo(&format!("guarda-{prueba}-{fase}"));
    let cajon = limpieza.cajon.clone();
    let exe = limpieza.instalar(EXE);
    diario_en(&limpieza.raiz().join("data"), fase);
    let bd = cajon.join("memorias.db");
    // Sin `ENGRAM_DAEMON=0` de `Cajon::orden`: aquí el proceso ES el demonio.
    let mut orden = entorno::aislada(&exe, &cajon, &limpieza.tmp());
    orden
        .arg("demonio")
        .envs(entorno_aislado(&cajon, &bd, &[]))
        .current_dir(limpieza.ws())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    entorno::comprobar_confinado(&orden, &cajon);
    Montaje {
        hijo: orden.spawn().unwrap(),
        cajon,
        bd,
        _limpieza: limpieza,
    }
}

/// Espera la salida del hijo (muere en `TOPE` si no se niega) y recoge su stderr.
fn salida_o_matar(m: &mut Montaje) -> (Option<i32>, String) {
    let estado = demonio_proceso::comun::proceso::esperar_o_matar(
        &mut m.hijo,
        TOPE,
        "el demonio no se negó ni salió",
    );
    let mut err = String::new();
    if let Some(mut s) = m.hijo.stderr.take() {
        std::io::Read::read_to_string(&mut s, &mut err).unwrap();
    }
    (estado.code(), err)
}

#[test]
fn el_demonio_se_niega_con_el_diario_a_medias_o_ilegible() {
    for fase in ["colocando", "restaurando", "volviendo", "ilegible"] {
        let mut m = lanzar("niega", fase);
        let (codigo, err) = salida_o_matar(&mut m);
        assert_eq!(codigo, Some(1), "{fase}: {err}");
        assert!(
            err.contains("engram actualizar --recuperar"),
            "{fase}: {err}"
        );
        // Sin enlace, sin testigo y sin base: no se abrió ni se creó nada.
        assert!(!m.cajon.join("daemon.token").exists(), "{fase}: testigo");
        assert!(!m.bd.exists(), "{fase}: base creada");
        let log = std::fs::read_to_string(m.cajon.join("daemon.log")).unwrap_or_default();
        assert!(log.contains("fallo en el arranque"), "{fase}: {log}");
    }
}

#[test]
fn el_demonio_arranca_en_reposo_preparando_y_colocado() {
    for fase in ["reposo", "preparando", "colocado"] {
        let m = lanzar("abre", fase);
        let mut p = Proceso::adoptar(Some(m.hijo), m.cajon.clone(), m.bd.clone());
        p.esperar_listo();
        assert!(p.apagar().is_some(), "{fase}: no se apagó");
        drop(m._limpieza);
    }
}
