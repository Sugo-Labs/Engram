#![expect(
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]
//! El demonio de Rust como PROCESO (`engram demonio`, el ejecutable real) para las pruebas de
//! interoperabilidad, el diferencial de protocolo y las cáscaras de hook, cada uno sobre una base y
//! una carpeta temporales propias. (El de Node, `node bin/engramd.js`, no está en el repositorio:
//! lo que respondía está congelado en los oráculos de cada prueba.)
//!
//! Aislamiento (el demonio EN MARCHA del dueño no se toca jamás): el extremo es un hash de
//! (usuario, ruta de la base) y la base de cada demonio vive en una carpeta única, así que ni el
//! extremo, ni el testigo, ni el registro, ni la base coinciden con los de la instalación. El
//! entorno del proceso hijo se construye desde cero (nada heredado salvo lo imprescindible para
//! que el sistema lo arranque) y apaga la Colmena, el panel, la precarga de modelos y la descarga.
//! El demonio lee el `.env` de la RAÍZ del repositorio: estas pruebas JAMÁS lo escriben.
//!
//! Se apaga lo que se arranca, también si la prueba falla (`Drop`): primero por `admin.shutdown`
//! y, si el proceso no obedece, por la fuerza. No quedan procesos al terminar.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]
#![expect(
    dead_code,
    reason = "andamiaje de pruebas: cada prueba usa solo parte de sus ayudantes"
)]

#[path = "../../../motor/tests/comun/mod.rs"]
pub mod comun;

use comun::cruda::Cruda;
use comun::{dir_temporal, raiz_repo};
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

/// Plazo para que un demonio recién lanzado acepte conexiones autenticadas.
const PLAZO_LISTO: Duration = Duration::from_secs(15);

/// Un demonio en marcha.
pub struct Proceso {
    pub hijo: Option<Child>,
    pub dir: PathBuf,
    pub bd: PathBuf,
    pub extremo: String,
}

/// Entorno del hijo: desde cero, con lo heredado imprescindible y los interruptores de aislamiento.
pub fn entorno_aislado(
    dir: &std::path::Path,
    bd: &std::path::Path,
    extra: &[(&str, &str)],
) -> Vec<(String, String)> {
    // Política de aislamiento (sistema mínimo, hogar y temporal del montaje) en su único dueño.
    // Antes se heredaba `HOME`, y el demonio leía `~/.claude/agents` de la máquina del dueño.
    let mut v: Vec<(String, String)> =
        comun::entorno::variables(dir, &dir.join("tmp"), std::env::vars_os())
            .into_iter()
            .map(|(k, x)| {
                (
                    k.to_string_lossy().into_owned(),
                    x.to_string_lossy().into_owned(),
                )
            })
            .collect();
    v.push(("MCP_MEMORY_DB".into(), bd.to_string_lossy().into_owned()));
    // Sin ella, el registro del canario sería el de la raíz, que aquí es el repositorio.
    v.push((
        "ENGRAM_HOOK_LOG".into(),
        dir.join("hook.log").to_string_lossy().into_owned(),
    ));
    // En Unix el socket vive en `$XDG_RUNTIME_DIR` (o, sin ella, junto a la base): el del
    // montaje, no el de la máquina.
    v.push((
        "XDG_RUNTIME_DIR".into(),
        dir.join("xdg").to_string_lossy().into_owned(),
    ));
    comun::demonio::crear_xdg_privado(&dir.join("xdg"));
    // Los interruptores comunes los posee `comun::entorno`; aquí solo lo propio de un demonio de
    // larga vida: sin reranker ni descarga por inactividad (el caso quiere el demonio estable).
    for (k, x) in comun::entorno::INTERRUPTORES_DEL_DEMONIO
        .into_iter()
        .chain([("ENGRAM_RERANKER", "0"), ("ENGRAM_UNLOAD_IDLE", "0")])
    {
        v.push((k.into(), x.into()));
    }
    for (k, x) in extra {
        v.retain(|(c, _)| c != k);
        v.push((k.to_string(), x.to_string()));
    }
    v
}

/// Orden que lanza el demonio con el entorno aislado (sin esperar a que esté listo).
pub fn orden(dir: &std::path::Path, bd: &std::path::Path, extra: &[(&str, &str)]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_engram"));
    c.arg("demonio")
        .env_clear()
        .envs(entorno_aislado(dir, bd, extra))
        .current_dir(raiz_repo())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    c
}

