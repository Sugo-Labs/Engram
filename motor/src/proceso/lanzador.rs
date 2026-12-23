//! Lanzar un programa con tope de tiempo y recoger su salida: dueño ÚNICO de esa regla.
//!
//! Antes había dos lanzadores con reglas distintas (el del instalador descartaba `stderr` y podía
//! colgarse; el del servicio era el robusto). Si cambia cómo se espera, se mata o se lee, cambia
//! para todos, así que vive aquí y los demás solo traducen el [`Resultado`] a sus tipos.
//!
//! `std::process` no tiene tope, así que se espera con sondeo corto y, vencido el plazo, se mata
//! al hijo por su manejador. Las dos salidas se leen en hilos aparte: un programa que escribe más
//! de lo que cabe en la tubería se bloquearía si nadie la vaciara, y leer una sola mientras se
//! espera bloquearía al hijo con la otra. Si el programa deja un descendiente que hereda las
//! tuberías (un lanzador que deja un demonio residente), el fin de fichero no llega hasta que
//! éste muera: tras terminar el hijo se espera un momento a las salidas y se devuelve lo que
//! haya, sin colgarse.
//!
//! No es para hijos persistentes ni tuberías vivas (`tuberia::arranque::lanzar_desligado`).
//!
//! [`lanzar_visible`] es la variante para quien delega en una orden que habla con el usuario
//! (progreso largo, preguntas escritas): el hijo hereda entrada, salida y error del proceso
//! padre. Comparte con [`lanzar`] el arranque y la espera con tope; nada se captura.
//!
//! Puerta pública (la reexporta [`super`]): [`lanzar`], [`lanzar_linea_cmd`] (solo Windows),
//! [`lanzar_visible`], [`Resultado`], [`Desenlace`].

#[cfg(windows)]
use crate::programas_sistema;
use std::ffi::OsStr;
use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{sync_channel, RecvTimeoutError};
use std::time::{Duration, Instant};

/// Cuánto se espera a las salidas tras terminar el programa.
const ESPERA_SALIDAS: Duration = Duration::from_secs(2);
/// Bytes máximos que se guardan de cada salida (stdout/stderr) del hijo. Los programas que se
/// lanzan (`git`, `claude --version`, ...) dan unas líneas; sin tope, uno que escupiera sin fin
/// llenaba la memoria antes de que venciera el plazo. Superado, se deja de leer y se suelta la
/// tubería: el hijo recibe «tubería rota» en su siguiente escritura y suele morir (no se queda
/// esperando); lo que ya había escrito se conserva y [`Resultado::truncada`] avisa del corte.
const TOPE_SALIDA_BYTES: u64 = 16 << 20;
/// Intervalo del sondeo de `try_wait`.
const SONDEO: Duration = Duration::from_millis(10);

/// Cómo acabó el intento de lanzar el programa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Desenlace {
    /// Terminó por sí mismo con este código (`None` si lo mató una señal).
    Termino(Option<i32>),
    /// El programa (o el directorio de trabajo) no existe: el `ENOENT` de Node.
    NoEncontrado,
    /// Venció el tope: se mató al hijo y se recogió.
    Vencio,
    /// No se pudo lanzar o esperar por otra causa (la causa va en `stderr`).
    Fallo,
}

/// Lo que dejó el programa. `stdout`/`stderr` traen lo recogido aunque venciera el tope; si no
/// llegó a lanzarse, `stderr` describe la causa.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resultado {
    /// Cómo acabó.
    pub desenlace: Desenlace,
    /// Salida estándar (UTF-8 con sustitución).
    pub stdout: String,
    /// Error estándar (UTF-8 con sustitución).
    pub stderr: String,
    /// `true` si `stdout` o `stderr` se cortaron al llegar al tope de captura: el texto está
    /// incompleto y quien lo interprete (p. ej. un JSON) no debe fiarse de su final.
    pub truncada: bool,
}

impl Resultado {
    /// Terminó por sí mismo con código 0.
    pub fn exito(&self) -> bool {
        self.desenlace == Desenlace::Termino(Some(0))
    }

