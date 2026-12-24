//! `engram panel`: abre el panel local de Engram. Cáscara fina: NO sirve nada por su cuenta.
//!
//! El panel lo sirve el propio demonio (con `ENGRAM_HTTP`), el único proceso dueño del almacén:
//! un segundo servidor con su propio acceso a la base sería otro escritor sobre el mismo corpus,
//! justo lo que el demonio vino a evitar. Esta orden solo se asegura de que el demonio esté en
//! marcha con el panel activo y abre el navegador.
//!
//! La dirección que se abre lleva un VALE en el fragmento (`/#vale=<vale>`): un permiso de un solo uso
//! que caduca a los dos minutos y que el panel cambia por su sesión nada más cargar
//! ([`crate::demonio::accesos`]). La dirección acaba en la línea de órdenes del navegador, que en
//! algunos sistemas leen los demás usuarios, así que la llave del demonio no va nunca en ella. El vale
//! se pide por la tubería, ya autenticada; aquí solo se compone la dirección ([`url`], dueño único).
//!
//! Por eso mismo la dirección con vale NO se imprime cuando se abre el navegador (la salida de un
//! proceso lanzado por un asistente queda en su historial): solo la enseñan `--no-open` y `--json`,
//! que existen para dársela a quien la va a abrir.
//!
//! Las carpetas de trabajo (para que el mapa del panel encienda sus proyectos) viajan en ese mismo
//! fragmento, `&carpetas=<ruta con %>` repetido: son rutas del equipo y por eso van donde el vale
//! (no en la petición ni en registros). Salen de `--carpeta` (la extensión pasa las del espacio de
//! trabajo abierto) o, sin ella, del directorio actual desde el que se lanza la orden.
//!
//! Casos, tras sondear SIN arrancar nada (consultar no debe resucitar un demonio parado):
//! - demonio vivo con panel: abre el navegador (o da la dirección con `--no-open` o `--json`);
//! - demonio vivo sin panel: dice cómo activarlo y sale con 1 (no hay URL que dar; reiniciarlo por
//!   su cuenta sería una decisión que no le toca a una orden de consulta);
//! - demonio de una versión anterior, que no sabe emitir vales: dice que hay que reiniciarlo y sale
//!   con 1 (nunca se vuelve a poner la llave en la dirección);
//! - sin demonio: lo lanza desligado (`engram demonio` con `ENGRAM_HTTP=1`), espera con tope a que
//!   el panel conteste y entonces como el primer caso.
//!
//! Todo lo que toca el mundo (sondear, lanzar, abrir el navegador, dormir) entra inyectado
//! ([`Mundo`]): la lógica de decisión se prueba sin procesos ni red.
//!
//! Códigos de salida: 0 hecho, 1 el panel no está disponible, 2 error de uso.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::argumentos::{Gramatica, Opcion};
use crate::config::Config;
use crate::consola::instalacion::config_de_consola_del_proceso;
use crate::demonio::accesos::ClaveDeAcceso;
use crate::error::ErrorTuberia;
use crate::instalador::orden_en_path::orden_de_este_ejecutable;
use crate::json::Valor;
use crate::json::{escribir, objeto};
use crate::plazos::limite_tras;
#[cfg(windows)]
use crate::programas_sistema;
use crate::red::codificar_componente;
use crate::rutas::Rutas;
use crate::tuberia::arranque::lanzar_desligado;
use crate::tuberia::sesion::TipoCliente;
use crate::tuberia::{Cliente, Opciones, TIEMPO_LLAMADA};

/// Espera máxima a que un demonio recién lanzado tenga el panel en marcha.
const ESPERA_ARRANQUE: Duration = Duration::from_secs(15);

/// Pausa entre sondeos mientras arranca.
const PAUSA_SONDEO: Duration = Duration::from_millis(200);

/// Lo que dice el sondeo del demonio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sondeo {
    /// Hay demonio y su panel escucha en `puerto`; `vale` lo abre una vez.
    ConPanel {
        /// Puerto del panel en `127.0.0.1`.
        puerto: u16,
        /// Vale de apertura recién emitido (`Debug` no lo enseña).
        vale: ClaveDeAcceso,
    },
    /// Hay demonio, pero su panel está desactivado o no pudo arrancar.
    SinPanel,
    /// Hay demonio con panel, pero es de una versión que no sabe emitir vales.
    DemonioAntiguo,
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
    /// Cómo se teclea `engram <resto>` en este equipo (`instalador::orden_en_path`).
    pub orden: &'a dyn Fn(&str) -> String,
}

