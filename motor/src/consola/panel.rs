//! `engram panel`: abre el panel local de Engram. Cáscara fina: NO sirve nada por su cuenta.
//!
//! El panel lo sirve el propio demonio (con `ENGRAM_HTTP`), el único proceso dueño del almacén:
//! un segundo servidor con su propio acceso a la base sería otro escritor sobre el mismo corpus,
//! justo lo que el demonio vino a evitar. Esta orden solo se asegura de que el demonio esté en
//! marcha con el panel activo, imprime la URL y abre el navegador.
//!
//! La URL lleva la llave del demonio en el FRAGMENTO (`/#llave=<llave>`): la API del panel la exige
//! (auditoría M7-05) y el fragmento es lo único de una URL que el navegador NO manda al servidor,
//! así que la llave no viaja en la línea de petición ni acaba en un registro. El panel la recoge de
//! ahí al cargar y la quita de la barra de direcciones. La llave la lee [`Cliente::llave`], el
//! dueño de cómo se lee `daemon.token`; aquí solo se compone la URL ([`url`], dueño único).
//!
//! Las carpetas de trabajo (para que el mapa del panel encienda sus proyectos) viajan en ese mismo
//! fragmento, `&carpetas=<ruta con %>` repetido: son rutas del equipo y por eso van donde la llave
//! (no en la petición ni en registros). Salen de `--carpeta` (la extensión pasa las del espacio de
//! trabajo abierto) o, sin ella, del directorio actual desde el que se lanza la orden.
//!
//! Casos, tras sondear SIN arrancar nada (consultar no debe resucitar un demonio parado):
//! - demonio vivo con panel: imprime la URL (y abre el navegador salvo `--no-open`);
//! - demonio vivo sin panel: dice cómo activarlo y sale con 1 (no hay URL que dar; reiniciarlo por
//!   su cuenta sería una decisión que no le toca a una orden de consulta);
//! - sin demonio: lo lanza desligado (`engram demonio` con `ENGRAM_HTTP=1`), espera con tope a que
//!   el panel conteste y entonces como el primer caso.
//!
//! Todo lo que toca el mundo (sondear, lanzar, abrir el navegador, dormir) entra inyectado
//! ([`Mundo`]): la lógica de decisión se prueba sin procesos ni red.
//!
//! Con `--no-url` (la usa la orden `/engram-panel` de Claude Code) se abre el navegador SIN imprimir
//! la dirección: solo «Panel abierto…» o el motivo del fallo. Se combina con `--carpeta`, no con
//! `--json` ni `--no-open`.
//!
//! Códigos de salida: 0 hecho, 1 el panel no está disponible, 2 error de uso.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::argumentos::{Gramatica, Opcion};
use crate::config::Config;
use crate::consola::instalacion::config_de_consola_del_proceso;
use crate::error::ErrorTuberia;
use crate::json::Valor;
use crate::json::{escribir, objeto};
use crate::plazos::limite_tras;
use crate::red::codificar_componente;
use crate::rutas::Rutas;
use crate::tuberia::arranque::lanzar_desligado;
use crate::tuberia::sesion::TipoCliente;
use crate::tuberia::{Cliente, LlaveDemonio, Opciones, TIEMPO_LLAMADA};

/// Espera máxima a que un demonio recién lanzado tenga el panel en marcha.
const ESPERA_ARRANQUE: Duration = Duration::from_secs(15);

/// Pausa entre sondeos mientras arranca.
const PAUSA_SONDEO: Duration = Duration::from_millis(200);

/// Lo que dice el sondeo del demonio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sondeo {
    /// Hay demonio y su panel escucha en `puerto`; `llave` abre su API.
    ConPanel {
        /// Puerto del panel en `127.0.0.1`.
        puerto: u16,
        /// Llave del demonio (`Debug` no la enseña).
        llave: LlaveDemonio,
    },
    /// Hay demonio, pero su panel está desactivado o no pudo arrancar.
    SinPanel,
    /// Nadie escucha.
    SinDemonio,
    /// Algo escucha pero no responde como un demonio (token ajeno, protocolo distinto, avería).
    Fallo(String),
}

