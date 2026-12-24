//! El informe de `status`: el texto humano en español con colores y la salida de máquina (JSON).
//!
//! Todo son funciones puras sobre un [`Estado`]: pintar no consulta nada, así que se prueba sin
//! sistema ni demonio. El JSON y el texto son salidas ALTERNATIVAS: mezclarlas
//! rompería el `JSON.parse` del consumidor.
//!
//! Puerta pública: [`pintar_estado`], [`estado_json`], [`formatear_uptime`], [`sesiones_conectadas`],
//! [`aviso_sesiones_al_parar`]. El tamaño legible
//! ([`crate::formato::formatear_bytes`]) vive en `formato`: lo usan también el relevo y el almacén.

use super::contrato::{Estado, Registro};
use crate::colores::Paleta;
use crate::compat_js::{a_cadena_js, es_verdadero_js};
use crate::demonio::resumen_log::FichaLog;
use crate::error::ErrorJson;
use crate::formato::formatear_bytes;
use crate::json::{escribir, numero_a_texto, Objeto, Valor};

/// Tiempo en marcha legible (`45s`, `2m 5s`, `1h 1m`, `1d 1h 0m`); `?` si no es un número válido.
///
/// Recibe el valor JSON tal cual porque Node comprobaba `typeof ms === 'number'` sobre lo que
/// llegó del demonio.
pub fn formatear_uptime(ms: Option<&Valor>) -> String {
    let Some(Valor::Numero(ms)) = ms else {
        return "?".to_string();
    };
    if !ms.is_finite() || *ms < 0.0 {
        return "?".to_string();
    }
    let n = |x: f64| numero_a_texto(x);
    let s = (ms / 1000.0).floor();
    let d = (s / 86400.0).floor();
    let h = ((s % 86400.0) / 3600.0).floor();
    let m = ((s % 3600.0) / 60.0).floor();
    let seg = s % 60.0;
    if d > 0.0 {
        format!("{}d {}h {}m", n(d), n(h), n(m))
    } else if h > 0.0 {
        format!("{}h {}m", n(h), n(m))
    } else if m > 0.0 {
        format!("{}m {}s", n(m), n(seg))
    } else {
        format!("{}s", n(seg))
    }
}

/// Campo de `admin.status` con el número de sesiones de clientes conectadas al demonio.
const CAMPO_SESIONES: &str = "sessions";

/// Cuántas sesiones de clientes tiene conectadas el demonio, según su `admin.status` (0 si el
/// campo falta o no es un número válido). Único dueño de esa lectura: la comparten `status`
/// (que la pinta), `servicio stop` y `desinstalar` (que avisan de a quién deja sin demonio).
pub fn sesiones_conectadas(estado: &Valor) -> u64 {
    match estado.campo(CAMPO_SESIONES) {
        Some(Valor::Numero(n)) if n.is_finite() && *n >= 1.0 => *n as u64,
        _ => 0,
    }
}

/// La línea con la que `servicio stop` avisa de que las sesiones abiertas lo relanzarán.
pub fn aviso_sesiones_al_parar(n: u64) -> String {
    if n == 1 {
        "1 sesión abierta volverá a arrancarlo en cuanto lo use; para que siga parado, ciérrala."
            .to_string()
    } else {
        format!("{n} sesiones abiertas volverán a arrancarlo en cuanto lo usen; para que siga parado, ciérralas.")
    }
}

/// `valor ?? defecto` de un campo, como texto de JavaScript.
fn campo_o(v: Option<&Valor>, nombre: &str, defecto: &str) -> String {
    match v.and_then(|v| v.campo(nombre)) {
        None | Some(Valor::Nulo) => defecto.to_string(),
        Some(x) => a_cadena_js(x),
    }
}

/// Veracidad de JavaScript de un campo (`if (obj.campo)`); ausente es falso.
fn verdadero(v: Option<&Valor>, nombre: &str) -> bool {
    v.and_then(|v| v.campo(nombre)).is_some_and(es_verdadero_js)
}

