//! `engram servicio <orden>`: análisis de la línea de órdenes, ayuda, códigos de salida y salida
//! por consola (porte de `bin/service.js`).
//!
//! Órdenes: `install`, `uninstall`, `start`, `stop`, `restart`, `status` y `--json` (solo cambia
//! `status`). Códigos de salida: 0 hecho, 1 falló la operación, 2 error de uso (sin orden, orden
//! desconocida o sistema no soportado). La lectura de argumentos y la ayuda (`-h`, `--help` y
//! `help` salen con 0; sin orden es un error de uso) son de `crate::argumentos`.
//!
//! [`ejecutar_con`] recibe todo lo que toca el mundo (el servicio, el sistema, la paleta y los
//! flujos de salida) para poder probarse con un doble sin registrar nada; [`ejecutar_proceso`] lo
//! cablea con lo real y es lo único que usa el ejecutable.
//!
//! Puerta pública: [`ejecutar_proceso`], [`ejecutar_con`].

use super::contrato::Servicio;
use super::entorno::construir;
use super::informe::{aviso_sesiones_al_parar, estado_json, pintar_estado, sesiones_conectadas};
use super::mensaje::Mensaje;
use super::sistema::Sistema;
use crate::argumentos::{Gramatica, Opcion};
use crate::colores::Paleta;
use crate::config::Config;
use crate::error::ErrorServicio;
use std::io::Write;

static INSTALL: Gramatica = Gramatica::nueva(
    "servicio install",
    "Registra el servicio en el SO (arranca al login).",
);
static UNINSTALL: Gramatica =
    Gramatica::nueva("servicio uninstall", "Lo elimina (parándolo antes).");
static START: Gramatica = Gramatica::nueva("servicio start", "Arranca el daemon ya.");
static STOP: Gramatica = Gramatica::nueva("servicio stop", "Lo detiene (limpio si se puede).");
static RESTART: Gramatica = Gramatica::nueva("servicio restart", "stop + start.");
static STATUS: Gramatica = Gramatica::nueva(
    "servicio status",
    "Estado: registrado + daemon respondiendo.",
);

/// Declaración de la orden: de aquí salen la lectura de argumentos y la ayuda. A diferencia de
/// Node, nombra las órdenes de Rust y el mecanismo REAL de Windows (clave Run de
/// HKCU; no una tarea programada). `--json` solo cambia `status` (salida estructurada para
/// consumidores de máquina: extensión del IDE, panel); en las demás órdenes se ignora, como en Node.
pub static GRAMATICA: Gramatica = Gramatica::nueva(
    "servicio",
    "gestiona el daemon como servicio por-usuario (arranque automático)",
)
.con_detalle(
    "Mecanismo por SO: Windows=clave Run de HKCU · macOS=LaunchAgent · Linux=systemd user.
El daemon es por-usuario (sin admin/root). Ver docs/DAEMON.md.",
)
.con_opciones(&[Opcion::bandera(
    "json",
    "Con status: el estado como una línea JSON (en las demás órdenes no cambia nada).",
)])
.con_subordenes(&[&INSTALL, &UNINSTALL, &START, &STOP, &RESTART, &STATUS]);

/// El servicio y el sistema con el que se aplica.
pub type Montaje = (Box<dyn Servicio>, Box<dyn Sistema>);

/// Cómo se obtiene el [`Montaje`]: el real lo hace [`construir`]; las pruebas dan un doble.
pub type Fabrica<'a> = &'a dyn Fn() -> Result<Montaje, ErrorServicio>;