/// Lo que la orden hace en el mundo, inyectable.
pub struct Mundo<'a> {
    /// Sondea el demonio sin arrancarlo.
    pub sondear: &'a dyn Fn() -> Sondeo,
    /// Lanza un demonio con el panel activo y vuelve sin esperarle.
    pub lanzar: &'a dyn Fn() -> Result<(), String>,
    /// Abre la URL en el navegador del sistema.
    pub abrir: &'a dyn Fn(&str) -> Result<(), String>,
    /// Directorio desde el que se lanzó la orden: la carpeta que se enciende cuando no hay
    /// `--carpeta`. Inyectado para probar sin depender del directorio real del proceso.
    pub directorio_actual: &'a dyn Fn() -> Option<String>,
    /// Espera máxima al arranque de un demonio lanzado.
    pub espera_arranque: Duration,
    /// Pausa entre sondeos (las pruebas la acortan).
    pub pausa: Duration,
}

/// Declaración de la orden: de aquí salen la lectura de argumentos y la ayuda.
pub static GRAMATICA: Gramatica = Gramatica::nueva(
    "panel",
    "abre el panel local de Engram (se asegura de que el demonio lo sirva)",
)
.con_detalle(
    "El panel lo sirve el demonio (con ENGRAM_HTTP=1) sobre el mismo almacén; esta orden se asegura de
que esté en marcha, imprime la URL y abre el navegador.",
)
.con_opciones(&[
    Opcion::bandera("no-open", "No abre el navegador: solo imprime la URL."),
    Opcion::valor(
        "carpeta",
        "ruta",
        "Carpeta de trabajo cuyo proyecto se enciende en el mapa (repetible). Sin ella, el directorio actual.",
    ),
    Opcion::bandera(
        "no-url",
        "Abre el navegador SIN imprimir la dirección (lleva la llave): para quien lanza la orden desde un asistente, cuya salida queda en el historial de la conversación.",
    ),
    Opcion::bandera(
        "json",
        "Solo imprime {\"url\": …} en una línea (para la extensión); no abre el navegador.",
    ),
])
.con_excluyentes(&[&["no-url", "json"], &["no-url", "no-open"]]);

/// URL del panel de un demonio que escucha en `puerto`, con su llave en el fragmento (ver la
/// cabecera del módulo). Dueño único de la forma: el panel (`web/panel/panel.js`) lee `#llave=`.
/// La llave es hexadecimal (la genera el demonio), así que no necesita codificarse; cada carpeta
/// sí, con [`codificar_componente`], para que un `&`, un `#` o un espacio de su nombre no rompan el
/// fragmento. Una ruta por parámetro (formato que lee `web/panel/panel-mapa.js`); sin carpetas, la
/// forma antigua `#llave=<llave>`.
pub fn url(puerto: u16, llave: &LlaveDemonio, carpetas: &[String]) -> String {
    let mut direccion = format!("http://127.0.0.1:{puerto}/#llave={}", llave.texto());
    for carpeta in carpetas {
        direccion.push_str("&carpetas=");
        direccion.push_str(&codificar_componente(carpeta));
    }
    direccion
}

/// Espera, hasta `espera`, a que el demonio recién lanzado conteste con panel o con un veredicto
/// definitivo (sin panel, fallo). Mientras nadie escuche, sigue intentando.
fn esperar_arranque(mundo: &Mundo<'_>) -> Sondeo {
    let limite = limite_tras(Instant::now(), mundo.espera_arranque);
    loop {
        let s = (mundo.sondear)();
        if s != Sondeo::SinDemonio || Instant::now() >= limite {
            return s;
        }
        std::thread::sleep(mundo.pausa);
    }
}

