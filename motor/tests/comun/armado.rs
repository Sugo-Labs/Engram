//! Montaje de pruebas: un demonio de Rust EN EL MISMO PROCESO sobre una base temporal propia.
//!
//! Aislamiento (el demonio EN MARCHA del dueño no se toca jamás): el extremo es un hash de
//! (usuario, ruta de la base), y la base vive en una carpeta temporal única, así que cada montaje
//! tiene su propio extremo, su propio testigo y su propio registro. En Unix el socket cuelga de
//! la carpeta de la base. Nada lee ni escribe fuera de la carpeta del montaje (ni el
//! `.env` de la instalación: el de pruebas es un fichero temporal).

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

use super::cruda::Cruda;
use super::entorno::ENDPOINT_SIN_RED;
use super::{dir_temporal, raiz_repo};
use engram_motor::config::Config;
use engram_motor::demonio::{Demonio, Opciones};
use engram_motor::json::{objeto, Valor};
use engram_motor::tuberia::{Cliente, Opciones as OpcionesCliente, TipoCliente};
use std::path::PathBuf;
use std::time::Duration;

/// Un demonio de pruebas y su carpeta.
pub struct Armado {
    pub dir: PathBuf,
    pub bd: PathBuf,
    pub config: Config,
    pub demonio: Option<Demonio>,
}

impl Armado {
    /// Carpeta y entorno nuevos, sin arrancar.
    pub fn nuevo(nombre: &str) -> Self {
        let dir = dir_temporal(nombre);
        // `HF_ENDPOINT` sin red: el demonio de pruebas no puede bajar modelos de la red real
        // (D-570); ver `entorno::ENDPOINT_SIN_RED`.
        // Sin `ENGRAM_HOOK_LOG`, el registro del canario sería el de la raíz, que aquí es el repositorio.
        let config = Config::desde_pares([
            ("HF_ENDPOINT", ENDPOINT_SIN_RED.to_string()),
            (
                "ENGRAM_HOOK_LOG",
                dir.join("hook.log").to_string_lossy().into_owned(),
            ),
        ]);
        Self {
            bd: dir.join("memorias.db"),
            dir,
            config,
            demonio: None,
        }
    }

    /// Opciones por defecto del montaje.
    pub fn opciones(&self) -> Opciones {
        let mut o = Opciones::nuevas(&self.bd, raiz_repo(), self.config.clone());
        o.ruta_env = self.dir.join(".env");
        o
    }

    /// Arranca con las opciones por defecto.
    pub fn arrancar(&mut self) -> &mut Self {
        self.arrancar_con(|_| {})
    }

    /// Arranca tras ajustar las opciones.
    pub fn arrancar_con(&mut self, ajustar: impl FnOnce(&mut Opciones)) -> &mut Self {
        let mut o = self.opciones();
        ajustar(&mut o);
        self.demonio = Some(Demonio::arrancar(o).expect("arrancar el demonio de pruebas"));
        self
    }

    pub fn d(&self) -> &Demonio {
        self.demonio.as_ref().expect("demonio sin arrancar")
    }

    pub fn extremo(&self) -> String {
        self.d().extremo().to_string()
    }

    pub fn ruta_testigo(&self) -> PathBuf {
        self.dir.join("daemon.token")
    }

    /// Testigo del demonio, leído de su fichero (como hace cualquier cliente).
    pub fn testigo(&self) -> String {
        std::fs::read_to_string(self.ruta_testigo())
            .unwrap()
            .trim()
            .to_string()
    }

    /// Texto del registro.
    pub fn log(&self) -> String {
        std::fs::read_to_string(self.dir.join("daemon.log")).unwrap_or_default()
    }

    /// Sesión cruda sin saludar.
    pub fn cruda(&self) -> Cruda {
        Cruda::conectar(&self.extremo()).unwrap()
    }

    /// Sesión cruda ya autenticada.
    pub fn cruda_autenticada(&self) -> Cruda {
        let mut c = self.cruda();
        let r = c.saludar_y_verificar(&self.testigo());
        assert!(r.campo("result").is_some(), "no se autenticó: {r:?}");
        c
    }

    /// Cliente de `motor::tuberia` (el mismo que usan los hooks y `engram mcp`), SIN permiso de
    /// arrancar demonios: si no encuentra el de pruebas, falla en vez de lanzar uno de Node.
    pub fn cliente(&self, tipo: TipoCliente) -> Cliente {
        let mut o = OpcionesCliente::nuevas(&self.bd, tipo);
        o.arrancar_demonio = false;
        o.raiz = Some(raiz_repo());
        o.config = self.config.clone();
        Cliente::conectar(o).expect("el cliente de Rust conecta con el demonio de pruebas")
    }

    /// Llamada de una línea con el cliente de Rust.
    pub fn llamar(&self, c: &Cliente, metodo: &str, params: Valor) -> Valor {
        c.llamar(metodo, params, Duration::from_secs(10)).unwrap()
    }

    /// Apaga el demonio (idempotente) y devuelve su registro final.
    pub fn apagar(&mut self) {
        if let Some(d) = self.demonio.take() {
            d.apagar("prueba");
        }
    }
}

impl Drop for Armado {
    fn drop(&mut self) {
        self.apagar();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// `{}`.
pub fn vacio() -> Valor {
    objeto([])
}