/// Ejecuta la orden `args` (lo que sigue a `engram servicio`) y devuelve el código de salida.
///
/// Lo que va por `out` es stdout (ayuda, informe, JSON, mensajes de éxito) y lo que va por `err`
/// es stderr (errores), como en Node.
pub fn ejecutar_con(
    args: &[String],
    p: &Paleta,
    fabrica: Fabrica<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let l = match GRAMATICA.leer(args, out, err) {
        Ok(l) => l,
        Err(codigo) => return codigo,
    };
    let json = l.hay("json");
    let orden = l.suborden().unwrap_or_default();

    let (servicio, sistema) = match fabrica() {
        Ok(par) => par,
        Err(e) => {
            let _ = writeln!(err, "{}✗{} {e}", p.red, p.reset);
            return 2;
        }
    };
    // Antes de parar: tras el cierre ya no hay a quién preguntar cuántas sesiones tenía.
    let sesiones = if orden == STOP.nombre_corto() {
        sistema
            .consultar_demonio()
            .map_or(0, |estado| sesiones_conectadas(&estado))
    } else {
        0
    };
    let resultado = if orden == STATUS.nombre_corto() {
        mostrar_estado(servicio.as_ref(), sistema.as_ref(), json, p, out)
    } else {
        // Los mensajes salen a medida que ocurren: si la operación falla a medias, lo ya dicho
        // ya se dijo (como en Node, que escribía desde dentro de cada operación).
        let mut emitir = |m: Mensaje| {
            let _ = out.write_all(m.pintar(p).as_bytes());
        };
        let s = sistema.as_ref();
        match orden {
            "install" => servicio.registrar_propio(s, &mut emitir),
            "uninstall" => servicio.retirar_propio(s, &mut emitir),
            "start" => servicio.arrancar(s, &mut emitir),
            "stop" => servicio.parar(s, &mut emitir),
            _ => servicio.reiniciar(s, &mut emitir),
        }
    };
    match resultado {
        Ok(()) => {
            // Un cliente abierto relanza el demonio en cuanto lo usa (hooks, MCP): parar no basta si
            // siguen abiertos, y el usuario debe saberlo. No cambia el código de salida.
            if sesiones > 0 {
                let _ = writeln!(out, "{}", aviso_sesiones_al_parar(sesiones));
            }
            0
        }
        Err(e) => {
            let _ = writeln!(err, "{}✗ {orden} falló:{} {e}", p.red, p.reset);
            1
        }
    }
}

/// `status`: el informe humano o, con `--json`, la línea de máquina. NUNCA las dos cosas: mezclarlas
/// rompe el `JSON.parse` del consumidor (R-19: Node lo hacía en Linux; aquí la salida JSON es solo JSON).
fn mostrar_estado(
    servicio: &dyn Servicio,
    sistema: &dyn Sistema,
    json: bool,
    p: &Paleta,
    out: &mut dyn Write,
) -> Result<(), ErrorServicio> {
    let estado = servicio.estado(sistema);
    if json {
        // Inalcanzable con lo que envía el demonio; si pasara, es un fallo de la orden.
        let linea = estado_json(&estado).map_err(|e| ErrorServicio::Escritura {
            ruta: "salida JSON".to_string(),
            detalle: e.to_string(),
        })?;
        let _ = writeln!(out, "{linea}");
    } else {
        let texto = pintar_estado(
            p,
            servicio.plataforma(),
            &estado,
            servicio.recordatorio_estado(),
            &servicio.definicion().orden_de_engram("servicio start"),
        );
        let _ = out.write_all(texto.as_bytes());
    }
    Ok(())
}

