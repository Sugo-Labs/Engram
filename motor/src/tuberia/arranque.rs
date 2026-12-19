//! Arranque automático del demonio cuando nadie escucha (contrato §6.2).
//!
//! QUÉ se lanza lo decide `rutas::demonio::Demonio` (el ejecutable de Rust de `<raíz>/bin/`,
//! D-722): este módulo solo recibe el programa y los argumentos ya resueltos y los lanza, con la
//! raíz como directorio de trabajo.
//!
//! El demonio se lanza DESLIGADO del proceso que lo pide, sin ventana ni
//! entradas/salidas, porque debe sobrevivir a un hook de vida corta: en Windows con
//! las banderas de proceso desligado y grupo propio; en Unix con una sesión nueva
//! (`setsid`), así ni el cierre de la terminal ni una señal al grupo de procesos del
//! padre lo alcanzan.
//!
//! Nadie lo lanza mientras el actualizador trabaja: [`permiso_de_arranque`] se consulta dentro de
//! [`lanzar_demonio`], el único punto de arranque que alcanzan hooks, oído y puente MCP.
//!
//! Puerta pública: [`PlanArranque`], [`lanzar_demonio`], [`permiso_de_arranque`],
//! [`lanzar_desligado`], [`esperar_con_retroceso`].

#![expect(
    unsafe_code,
    reason = "frontera con el sistema operativo: creación de procesos desacoplados"
)]

use crate::actualizador::cerrojo;
use crate::error::ErrorTuberia;
use crate::rutas::Rutas;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Presupuesto total del arranque: lanzar y reintentar la conexión (contrato §6.2: 3 s).
pub const PRESUPUESTO_ARRANQUE: Duration = Duration::from_millis(3000);
/// Espera inicial entre reintentos de conexión tras lanzar el demonio (contrato §6.2: 100 ms).
pub const ESPERA_INICIAL: Duration = Duration::from_millis(100);
/// Factor por el que crece la espera en cada reintento (contrato §6.2: 1,5).
pub const FACTOR_ESPERA: f64 = 1.5;

/// Qué lanzar y con qué entorno.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanArranque {
    /// Programa a ejecutar (el de la orden del dueño: ejecutable de Rust o `node`).
    pub programa: OsString,
    /// Argumentos del programa (`demonio`, o el script de Node).
    pub argumentos: Vec<OsString>,
    /// Directorio de trabajo del demonio: la raíz de la instalación.
    pub directorio: PathBuf,
    /// Ruta de la base, que el demonio lee de `MCP_MEMORY_DB`. Se le pasa la MISMA que
    /// usa el cliente: el extremo es un hash (usuario, ruta de la base) y sin esto un
    /// cliente con una base distinta de la de por defecto levantaría el demonio en otro extremo.
    pub ruta_bd: PathBuf,
    /// Variables adicionales del entorno del demonio (las pruebas apagan colmena, REST y precarga).
    pub entorno: Vec<(String, String)>,
    /// El que lanza ES el actualizador y ya tiene el cerrojo de la instalación: no se consulta
    /// (se vería a sí mismo como «actualización en curso» y no podría rearrancar el demonio que
    /// acaba de parar). Solo lo fija el actualizador; todo lo demás deja `false`.
    pub bajo_cerrojo_del_actualizador: bool,
}

/// ¿Se puede lanzar el demonio de la instalación `raiz`? No, si el actualizador tiene su cerrojo.
///
/// CAUSA RAÍZ que corrige: el actualizador para el demonio bajo ese cerrojo, pero nada del lado
/// cliente lo consultaba, así que un hook (o el oído, o el puente) podía relanzar un demonio que
/// abriera la base mientras se migra o se restaura. Si consultar el cerrojo falla por E/S se deja
/// pasar: una consulta rota no debe dejar al usuario sin demonio.
///
/// # Errors
/// [`ErrorTuberia::SinDaemon`] con el motivo «Engram está en mantenimiento (actualización, traslado o desinstalación)». Un solo texto veraz para los tres usos del cerrojo: el fichero no lleva el motivo (su contenido no importa y un `LockFileEx` exclusivo impide leerlo en Windows), así que quien consulta no puede distinguirlos.
pub fn permiso_de_arranque(raiz: &Path) -> Result<(), ErrorTuberia> {
    match cerrojo::ocupado(&Rutas::desde_raiz(raiz).datos()) {
        Ok(true) => Err(ErrorTuberia::SinDaemon(
            "Engram está en mantenimiento (actualización, traslado o desinstalación): no se lanza el demonio hasta que termine".to_string(),
        )),
        Ok(false) | Err(_) => Ok(()),
    }
}