/// Ejecuta la orden. `err` recibe los motivos de un fallo; `out`, la URL y los avisos.
pub fn ejecutar(
    args: &[String],
    mundo: &Mundo<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let a = match GRAMATICA.leer(args, out, err) {
        Ok(l) => l,
        Err(codigo) => return codigo,
    };
    let json = a.hay("json");
    let mut sondeo = (mundo.sondear)();
    if sondeo == Sondeo::SinDemonio {
        // Con `--json` la salida estándar es solo la línea JSON: el aviso va a la de error.
        let aviso: &mut dyn Write = if json { &mut *err } else { &mut *out };
        let _ = writeln!(
            aviso,
            "No hay demonio en marcha: lo lanzo con el panel activo..."
        );
        if let Err(e) = (mundo.lanzar)() {
            let _ = writeln!(err, "No se pudo lanzar el demonio: {e}");
            return 1;
        }
        sondeo = esperar_arranque(mundo);
    }
    match sondeo {
        Sondeo::ConPanel { puerto, llave } => {
            // `--carpeta` manda; sin ella, el directorio actual. Una ruta vacía no enciende nada.
            let mut carpetas: Vec<String> = a
                .valores("carpeta")
                .filter(|c| !c.is_empty())
                .map(str::to_string)
                .collect();
            if carpetas.is_empty() {
                carpetas.extend((mundo.directorio_actual)().filter(|c| !c.is_empty()));
            }
            let direccion = url(puerto, &llave, &carpetas);
            if json {
                return match escribir(&objeto([("url", Valor::Texto(direccion))])) {
                    Ok(linea) => {
                        let _ = writeln!(out, "{linea}");
                        0
                    }
                    Err(e) => {
                        let _ = writeln!(err, "No se pudo componer la respuesta JSON: {e}");
                        1
                    }
                };
            }
            // `--no-url`: la dirección lleva la llave y la salida de un proceso lanzado por un
            // asistente queda en el historial de su conversación (donde cualquiera con acceso al
            // historial podría usarla mientras el demonio siga vivo). Solo se cuenta el resultado.
            if a.hay("no-url") {
                return match (mundo.abrir)(&direccion) {
                    Ok(()) => {
                        let _ = writeln!(out, "Panel abierto en el navegador.");
                        0
                    }
                    Err(e) => {
                        let _ = writeln!(err, "No se pudo abrir el navegador: {e}");
                        1
                    }
                };
            }
            let _ = writeln!(out, "Panel de Engram en {direccion}");
            let _ = writeln!(
                out,
                "Es un panel LOCAL (solo esta máquina). La URL lleva la llave de este arranque del \
                 demonio: no la compartas; cambia cada vez que el demonio se reinicia."
            );
            if !a.hay("no-open") {
                let _ = (mundo.abrir)(&direccion);
            }
            0
        }
        Sondeo::SinPanel => {
            let _ = writeln!(
                err,
                "El demonio está en marcha, pero su panel está desactivado o no pudo arrancar \
                 (puerto ocupado: mira daemon.log). Actívalo con ENGRAM_HTTP=1 (y, si quieres, \
                 ENGRAM_HTTP_PORT) en el .env y reinicia el demonio."
            );
            1
        }
        Sondeo::SinDemonio => {
            let _ = writeln!(
                err,
                "El demonio no llegó a arrancar a tiempo: míralo con `engram servicio status` o en daemon.log."
            );
            1
        }
        Sondeo::Fallo(motivo) => {
            let _ = writeln!(err, "No se pudo hablar con el demonio: {motivo}");
            1
        }
    }
}

