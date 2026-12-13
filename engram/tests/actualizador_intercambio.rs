// Código de prueba: un pánico ES el fallo del test. clippy.toml solo exime a las `#[test]`, no a sus ayudantes.
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]

//! El intercambio del ejecutable con una VÍCTIMA VIVA de verdad: una copia del `engram` de la
//! prueba instalada en un `bin/` temporal y lanzada como `engram puente` (espera en su entrada,
//! contesta cada línea y sale al cerrarla). Con ella viva:
//! - colocar funciona y el proceso sigue respondiendo;
//! - un arranque nuevo desde `bin/engram` ejecuta el NUEVO (otra versión: la copia nueva lleva
//!   parcheado el texto de la versión);
//! - en Windows, limpiar no consigue borrar lo apartado y no falla; tras cerrarla, sí lo borra.
//!
//! El entorno del hijo se construye desde vacío y con su propia base: el puente calcula su
//! tubería por la ruta de la base, así que nunca habla con un demonio real. Solo se terminan
//! procesos lanzados aquí, por su manejador.

#[path = "../../motor/tests/comun/mod.rs"]
mod comun;

use engram_motor::actualizador::cerrojo::{self, Testigo};
use engram_motor::actualizador::diario::{self, Diario, Fase, Lectura, Operacion};
use engram_motor::actualizador::intercambio::{
    arranca, colocar_conservando, colocar_desechando, limpiar, preparar, volver, Bin, Fichero,
    Politica, Vuelta,
};
use engram_motor::actualizador::version::Version;
use engram_motor::cifra::Huella;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::Receiver;
use std::time::Duration;

/// Plazo de una respuesta del puente (`sin_daemon` es inmediata).
const PLAZO: Duration = Duration::from_secs(20);

fn exe() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_engram"))
}

/// Una instalación temporal con `bin/engram` = copia del ejecutable de la prueba.
struct Instalacion {
    /// El cerrojo de la instalación temporal (las operaciones que mutan lo exigen).
    testigo: Testigo,
    raiz: PathBuf,
    bin: Bin,
    ruta_diario: PathBuf,
    actual: Version,
    /// Último campo: los campos se sueltan en orden de declaración, así que el cerrojo (el primero)
    /// ya está suelto cuando se borra la carpeta (en Windows un fichero con cerrojo vivo no se borra).
    _borrar: comun::Limpieza,
}

impl Instalacion {
    fn nueva(nombre: &str) -> Instalacion {
        let raiz = comun::dir_temporal(nombre);
        // `engram puente` deduce su raíz subiendo desde el ejecutable hasta este marcador.
        std::fs::write(
            raiz.join("package.json"),
            "{\"name\":\"sugo-labs-engram\",\"version\":\"0.0.0\"}",
        )
        .unwrap();
        for d in ["bin", "data", "home", "tmp"] {
            std::fs::create_dir_all(raiz.join(d)).unwrap();
        }
        let ruta = raiz.join("bin").join(comun::proceso::nombre_exe());
        std::fs::copy(exe(), &ruta).unwrap();
        Instalacion {
            testigo: cerrojo::tomar(&raiz.join("data")).unwrap(),
            bin: Bin::de_ejecutable(&ruta).unwrap(),
            ruta_diario: diario::ruta_en(&raiz.join("data")),
            _borrar: comun::Limpieza(raiz.clone()),
            raiz,
            actual: Version::del_ejecutable().unwrap(),
        }
    }

    /// El mismo ejecutable con el texto de su versión cambiado (misma longitud): arranca igual y
    /// `--version` dice otra cosa. Se deja preparado en `bin/` como el nuevo.
    fn preparar_nuevo(&self) -> Version {
        let viejo = self.actual.to_string();
        let nuevo = comun::version::vecina(&viejo);
        let bytes = comun::version::con_version(exe(), &viejo, &nuevo);
        let origen = self.raiz.join("tmp").join("descargado");
        std::fs::write(&origen, &bytes).unwrap();
        let version = Version::leer(&nuevo).unwrap();
        preparar(&self.testigo, &self.bin, &origen, version).unwrap();
        version
    }

    /// `engram puente` lanzado desde `ruta`, vivo y respondiendo.
    fn victima(&self, ruta: &Path) -> Victima {
        let tmp = self.raiz.join("tmp");
        // Entorno desde vacío por la política única (`comun::entorno`); aquí solo cambia que el
        // hogar de la instalación temporal se llama `home` y no `hogar`.
        let mut orden = Command::new(ruta);
        orden
            .arg("puente")
            .env_clear()
            .envs(comun::entorno::variables_con_hogar(
                &self.raiz.join("home"),
                &tmp,
                None,
                std::env::vars_os(),
            ))
            .current_dir(&self.raiz)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .env("XDG_RUNTIME_DIR", &tmp)
            .env("MCP_MEMORY_DB", self.raiz.join("data").join("memories.db"))
            .env("ENGRAM_DAEMON", "0");
        comun::entorno::comprobar_confinado(&orden, &self.raiz);
        let mut hijo = comun::proceso::lanzar_hijo(&mut orden).unwrap();
        let entrada = hijo.stdin.take().unwrap();
        let salida = hijo.stdout.take().unwrap();
        let rx = comun::proceso::lineas_de(salida);
        let mut v = Victima {
            hijo,
            entrada: Some(entrada),
            lineas: rx,
            siguiente: 0,
        };
        v.responde("al arrancar");
        v
    }

    fn limpiar(&self, politica: Politica) -> engram_motor::actualizador::intercambio::Limpieza {
        let mut lectura = Diario::abrir(&self.ruta_diario);
        limpiar(
            &self.testigo,
            &self.bin,
            &mut lectura,
            &self.ruta_diario,
            politica,
            &arranca,
        )
    }
}