    /// Un resultado sin salida: el programa no llegó a ejecutarse.
    fn sin_lanzar(desenlace: Desenlace, causa: String) -> Self {
        Self {
            desenlace,
            stdout: String::new(),
            stderr: causa,
            truncada: false,
        }
    }
}

/// Lanza `programa` con `args`, sin shell, sin entrada y sin ventana, en `directorio` (el del
/// proceso actual si es `None`), y espera su final como mucho `tope`. Nunca falla: lo que no se
/// pudo hacer queda en el [`Desenlace`].
pub fn lanzar<I, S>(programa: &str, args: I, directorio: Option<&Path>, tope: Duration) -> Resultado
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut orden = Command::new(programa);
    orden.args(args);
    lanzar_orden(orden, directorio, tope)
}

/// Lanza `linea` como una sola línea de órdenes de `cmd` (`cmd /d /s /c "<linea>"`), con la misma
/// espera y captura que [`lanzar`]. Existe porque el lanzador de un programa instalado con npm es
/// un `.cmd` que no se resuelve sin intérprete, y porque `Command::arg` escapa las comillas
/// interiores al estilo de la biblioteca C (`\"`), que `cmd` no entiende: sin `raw_arg` una ruta
/// con espacios llegaría rota al programa. Quien llama es responsable de que `linea` no lleve
/// metacaracteres sin entrecomillar (el único dueño de ese saneado es `instalador::version_claude`)
/// y de que su programa vaya por RUTA COMPLETA. `directorio` es el de trabajo (el del proceso si es
/// `None`).
///
/// Defensa añadida: `NoDefaultCurrentDirectoryInExePath=1` en el entorno del hijo, que `cmd`
/// respeta (lo prueba `cmd_no_busca_en_la_carpeta_actual_con_la_variable`): sin ella, un nombre
/// desnudo dentro de la orden o del propio `.cmd` lanzado (un lanzador de npm que llama a `node`)
/// se buscaría primero en la carpeta actual, y un `node.cmd` de un repositorio se ejecutaría.
#[cfg(windows)]
pub fn lanzar_linea_cmd(linea: &str, directorio: Option<&Path>, tope: Duration) -> Resultado {
    use std::os::windows::process::CommandExt;
    let cmd = match programas_sistema::ruta(programas_sistema::CMD) {
        Ok(ruta) => ruta,
        Err(causa) => return Resultado::sin_lanzar(Desenlace::Fallo, causa),
    };
    let mut orden = Command::new(cmd);
    orden
        .args(["/d", "/s", "/c"])
        .raw_arg(format!("\"{linea}\""))
        .env("NoDefaultCurrentDirectoryInExePath", "1");
    lanzar_orden(orden, directorio, tope)
}