/// Lanza el demonio desligado y vuelve sin esperarle.
///
/// # Errors
///
/// [`ErrorTuberia::SinDaemon`] si el programa no se puede ejecutar (por ejemplo, el ejecutable no
/// existe o `node` no está en el PATH: no tiene sentido esperar a un demonio que no existe), o si
/// hay una actualización en curso (ver [`permiso_de_arranque`]).
pub fn lanzar_demonio(plan: &PlanArranque) -> Result<(), ErrorTuberia> {
    if !plan.bajo_cerrojo_del_actualizador {
        permiso_de_arranque(&plan.directorio)?;
    }
    let mut orden = Command::new(&plan.programa);
    orden
        .args(&plan.argumentos)
        .current_dir(&plan.directorio)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env("MCP_MEMORY_DB", &plan.ruta_bd);
    for (clave, valor) in &plan.entorno {
        orden.env(clave, valor);
    }
    lanzar_desligado(&mut orden).map_err(|e| {
        ErrorTuberia::SinDaemon(format!(
            "no se pudo lanzar el demonio ({:?}): {e}",
            plan.programa
        ))
    })
}

/// Lanza `orden` como proceso independiente (sin consola, sin heredar las entradas/salidas del
/// proceso actual y a salvo de las señales de su grupo) y vuelve sin esperarle. Dueño único de
/// esa mecánica: la usan el arranque del demonio y los lanzamientos de segundo plano del demonio
/// (el afinador de la profundidad automática), que deben sobrevivir al proceso que los pide.
///
/// # Errors
/// El del sistema si el programa no se puede ejecutar.
pub fn lanzar_desligado(orden: &mut Command) -> std::io::Result<()> {
    desligar(orden);
    aislar_manejadores_estandar();
    let hijo = orden.spawn()?;
    segar(hijo);
    Ok(())
}

/// Impide que el demonio herede las entradas/salidas del proceso que lo lanza (Windows).
///
/// CAUSA RAÍZ del cuelgue que destapó la paridad de los hooks con el demonio real: `CreateProcess`
/// se llama con herencia de manejadores activada y hereda TODO manejador heredable del
/// proceso, no solo los tres estándar que `Stdio::null()` sustituye por `NUL`. Un hook lanzado
/// por Claude Code tiene como estándar los extremos de escritura de sus tuberías; el demonio
/// los heredaba y los mantenía abiertos para siempre, así que el cliente, que espera el fin de
/// fichero de la salida del hook, no lo daba por terminado hasta que el demonio muriera (o
/// hasta el timeout del hook). Se marcan como no heredables antes de lanzar: el proceso sigue
/// usando los suyos con normalidad. En Unix no hace falta: el hijo reemplaza los descriptores
/// 0, 1 y 2 por `/dev/null` y el resto son CLOEXEC.
#[cfg(windows)]
fn aislar_manejadores_estandar() {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetStdHandle(id: u32) -> *mut c_void;
        fn SetHandleInformation(manejador: *mut c_void, mascara: u32, valores: u32) -> i32;
    }
    const HANDLE_FLAG_INHERIT: u32 = 0x0000_0001;
    // STD_INPUT_HANDLE, STD_OUTPUT_HANDLE y STD_ERROR_HANDLE: -10, -11 y -12 como u32.
    for id in [0xFFFF_FFF6_u32, 0xFFFF_FFF5, 0xFFFF_FFF4] {
        // SAFETY: `GetStdHandle` solo lee el estado del proceso y devuelve un manejador (o nulo /
        // INVALID_HANDLE_VALUE); `SetHandleInformation` con un manejador inválido falla sin
        // efectos, y su resultado se ignora a propósito: no poder aislar uno no impide lanzar
        // el demonio, solo conserva el comportamiento anterior.
        unsafe {
            let h = GetStdHandle(id);
            if !h.is_null() && h as isize != -1 {
                SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0);
            }
        }
    }
}

#[cfg(unix)]
fn aislar_manejadores_estandar() {}

#[cfg(windows)]
fn desligar(orden: &mut Command) {
    use std::os::windows::process::CommandExt;
    // DETACHED_PROCESS: sin consola heredada (y, por tanto, sin ventana);
    // CREATE_NEW_PROCESS_GROUP: un Ctrl+C del padre no le llega.
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    orden.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
}