struct Victima {
    hijo: Child,
    entrada: Option<ChildStdin>,
    lineas: Receiver<String>,
    siguiente: u32,
}

impl Victima {
    /// Manda una petición sin arranque de demonio y exige su respuesta con el mismo `id`.
    fn responde(&mut self, cuando: &str) {
        self.siguiente += 1;
        let id = self.siguiente;
        let entrada = self.entrada.as_mut().unwrap();
        writeln!(
            entrada,
            r#"{{"id":{id},"metodo":"admin.status","params":{{}},"arrancar":false}}"#
        )
        .unwrap();
        entrada.flush().unwrap();
        let linea = self
            .lineas
            .recv_timeout(PLAZO)
            .unwrap_or_else(|e| panic!("{cuando}: la víctima no responde ({e})"));
        assert!(
            linea.contains(&format!("\"id\":{id}")),
            "{cuando}: respuesta inesperada {linea}"
        );
    }

    /// Cierra su entrada (el puente sale limpio) y espera; si no sale en el plazo, se mata por
    /// su manejador (es nuestro).
    fn cerrar(mut self) {
        drop(self.entrada.take());
        if comun::proceso::esperar_hijo(&mut self.hijo, PLAZO).is_some() {
            return;
        }
        let _ = self.hijo.kill();
        let _ = self.hijo.wait();
        panic!("la víctima no salió al cerrar su entrada");
    }
}

fn existe(inst: &Instalacion, f: Fichero) -> bool {
    inst.bin.ruta(f).exists()
}

#[test]
fn colocar_desechando_con_la_victima_viva() {
    let inst = Instalacion::nueva("intercambio-desechar");
    let nueva = inst.preparar_nuevo();
    let mut victima = inst.victima(inst.bin.ejecutable());

    colocar_desechando(&inst.testigo, &inst.bin, nueva).unwrap();
    victima.responde("tras colocar");
    assert_eq!(
        arranca(inst.bin.ejecutable()),
        Some(nueva),
        "un arranque nuevo es el nuevo"
    );

    let l = inst.limpiar(Politica::SoloBasura);
    assert_eq!(l.bloqueo, None, "{l:?}");
    if cfg!(windows) {
        assert_eq!(
            (l.borrados, l.pendientes),
            (0, 1),
            "en uso: queda para otra pasada"
        );
        assert!(existe(&inst, Fichero::Viejo(1)));
    }
    victima.responde("tras limpiar");
    victima.cerrar();

    let l = inst.limpiar(Politica::SoloBasura);
    if cfg!(windows) {
        assert_eq!((l.borrados, l.pendientes), (1, 0), "{l:?}");
    }
    assert!(!existe(&inst, Fichero::Viejo(1)));
    assert_eq!(arranca(inst.bin.ejecutable()), Some(nueva));
}

#[test]
fn conservar_y_volver_con_la_victima_viva() {
    let inst = Instalacion::nueva("intercambio-conservar");
    let nueva = inst.preparar_nuevo();
    let huella_en_marcha = Huella::de_fichero(inst.bin.ejecutable()).unwrap();
    let op = Operacion::nueva(
        inst.actual,
        huella_en_marcha,
        nueva,
        Huella::de_fichero(&inst.bin.nuevo(nueva)).unwrap(),
    )
    .unwrap();
    let mut d = Diario::vacio();
    d.anotar(&inst.ruta_diario, Fase::Preparando(op)).unwrap();
    let mut victima = inst.victima(inst.bin.ejecutable());

    colocar_conservando(
        &inst.testigo,
        &inst.bin,
        &mut d,
        &inst.ruta_diario,
        &arranca,
    )
    .unwrap();
    victima.responde("tras colocar");
    assert_eq!(arranca(inst.bin.ejecutable()), Some(nueva));
    assert_eq!(
        arranca(&inst.bin.conservado(inst.actual)),
        Some(inst.actual)
    );
    // Por qué la huella además de la versión: en POSIX el conservado es el MISMO fichero (mismo
    // inodo) que la víctima tiene en marcha, enlazado antes de renombrar encima; si fuera una
    // copia o el nuevo, la versión podría coincidir de casualidad pero el contenido no.
    assert_eq!(
        Huella::de_fichero(&inst.bin.conservado(inst.actual)).unwrap(),
        huella_en_marcha,
        "el conservado es el fichero que estaba en marcha"
    );
    assert_eq!(Diario::abrir(&inst.ruta_diario), Lectura::Valido(d.clone()));
    // Sin confirmar no se toca el conservado (está además en uso en Windows).
    let l = inst.limpiar(Politica::ConservarUltimos(0));
    assert_eq!((l.borrados, l.pendientes), (0, 0), "{l:?}");

    // La prueba del nuevo «falla»: se vuelve, con el anterior aún en uso por la víctima.
    volver(
        &inst.testigo,
        &inst.bin,
        &mut d,
        &inst.ruta_diario,
        Vuelta::DeLaColocada,
        &arranca,
    )
    .unwrap();
    victima.responde("tras volver");
    assert_eq!(arranca(inst.bin.ejecutable()), Some(inst.actual));
    assert_eq!(*d.fase(), Fase::Reposo);
    let l = inst.limpiar(Politica::ConservarUltimos(1));
    if cfg!(windows) {
        // El fallido no lo usa nadie (sus arranques ya acabaron): se borra.
        assert_eq!((l.borrados, l.pendientes), (1, 0), "{l:?}");
    }
    victima.cerrar();
    assert!(arranca(inst.bin.ejecutable()).is_some());
}