/// Cuerpo común de [`lanzar`] y [`lanzar_linea_cmd`]: sin entrada, sin ventana, con las dos
/// salidas capturadas y el tope de espera.
fn lanzar_orden(mut orden: Command, directorio: Option<&Path>, tope: Duration) -> Resultado {
    orden
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    sin_ventana(&mut orden);
    let mut hijo = match arrancar(&mut orden, directorio) {
        Ok(h) => h,
        Err(sin_lanzar) => return sin_lanzar,
    };
    // Capacidad 2: dos lectores (stdout y stderr) y UN mensaje cada uno, así que ninguno se
    // bloquea al entregar aunque ya nadie espere (rust.md B.3, auditoría 09/12, M1-14).
    let (tx, rx) = sync_channel::<(bool, Vec<u8>, bool)>(2);
    // `Builder::spawn` y no `thread::spawn` (auditoría 09/12, M1-13): éste entra en pánico si el
    // sistema no puede crear el hilo, y aquí hay un hijo vivo que recoger. Sin lector el hijo
    // llenaría su tubería y se colgaría hasta el tope, así que se mata y se devuelve el fallo.
    let lectores = [
        (
            false,
            hijo.stdout
                .take()
                .map(|f| Box::new(f) as Box<dyn Read + Send>),
        ),
        (
            true,
            hijo.stderr
                .take()
                .map(|f| Box::new(f) as Box<dyn Read + Send>),
        ),
    ];
    for (es_error, flujo) in lectores {
        let Some(flujo) = flujo else { continue };
        let tx = tx.clone();
        let lanzado = std::thread::Builder::new()
            .name(
                if es_error {
                    "proceso-stderr"
                } else {
                    "proceso-stdout"
                }
                .to_string(),
            )
            .spawn(move || {
                // La cima del hilo captura (rust.md B.6): un pánico leyendo entrega la salida
                // vacía y marcada como cortada en vez de dejarla sin aviso.
                let (b, corte) = crate::panico::capturar(|| leer_acotada(flujo, TOPE_SALIDA_BYTES))
                    .unwrap_or((Vec::new(), true));
                // Si quien esperaba ya se fue (venció su tope), nadie recibe y no importa.
                let _ = tx.send((es_error, b, corte));
            });
        if let Err(e) = lanzado {
            let _ = hijo.kill();
            let _ = hijo.wait();
            return Resultado::sin_lanzar(
                Desenlace::Fallo,
                format!("no se pudo crear el hilo lector de la salida: {e}"),
            );
        }
    }
    drop(tx);

    let desenlace = match esperar(&mut hijo, tope) {
        Ok(d) => d,
        Err(sin_lanzar) => return sin_lanzar,
    };

    let (mut stdout, mut stderr, mut truncada) = (Vec::new(), Vec::new(), false);
    let limite = Instant::now() + ESPERA_SALIDAS;
    for _ in 0..2 {
        let resto = limite.saturating_duration_since(Instant::now());
        match rx.recv_timeout(resto) {
            Ok((es_error, bytes, corte)) => {
                truncada |= corte;
                if es_error {
                    stderr = bytes;
                } else {
                    stdout = bytes;
                }
            }
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => break,
        }
    }
    Resultado {
        desenlace,
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
        truncada,
    }
}

/// Lee `lector` hasta el final o hasta `tope` bytes. Devuelve lo leído y si había MÁS que el tope.
/// Se lee `tope + 1` para distinguir «justo el tope» de «lo superó»: un hijo que escribe
/// exactamente `tope` bytes no está truncado.
fn leer_acotada(lector: impl Read, tope: u64) -> (Vec<u8>, bool) {
    let mut b = Vec::new();
    // Un error de lectura deja la salida incompleta: se marca como truncada para que no pase por
    // completa (auditoría 09/12, M1-13).
    let incompleta = lector
        .take(tope.saturating_add(1))
        .read_to_end(&mut b)
        .is_err();
    let corte = incompleta || b.len() as u64 > tope;
    if corte {
        b.truncate(usize::try_from(tope).unwrap_or(usize::MAX));
    }
    (b, corte)
}

/// Como [`lanzar`] pero el hijo hereda la entrada, la salida y el error del proceso padre: lo que
/// escribe lo ve el usuario en el momento y lo que el usuario teclee le llega. Para órdenes largas
/// o interactivas lanzadas desde una terminal visible. `Resultado::stdout` va siempre vacío (nada
/// se captura) y `stderr` solo lleva la causa si no llegó a lanzarse.
///
/// No oculta la ventana (`sin_ventana`): en Windows el hijo sin consola propia ni heredada
/// perdería los descriptores que se le quieren dar.
pub fn lanzar_visible<I, S>(
    programa: &str,
    args: I,
    directorio: Option<&Path>,
    tope: Duration,
) -> Resultado
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut orden = Command::new(programa);
    orden
        .args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    let mut hijo = match arrancar(&mut orden, directorio) {
        Ok(h) => h,
        Err(sin_lanzar) => return sin_lanzar,
    };
    match esperar(&mut hijo, tope) {
        Ok(desenlace) => Resultado {
            desenlace,
            stdout: String::new(),
            stderr: String::new(),
            truncada: false,
        },
        Err(sin_lanzar) => sin_lanzar,
    }
}