/// Declaración de la orden: de aquí salen la lectura de argumentos y la ayuda.
pub static GRAMATICA: Gramatica = Gramatica::nueva(
    "panel",
    "abre el panel local de Engram (se asegura de que el demonio lo sirva)",
)
.con_detalle(
    "El panel lo sirve el demonio (con ENGRAM_HTTP=1) sobre el mismo almacén; esta orden se asegura de
que esté en marcha y abre el navegador. La dirección que lo abre vale para una sola apertura y caduca
a los 2 minutos: solo se enseña con --no-open o --json.",
)
.con_opciones(&[
    Opcion::bandera("no-open", "No abre el navegador: imprime la dirección que lo abre."),
    Opcion::valor(
        "carpeta",
        "ruta",
        "Carpeta de trabajo cuyo proyecto se enciende en el mapa (repetible). Sin ella, el directorio actual.",
    ),
    Opcion::bandera(
        "json",
        "Solo imprime {\"url\": …} en una línea (para la extensión); no abre el navegador.",
    ),
]);

/// Dirección del panel de un demonio que escucha en `puerto`, sin nada que lo abra.
fn direccion_base(puerto: u16) -> String {
    format!("http://127.0.0.1:{puerto}/")
}

/// Dirección que abre el panel UNA vez, con su vale en el fragmento (ver la cabecera del módulo).
/// Dueño único de la forma: el panel (`web/panel/panel-mapa.js`) lee `vale=` y `carpetas=`. El vale es
/// hexadecimal y no necesita codificarse; cada carpeta sí, con [`codificar_componente`], para que un
/// `&`, un `#` o un espacio de su nombre no rompan el fragmento. Una ruta por parámetro.
pub fn url(puerto: u16, vale: &ClaveDeAcceso, carpetas: &[String]) -> String {
    let mut direccion = format!("{}#vale={}", direccion_base(puerto), vale.texto());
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

/// Ejecuta la orden. `err` recibe los motivos de un fallo; `out`, la dirección y los avisos.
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
        Sondeo::ConPanel { puerto, vale } => {
            // `--carpeta` manda; sin ella, el directorio actual. Una ruta vacía no enciende nada.
            let mut carpetas: Vec<String> = a
                .valores("carpeta")
                .filter(|c| !c.is_empty())
                .map(str::to_string)
                .collect();
            if carpetas.is_empty() {
                carpetas.extend((mundo.directorio_actual)().filter(|c| !c.is_empty()));
            }
            let direccion = url(puerto, &vale, &carpetas);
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
            if a.hay("no-open") {
                let _ = writeln!(out, "Panel de Engram en {direccion}");
                let _ = writeln!(
                    out,
                    "Es un panel LOCAL (solo esta máquina). Esta dirección vale para una sola apertura y \
                     caduca a los 2 minutos."
                );
                return 0;
            }
            match (mundo.abrir)(&direccion) {
                Ok(()) => {
                    let _ = writeln!(
                        out,
                        "Panel abierto en el navegador: {}\nSi no lo ves, \
                         `{}` te da una dirección para abrirlo tú.",
                        direccion_base(puerto),
                        (mundo.orden)("panel --no-open")
                    );
                    0
                }
                Err(e) => {
                    let _ = writeln!(
                        err,
                        "No se pudo abrir el navegador: {e}. Pide la dirección con `{}` y ábrela \
                         tú.",
                        (mundo.orden)("panel --no-open")
                    );
                    1
                }
            }
        }
        Sondeo::DemonioAntiguo => {
            let _ = writeln!(
                err,
                "El demonio en marcha es de una versión anterior a esta orden y no sabe abrir el panel \
                 así. Reinícialo con `{}` y vuelve a intentarlo.",
                (mundo.orden)("servicio restart")
            );
            1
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
                "El demonio no llegó a arrancar a tiempo: míralo con `{}` o en daemon.log.",
                (mundo.orden)("servicio status")
            );
            1
        }
        Sondeo::Fallo(motivo) => {
            let _ = writeln!(err, "No se pudo hablar con el demonio: {motivo}");
            1
        }
    }
}

/// Lee `http` de un `admin.status`: el puerto del panel si está en marcha
/// (`{enabled: true, port}`); cualquier otra forma es que no lo está.
fn puerto_del_estado(estado: &Valor) -> Option<u16> {
    let http = estado.campo("http")?;
    if http.campo("enabled") != Some(&Valor::Booleano(true)) {
        return None;
    }
    http.campo("port")
        .and_then(Valor::como_numero)
        .filter(|p| (1.0..=f64::from(u16::MAX)).contains(p) && p.fract() == 0.0)
        .map(|p| p as u16)
}