#[cfg(unix)]
fn desligar(orden: &mut Command) {
    use std::os::unix::process::CommandExt;
    extern "C" {
        fn setsid() -> i32;
    }
    // SAFETY: el cierre se ejecuta en el hijo entre `fork` y `exec`, donde solo es
    // seguro llamar a funciones async-signal-safe: `setsid` lo es, no toca memoria
    // del montón ni toma cerrojos. Su fallo (ya es líder de sesión) es inocuo y se ignora.
    unsafe {
        orden.pre_exec(|| {
            setsid();
            Ok(())
        });
    }
}

/// Recoge al hijo cuando termine para que no quede zombi en procesos largos (el
/// servidor MCP puede relanzar el demonio varias veces en su vida). En Windows no
/// hace falta: cerrar el manejador basta.
///
/// `Builder::spawn` y no `thread::spawn`, que entra en pánico si el sistema no deja crear el hilo
/// (auditoría 09/12, gemelo de M1-13): sin hilo el hijo queda zombi hasta que este proceso
/// termine, que es menos grave que tumbarlo.
#[cfg(unix)]
fn segar(mut hijo: std::process::Child) {
    // Si el hilo no nace, el hijo queda zombi (ver arriba): no hay nada más que hacer aquí.
    let _ = std::thread::Builder::new().spawn(move || {
        // El error de `wait` no importa a nadie: solo se recoge el estado del hijo.
        let _ = hijo.wait();
    });
}

#[cfg(windows)]
fn segar(hijo: std::process::Child) {
    drop(hijo);
}