/// Lee `http` de un `admin.status`: `{enabled: true, port}` es panel; cualquier otra forma, no.
/// Con panel hace falta la `llave` que abre su API; sin ella (el `daemon.token` desapareció entre
/// la respuesta y la lectura) no hay URL útil que dar y es un fallo. También lo es una llave que no
/// sea hexadecimal (el demonio solo las genera así): la URL acaba en la línea de órdenes de
/// la orden que abre el navegador (en macOS y Linux, sin intérprete), donde un `&` o un `|` de un
/// fichero manipulado se ejecutaría como orden si algún día volviera a pasar por una consola.
fn sondeo_de_estado(estado: &Valor, llave: Option<LlaveDemonio>) -> Sondeo {
    let http = estado.campo("http");
    let activo = http.and_then(|h| h.campo("enabled")) == Some(&Valor::Booleano(true));
    let puerto = http
        .and_then(|h| h.campo("port"))
        .and_then(Valor::como_numero)
        .filter(|p| (1.0..=f64::from(u16::MAX)).contains(p) && p.fract() == 0.0);
    let llave = llave.filter(|l| l.texto().bytes().all(|b| b.is_ascii_hexdigit()));
    match (activo, puerto, llave) {
        (true, Some(p), Some(llave)) => Sondeo::ConPanel {
            puerto: p as u16,
            llave,
        },
        (true, Some(_), None) => Sondeo::Fallo(
            "el demonio sirve el panel, pero su daemon.token falta o no tiene la forma de una llave"
                .to_string(),
        ),
        _ => Sondeo::SinPanel,
    }
}

/// Sondeo real: conecta como cliente de consola SIN arrancar nada y pregunta `admin.status`. Pública
/// para que las pruebas con un demonio de verdad compartan EL sondeo de producción, no una copia.
pub fn sondear_demonio(ruta_bd: &Path, config: &Config) -> Sondeo {
    let mut o = Opciones::nuevas(ruta_bd, TipoCliente::Cli);
    o.arrancar_demonio = false;
    o.config = config.clone();
    let cliente = match Cliente::conectar(o) {
        Ok(c) => c,
        Err(ErrorTuberia::SinDaemon(_)) => return Sondeo::SinDemonio,
        Err(e) => return Sondeo::Fallo(e.to_string()),
    };
    let r = cliente.llamar(
        "admin.status",
        Valor::Objeto(Default::default()),
        TIEMPO_LLAMADA,
    );
    // Se lee con la conexión aún abierta: el demonio que acaba de contestar sigue vivo y su
    // `daemon.token` es el bueno (salvo un reinicio justo en este instante).
    let llave = cliente.llave();
    cliente.cerrar();
    match r {
        Ok(estado) => sondeo_de_estado(&estado, llave),
        Err(e) => Sondeo::Fallo(e.to_string()),
    }
}

/// Lanza `engram demonio` desligado y con el panel activo. Se le pasa la MISMA base que usa esta
/// orden: el extremo es un hash de (usuario, ruta de la base), y con otra base levantaría el demonio
/// en un extremo distinto del que se sondea.
fn lanzar_real(ruta_bd: &Path) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut orden = Command::new(exe);
    orden
        .arg("demonio")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env("MCP_MEMORY_DB", ruta_bd)
        .env("ENGRAM_HTTP", "1");
    lanzar_desligado(&mut orden).map_err(|e| e.to_string())
}

/// El programa y los argumentos que abren `url` en el navegador del sistema.
fn orden_de_abrir(url: &str) -> (&'static str, Vec<String>) {
    if cfg!(windows) {
        // Sin intérprete de órdenes a propósito: el fragmento lleva `&` (separa las carpetas) y `%`
        // (las codifica), que `cmd` leería como separador de órdenes y como variable de entorno.
        // `FileProtocolHandler` recibe la URL como argumento suelto y la abre con el navegador
        // predeterminado.
        (
            "rundll32",
            vec!["url.dll,FileProtocolHandler".into(), url.into()],
        )
    } else if cfg!(target_os = "macos") {
        ("open", vec![url.into()])
    } else {
        ("xdg-open", vec![url.into()])
    }
}

