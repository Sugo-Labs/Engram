//! La zona horaria del usuario y la línea de «fecha y hora actual» que el hook de turno antepone a
//! todo lo que inyecta (`formatNowLine` de `hook-runners.js`).
//!
//! Por qué existe la línea: el cliente solo aporta la fecha (estática) y sin hora el agente no
//! razona sobre plazos ni «hace X horas». Va primero, sobre el bloque de Engram.
//!
//! La zona se resuelve como Node con `ENGRAM_TZ`: `std` no trae base de datos de zonas, así que
//! solo se entienden los nombres que se calculan sin ella (`UTC`, `Etc/UTC`, `GMT`, `Z`,
//! `Etc/GMT±N`); cualquier otra cosa usa la zona del sistema, con su horario de verano, y su nombre
//! sale de `TZ` o, en su defecto, del desfase (divergencia D-115).
//!
//! Puerta pública: [`zona_del_usuario`], [`linea_de_hora`].

use crate::compat_js::{fecha_larga_es_local, iso_desde_ms, recortar_js, ZonaHoraria};
use crate::config::Config;

/// La zona y el nombre con el que se rotula (`resolvedOptions().timeZone`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZonaDelUsuario {
    /// Con qué se pintan las horas.
    pub zona: ZonaHoraria,
    /// Cómo se llama en el rótulo.
    pub nombre: String,
}

/// Desfase fijo, en minutos, de los nombres que se resuelven sin base de zonas. `Etc/GMT-2` es
/// UTC+2: el signo de POSIX va invertido y se conserva.
fn desfase_de_nombre(nombre: &str) -> Option<i32> {
    match nombre {
        "UTC" | "Etc/UTC" | "Etc/UCT" | "UCT" | "GMT" | "Etc/GMT" | "Etc/Greenwich" | "Z"
        | "Etc/Zulu" | "Zulu" | "Greenwich" | "Etc/GMT0" | "Etc/GMT+0" | "Etc/GMT-0" => Some(0),
        _ => {
            let horas = nombre.strip_prefix("Etc/GMT")?;
            let (signo, cifras) = match horas.as_bytes().first()? {
                b'+' => (-1, horas.get(1..)?),
                b'-' => (1, horas.get(1..)?),
                _ => return None,
            };
            let h: i32 = cifras.parse().ok().filter(|h| (1..=14).contains(h))?;
            Some(signo * h * 60)
        }
    }
}

/// Nombre de un desfase como último recurso: `UTC+02:00`.
fn nombre_de_desfase(minutos: i64) -> String {
    let signo = if minutos < 0 { '-' } else { '+' };
    let m = minutos.abs();
    format!("UTC{signo}{:02}:{:02}", m / 60, m % 60)
}

/// La zona del usuario: `ENGRAM_TZ` si es un nombre calculable; si no, la del sistema, rotulada
/// con `TZ` si existe o con su desfase actual.
pub fn zona_del_usuario(config: &Config, ahora: i64) -> ZonaDelUsuario {
    let pedida = config
        .texto("ENGRAM_TZ")
        .map(recortar_js)
        .filter(|t| !t.is_empty());
    if let Some(nombre) = pedida {
        if let Some(minutos) = desfase_de_nombre(nombre) {
            return ZonaDelUsuario {
                zona: ZonaHoraria::Fija { minutos },
                nombre: nombre.to_string(),
            };
        }
    }
    let nombre = config
        .texto("TZ")
        .map(recortar_js)
        .filter(|t| !t.is_empty() && !t.starts_with(':'))
        .map_or_else(
            || nombre_de_desfase(ZonaHoraria::Sistema.desfase_ms(ahora) / 60_000),
            str::to_string,
        );
    ZonaDelUsuario {
        zona: ZonaHoraria::Sistema,
        nombre,
    }
}

/// `🕐 Fecha y hora actual (<zona>): <sábado, 05/12/2026, 10:30:15>`. Fuera del rango de fechas de
/// JS el `catch` de Node cae a la forma ISO en UTC.
pub fn linea_de_hora(z: &ZonaDelUsuario, ahora: i64) -> String {
    match fecha_larga_es_local(ahora, z.zona) {
        Some(f) => format!("🕐 Fecha y hora actual ({}): {f}", z.nombre),
        None => format!("🕐 Fecha y hora actual: {} (UTC)", iso_desde_ms(ahora)),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn config(pares: &[(&str, &str)]) -> Config {
        Config::desde_pares(pares.iter().map(|(k, v)| (k.to_string(), v.to_string())))
    }

    #[test]
    fn nombres_sin_base_de_zonas() {
        assert_eq!(desfase_de_nombre("Etc/GMT-2"), Some(120));
        assert_eq!(desfase_de_nombre("Etc/GMT+5"), Some(-300));
        assert_eq!(desfase_de_nombre("UTC"), Some(0));
        assert_eq!(desfase_de_nombre("Etc/GMT+15"), None);
        assert_eq!(desfase_de_nombre("Europe/Madrid"), None);
    }

    #[test]
    fn la_linea_es_la_de_intl() {
        let z = zona_del_usuario(&config(&[("ENGRAM_TZ", "Etc/GMT-2")]), 0);
        assert_eq!(z.nombre, "Etc/GMT-2");
        // 2026-12-05T22:00:00Z es ya domingo 6 a las 00:00 en UTC+2.
        let ahora = 1_796_508_000_000;
        assert_eq!(
            linea_de_hora(&z, ahora),
            "🕐 Fecha y hora actual (Etc/GMT-2): domingo, 06/12/2026, 00:00:00"
        );
        assert_eq!(
            linea_de_hora(&z, 1_780_000_000_000),
            "🕐 Fecha y hora actual (Etc/GMT-2): jueves, 28/05/2026, 22:26:40"
        );
    }

    #[test]
    fn fuera_de_rango_cae_a_iso() {
        let z = zona_del_usuario(&config(&[("ENGRAM_TZ", "UTC")]), 0);
        assert!(linea_de_hora(&z, i64::MAX / 4).ends_with("(UTC)"));
    }
}
