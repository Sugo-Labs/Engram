#![expect(
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]
//! DUEÑO ÚNICO del arranque del bróker de la Colmena REAL (Node) como proceso hijo, para las
//! pruebas que cruzan nodos de Rust con él.
//!
//! El repositorio del bróker se LEE y se EJECUTA, nunca se toca: llega por
//! [`VARIABLE_REPO`] (su carpeta), `node` por [`VARIABLE_NODE`] o, si no está, por el `PATH`. El
//! bróker valida los carnets contra el JWKS de un panel (`BROKER_PANEL_JWKS_URL`): en las pruebas
//! es el panel falso del propio banco, así que no hay ninguna clave real ni ningún `.env`.
//!
//! Disciplina: solo 127.0.0.1 al conectar y un puerto libre elegido por la prueba, un entorno
//! limpio de `BROKER_*` heredados (una variable del desarrollador no puede cambiar el bróker de la
//! prueba) y el hijo muere al soltarse el valor, también si la prueba falla. Si la prueba falla se
//! vuelca el registro del bróker: es lo único que dice por qué rechazó algo.
//!
//! Sin la variable de la carpeta la prueba FALLA, salvo que se declare a propósito la renuncia
//! [`RENUNCIA_BROKER_NODE`](super::sin_modelos::RENUNCIA_BROKER_NODE) (la integración continua no
//! tiene el bróker): entonces se omite con un aviso, con la misma regla que los modelos.

use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use engram_motor::cifra::uuid_v4;
use engram_motor::json::{leer, Valor};
use engram_motor::red::http::{pedir, Opciones, Peticion};
use engram_motor::red::Url;

use super::proceso::{esperar_hasta, HijoGuardado};
use super::sin_modelos::{omitir_si_falta_con, RENUNCIA_BROKER_NODE};

/// Variable con la carpeta del repositorio del bróker de Node (la que contiene `src/broker.js`).
pub const VARIABLE_REPO: &str = "ENGRAM_PRUEBAS_BROKER_NODE";

/// Variable con la ruta del ejecutable `node`; sin ella se busca en el `PATH`.
pub const VARIABLE_NODE: &str = "ENGRAM_PRUEBAS_NODE";

/// Plazo para que el bróker diga que escucha y para cada espera de un suceso suyo.
const PLAZO: Duration = Duration::from_secs(20);

/// Cómo se anuncian en la salida de error las líneas de registro del bróker (`console.error`).
const PREFIJO_REGISTRO: &str = "[broker] ";

/// Dónde está el bróker de Node: su carpeta y el `node` que lo ejecuta.
#[derive(Debug, Clone)]
pub struct EntornoNode {
    repo: PathBuf,
    node: PathBuf,
}

impl EntornoNode {
    /// Resuelve el entorno para `prueba`. `None` si la prueba debe omitirse: falta la carpeta del
    /// bróker y se declaró la renuncia (el aviso ya salió por la salida de error).
    ///
    /// Falla (la prueba entera) con un mensaje que dice qué variable poner si falta la carpeta sin
    /// renuncia, si la carpeta no es el bróker o si no hay `node`.
    pub fn preparar(prueba: &str) -> Option<EntornoNode> {
        if omitir_si_falta_con(RENUNCIA_BROKER_NODE, prueba, &[VARIABLE_REPO]) {
            return None;
        }
        let repo = std::env::var_os(VARIABLE_REPO)
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                panic!(
                "{prueba}: falta {VARIABLE_REPO} (carpeta del repositorio del bróker de Node). \
                 Declara {RENUNCIA_BROKER_NODE}=1 solo si esta máquina no puede tenerlo"
            )
            });
        let entrada = repo.join("src").join("broker.js");
        assert!(
            entrada.is_file(),
            "{prueba}: {VARIABLE_REPO}={} no contiene src/broker.js",
            repo.display()
        );
        Some(EntornoNode {
            node: localizar_node(prueba),
            repo,
        })
    }
}

/// `node` por [`VARIABLE_NODE`] o, si no está definida, el primero del `PATH`.
fn localizar_node(prueba: &str) -> PathBuf {
    if let Some(ruta) = std::env::var_os(VARIABLE_NODE).map(PathBuf::from) {
        assert!(
            ruta.is_file(),
            "{prueba}: {VARIABLE_NODE}={} no es un fichero",
            ruta.display()
        );
        return ruta;
    }
    let nombre = format!("node{}", std::env::consts::EXE_SUFFIX);
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|d| d.join(&nombre))
        .find(|c| c.is_file())
        .unwrap_or_else(|| {
            panic!(
                "{prueba}: no encuentro `{nombre}` en el PATH; define {VARIABLE_NODE} con su ruta"
            )
        })
}

/// Un puerto libre de 127.0.0.1. Hay una ventana entre soltarlo y que el bróker lo abra; si la
/// pierde, el bróker muere con `EADDRINUSE` y [`BrokerNode::lanzar`] lo dice con su registro.
fn puerto_libre() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .unwrap_or_else(|e| panic!("no hay puerto libre en 127.0.0.1: {e}"))
}

/// El bróker de Node en marcha. Soltarlo lo mata.
pub struct BrokerNode {
    // Se declara primero: se mata al soltarse ANTES de unir el lector de su salida (que termina
    // al cerrarse la tubería con la muerte del proceso).
    hijo: HijoGuardado,
    lector: Option<JoinHandle<()>>,
    registro: Arc<Mutex<Vec<Valor>>>,
    puerto: u16,
    token_admin: String,
}