/// Lanza `orden` en `directorio`. El `Err` es el resultado ya armado de «no se pudo lanzar».
fn arrancar(orden: &mut Command, directorio: Option<&Path>) -> Result<Child, Resultado> {
    // Un directorio de trabajo que no existe es `ENOENT` en Node en todos los sistemas; el error de
    // Windows de `CreateProcess` (ERROR_DIRECTORY) no es `NotFound` en Rust, así que se comprueba aquí.
    if let Some(d) = directorio.filter(|d| !d.is_dir()) {
        return Err(Resultado::sin_lanzar(
            Desenlace::NoEncontrado,
            format!("el directorio de trabajo no existe: {}", d.display()),
        ));
    }
    if let Some(d) = directorio {
        orden.current_dir(d);
    }
    super::aislar_estandar();
    orden.spawn().map_err(|e| {
        let desenlace = if e.kind() == std::io::ErrorKind::NotFound {
            Desenlace::NoEncontrado
        } else {
            Desenlace::Fallo
        };
        Resultado::sin_lanzar(desenlace, e.to_string())
    })
}

/// Espera a `hijo` como mucho `tope`; vencido, lo mata y lo recoge (sin zombi).
fn esperar(hijo: &mut Child, tope: Duration) -> Result<Desenlace, Resultado> {
    let inicio = Instant::now();
    loop {
        match hijo.try_wait() {
            Ok(Some(s)) => return Ok(Desenlace::Termino(s.code())),
            Ok(None) if inicio.elapsed() >= tope => {
                let _ = hijo.kill();
                let _ = hijo.wait();
                return Ok(Desenlace::Vencio);
            }
            Ok(None) => std::thread::sleep(SONDEO),
            // Auditoría 09/12, M1-13: sin `kill` ni `wait` el hijo quedaba huérfano (y zombi hasta
            // que terminara el padre); ahora se recoge igual que al vencer el tope.
            Err(e) => {
                let _ = hijo.kill();
                let _ = hijo.wait();
                return Err(Resultado::sin_lanzar(Desenlace::Fallo, e.to_string()));
            }
        }
    }
}