/// El informe de `status`. `plataforma` es el nombre legible del sistema (`windows`, `linux`,
/// `macos`); `arrancar` e `instalar` son cómo se teclean `engram servicio start` y
/// `engram instalar --apply` en este equipo.
pub fn pintar_estado(
    p: &Paleta,
    plataforma: &str,
    estado: &Estado,
    arrancar: &str,
    instalar: &str,
) -> String {
    let ok = format!("{}✓{}", p.green, p.reset);
    let no = format!("{}✗{}", p.red, p.reset);
    let mut s = String::new();
    s.push_str(&format!(
        "\n{}SUGO Engram — servicio ({plataforma}){}\n",
        p.bold, p.reset
    ));
    if let Some(linea) = linea_de_arranque(&estado.registro, instalar) {
        s.push_str(&format!("  {}⚠{} {linea}\n", p.yellow, p.reset));
    }
    match &estado.demonio {
        None => {
            s.push_str(&format!(
                "  {}Daemon:{}            {no} no responde por IPC\n",
                p.bold, p.reset
            ));
            s.push_str(&format!(
                "  {}(arráncalo con: {arrancar}){}\n",
                p.dim, p.reset
            ));
        }
        Some(st) => pintar_demonio(&mut s, p, &ok, st),
    }
    pintar_log(&mut s, p, &estado.log);
    s
}

/// Lo que hay que saber de la entrada de arranque que dejó una versión anterior, si queda algo.
fn linea_de_arranque(registro: &Registro, instalar: &str) -> Option<String> {
    match registro {
        Registro::Ausente => None,
        Registro::Propia => Some(format!(
            "Queda un arranque automático de una versión anterior; se quita con: {instalar}"
        )),
        Registro::Ajena(ruta) => Some(format!(
            "Hay un arranque automático de otra instalación (ruta {ruta}): no se toca."
        )),
        Registro::SinComprobar(causa) => Some(format!(
            "No se pudo comprobar si queda un arranque automático: {causa}."
        )),
    }
}

/// El bloque del demonio vivo (versión, uptime, sesiones, embebedor, colmena y REST).
fn pintar_demonio(s: &mut String, p: &Paleta, ok: &str, st: &Valor) {
    let etiqueta = |nombre: &str| format!("     {}{nombre}{}", p.gray, p.reset);
    s.push_str(&format!(
        "  {}Daemon:{}            {ok} respondiendo\n",
        p.bold, p.reset
    ));
    let sv = Some(st);
    s.push_str(&format!(
        "{}   {}\n",
        etiqueta("versión"),
        campo_o(sv, "version", "?")
    ));
    s.push_str(&format!(
        "{}    {}\n",
        etiqueta("uptime"),
        formatear_uptime(st.campo("uptime_ms"))
    ));
    s.push_str(&format!(
        "{}  {}\n",
        etiqueta("sesiones"),
        campo_o(sv, CAMPO_SESIONES, "0")
    ));
    let emb = st.campo("embedder");
    let embebedor = if verdadero(emb, "loaded") {
        format!("cargado ({})", campo_o(emb, "backend", "?"))
    } else {
        "perezoso (sin cargar)".to_string()
    };
    s.push_str(&format!("{} {embebedor}\n", etiqueta("embebedor")));
    let hive = st.campo("hive");
    let colmena = if !verdadero(hive, "enabled") {
        "desactivado (opt-in ENGRAM_HIVE)".to_string()
    } else if verdadero(hive, "connected") {
        let peer = if verdadero(hive, "peer_id") {
            format!(" · peer {}", campo_o(hive, "peer_id", ""))
        } else {
            String::new()
        };
        let owner = if verdadero(hive, "owner") {
            format!(" · owner {}", campo_o(hive, "owner", ""))
        } else {
            String::new()
        };
        format!("conectado{peer}{owner}")
    } else {
        "activado, reconectando…".to_string()
    };
    s.push_str(&format!("{}      {colmena}\n", etiqueta("hive")));
    let http = st.campo("http");
    let rest = if verdadero(http, "enabled") {
        format!("loopback:{}", campo_o(http, "port", "?"))
    } else {
        "desactivado".to_string()
    };
    s.push_str(&format!("{}      {rest}\n", etiqueta("http")));
}