impl BrokerNode {
    /// Lanza `node src/broker.js` en un puerto libre y espera a que escuche. El bróker valida los
    /// carnets con el JWKS de `url_jwks` y su API de administración queda tras un secreto
    /// aleatorio de esta prueba (sin él no existe: falla cerrada).
    pub fn lanzar(entorno: &EntornoNode, url_jwks: &str) -> BrokerNode {
        let puerto = puerto_libre();
        let token_admin = uuid_v4().unwrap_or_else(|e| panic!("sin azar del sistema: {e:?}"));
        let mut orden = Command::new(&entorno.node);
        orden
            .arg(entorno.repo.join("src").join("broker.js"))
            .current_dir(&entorno.repo)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        for (nombre, _) in std::env::vars_os() {
            if nombre.to_string_lossy().starts_with("BROKER_") {
                orden.env_remove(nombre);
            }
        }
        orden
            .env("BROKER_PORT", puerto.to_string())
            .env("BROKER_PANEL_JWKS_URL", url_jwks)
            .env("BROKER_ADMIN_TOKEN", &token_admin);
        let mut hijo = HijoGuardado(
            orden
                .spawn()
                .unwrap_or_else(|e| panic!("no se pudo lanzar `{}`: {e}", entorno.node.display())),
        );
        let registro = Arc::new(Mutex::new(Vec::new()));
        let salida = hijo.stderr.take();
        let destino = Arc::clone(&registro);
        let lector = std::thread::spawn(move || {
            let Some(salida) = salida else { return };
            for linea in BufReader::new(salida).lines().map_while(Result::ok) {
                let valor = linea
                    .strip_prefix(PREFIJO_REGISTRO)
                    .and_then(|json| leer(json).ok())
                    // Una línea que no es del registro (un aviso de Node) se conserva como texto,
                    // para el volcado de un fallo.
                    .unwrap_or(Valor::Texto(linea));
                destino
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(valor);
            }
        });
        let b = BrokerNode {
            hijo,
            lector: Some(lector),
            registro,
            puerto,
            token_admin,
        };
        let escuchando = esperar_hasta(PLAZO, || {
            !b.eventos("listening").is_empty() || b.ha_muerto()
        });
        assert!(
            escuchando && !b.ha_muerto(),
            "el bróker de Node no llegó a escuchar. Registro:\n{}",
            b.volcado()
        );
        b
    }

    /// El proceso murió: al morir cierra su salida de error y el lector termina (`try_wait` pide
    /// `&mut` y chocaría con las esperas que prestan `self`).
    fn ha_muerto(&self) -> bool {
        self.lector.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// URL WebSocket del bróker.
    pub fn url_broker(&self) -> String {
        format!("ws://127.0.0.1:{}/", self.puerto)
    }

    /// Copia de los sucesos de registro con `evento` (campo `event`), en orden.
    pub fn eventos(&self, evento: &str) -> Vec<Valor> {
        self.registro
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter(|v| texto(v, "event") == evento)
            .cloned()
            .collect()
    }

    /// Espera con plazo a que haya al menos `n` sucesos `evento` que cumplan `filtro`.
    pub fn esperar_n(&self, n: usize, evento: &str, filtro: impl Fn(&Valor) -> bool) -> bool {
        esperar_hasta(PLAZO, || {
            self.eventos(evento).iter().filter(|v| filtro(v)).count() >= n
        })
    }

    /// `GET` de la API de administración (con el secreto de esta prueba) como JSON.
    pub fn admin(&self, ruta: &str) -> Valor {
        let url = Url::leer(&format!("http://127.0.0.1:{}{ruta}", self.puerto))
            .unwrap_or_else(|e| panic!("URL de administración: {e:?}"));
        let peticion = Peticion::get(url)
            .and_then(|p| p.con_cabecera("x-admin-token", &self.token_admin))
            .unwrap_or_else(|e| panic!("petición de administración: {e:?}"));
        let r = pedir(&peticion, &Opciones::default())
            .unwrap_or_else(|e| panic!("GET {ruta} al bróker: {e:?}"));
        assert_eq!(
            r.estado,
            200,
            "GET {ruta}: {}",
            String::from_utf8_lossy(&r.cuerpo)
        );
        leer(&String::from_utf8_lossy(&r.cuerpo))
            .unwrap_or_else(|e| panic!("GET {ruta} no devolvió JSON: {e:?}"))
    }

    /// Todo lo que dijo el bróker, una línea por suceso, para el mensaje de un fallo.
    pub fn volcado(&self) -> String {
        self.registro
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .map(|v| match v {
                Valor::Texto(t) => t.clone(),
                otro => engram_motor::json::escribir(otro).unwrap_or_default(),
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl Drop for BrokerNode {
    fn drop(&mut self) {
        let _ = self.hijo.0.kill();
        let _ = self.hijo.0.wait();
        if let Some(lector) = self.lector.take() {
            let _ = lector.join();
        }
        if std::thread::panicking() {
            eprintln!("--- registro del bróker de Node ---\n{}", self.volcado());
        }
    }
}

/// Texto del campo `campo` de un suceso ("" si falta).
fn texto(v: &Valor, campo: &str) -> String {
    v.campo(campo)
        .and_then(Valor::como_texto)
        .unwrap_or_default()
        .to_owned()
}
