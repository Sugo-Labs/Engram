//! Demonio FALSO en el proceso de la prueba: el esqueleto común (escucha, testigo y saludo de
//! servidor) de los demonios de mentira que necesitan las pruebas para provocar lo que el demonio
//! real no deja provocar de forma determinista (silencio, caídas a media petición, empujes,
//! errores concretos).
//!
//! Por qué en el proceso y no como proceso aparte: los falsos eran guiones de Node con el saludo
//! de `handshake.js` (D-369: en la 5.0 Node sale del repositorio). Aquí usan el transporte
//! (`Escucha`) y las pruebas del saludo REALES del motor, así que el cliente bajo prueba habla con
//! él exactamente como con un demonio: mismo extremo, mismo testigo y mismo saludo.
//!
//! Dueño ÚNICO del esqueleto: lo usan el e2e de la tubería del motor (cuatro conductas fijas) y los
//! arneses de paridad de `engram/tests` (conducta guiada por una configuración JSON). Cada uno pone
//! solo su [`Falso::lanzar`]`(instancia, conducta)`; si cambia el saludo, cambia aquí.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]
// `dead_code` lo cubre el `#![expect]` de `comun/mod.rs`.

use super::cruda::{Cruda, Lectura};
use engram_motor::json::{objeto, Valor};
use engram_motor::tuberia::extremo::Instancia;
use engram_motor::tuberia::saludo::{
    mensaje_server_hello, nuevo_nonce, prueba_cliente, prueba_servidor, pruebas_iguales,
};
use engram_motor::tuberia::transporte::Escucha;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

/// Versión que anuncia el falso en su `server_hello`: la que guardan los vectores de los hooks y
/// del servidor MCP, que la grabaron contra el falso de Node.
pub const VERSION_FALSA: &str = "0.0.0-falso";

/// Lo que hace el falso con cada conexión que supera el saludo: recibe la conexión, su número de
/// orden entre las AUTENTICADAS (0 la primera) y la escucha, para quien quiera dejar de escuchar a
/// media prueba. Termina cuando decide o cuando el cliente cierra.
pub trait Conducta: Fn(Cruda, usize, &Escucha) + Send + Sync + 'static {}

impl<F: Fn(Cruda, usize, &Escucha) + Send + Sync + 'static> Conducta for F {}

/// Un demonio falso escuchando en el extremo de una base, con su testigo en disco. Al soltarse deja
/// de escuchar, retira el socket y borra su testigo: un testigo huérfano haría que el apagado de
/// las pruebas esperase su tope intentando conectar con un extremo muerto.
pub struct Falso {
    escucha: Arc<Escucha>,
    aceptador: Option<JoinHandle<()>>,
    ruta_token: PathBuf,
}

impl Falso {
    /// Escribe un testigo nuevo (32 bytes al azar en hexadecimal, como el de un demonio real) en
    /// `instancia.ruta_token`, escucha en `instancia.extremo` y atiende cada conexión en su hilo:
    /// saludo de servidor y, si el cliente lo supera, `conducta`.
    ///
    /// # Panics
    /// Si no puede escribir el testigo o abrir la escucha: es el fallo de la prueba.
    pub fn lanzar(instancia: &Instancia, conducta: impl Conducta) -> Self {
        let token = nuevo_nonce().unwrap();
        std::fs::write(&instancia.ruta_token, &token).unwrap();
        let escucha =
            Arc::new(Escucha::abrir(&instancia.extremo).expect("escucha del demonio falso"));
        let conducta = Arc::new(conducta);
        let autenticadas = Arc::new(AtomicUsize::new(0));
        let de_aceptador = Arc::clone(&escucha);
        let aceptador = std::thread::spawn(move || {
            // `None` cuando se detiene la escucha; un fallo de `accept` también la termina (en una
            // prueba no hay a quien reintentar).
            while let Ok(Some(c)) = de_aceptador.aceptar() {
                let escucha = Arc::clone(&de_aceptador);
                let (token, conducta) = (token.clone(), Arc::clone(&conducta));
                let autenticadas = Arc::clone(&autenticadas);
                std::thread::spawn(move || {
                    let mut c = Cruda::desde(c);
                    if saludar_como_servidor(&mut c, &token) {
                        // El número se toma al autenticar, no al aceptar: es el que elige la
                        // conducta de cada conexión en las configuraciones por lista.
                        let n = autenticadas.fetch_add(1, Ordering::SeqCst);
                        conducta(c, n, &escucha);
                    }
                });
            }
        });
        Self {
            escucha,
            aceptador: Some(aceptador),
            ruta_token: instancia.ruta_token.clone(),
        }
    }
}

impl Drop for Falso {
    fn drop(&mut self) {
        self.escucha.detener();
        if let Some(h) = self.aceptador.take() {
            let _ = h.join();
        }
        self.escucha.retirar_socket();
        let _ = std::fs::remove_file(&self.ruta_token);
    }
}

/// Saludo del lado servidor (contrato §3.3): `server_hello`, espera el `auth` y lo contesta con su
/// `proof_s` si la prueba del cliente es buena. `false` (y la conexión cerrada) si no llega o no es
/// buena, como hace un demonio real.
fn saludar_como_servidor(c: &mut Cruda, token: &str) -> bool {
    let nonce_s = nuevo_nonce().unwrap();
    c.enviar(&mensaje_server_hello(&nonce_s, VERSION_FALSA, 1));
    let Lectura::Mensaje(auth) = c.leer(Duration::from_secs(10)) else {
        return false;
    };
    let param = |k: &str| {
        auth.campo("params")
            .and_then(|p| p.campo(k))
            .and_then(Valor::como_texto)
            .unwrap_or_default()
            .to_string()
    };
    let nonce_c = param("nonce_c");
    if !pruebas_iguales(
        &param("proof_c"),
        &prueba_cliente(token, &nonce_s, &nonce_c),
    ) {
        c.conexion.cerrar();
        return false;
    }
    c.enviar(&objeto([
        ("id", Valor::Numero(0.0)),
        (
            "result",
            objeto([
                ("ok", Valor::Booleano(true)),
                (
                    "proof_s",
                    Valor::Texto(prueba_servidor(token, &nonce_s, &nonce_c)),
                ),
            ]),
        ),
    ]));
    true
}