/// El bloque `Log:`: ruta, tamaño y última línea; el atajo al diagnóstico de un demonio que corre
/// oculto, así que se pinta tanto si responde como si no.
fn pintar_log(s: &mut String, p: &Paleta, log: &FichaLog) {
    s.push_str(&format!(
        "  {}Log:{}               {}\n",
        p.bold, p.reset, log.ruta
    ));
    if !log.existe {
        s.push_str(&format!(
            "     {}(aún no existe: el daemon no ha escrito nada todavía){}\n",
            p.dim, p.reset
        ));
        return;
    }
    let rotado = if log.rotado {
        format!(" · hay generación previa en {}.1", log.ruta)
    } else {
        String::new()
    };
    s.push_str(&format!(
        "     {}tamaño{}    {}{rotado}\n",
        p.gray,
        p.reset,
        formatear_bytes(log.bytes as f64)
    ));
    if let Some(ultima) = &log.ultima {
        s.push_str(&format!("     {}última{}    {ultima}\n", p.gray, p.reset));
    }
    // Comando de «seguir en vivo» del sistema en el que se corre: copiar y pegar sin traducir.
    let seguir = if cfg!(windows) {
        format!("Get-Content \"{}\" -Wait -Tail 20", log.ruta)
    } else {
        format!("tail -f \"{}\"", log.ruta)
    };
    s.push_str(&format!("     {}(en vivo: {seguir}){}\n", p.dim, p.reset));
}