/// Extremo que usará un demonio lanzado por [`orden`]: `TMPDIR` y `XDG_RUNTIME_DIR` propios del
/// cajón `dir` (los mismos que [`entorno_aislado`] le pone al proceso). Con `XDG_RUNTIME_DIR` el
/// cálculo no toca `TMPDIR`, así que solo falla si el sistema no da el nombre del usuario.
pub fn extremo_de(dir: &std::path::Path, bd: &std::path::Path) -> String {
    comun::demonio::extremo_de(dir, bd, Some(&dir.join("xdg"))).unwrap()
}

impl Proceso {
    /// Arranca el demonio y espera a que acepte conexiones autenticadas.
    pub fn arrancar(nombre: &str) -> Self {
        Self::arrancar_con(nombre, &[])
    }

    /// Como [`Proceso::arrancar`] con variables de entorno extra.
    pub fn arrancar_con(nombre: &str, extra: &[(&str, &str)]) -> Self {
        let dir = dir_temporal(nombre);
        let bd = dir.join("memorias.db");
        let hijo = orden(&dir, &bd, extra).spawn().expect("lanzar el demonio");
        let mut p = Self::adoptar(Some(hijo), dir, bd);
        p.esperar_listo();
        p
    }

    /// Envuelve un demonio (o ninguno, `hijo = None`) lanzado por quien llama sobre `dir`/`bd`, para
    /// que el `Drop` lo apague y borre la carpeta. Es el ÚNICO sitio que calcula el extremo: antes
    /// tres pruebas armaban el literal a mano y cada una habría de enterarse si cambia su regla.
    pub fn adoptar(hijo: Option<Child>, dir: PathBuf, bd: PathBuf) -> Self {
        let extremo = extremo_de(&dir, &bd);
        Self {
            hijo,
            dir,
            bd,
            extremo,
        }
    }

    pub fn ruta_testigo(&self) -> PathBuf {
        self.dir.join("daemon.token")
    }

    pub fn testigo(&self) -> String {
        std::fs::read_to_string(self.ruta_testigo())
            .unwrap()
            .trim()
            .to_string()
    }

    pub fn log(&self) -> String {
        std::fs::read_to_string(self.dir.join("daemon.log")).unwrap_or_default()
    }

    pub fn pid(&self) -> u32 {
        self.hijo.as_ref().unwrap().id()
    }

    pub fn esperar_listo(&mut self) {
        let limite = Instant::now() + PLAZO_LISTO;
        loop {
            if let Some(h) = self.hijo.as_mut() {
                if let Ok(Some(estado)) = h.try_wait() {
                    panic!(
                        "el demonio salió antes de estar listo: {estado}\n{}",
                        self.log()
                    );
                }
            }
            if self.ruta_testigo().exists() {
                if let Ok(mut c) = Cruda::conectar(&self.extremo) {
                    // Una conexión que llega antes de `listo` puede cerrarse sin saludo: un cierre
                    // aquí es «todavía no», no un fallo.
                    let r = c.saludar_si_puede(&self.testigo(), "test");
                    if r.is_some_and(|r| r.campo("result").is_some()) {
                        return;
                    }
                }
            }
            assert!(
                Instant::now() < limite,
                "el demonio no llegó a estar listo\n{}",
                self.log()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Sesión cruda ya autenticada.
    pub fn sesion(&self) -> Cruda {
        let mut c = Cruda::conectar(&self.extremo).unwrap();
        let r = c.saludar_y_verificar(&self.testigo());
        assert!(r.campo("result").is_some(), "no se autenticó: {r:?}");
        c
    }

    /// Sesión cruda sin saludar.
    pub fn cruda(&self) -> Cruda {
        Cruda::conectar(&self.extremo).unwrap()
    }

    /// Espera a que el proceso termine y devuelve su estado (`None` si no termina en `tope`).
    pub fn esperar_salida(&mut self, tope: Duration) -> Option<ExitStatus> {
        let estado = comun::proceso::esperar_hijo(self.hijo.as_mut()?, tope)?;
        self.hijo = None;
        Some(estado)
    }

    /// Pide el apagado limpio y espera la salida.
    pub fn apagar(&mut self) -> Option<ExitStatus> {
        self.hijo.as_ref()?;
        comun::demonio::pedir_apagado(&self.extremo, &self.ruta_testigo());
        let estado = self.esperar_salida(Duration::from_secs(15));
        if estado.is_none() {
            if let Some(mut h) = self.hijo.take() {
                let _ = h.kill();
                let _ = h.wait();
            }
        }
        estado
    }
}

impl Drop for Proceso {
    fn drop(&mut self) {
        self.apagar();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