/// Cablea [`ejecutar_con`] con el sistema real, la paleta del terminal y stdout/stderr.
pub fn ejecutar_proceso(args: &[String]) -> i32 {
    let paleta = Paleta::del_proceso(&Config::desde_proceso());
    let fabrica = || {
        let (servicio, sistema) = construir()?;
        Ok((servicio, Box::new(sistema) as Box<dyn Sistema>))
    };
    ejecutar_con(
        args,
        &paleta,
        &fabrica,
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    )
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// Fábrica que no debe usarse: las órdenes de ayuda y uso no construyen nada.
    fn sin_fabrica() -> Result<Montaje, ErrorServicio> {
        Err(ErrorServicio::SinDirectorioPersonal)
    }

    fn correr(args: &[&str]) -> (i32, String, String) {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let codigo = ejecutar_con(&args, &Paleta::SIN_COLOR, &sin_fabrica, &mut out, &mut err);
        (
            codigo,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    #[test]
    fn sin_orden_es_un_error_de_uso_con_2() {
        let (c, out, err) = correr(&[]);
        assert_eq!(c, 2);
        assert!(out.is_empty());
        assert!(err.contains("falta la suborden") && err.contains("engram servicio --help"));
        // Solo `--json` sigue siendo «sin orden».
        assert_eq!(correr(&["--json"]).0, 2);
    }

    #[test]
    fn ayuda_explicita_sale_con_0_en_cualquier_caja() {
        for a in ["help", "-h", "--help", "HELP", "--ayuda"] {
            let (c, out, err) = correr(&[a]);
            assert_eq!(c, 0, "{a}");
            assert!(out.contains("Subórdenes:") && err.is_empty());
            assert!(out.contains("Windows=clave Run de HKCU"));
        }
        let (c, out, _) = correr(&["status", "--help"]);
        assert_eq!(c, 0);
        assert!(out.starts_with("engram servicio status — "), "{out}");
    }

    #[test]
    fn una_orden_desconocida_va_a_stderr_y_sale_con_2() {
        let (c, out, err) = correr(&["Borrar"]);
        assert_eq!(c, 2);
        assert!(out.is_empty());
        assert!(err.contains("suborden desconocida «Borrar»"), "{err}");
    }

    #[test]
    fn la_orden_se_lee_sin_distinguir_mayusculas() {
        // Llega a la fábrica (que falla a propósito): la orden se reconoció.
        let (c, _, err) = correr(&["STATUS"]);
        assert_eq!(c, 2);
        assert!(err.starts_with("✗ "), "{err}");
    }

    #[test]
    fn un_sistema_no_soportado_sale_con_2_y_su_mensaje() {
        let args = vec!["status".to_string()];
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let fabrica = || {
            Err(ErrorServicio::PlataformaNoSoportada {
                plataforma: "freebsd".into(),
            })
        };
        let c = ejecutar_con(&args, &Paleta::SIN_COLOR, &fabrica, &mut out, &mut err);
        assert_eq!(c, 2);
        assert!(String::from_utf8(err)
            .unwrap()
            .starts_with("✗ plataforma no soportada para el servicio: \"freebsd\"."));
    }

    /// Un `servicio stop` sobre un demonio de pruebas con `sesiones` sesiones conectadas: devuelve
    /// el código, lo que salió por stdout y por stderr.
    fn parar_con_sesiones(sesiones: u64) -> (i32, String, String) {
        use crate::servicio::doble::SistemaFalso;
        use crate::servicio::{crear, Definicion, OrdenLanzada, PlataformaServicio};
        let args = vec!["stop".to_string()];
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let fabrica = || -> Result<Montaje, ErrorServicio> {
            let def = Definicion {
                raiz: "/r".to_string(),
                orden: OrdenLanzada::demonio_de_rust("/r/bin/engram"),
                home: None,
                xdg_config: None,
                log_demonio: String::new(),
            };
            let sistema = SistemaFalso::nuevo(None, Default::default())
                .con_demonio(true)
                .con_sesiones(sesiones);
            Ok((
                crear(PlataformaServicio::Windows, def).unwrap(),
                Box::new(sistema),
            ))
        };
        let c = ejecutar_con(&args, &Paleta::SIN_COLOR, &fabrica, &mut out, &mut err);
        (
            c,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    /// Parar con sesiones abiertas avisa de que volverán a arrancarlo; sin ellas, no dice nada. El
    /// código de salida no cambia.
    #[test]
    fn stop_avisa_de_las_sesiones_que_lo_relanzaran() {
        let (c, out, err) = parar_con_sesiones(3);
        assert_eq!(c, 0, "{err}");
        assert!(
            out.contains("3 sesiones abiertas volverán a arrancarlo en cuanto lo usen; para que siga parado, ciérralas"),
            "{out}"
        );
        let (_, out, _) = parar_con_sesiones(1);
        assert!(
            out.contains("1 sesión abierta volverá a arrancarlo"),
            "{out}"
        );
        let (c, out, _) = parar_con_sesiones(0);
        assert_eq!(c, 0);
        assert!(!out.contains("sesion"), "{out}");
    }
}