/// Lo que se sabe con el panel escuchando en `puerto` y la respuesta a `admin.panelVale`. El vale se
/// lee en su forma exacta: la dirección acaba en la línea de órdenes de la orden que abre el
/// navegador, donde un `&` o un `|` se ejecutaría como orden si algún día pasara por una consola.
fn sondeo_con_vale(puerto: u16, respuesta: Result<Valor, ErrorTuberia>) -> Sondeo {
    match respuesta {
        Ok(r) => match r
            .campo("vale")
            .and_then(Valor::como_texto)
            .and_then(ClaveDeAcceso::leer)
        {
            Some(vale) => Sondeo::ConPanel { puerto, vale },
            None => Sondeo::Fallo("el demonio no ha dado un vale para abrir el panel".to_string()),
        },
        // El método no falla nunca con este código: es la respuesta a un método desconocido.
        Err(ErrorTuberia::BadRequest(_)) => Sondeo::DemonioAntiguo,
        Err(e) => Sondeo::Fallo(e.to_string()),
    }
}

/// Sondeo real: conecta como cliente de consola SIN arrancar nada, pregunta `admin.status` y, con el
/// panel en marcha, pide un vale. Pública para que las pruebas con un demonio de verdad compartan EL
/// sondeo de producción, no una copia.
pub fn sondear_demonio(ruta_bd: &Path, config: &Config) -> Sondeo {
    let mut o = Opciones::nuevas(ruta_bd, TipoCliente::Cli);
    o.arrancar_demonio = false;
    o.config = config.clone();
    let cliente = match Cliente::conectar(o) {
        Ok(c) => c,
        Err(ErrorTuberia::SinDaemon(_)) => return Sondeo::SinDemonio,
        Err(e) => return Sondeo::Fallo(e.to_string()),
    };
    let pedir = |metodo| cliente.llamar(metodo, Valor::Objeto(Default::default()), TIEMPO_LLAMADA);
    let sondeo = match pedir("admin.status") {
        Ok(estado) => match puerto_del_estado(&estado) {
            Some(puerto) => sondeo_con_vale(puerto, pedir("admin.panelVale")),
            None => Sondeo::SinPanel,
        },
        Err(e) => Sondeo::Fallo(e.to_string()),
    };
    cliente.cerrar();
    sondeo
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
#[cfg(windows)]
fn orden_de_abrir(url: &str) -> Result<(PathBuf, Vec<String>), String> {
    // Sin intérprete de órdenes a propósito: el fragmento lleva `&` (separa las carpetas) y `%`
    // (las codifica), que `cmd` leería como separador de órdenes y como variable de entorno.
    // `FileProtocolHandler` recibe la URL como argumento suelto y la abre con el navegador
    // predeterminado.
    Ok((
        programas_sistema::ruta(programas_sistema::RUNDLL32)?,
        vec!["url.dll,FileProtocolHandler".into(), url.into()],
    ))
}

/// El programa y los argumentos que abren `url` en el navegador del sistema.
#[cfg(not(windows))]
fn orden_de_abrir(url: &str) -> Result<(PathBuf, Vec<String>), String> {
    let programa = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    Ok((programa.into(), vec![url.into()]))
}

/// Abre la URL, desligado del proceso. Devuelve el motivo si no se pudo lanzar el navegador.
fn abrir_real(url: &str) -> Result<(), String> {
    let (programa, args) = orden_de_abrir(url)?;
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
        orden: &orden_de_este_ejecutable,
    };
    ejecutar(args, &mundo, &mut std::io::stdout(), &mut std::io::stderr())
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::leer;
    use std::cell::{Cell, RefCell};

    /// El vale de las pruebas: 64 dígitos reconocibles en una salida.
    const VALE: &str = "ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12";

    fn vale() -> ClaveDeAcceso {
        ClaveDeAcceso::leer(VALE).unwrap()
    }

    fn con_panel(puerto: u16) -> Sondeo {
        Sondeo::ConPanel {
            puerto,
            vale: vale(),
        }
    }

    /// Un mundo de mentira: una secuencia de sondeos, y anota qué se lanzó y se abrió.
    struct Falso {
        sondeos: RefCell<Vec<Sondeo>>,
        lanzados: Cell<usize>,
        abiertos: RefCell<Vec<String>>,
        lanzar_falla: bool,
        abrir_falla: bool,
        directorio: Option<String>,
    }

    impl Falso {
        fn con(sondeos: Vec<Sondeo>) -> Falso {
            Falso {
                sondeos: RefCell::new(sondeos),
                lanzados: Cell::new(0),
                abiertos: RefCell::new(Vec::new()),
                lanzar_falla: false,
                abrir_falla: false,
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
                if self.abrir_falla {
                    Err("sin navegador".to_string())
                } else {
                    Ok(())
                }
            };
            let directorio = || self.directorio.clone();
            let mundo = Mundo {
                sondear: &sondear,
                lanzar: &lanzar,
                abrir: &abrir,
                directorio_actual: &directorio,
                espera_arranque: Duration::from_millis(200),
                pausa: Duration::from_millis(1),
                orden: &|resto| format!("<engram> {resto}"),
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

    /// Lo que imprime un proceso lanzado por un asistente queda en el historial de la conversación: al
    /// abrir el navegador no sale ni el vale ni las carpetas, solo la dirección que no abre nada.
    #[test]
    fn al_abrir_el_navegador_no_se_imprime_la_direccion_que_abre_el_panel() {
        let mut f = Falso::con(vec![Sondeo::SinDemonio, con_panel(4242)]);
        f.directorio = Some("/aqui".to_string());
        let (c, out, err) = f.correr(&[]);
        assert_eq!(c, 0, "{err}");
        for salida in [&out, &err] {
            assert!(
                !salida.contains(VALE) && !salida.contains('#') && !salida.contains("aqui"),
                "{salida}"
            );
        }
        assert!(
            out.contains("Panel abierto en el navegador: http://127.0.0.1:4242/\n"),
            "{out}"
        );
        assert_eq!(
            *f.abiertos.borrow(),
            vec![format!(
                "http://127.0.0.1:4242/#vale={VALE}&carpetas=%2Faqui"
            )],
            "la dirección completa sí llega al navegador"
        );
    }

    #[test]
    fn con_el_panel_en_marcha_no_se_lanza_nada_y_no_open_da_la_direccion() {
        let f = Falso::con(vec![con_panel(3001)]);
        let (c, out, _) = f.correr(&["--no-open"]);
        assert_eq!(c, 0);
        assert!(out.contains(&format!("http://127.0.0.1:3001/#vale={VALE}\n")));
        assert!(
            out.contains("Esta dirección vale para una sola apertura y caduca a los 2 minutos."),
            "{out}"
        );
        assert!(f.abiertos.borrow().is_empty(), "--no-open no abre nada");
        assert_eq!(f.lanzados.get(), 0);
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
        assert!(out.contains(&format!("http://127.0.0.1:4242/#vale={VALE}")));
    }

    #[test]
    fn con_json_solo_sale_la_url_y_no_se_abre_nada() {
        let f = Falso::con(vec![Sondeo::SinDemonio, con_panel(4242)]);
        let (c, out, err) = f.correr(&["--json"]);
        assert_eq!(c, 0);
        assert_eq!(
            out,
            format!("{{\"url\":\"http://127.0.0.1:4242/#vale={VALE}\"}}\n")
        );
        assert!(err.contains("lo lanzo"), "el aviso va a la salida de error");
        assert!(f.abiertos.borrow().is_empty());
    }

    /// Las carpetas viajan en el fragmento, una por parámetro y con %, tal como las lee
    /// `web/panel/panel-mapa.js`.
    #[test]
    fn la_url_lleva_las_carpetas_codificadas_una_por_parametro() {
        assert_eq!(
            url(3001, &vale(), &[]),
            format!("http://127.0.0.1:3001/#vale={VALE}")
        );
        let carpetas = vec!["C:\\Mis Proyectos\\a&b#c".to_string(), "/x/ñ".to_string()];
        assert_eq!(
            url(3001, &vale(), &carpetas),
            format!("http://127.0.0.1:3001/#vale={VALE}&carpetas=C%3A%5CMis%20Proyectos%5Ca%26b%23c&carpetas=%2Fx%2F%C3%B1")
        );
    }

    #[test]
    fn las_carpetas_de_la_orden_entran_en_la_url_y_sustituyen_al_directorio_actual() {
        let mut f = Falso::con(vec![con_panel(3001)]);
        f.directorio = Some("/aqui".to_string());
        let (c, out, _) = f.correr(&["--no-open", "--carpeta", "/a b", "--carpeta", "/c"]);
        assert_eq!(c, 0);
        assert!(
            out.contains(&format!("#vale={VALE}&carpetas=%2Fa%20b&carpetas=%2Fc")),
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
            format!("{{\"url\":\"http://127.0.0.1:3001/#vale={VALE}&carpetas=%2Faqui\"}}\n")
        );
    }

    /// Un navegador que no se pudo lanzar no puede quedar en silencio: el motivo sale por la salida de
    /// error, sin la dirección que lleva el vale, y el código es 1.
    #[test]
    fn un_navegador_que_no_se_lanza_dice_el_motivo() {
        let mut f = Falso::con(vec![con_panel(3001)]);
        f.abrir_falla = true;
        let (c, out, err) = f.correr(&[]);
        assert_eq!(c, 1);
        assert!(err.contains("sin navegador"), "{err}");
        assert!(out.is_empty() && !err.contains(VALE), "{out}{err}");
    }

    /// Un demonio que no sabe emitir vales: se dice que hay que reiniciarlo, sin abrir ni dar ninguna
    /// dirección en ningún modo.
    #[test]
    fn un_demonio_anterior_a_los_vales_pide_reiniciarlo() {
        for args in [&[][..], &["--no-open"], &["--json"]] {
            let f = Falso::con(vec![Sondeo::DemonioAntiguo]);
            let (c, out, err) = f.correr(args);
            assert_eq!(c, 1, "{args:?}");
            assert!(err.contains("<engram> servicio restart"), "{err}");
            assert!(out.is_empty() && f.abiertos.borrow().is_empty());
            assert_eq!(f.lanzados.get(), 0);
        }
    }

    #[test]
    fn abrir_el_navegador_no_pasa_por_un_interprete_de_ordenes() {
        // El fragmento lleva `&` y `%`: cmd los leería como separador y como variable.
        let (programa, _) = orden_de_abrir("http://127.0.0.1:1/#vale=ab&carpetas=%25x%25").unwrap();
        assert_ne!(programa.file_stem().unwrap(), "cmd");
        // En Windows, por su ruta: un `rundll32.exe` puesto junto a `engram.exe` no se ejecuta.
        assert_eq!(programa.is_absolute(), cfg!(windows), "{programa:?}");
    }

    #[test]
    fn el_vale_no_se_ve_en_debug() {
        let texto = format!("{:?}", con_panel(1));
        assert!(!texto.contains(VALE), "{texto}");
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
        let ver = |t: &str| puerto_del_estado(&leer(t).unwrap());
        assert_eq!(ver(r#"{"http":{"enabled":true,"port":3001}}"#), Some(3001));
        for sin_panel in [
            r#"{"http":{"enabled":false}}"#,
            r#"{"http":{"enabled":false,"port":3001}}"#,
            r#"{"http":{"enabled":true}}"#,
            r#"{"http":{"enabled":true,"port":0}}"#,
            r#"{"http":{"enabled":true,"port":70000}}"#,
            r#"{"http":{"enabled":true,"port":3001.5}}"#,
            r#"{}"#,
        ] {
            assert_eq!(ver(sin_panel), None, "{sin_panel}");
        }
    }

    #[test]
    fn la_respuesta_del_vale_decide_si_hay_direccion() {
        let con = |vale: &str| Ok(objeto([("vale", Valor::Texto(vale.to_string()))]));
        assert_eq!(sondeo_con_vale(3001, con(VALE)), con_panel(3001));
        for malo in ["", "ab&calc", &VALE[1..]] {
            assert!(matches!(sondeo_con_vale(3001, con(malo)), Sondeo::Fallo(_)));
        }
        assert!(matches!(
            sondeo_con_vale(3001, Ok(objeto([]))),
            Sondeo::Fallo(_)
        ));
        let desconocido = ErrorTuberia::BadRequest("método desconocido".to_string());
        assert_eq!(
            sondeo_con_vale(3001, Err(desconocido)),
            Sondeo::DemonioAntiguo
        );
        let apagado = ErrorTuberia::Internal("apagado".to_string());
        assert!(matches!(
            sondeo_con_vale(3001, Err(apagado)),
            Sondeo::Fallo(motivo) if motivo.contains("apagado")
        ));
    }

    #[test]
    fn la_orden_de_abrir_el_navegador_lleva_la_url() {
        let (programa, args) = orden_de_abrir("http://127.0.0.1:1/").unwrap();
        assert!(!programa.as_os_str().is_empty());
        assert_eq!(args.last().map(String::as_str), Some("http://127.0.0.1:1/"));
    }
}
