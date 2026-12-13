// Código de prueba: un pánico ES el fallo del test. clippy.toml solo exime a las `#[test]`, no a sus ayudantes.
#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]

//! `engram actualizar --comprobar` como PROCESO aislado: salidas de texto y `--json`, códigos y qué
//! queda en la caché, contra una instalación fabricada en un cajón temporal (el ejecutable se copia
//! a `<raíz>/bin/` con su marcador: lo que decide la raíz, y con ella la caché, es dónde está el
//! binario) y con la base del canal apuntando a un servidor LOCAL por la característica de pruebas.
//!
//! Lo que demuestra esta batería es que, con un llavero SIN claves (la puerta de pruebas pide uno
//! vacío con `ENGRAM_LLAVERO_PRUEBAS=vacio`: el de producción ya lleva las suyas), la orden falla
//! cerrada SIN abrir la red (el servidor local no recibe ni una conexión), que el fallo conserva la última versión conocida y que
//! ninguna puerta de pruebas cambia eso. Los desenlaces «al día» y «hay nueva» y el flujo de
//! instalar de punta a punta, con una release firmada de verdad, los cubre `actualizar_flujo.rs`.

#[path = "../../motor/tests/comun/mod.rs"]
mod comun;

use comun::cajon::Cajon;
use comun::proceso::{stderr_de, stdout_de};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Output;

const EXE: &str = env!("CARGO_BIN_EXE_engram");

/// Instalación 5.0 fabricada y un servidor local que cuenta conexiones (no contesta a ninguna: si
/// alguien conecta, la prueba lo sabe).
struct Instalacion {
    cajon: Cajon,
    exe: PathBuf,
    oyente: TcpListener,
}

impl Instalacion {
    fn nueva(nombre: &str) -> Self {
        let cajon = Cajon::nuevo(nombre);
        let exe = cajon.instalar(EXE);
        let oyente = TcpListener::bind("127.0.0.1:0").unwrap();
        oyente.set_nonblocking(true).unwrap();
        Self { cajon, exe, oyente }
    }

    fn raiz(&self) -> PathBuf {
        self.cajon.raiz()
    }

    fn cache(&self) -> PathBuf {
        self.raiz().join("data").join("update-check.json")
    }

    fn base(&self) -> String {
        format!(
            "http://127.0.0.1:{}",
            self.oyente.local_addr().unwrap().port()
        )
    }

    fn lanzar(&self, args: &[&str], extra: &[(&str, &str)]) -> Output {
        let base = self.base();
        // Llavero vacío por defecto: lo que esta batería protege es el cierre sin claves.
        let mut todas = vec![
            ("ENGRAM_CANAL_PRUEBAS", base.as_str()),
            ("ENGRAM_LLAVERO_PRUEBAS", "vacio"),
        ];
        todas.extend_from_slice(extra);
        self.cajon.lanzar_con(&self.exe, args, &todas, None)
    }

    /// ¿Conectó alguien al servidor local?
    fn hubo_conexion(&self) -> bool {
        self.oyente.accept().is_ok()
    }
}

/// Caché de una comprobación anterior. La versión sale de `CARGO_PKG_VERSION` (su único dueño) para
/// que el siguiente bump no la deje con una versión que ya no es la instalada.
fn cache_previa() -> String {
    format!(
        r#"{{"checked_at":1,"current":"{}","latest":"v999.0.0","error":null}}"#,
        env!("CARGO_PKG_VERSION")
    )
}

/// Caza: abrir la red con un llavero que no puede aceptar nada; no decir por qué; borrar `latest`
/// con el fallo; o sacar un código distinto de 5.
#[test]
fn con_el_llavero_vacio_falla_cerrado_sin_red_y_conserva_la_ultima() {
    let i = Instalacion::nueva("actualizar-cerrado");
    std::fs::create_dir_all(i.raiz().join("data")).unwrap();
    std::fs::write(i.cache(), cache_previa()).unwrap();
    let o = i.lanzar(&["actualizar", "--comprobar"], &[]);
    assert_eq!(
        o.status.code(),
        Some(5),
        "{}{}",
        stdout_de(&o),
        stderr_de(&o)
    );
    assert!(stdout_de(&o).is_empty(), "{}", stdout_de(&o));
    assert!(stderr_de(&o).contains("ninguna clave"), "{}", stderr_de(&o));
    assert!(!i.hubo_conexion(), "el llavero vacío no debe abrir la red");
    let guardada = std::fs::read_to_string(i.cache()).unwrap();
    assert!(guardada.contains("\"latest\": \"v999.0.0\""), "{guardada}");
    assert!(guardada.contains("ninguna clave"), "{guardada}");
    assert!(
        !guardada.contains("\"checked_at\": 1,"),
        "se renueva la hora: {guardada}"
    );
}