/// Abre la URL, desligado del proceso. Devuelve el motivo si no se pudo lanzar el navegador: con la
/// URL impresa quien llama lo ignora (la tiene a mano); con `--no-url` es lo único que queda por
/// contar.
fn abrir_real(url: &str) -> Result<(), String> {
    let (programa, args) = orden_de_abrir(url);
    let mut orden = Command::new(programa);
    orden
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    lanzar_desligado(&mut orden).map_err(|e| e.to_string())
}

/// Punto de entrada del ejecutable: el mundo real y los flujos del proceso.
pub fn ejecutar_proceso(args: &[String]) -> i32 {
    // El panel debe hablar con el mismo demonio y base que el resto: misma config de consola.
    let config = config_de_consola_del_proceso();
    let directorio = || {
        std::env::current_dir()
            .ok()
            .map(|d| d.to_string_lossy().into_owned())
    };
    let ruta_bd: PathBuf = match Rutas::base_de_la_instalacion(&config) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("No se pudo localizar la base: {e}");
            return 1;
        }
    };
    let sondear = || sondear_demonio(&ruta_bd, &config);
    let lanzar = || lanzar_real(&ruta_bd);
    let mundo = Mundo {
        sondear: &sondear,
        lanzar: &lanzar,
        abrir: &abrir_real,
        directorio_actual: &directorio,
        espera_arranque: ESPERA_ARRANQUE,
        pausa: PAUSA_SONDEO,
    };
    ejecutar(args, &mundo, &mut std::io::stdout(), &mut std::io::stderr())
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::leer;
    use std::cell::{Cell, RefCell};

    fn con_panel(puerto: u16) -> Sondeo {
        Sondeo::ConPanel {
            puerto,
            llave: LlaveDemonio::de_prueba("ab12"),
        }
    }

    /// Un mundo de mentira: una secuencia de sondeos, y anota qué se lanzó y se abrió.
    struct Falso {
        sondeos: RefCell<Vec<Sondeo>>,
        lanzados: Cell<usize>,
        abiertos: RefCell<Vec<String>>,
        lanzar_falla: bool,
        directorio: Option<String>,
    }

    impl Falso {
        fn con(sondeos: Vec<Sondeo>) -> Falso {
            Falso {
                sondeos: RefCell::new(sondeos),
                lanzados: Cell::new(0),
                abiertos: RefCell::new(Vec::new()),
                lanzar_falla: false,
                directorio: None,
            }
        }

        fn correr(&self, args: &[&str]) -> (i32, String, String) {
            let sondear = || {
                let mut s = self.sondeos.borrow_mut();
                if s.len() > 1 {
                    s.remove(0)
                } else {
                    s[0].clone()
                }
            };
            let lanzar = || {
                self.lanzados.set(self.lanzados.get() + 1);
                if self.lanzar_falla {
                    Err("no hay ejecutable".to_string())
                } else {
                    Ok(())
                }
            };
            let abrir = |u: &str| {
                self.abiertos.borrow_mut().push(u.to_string());
                Ok(())
            };
            let directorio = || self.directorio.clone();
            let mundo = Mundo {
                sondear: &sondear,
                lanzar: &lanzar,
                abrir: &abrir,
                directorio_actual: &directorio,
                espera_arranque: Duration::from_millis(200),
                pausa: Duration::from_millis(1),
            };
            let args: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let c = ejecutar(&args, &mundo, &mut out, &mut err);
            (
                c,
                String::from_utf8(out).unwrap_or_default(),
                String::from_utf8(err).unwrap_or_default(),
            )
        }
    }

    #[test]
    fn con_el_panel_en_marcha_imprime_la_url_y_abre_el_navegador() {
        let f = Falso::con(vec![con_panel(3001)]);
        let (c, out, _) = f.correr(&[]);
        assert_eq!(c, 0);
        assert!(out.contains("http://127.0.0.1:3001/#llave=ab12"));
        assert_eq!(
            *f.abiertos.borrow(),
            vec!["http://127.0.0.1:3001/#llave=ab12"]
        );
        assert_eq!(f.lanzados.get(), 0, "no se lanza nada si ya está en marcha");
        let (c, _, _) = f.correr(&["--no-open"]);
        assert_eq!(c, 0);
        assert_eq!(
            f.abiertos.borrow().len(),
            1,
            "--no-open no abre el navegador"
        );
    }

    #[test]
    fn sin_demonio_lo_lanza_espera_y_da_la_url() {
        let f = Falso::con(vec![
            Sondeo::SinDemonio,
            Sondeo::SinDemonio,
            Sondeo::SinDemonio,
            con_panel(4242),
        ]);
        let (c, out, _) = f.correr(&["--no-open"]);
        assert_eq!(c, 0);
        assert_eq!(f.lanzados.get(), 1);
        assert!(out.contains("http://127.0.0.1:4242/#llave=ab12"));
    }

    #[test]
    fn con_json_solo_sale_la_url_y_no_se_abre_nada() {
        let f = Falso::con(vec![Sondeo::SinDemonio, con_panel(4242)]);
        let (c, out, err) = f.correr(&["--json"]);
        assert_eq!(c, 0);
        assert_eq!(out, "{\"url\":\"http://127.0.0.1:4242/#llave=ab12\"}\n");
        assert!(err.contains("lo lanzo"), "el aviso va a la salida de error");
        assert!(f.abiertos.borrow().is_empty());
    }

    /// Criterio 15 (consola): las carpetas viajan en el fragmento, una por parámetro y con %,
    /// tal como las lee `web/panel/panel-mapa.js`; sin carpetas la forma antigua no cambia.
    #[test]
    fn la_url_lleva_las_carpetas_codificadas_una_por_parametro() {
        let llave = LlaveDemonio::de_prueba("ab12");
        assert_eq!(url(3001, &llave, &[]), "http://127.0.0.1:3001/#llave=ab12");
        let carpetas = vec!["C:\\Mis Proyectos\\a&b#c".to_string(), "/x/ñ".to_string()];
        assert_eq!(
            url(3001, &llave, &carpetas),
            "http://127.0.0.1:3001/#llave=ab12&carpetas=C%3A%5CMis%20Proyectos%5Ca%26b%23c&carpetas=%2Fx%2F%C3%B1"
        );
    }

    #[test]
    fn las_carpetas_de_la_orden_entran_en_la_url_y_sustituyen_al_directorio_actual() {
        let mut f = Falso::con(vec![con_panel(3001)]);
        f.directorio = Some("/aqui".to_string());
        let (c, out, _) = f.correr(&["--no-open", "--carpeta", "/a b", "--carpeta", "/c"]);
        assert_eq!(c, 0);
        assert!(
            out.contains("#llave=ab12&carpetas=%2Fa%20b&carpetas=%2Fc"),
            "{out}"
        );
        assert!(!out.contains("aqui"), "{out}");
    }

    #[test]
    fn sin_carpetas_en_la_orden_se_usa_el_directorio_actual() {
        let mut f = Falso::con(vec![con_panel(3001)]);
        f.directorio = Some("/aqui".to_string());
        let (c, out, _) = f.correr(&["--json"]);
        assert_eq!(c, 0);
        assert_eq!(
            out,
            "{\"url\":\"http://127.0.0.1:3001/#llave=ab12&carpetas=%2Faqui\"}\n"
        );
    }

    /// Criterio 21: con `--no-url` (la opción de la orden `/engram-panel`) el navegador se abre y
    /// NI la salida estándar NI la de error llevan la dirección ni la llave: lo que imprime un
    /// proceso lanzado por el asistente queda en el historial de la conversación.
    #[test]
    fn con_no_url_se_abre_el_navegador_sin_imprimir_la_direccion_ni_la_llave() {
        let mut f = Falso::con(vec![Sondeo::SinDemonio, con_panel(4242)]);
        f.directorio = Some("/aqui".to_string());
        let (c, out, err) = f.correr(&["--no-url"]);
        assert_eq!(c, 0, "{err}");
        for salida in [&out, &err] {
            assert!(
                !salida.contains("ab12")
                    && !salida.contains("127.0.0.1")
                    && !salida.contains("aqui"),
                "{salida}"
            );
        }
        assert!(out.contains("Panel abierto en el navegador"), "{out}");
        assert_eq!(
            *f.abiertos.borrow(),
            vec!["http://127.0.0.1:4242/#llave=ab12&carpetas=%2Faqui"],
            "la dirección completa sí llega al navegador"
        );
    }

    /// Criterio 22 con `--no-url`: el panel apagado conserva su explicación y el código de error;
    /// el sondeo que falla tampoco calla.
    #[test]
    fn con_no_url_el_panel_apagado_explica_como_encenderlo_y_sale_con_error() {
        let f = Falso::con(vec![Sondeo::SinPanel]);
        let (c, out, err) = f.correr(&["--no-url"]);
        assert_eq!(c, 1);
        assert!(err.contains("ENGRAM_HTTP=1"), "{err}");
        assert!(out.is_empty() && f.abiertos.borrow().is_empty());
        let f = Falso::con(vec![Sondeo::Fallo("token ajeno".to_string())]);
        let (c, _, err) = f.correr(&["--no-url"]);
        assert_eq!(c, 1);
        assert!(err.contains("token ajeno"));
    }

    /// `--no-url` es incompatible con las opciones que existen para ENSEÑAR la dirección
    /// (`--json`) o para NO abrir (`--no-open`: sin dirección ni navegador no queda nada que hacer).
    #[test]
    fn no_url_no_se_combina_con_json_ni_con_no_open() {
        for otra in ["--json", "--no-open"] {
            let f = Falso::con(vec![con_panel(3001)]);
            let (c, out, err) = f.correr(&["--no-url", otra]);
            assert_eq!(c, 2, "{otra}");
            assert!(err.contains("no se combinan") && out.is_empty(), "{err}");
            assert!(f.abiertos.borrow().is_empty());
        }
    }

    /// Sin la dirección impresa, un navegador que no se pudo lanzar no puede quedar en silencio:
    /// el motivo sale por la salida de error y el código es 1.
    #[test]
    fn con_no_url_un_navegador_que_no_se_lanza_dice_el_motivo() {
        let sondear = || con_panel(3001);
        let lanzar = || Ok(());
        let abrir = |_: &str| Err("sin navegador".to_string());
        let directorio = || None;
        let mundo = Mundo {
            sondear: &sondear,
            lanzar: &lanzar,
            abrir: &abrir,
            directorio_actual: &directorio,
            espera_arranque: Duration::from_millis(1),
            pausa: Duration::from_millis(1),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let c = ejecutar(&["--no-url".to_string()], &mundo, &mut out, &mut err);
        let (out, err) = (
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        );
        assert_eq!(c, 1);
        assert!(err.contains("sin navegador"), "{err}");
        assert!(
            !out.contains("abierto") && !err.contains("ab12"),
            "{out}{err}"
        );
    }

    #[test]
    fn abrir_el_navegador_no_pasa_por_un_interprete_de_ordenes() {
        // El fragmento lleva `&` y `%`: cmd los leería como separador y como variable.
        let (programa, _) = orden_de_abrir("http://127.0.0.1:1/#llave=ab&carpetas=%25x%25");
        assert_ne!(programa, "cmd");
    }

    #[test]
    fn la_llave_no_se_ve_en_debug() {
        let texto = format!("{:?}", con_panel(1));
        assert!(!texto.contains("ab12"), "{texto}");
    }

    #[test]
    fn un_demonio_que_no_llega_a_arrancar_es_un_fallo_y_no_se_lanza_dos_veces() {
        let f = Falso::con(vec![Sondeo::SinDemonio]);
        let (c, _, err) = f.correr(&["--no-open"]);
        assert_eq!(c, 1);
        assert_eq!(f.lanzados.get(), 1);
        assert!(err.contains("no llegó a arrancar"));
    }

    #[test]
    fn no_poder_lanzar_es_un_fallo_con_su_motivo() {
        let mut f = Falso::con(vec![Sondeo::SinDemonio]);
        f.lanzar_falla = true;
        let (c, _, err) = f.correr(&[]);
        assert_eq!(c, 1);
        assert!(err.contains("no hay ejecutable"));
    }

    #[test]
    fn un_demonio_sin_panel_explica_como_activarlo_y_no_lo_toca() {
        let f = Falso::con(vec![Sondeo::SinPanel]);
        let (c, _, err) = f.correr(&[]);
        assert_eq!(c, 1);
        assert!(err.contains("ENGRAM_HTTP=1"));
        assert_eq!(f.lanzados.get(), 0);
        assert!(f.abiertos.borrow().is_empty());
    }

    #[test]
    fn un_fallo_de_sondeo_se_cuenta_tal_cual() {
        let f = Falso::con(vec![Sondeo::Fallo("token ajeno".to_string())]);
        let (c, _, err) = f.correr(&[]);
        assert_eq!(c, 1);
        assert!(err.contains("token ajeno"));
    }

    #[test]
    fn argumentos_y_ayuda() {
        let f = Falso::con(vec![Sondeo::SinDemonio]);
        let (c, out, err) = f.correr(&["--raro"]);
        assert_eq!(c, 2);
        assert!(err.contains("--raro") && err.contains("--help") && out.is_empty());
        assert_eq!(f.lanzados.get(), 0, "un error de uso no toca el demonio");
        let (c, out, _) = f.correr(&["--ayuda"]);
        assert_eq!(c, 0);
        assert!(out.contains("engram panel"));
    }

    #[test]
    fn lee_el_puerto_del_estado_del_demonio() {
        let ver =
            |t: &str| sondeo_de_estado(&leer(t).unwrap(), Some(LlaveDemonio::de_prueba("ab12")));
        assert_eq!(
            ver(r#"{"http":{"enabled":true,"port":3001}}"#),
            con_panel(3001)
        );
        // Con panel pero sin llave legible (o con una que no es hexadecimal) no hay URL útil; sin
        // panel, la llave no importa.
        let panel = leer(r#"{"http":{"enabled":true,"port":3001}}"#).unwrap();
        assert!(matches!(
            sondeo_de_estado(&panel, Some(LlaveDemonio::de_prueba("ab&calc"))),
            Sondeo::Fallo(_)
        ));
        assert!(matches!(
            sondeo_de_estado(
                &leer(r#"{"http":{"enabled":true,"port":3001}}"#).unwrap(),
                None
            ),
            Sondeo::Fallo(_)
        ));
        assert_eq!(
            sondeo_de_estado(&leer(r#"{"http":{"enabled":false}}"#).unwrap(), None),
            Sondeo::SinPanel
        );
        assert_eq!(ver(r#"{"http":{"enabled":false}}"#), Sondeo::SinPanel);
        assert_eq!(ver(r#"{"http":{"enabled":true}}"#), Sondeo::SinPanel);
        assert_eq!(
            ver(r#"{"http":{"enabled":true,"port":0}}"#),
            Sondeo::SinPanel
        );
        assert_eq!(
            ver(r#"{"http":{"enabled":true,"port":70000}}"#),
            Sondeo::SinPanel
        );
        assert_eq!(ver(r#"{}"#), Sondeo::SinPanel);
    }

    #[test]
    fn la_orden_de_abrir_el_navegador_lleva_la_url() {
        let (programa, args) = orden_de_abrir("http://127.0.0.1:1/");
        assert!(!programa.is_empty());
        assert_eq!(args.last().map(String::as_str), Some("http://127.0.0.1:1/"));
    }
}