/// Sin ventana de consola (`windowsHide: true` de Node). En Unix no hay nada que hacer.
#[cfg(windows)]
fn sin_ventana(orden: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    orden.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn sin_ventana(_orden: &mut Command) {}

#[cfg(test)]
mod pruebas {
    use super::super::pruebas_hijos::{argumentos_de_hijo, es_hijo, MARCA};
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;
    use std::io::Write;

    /// Tope de seguridad amplio para lo que NO debe vencer.
    const AMPLIO: Duration = Duration::from_secs(120);

    /// Lanza como hijo la prueba-hijo `nombre` del propio binario de pruebas, en una carpeta con la
    /// marca. Sin variables de entorno (carrera entre pruebas) y sin programas externos.
    fn lanzar_hijo(nombre: &str, carpeta: &Carpeta, tope: Duration) -> Resultado {
        lanzar_hijo_con(false, nombre, carpeta, tope)
    }

    /// Como [`lanzar_hijo`], con [`lanzar_visible`] si `visible` y con [`lanzar`] si no.
    fn lanzar_hijo_con(
        visible: bool,
        nombre: &str,
        carpeta: &Carpeta,
        tope: Duration,
    ) -> Resultado {
        std::fs::write(carpeta.fichero(MARCA), "").unwrap();
        let yo = std::env::current_exe().unwrap();
        let args = argumentos_de_hijo(&format!("proceso::lanzador::pruebas::{nombre}"));
        let donde = carpeta.fichero("");
        let programa = yo.to_string_lossy();
        if visible {
            lanzar_visible(&programa, args, Some(&donde), tope)
        } else {
            lanzar(&programa, args, Some(&donde), tope)
        }
    }

    #[test]
    #[ignore = "hijo de las pruebas del lanzador"]
    fn hijo_codigo() {
        if es_hijo() {
            print!("hola");
            eprint!("ay");
            std::process::exit(3);
        }
    }

    #[test]
    #[ignore = "hijo de las pruebas del lanzador"]
    fn hijo_salida_grande() {
        if es_hijo() {
            let trozo = [b'x'; 4096];
            for _ in 0..512 {
                // Alternar: con una sola salida leída, la otra llenaría su tubería y bloquearía.
                std::io::stdout().write_all(&trozo).unwrap();
                std::io::stderr().write_all(&trozo).unwrap();
            }
            std::process::exit(0);
        }
    }

    #[test]
    #[ignore = "hijo de las pruebas del lanzador"]
    fn hijo_latido() {
        if es_hijo() {
            let mut f = std::fs::File::create("latido").unwrap();
            // Se corta solo a los 30 s: si el tope no lo matara no quedaría vivo para siempre.
            for _ in 0..1500 {
                f.write_all(b".").unwrap();
                f.flush().unwrap();
                std::thread::sleep(Duration::from_millis(20));
            }
            std::process::exit(0);
        }
    }

    #[test]
    fn recoge_codigo_y_las_dos_salidas() {
        let c = Carpeta::nueva();
        let r = lanzar_hijo("hijo_codigo", &c, AMPLIO);
        assert_eq!(r.desenlace, Desenlace::Termino(Some(3)), "{r:?}");
        assert!(!r.exito());
        assert!(r.stdout.contains("hola"), "{r:?}");
        assert_eq!(r.stderr, "ay");
    }

    #[test]
    fn la_variante_visible_da_el_codigo_y_no_captura_nada() {
        let c = Carpeta::nueva();
        let r = lanzar_hijo_con(true, "hijo_codigo", &c, AMPLIO);
        assert_eq!(r.desenlace, Desenlace::Termino(Some(3)), "{r:?}");
        assert!(r.stdout.is_empty() && r.stderr.is_empty(), "{r:?}");
    }

    #[test]
    fn la_variante_visible_tambien_vence_y_no_encuentra() {
        let c = Carpeta::nueva();
        let r = lanzar_hijo_con(true, "hijo_latido", &c, Duration::from_secs(3));
        assert_eq!(r.desenlace, Desenlace::Vencio, "{r:?}");
        let ausente = c.fichero("no-existe-engram-xyz");
        let r = lanzar_visible(&ausente.to_string_lossy(), ["--version"], None, AMPLIO);
        assert_eq!(r.desenlace, Desenlace::NoEncontrado, "{r:?}");
        assert!(!r.stderr.is_empty(), "la causa va en stderr");
    }

    #[test]
    fn programa_ausente_por_ruta_absoluta_es_no_encontrado() {
        let c = Carpeta::nueva();
        let ruta = c.fichero("no-existe-engram-xyz");
        let r = lanzar(&ruta.to_string_lossy(), ["--version"], None, AMPLIO);
        assert_eq!(r.desenlace, Desenlace::NoEncontrado, "{r:?}");
        assert!(!r.exito());
        assert!(!r.stderr.is_empty());
    }

    #[test]
    fn directorio_inexistente_es_no_encontrado() {
        let c = Carpeta::nueva();
        let yo = std::env::current_exe().unwrap();
        let sin = c.fichero("no-existe-engram-xyz");
        let r = lanzar(
            &yo.to_string_lossy(),
            std::iter::empty::<&str>(),
            Some(&sin),
            AMPLIO,
        );
        assert_eq!(r.desenlace, Desenlace::NoEncontrado, "{r:?}");
    }

    #[test]
    fn al_vencer_el_tope_el_hijo_muere_y_no_sigue_vivo() {
        let c = Carpeta::nueva();
        let latido = c.fichero("latido");
        // El hijo es este mismo binario de pruebas: con la batería entera en marcha (y el
        // antivirus revisando el ejecutable) puede tardar más de 3 s en arrancar, y entonces el
        // tope lo mata antes de su primer latido y la prueba no demuestra nada. Si no llegó a
        // latir, se repite con un tope mayor: el caso rápido sigue costando 3 s y la prueba solo
        // falla si el hijo no arranca ni con 20 s.
        for tope in [3, 20] {
            let _ = std::fs::remove_file(&latido);
            let intento = lanzar_hijo("hijo_latido", &c, Duration::from_secs(tope));
            assert_eq!(intento.desenlace, Desenlace::Vencio, "{intento:?}");
            assert!(!intento.exito());
            if latido.exists() {
                break;
            }
        }
        let antes = std::fs::metadata(&latido)
            .expect("el hijo no llegó a arrancar ni con el tope amplio")
            .len();
        assert!(antes > 0, "el hijo no llegó a latir antes del tope");
        // Un hijo vivo seguiría añadiendo un byte cada 20 ms: la longitud tiene que estar quieta.
        std::thread::sleep(Duration::from_millis(500));
        let despues = std::fs::metadata(&latido).unwrap().len();
        assert_eq!(antes, despues, "el hijo seguía vivo tras vencer el tope");
    }

    /// 10: `cmd` respeta `NoDefaultCurrentDirectoryInExePath`. Con un cebo `.cmd` en la carpeta de
    /// trabajo, [`lanzar_linea_cmd`] (que pone la variable) no lo ejecuta por su nombre; el control
    /// sin la variable sí lo ejecuta, así que la prueba no pasa por casualidad (por ejemplo porque el
    /// proceso que corre las pruebas ya la herede). Nombre inventado: nada real se lanza.
    #[cfg(windows)]
    #[test]
    fn cmd_no_busca_en_la_carpeta_actual_con_la_variable() {
        let c = Carpeta::nueva();
        let dir = c.fichero("");
        std::fs::write(
            dir.join("zzengramcebo.cmd"),
            "@echo off\r\necho x> \"%~dp0testigo\"\r\n",
        )
        .unwrap();
        let testigo = dir.join("testigo");
        let r = lanzar_linea_cmd("zzengramcebo", Some(&dir), AMPLIO);
        assert!(!testigo.exists(), "el cebo se ejecutó: {r:?}");
        let mut control = Command::new(programas_sistema::ruta(programas_sistema::CMD).unwrap());
        control
            .args(["/d", "/c", "zzengramcebo"])
            .env_remove("NoDefaultCurrentDirectoryInExePath")
            .current_dir(&dir)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let _ = control.status().unwrap();
        assert!(testigo.exists(), "sin la variable cmd sí lo busca aquí");
    }

    #[test]
    fn la_lectura_acotada_avisa_solo_si_supera_el_tope() {
        let datos = [7u8; 10];
        assert_eq!(leer_acotada(&datos[..], 10), (datos.to_vec(), false));
        assert_eq!(leer_acotada(&datos[..], 9), (datos[..9].to_vec(), true));
        assert_eq!(leer_acotada(&datos[..], 100), (datos.to_vec(), false));
        assert_eq!(leer_acotada(&b""[..], 0), (Vec::new(), false));
    }

    /// Auditoría 09/12, M1-13: un error de lectura marca la salida como truncada.
    #[test]
    fn un_error_de_lectura_marca_la_salida_como_truncada() {
        struct Rota(bool);
        impl Read for Rota {
            fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
                if self.0 {
                    return Err(std::io::Error::other("tubería rota"));
                }
                self.0 = true;
                b[0] = 1;
                Ok(1)
            }
        }
        assert_eq!(leer_acotada(Rota(false), 100), (vec![1], true));
    }

    #[test]
    fn salida_grande_en_stdout_y_stderr_a_la_vez_no_bloquea() {
        let c = Carpeta::nueva();
        let r = lanzar_hijo("hijo_salida_grande", &c, AMPLIO);
        assert_eq!(
            r.desenlace,
            Desenlace::Termino(Some(0)),
            "{:?}",
            r.desenlace
        );
        let esperado = 4096 * 512;
        // stdout lleva además las líneas del arnés de pruebas.
        assert!(r.stdout.len() >= esperado, "stdout: {}", r.stdout.len());
        assert_eq!(r.stderr.len(), esperado, "stderr: {}", r.stderr.len());
        // Muy por debajo del tope de captura: nada truncado.
        assert!(!r.truncada);
    }
}