#[test]
fn json_y_silencioso() {
    let i = Instalacion::nueva("actualizar-json");
    let o = i.lanzar(&["actualizar", "--comprobar", "--json"], &[]);
    assert_eq!(o.status.code(), Some(5));
    let s = stdout_de(&o);
    assert!(
        s.starts_with("{\"estado\":\"no_se_pudo\",\"instalada\":\"")
            && s.contains("\"motivo\":\"")
            && s.ends_with("}\n"),
        "{s}"
    );
    assert!(stderr_de(&o).is_empty(), "{}", stderr_de(&o));
    // Silencioso: sin texto y código 0 siempre.
    let o = i.lanzar(&["actualizar", "--comprobar", "--silencioso"], &[]);
    assert_eq!(o.status.code(), Some(0));
    assert!(stdout_de(&o).is_empty() && stderr_de(&o).is_empty());
    // Silencioso con JSON: el JSON se mantiene, el código es 0.
    let o = i.lanzar(
        &["actualizar", "--comprobar", "--silencioso", "--json"],
        &[],
    );
    assert_eq!(o.status.code(), Some(0));
    assert!(
        stdout_de(&o).contains("\"no_se_pudo\""),
        "{}",
        stdout_de(&o)
    );
    assert!(!i.hubo_conexion());
}

/// Caza: que el interruptor histórico no rija también la consulta explícita (R-12), o que toque la
/// caché al estar apagado.
#[test]
fn el_interruptor_apaga_la_consulta_explicita_y_no_toca_la_cache() {
    let i = Instalacion::nueva("actualizar-apagado");
    let o = i.lanzar(
        &["actualizar", "--comprobar"],
        &[("ENGRAM_DISABLE_UPDATE_CHECK", "1")],
    );
    assert_eq!(o.status.code(), Some(5));
    assert!(stderr_de(&o).contains("desactivada"), "{}", stderr_de(&o));
    assert!(!i.cache().exists());
    assert!(!i.hubo_conexion());
}

/// Sin `--comprobar` es el flujo de instalar. Con un llavero sin claves la
/// consulta falla cerrada ANTES de tocar nada: código 3, el motivo dicho, sin abrir la red y con
/// `bin/` intacto. Una bandera desconocida sigue siendo error de uso.
#[test]
fn instalar_con_el_llavero_vacio_no_toca_nada() {
    let i = Instalacion::nueva("actualizar-sin-llavero");
    let antes = std::fs::read(&i.exe).unwrap();
    for args in [
        vec!["actualizar", "--si"],
        vec!["actualizar", "--si", "--json"],
    ] {
        let o = i.lanzar(&args, &[]);
        assert_eq!(
            o.status.code(),
            Some(3),
            "{args:?}{}{}",
            stdout_de(&o),
            stderr_de(&o)
        );
        let todo = format!("{}{}", stdout_de(&o), stderr_de(&o));
        assert!(todo.contains("no se pudo comprobar"), "{todo}");
    }
    assert_eq!(std::fs::read(&i.exe).unwrap(), antes);
    let o = i.lanzar(&["actualizar", "--comprobar", "--instalar"], &[]);
    assert_eq!(o.status.code(), Some(4));
    assert!(!i.hubo_conexion());
}

/// La puerta de pruebas NO admite un destino que no sea el bucle local ni un esquema que no sea
/// https: una base ajena en `http` ni siquiera se intenta (código 5, motivo dicho, caché anotada).
#[test]
fn la_puerta_de_pruebas_no_apunta_a_otro_sitio() {
    let i = Instalacion::nueva("actualizar-base-ajena");
    let o = i.lanzar(
        &["actualizar", "--comprobar"],
        &[("ENGRAM_CANAL_PRUEBAS", "http://example.com/releases")],
    );
    assert_eq!(o.status.code(), Some(5));
    assert!(
        stderr_de(&o).contains("no es admisible"),
        "{}",
        stderr_de(&o)
    );
}