/// Llama a `intento` con retroceso exponencial hasta que devuelva `Some` o se agote
/// `presupuesto` en tiempo transcurrido (contrato §6.2): espera la espera actual,
/// comprueba que el presupuesto no se ha agotado, intenta y multiplica la espera.
///
/// Por qué tiempo transcurrido y no un número de intentos: cada intento puede tardar hasta
/// su propio tiempo máximo (el saludo), y el tope del contrato es de tiempo total.
///
/// Ninguna espera pasa de lo que queda del presupuesto (auditoría 09/12, M9-17): la espera
/// crece sin tope y dormirla entera antes de mirar el presupuesto alargaba la última vuelta
/// hasta casi el doble del presupuesto.
pub fn esperar_con_retroceso<T>(
    presupuesto: Duration,
    mut intento: impl FnMut() -> Option<T>,
) -> Option<T> {
    let inicio = Instant::now();
    let mut espera = ESPERA_INICIAL;
    while inicio.elapsed() < presupuesto {
        std::thread::sleep(espera.min(presupuesto.saturating_sub(inicio.elapsed())));
        if inicio.elapsed() >= presupuesto {
            break;
        }
        if let Some(valor) = intento() {
            return Some(valor);
        }
        espera = Duration::from_millis((espera.as_millis() as f64 * FACTOR_ESPERA).round() as u64);
    }
    None
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn el_retroceso_crece_y_respeta_el_presupuesto() {
        let mut instantes = Vec::new();
        let t0 = Instant::now();
        let r: Option<()> = esperar_con_retroceso(Duration::from_millis(600), || {
            instantes.push(t0.elapsed().as_millis());
            None
        });
        assert!(r.is_none());
        // Esperas 100, 150, 225: intentos hacia 100, 250, 475 ms; la siguiente (337) pasa de 600.
        assert!((2..=4).contains(&instantes.len()), "{instantes:?}");
        assert!(instantes[0] >= 100);
        assert!(*instantes.last().unwrap() < 600);
    }

    #[test]
    fn ninguna_espera_pasa_del_presupuesto() {
        // 100 + 150 + 225 + 338 = 813 ms; la quinta espera (506) se recorta a lo que queda de los
        // 1000. Dormida entera, el total llegaba a 1319 ms.
        let t0 = Instant::now();
        let r: Option<()> = esperar_con_retroceso(Duration::from_millis(1000), || None);
        assert!(r.is_none());
        let total = t0.elapsed();
        assert!(total >= Duration::from_millis(1000), "{total:?}");
        assert!(total < Duration::from_millis(1250), "{total:?}");
    }

    #[test]
    fn devuelve_el_primer_exito() {
        let mut n = 0;
        let r = esperar_con_retroceso(Duration::from_secs(5), || {
            n += 1;
            (n == 2).then_some(n)
        });
        assert_eq!(r, Some(2));
    }

    #[test]
    fn programa_inexistente_es_sin_daemon() {
        let plan = PlanArranque {
            programa: OsString::from("este-programa-no-existe-engram"),
            argumentos: vec![OsString::from("x.js")],
            directorio: std::env::temp_dir(),
            ruta_bd: PathBuf::from("x.db"),
            entorno: Vec::new(),
            bajo_cerrojo_del_actualizador: false,
        };
        assert_eq!(lanzar_demonio(&plan).unwrap_err().codigo(), "sin_daemon");
    }

    /// Plan cuyo «demonio» es un centinela que escribe `marca`: si existe, hubo lanzamiento.
    fn plan_centinela(raiz: &Path, marca: &Path, bajo_cerrojo: bool) -> PlanArranque {
        // En Windows cada palabra va suelta: una sola con espacios la entrecomilla Rust y `cmd` ya
        // no ve la redirección (la ruta temporal no lleva espacios).
        let ruta = marca.display().to_string();
        let (programa, argumentos) = if cfg!(windows) {
            (
                "cmd",
                ["/C", "echo", "x", ">", ruta.as_str()]
                    .map(String::from)
                    .to_vec(),
            )
        } else {
            ("sh", vec!["-c".to_string(), format!("echo x > '{ruta}'")])
        };
        PlanArranque {
            programa: OsString::from(programa),
            argumentos: argumentos.into_iter().map(OsString::from).collect(),
            directorio: raiz.to_path_buf(),
            ruta_bd: raiz.join("data").join("x.db"),
            entorno: Vec::new(),
            bajo_cerrojo_del_actualizador: bajo_cerrojo,
        }
    }

    /// El lanzamiento es desligado: se espera (con tope) a que el centinela deje su marca.
    fn marca_aparece(marca: &Path) -> bool {
        let limite = Instant::now() + Duration::from_secs(5);
        while Instant::now() < limite {
            if marca.is_file() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        false
    }

    #[test]
    fn con_el_cerrojo_del_actualizador_tomado_no_se_lanza() {
        let c = crate::almacen::pruebas_comunes::Carpeta::nueva();
        let raiz = c.fichero("raiz");
        let marca = c.fichero("marca-1");
        let testigo = cerrojo::tomar(&Rutas::desde_raiz(&raiz).datos()).unwrap();
        let e = lanzar_demonio(&plan_centinela(&raiz, &marca, false)).unwrap_err();
        assert_eq!(e.codigo(), "sin_daemon");
        assert!(e.to_string().contains("en mantenimiento"), "{e}");
        std::thread::sleep(Duration::from_millis(300));
        assert!(!marca.exists(), "no debía lanzarse nada");
        // La vía del actualizador salta la consulta aunque el cerrojo esté tomado (por él mismo).
        let marca_propia = c.fichero("marca-propia");
        lanzar_demonio(&plan_centinela(&raiz, &marca_propia, true)).unwrap();
        assert!(marca_aparece(&marca_propia));
        drop(testigo);
    }

    #[test]
    fn con_el_cerrojo_libre_o_sin_cerrojo_se_lanza() {
        let c = crate::almacen::pruebas_comunes::Carpeta::nueva();
        let raiz = c.fichero("raiz");
        std::fs::create_dir_all(&raiz).unwrap();
        // Nunca hubo actualizador (sin fichero): se lanza.
        let sin = c.fichero("marca-sin");
        lanzar_demonio(&plan_centinela(&raiz, &sin, false)).unwrap();
        assert!(marca_aparece(&sin));
        // Cerrojo tomado y soltado: la consulta no lo deja tomado y se lanza.
        drop(cerrojo::tomar(&Rutas::desde_raiz(&raiz).datos()).unwrap());
        let libre = c.fichero("marca-libre");
        lanzar_demonio(&plan_centinela(&raiz, &libre, false)).unwrap();
        assert!(marca_aparece(&libre));
        assert!(cerrojo::tomar(&Rutas::desde_raiz(&raiz).datos()).is_ok());
    }

    #[test]
    fn un_error_de_es_al_consultar_el_cerrojo_deja_pasar() {
        let c = crate::almacen::pruebas_comunes::Carpeta::nueva();
        let raiz = c.fichero("raiz");
        // Un directorio donde debería ir el fichero del cerrojo: abrirlo falla, y no es «no existe».
        std::fs::create_dir_all(cerrojo::ruta_en(&Rutas::desde_raiz(&raiz).datos())).unwrap();
        assert!(cerrojo::ocupado(&Rutas::desde_raiz(&raiz).datos()).is_err());
        let marca = c.fichero("marca-io");
        lanzar_demonio(&plan_centinela(&raiz, &marca, false)).unwrap();
        assert!(marca_aparece(&marca));
    }
}