/// La salida de máquina de `status --json`: UNA línea con `running`, `daemon_status` y `log`, sin
/// el salto final. La consume la extensión del IDE.
///
/// # Errors
///
/// [`ErrorJson`] solo si el estado del demonio trae un número no finito, que el escritor de
/// `motor::json` rechaza; el demonio no lo envía.
pub fn estado_json(estado: &Estado) -> Result<String, ErrorJson> {
    let mut log = Objeto::new();
    log.insertar("ruta", Valor::Texto(estado.log.ruta.clone()));
    log.insertar("existe", Valor::Booleano(estado.log.existe));
    log.insertar("bytes", Valor::Numero(estado.log.bytes as f64));
    log.insertar(
        "ultima",
        estado.log.ultima.clone().map_or(Valor::Nulo, Valor::Texto),
    );
    log.insertar("rotado", Valor::Booleano(estado.log.rotado));
    let mut o = Objeto::new();
    o.insertar("running", Valor::Booleano(estado.demonio.is_some()));
    o.insertar(
        "daemon_status",
        estado.demonio.clone().unwrap_or(Valor::Nulo),
    );
    o.insertar("log", Valor::Objeto(log));
    escribir(&Valor::Objeto(o))
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::leer;

    #[test]
    fn uptime_en_las_cuatro_escalas() {
        let n = |x: f64| Valor::Numero(x);
        assert_eq!(formatear_uptime(Some(&n(45_000.0))), "45s");
        assert_eq!(formatear_uptime(Some(&n(125_000.0))), "2m 5s");
        assert_eq!(formatear_uptime(Some(&n(3_660_000.0))), "1h 1m");
        assert_eq!(formatear_uptime(Some(&n(90_000_000.0))), "1d 1h 0m");
        assert_eq!(formatear_uptime(Some(&n(-1.0))), "?");
        assert_eq!(formatear_uptime(Some(&Valor::Texto("3".into()))), "?");
        assert_eq!(formatear_uptime(None), "?");
    }

    fn ficha(existe: bool) -> FichaLog {
        FichaLog {
            ruta: "/d/daemon.log".into(),
            existe,
            bytes: 17_400,
            ultima: existe.then(|| "2026 listo".to_string()),
            rotado: existe,
        }
    }

    fn estado(registro: Registro, demonio: Option<Valor>, log_existe: bool) -> Estado {
        Estado {
            registro,
            demonio,
            log: ficha(log_existe),
        }
    }

    fn pintar(e: &Estado) -> String {
        pintar_estado(
            &Paleta::SIN_COLOR,
            "linux",
            e,
            "<engram> servicio start",
            "<engram> instalar --apply",
        )
    }

    #[test]
    fn el_demonio_caido_pinta_el_remedio_y_la_ficha() {
        let t = pintar(&estado(Registro::Ausente, None, false));
        assert!(t.starts_with(
            "\nSUGO Engram — servicio (linux)\n  Daemon:            ✗ no responde por IPC\n"
        ));
        assert!(t.contains("  (arráncalo con: <engram> servicio start)\n"));
        assert!(t.contains("     (aún no existe: el daemon no ha escrito nada todavía)\n"));
    }

    /// Sin entrada no hay línea; con la propia, la orden que la quita; con la ajena o sin poder
    /// mirar, lo que hay.
    #[test]
    fn el_arranque_heredado_solo_se_menciona_si_queda_algo() {
        let con = |r| pintar(&estado(r, None, false));
        assert!(!con(Registro::Ausente).contains("arranque automático"));
        assert!(con(Registro::Propia).contains(
            "⚠ Queda un arranque automático de una versión anterior; se quita con: <engram> instalar --apply\n"
        ));
        assert!(con(Registro::Ajena("/opt/x".into()))
            .contains("de otra instalación (ruta /opt/x): no se toca."));
        assert!(con(Registro::SinComprobar("sin permiso".into()))
            .contains("No se pudo comprobar si queda un arranque automático: sin permiso."));
    }

    #[test]
    fn el_demonio_vivo_pinta_su_ficha_con_los_valores_por_defecto() {
        let st = leer(r#"{"version":"4.22.0","uptime_ms":125000,"embedder":{"loaded":true,"backend":"qwen"},"hive":{"enabled":true,"connected":true,"peer_id":"p1"},"http":{"enabled":false}}"#).unwrap();
        let t = pintar(&estado(Registro::Ausente, Some(st), true));
        assert!(t.contains("  Daemon:            ✓ respondiendo\n"));
        assert!(t.contains("     versión   4.22.0\n"));
        assert!(t.contains("     uptime    2m 5s\n"));
        assert!(t.contains("     sesiones  0\n"));
        assert!(t.contains("     embebedor cargado (qwen)\n"));
        assert!(t.contains("     hive      conectado · peer p1\n"));
        assert!(t.contains("     http      desactivado\n"));
        assert!(t.contains("     tamaño    17,4 KB · hay generación previa en /d/daemon.log.1\n"));
        assert!(t.contains("     última    2026 listo\n"));
    }

    #[test]
    fn el_json_es_una_sola_linea_con_sus_tres_claves_en_orden() {
        let e = estado(Registro::Propia, Some(leer(r#"{"pid":7}"#).unwrap()), true);
        assert_eq!(
            estado_json(&e).unwrap(),
            r#"{"running":true,"daemon_status":{"pid":7},"log":{"ruta":"/d/daemon.log","existe":true,"bytes":17400,"ultima":"2026 listo","rotado":true}}"#
        );
        let t = estado_json(&estado(Registro::Ausente, None, false)).unwrap();
        assert!(t.contains(r#""running":false"#) && t.contains(r#""daemon_status":null"#));
        assert!(t.contains(r#""ultima":null"#));
    }
}
