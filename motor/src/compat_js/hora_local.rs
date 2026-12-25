//! Hora LOCAL de un instante, como `fechaCortaLocal` y `horaLocal` de Node
//! (`Intl.DateTimeFormat('en-CA', {hourCycle: 'h23'})`).
//!
//! Solo para texto de agenda (pendientes, avisos): el lector compara la hora con su reloj de pared,
//! y en UTC la vería corrida. Los renders de Sparks siguen en UTC (`formato::spark::fecha_corta`).
//!
//! La zona es un valor explícito ([`ZonaHoraria`]) que pasa quien llama: las pruebas fijan una zona
//! y el producto usa la del sistema. `std` no conoce zonas horarias y no hay dependencias de
//! terceros, así que la del sistema se pide al propio sistema operativo (la API de zonas de
//! Windows o `localtime_r` de la biblioteca de C), que aplica el horario de verano vigente.
//!
//! Divergencia asumida con Node: Node respeta una variable `TZ` con nombre IANA; aquí, en Windows,
//! manda la zona configurada en el sistema (la API de Windows no entiende nombres IANA). Con el
//! entorno normal de un usuario (`TZ` sin definir) ambos dan la misma hora.
//!
//! Puerta pública: [`ZonaHoraria`], [`fecha_corta_local`], [`fecha_hora_local`],
//! [`fecha_media_local`], [`hora_local`], [`dia_local`], [`fecha_de_dia`], [`dia_de_fecha`],
//! [`inicio_de_mes`], [`medianoche_de_dia`], [`medianoche_local`],
//! [`fallos_de_zona`].

#![expect(
    unsafe_code,
    reason = "frontera con el sistema operativo: desfase de la zona horaria local"
)]

use super::fecha::{dias_civiles, fecha_civil};
use std::sync::atomic::{AtomicU64, Ordering};

/// Límite de `TimeClip` de ECMAScript: fuera de ±8,64·10¹⁵ ms `Intl` lanza `RangeError`.
const LIMITE_TIEMPO_JS: i64 = 8_640_000_000_000_000;
const MS_POR_DIA: i64 = 86_400_000;

/// Veces que el sistema no supo dar el desfase de un instante (fuera de su rango de fechas): se
/// usó UTC. Se cuenta para que no pase en silencio.
static FALLOS: AtomicU64 = AtomicU64::new(0);

/// Zona horaria con la que se pinta la hora local.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZonaHoraria {
    /// Desfase fijo respecto a UTC, en minutos (positivo al este). Para pruebas y para quien lo
    /// sepa de antemano.
    Fija {
        /// Minutos de desfase.
        minutos: i32,
    },
    /// La zona del sistema, con su horario de verano.
    Sistema,
    /// Una zona que cambia de desfase en un instante: las pruebas del cambio de hora, sin depender
    /// de la zona de la máquina.
    #[cfg(test)]
    ConCambio {
        /// Minutos de desfase antes del cambio.
        antes: i32,
        /// Minutos de desfase desde el cambio.
        despues: i32,
        /// Instante UTC del cambio, en ms.
        desde_utc_ms: i64,
    },
}

impl ZonaHoraria {
    /// Desfase en milisegundos de la hora local respecto a UTC en el instante `utc_ms`.
    pub fn desfase_ms(self, utc_ms: i64) -> i64 {
        match self {
            ZonaHoraria::Fija { minutos } => i64::from(minutos) * 60_000,
            #[cfg(test)]
            ZonaHoraria::ConCambio {
                antes,
                despues,
                desde_utc_ms,
            } => {
                i64::from(if utc_ms < desde_utc_ms {
                    antes
                } else {
                    despues
                }) * 60_000
            }
            ZonaHoraria::Sistema => desfase_del_sistema(utc_ms).unwrap_or_else(|| {
                FALLOS.fetch_add(1, Ordering::Relaxed);
                0
            }),
        }
    }
}

/// Veces que la zona del sistema no dio desfase y se pintó en UTC.
pub fn fallos_de_zona() -> u64 {
    FALLOS.load(Ordering::Relaxed)
}

/// Milisegundos «de pared» locales (instante más el desfase de la zona), o `None` fuera del rango
/// de fechas de JS. Pregunta el desfase al sistema UNA vez: quien además de los campos necesita el
/// día de la semana parte de este valor y no vuelve a consultarlo (podía dar dos respuestas
/// distintas si el desfase cambiaba entre llamadas).
fn local_ms(ms: i64, zona: ZonaHoraria) -> Option<i64> {
    if ms.checked_abs()? > LIMITE_TIEMPO_JS {
        return None;
    }
    Some(ms + zona.desfase_ms(ms))
}

type Campos = (i64, i64, i64, i64, i64, i64);

/// Campos `(año, mes, día, hora, minuto, segundo)` de unos milisegundos de pared locales.
fn campos_de_local(local: i64) -> Campos {
    let (anio, mes, dia) = fecha_civil(local.div_euclid(MS_POR_DIA));
    let del_dia = local.rem_euclid(MS_POR_DIA);
    (
        anio,
        mes,
        dia,
        del_dia / 3_600_000,
        del_dia / 60_000 % 60,
        del_dia / 1000 % 60,
    )
}

/// Campos locales de un instante, o `None` fuera del rango de fechas de JS.
fn campos(ms: i64, zona: ZonaHoraria) -> Option<Campos> {
    local_ms(ms, zona).map(campos_de_local)
}

/// `fechaCortaLocal(ms)`: `YYYY-MM-DD HH:MM` en hora local. El año va sin relleno, como `Intl` con
/// `year: 'numeric'`. `None` donde Node lanza `RangeError: Invalid time value`.
pub fn fecha_corta_local(ms: i64, zona: ZonaHoraria) -> Option<String> {
    campos(ms, zona).map(|(a, me, d, h, mi, _)| format!("{a}-{me:02}-{d:02} {h:02}:{mi:02}"))
}

/// Meses abreviados de `es-ES` en `Intl` (septiembre es «sept», como en CLDR).
const MESES_ES: [&str; 12] = [
    "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sept", "oct", "nov", "dic",
];

/// `toLocaleString('es-ES', {dateStyle: 'medium', timeStyle: 'medium'})`: `5 sept 2026, 9:07:03`
/// (día y hora sin relleno, 24 horas, mes abreviado) en hora local. Es el formato fijo que usa
/// `stats`; no es un `Intl` general. `None` fuera del rango de fechas de JS.
pub fn fecha_media_local(ms: i64, zona: ZonaHoraria) -> Option<String> {
    campos(ms, zona).map(|(a, me, d, h, mi, se)| {
        format!(
            "{d} {} {a}, {h}:{mi:02}:{se:02}",
            MESES_ES[usize::try_from(me - 1).unwrap_or(0).min(11)]
        )
    })
}

/// `toLocaleString('es-ES', {dateStyle: 'medium', timeStyle: 'short'})`: `5 sept 2026, 9:07`
/// (como [`fecha_media_local`] pero sin segundos). Formato fijo del informe del canario, no un
/// `Intl` general. `None` fuera del rango de fechas de JS.
pub fn fecha_media_hora_corta_local(ms: i64, zona: ZonaHoraria) -> Option<String> {
    campos(ms, zona).map(|(a, me, d, h, mi, _)| {
        format!(
            "{d} {} {a}, {h}:{mi:02}",
            MESES_ES[usize::try_from(me - 1).unwrap_or(0).min(11)]
        )
    })
}

/// `YYYY-MM-DD HH:MM:SS` en hora local, con el año sin relleno (`getFullYear()`): el `fmtDateTime` de
/// `src/transcript-cost.js`, que los renders usan SIEMPRE con la hora completa. `None` fuera del
/// rango de fechas de JS (donde `new Date(ms)` es inválida).
pub fn fecha_hora_local(ms: i64, zona: ZonaHoraria) -> Option<String> {
    campos(ms, zona)
        .map(|(a, me, d, h, mi, se)| format!("{a}-{me:02}-{d:02} {h:02}:{mi:02}:{se:02}"))
}

/// Días de la semana de `es-ES` en `Intl` (`weekday: 'long'`), empezando por el domingo.
const DIAS_ES: [&str; 7] = [
    "domingo",
    "lunes",
    "martes",
    "miércoles",
    "jueves",
    "viernes",
    "sábado",
];

/// `Intl.DateTimeFormat('es-ES', {weekday: 'long', year: 'numeric', month: '2-digit', day: '2-digit',
/// hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false})`: `sábado, 05/12/2026,
/// 10:30:15` en hora local, con las 24 horas de `00` a `23`. Es la línea de consciencia temporal
/// del hook de turno, no un `Intl` general. `None` fuera del rango de fechas de JS.
pub fn fecha_larga_es_local(ms: i64, zona: ZonaHoraria) -> Option<String> {
    let local = local_ms(ms, zona)?;
    let (a, me, d, h, mi, se) = campos_de_local(local);
    let dias = local.div_euclid(MS_POR_DIA);
    // El 1-1-1970 fue jueves (4 con el domingo en 0).
    let semana = usize::try_from((dias + 4).rem_euclid(7)).unwrap_or(0);
    Some(format!(
        "{}, {d:02}/{me:02}/{a}, {h:02}:{mi:02}:{se:02}",
        DIAS_ES[semana]
    ))
}

/// `horaLocal(ms)`: `HH:MM` en hora local. `None` donde Node lanza `RangeError`.
pub fn hora_local(ms: i64, zona: ZonaHoraria) -> Option<String> {
    campos(ms, zona).map(|(_, _, _, h, mi, _)| format!("{h:02}:{mi:02}"))
}

/// Días desde el 1-1-1970 del día local de un instante, o `None` fuera del rango de fechas de JS.
pub fn dia_local(ms: i64, zona: ZonaHoraria) -> Option<i64> {
    local_ms(ms, zona).map(|l| l.div_euclid(MS_POR_DIA))
}

/// `YYYY-MM-DD` de un día contado desde el 1-1-1970.
pub fn fecha_de_dia(dia: i64) -> String {
    let (a, m, d) = fecha_civil(dia);
    format!("{a:04}-{m:02}-{d:02}")
}

/// El día desde el 1-1-1970 de una fecha `YYYY-MM-DD`, o `None` si no tiene esa forma.
pub fn dia_de_fecha(texto: &str) -> Option<i64> {
    let mut partes = texto.splitn(3, '-').map(|p| p.parse::<i64>().ok());
    let (a, m, d) = (partes.next()??, partes.next()??, partes.next()??);
    let dia = ((0..=9999).contains(&a) && (1..=12).contains(&m) && (1..=31).contains(&d))
        .then(|| dias_civiles(a, m, d))?;
    (fecha_de_dia(dia) == texto).then_some(dia)
}

/// El día 1 del mes de `dia` (ambos contados desde el 1-1-1970).
pub fn inicio_de_mes(dia: i64) -> i64 {
    let (a, m, _) = fecha_civil(dia);
    dias_civiles(a, m, 1)
}

/// Instante UTC (ms) en que empieza, en la hora local de `zona`, el día `dia`. El desfase se corrige
/// una vez con el de la propia medianoche: un cambio de hora cercano movería la estimación.
pub fn medianoche_de_dia(dia: i64, zona: ZonaHoraria) -> i64 {
    let inicio_local = dia * MS_POR_DIA;
    let estimada = inicio_local - zona.desfase_ms(inicio_local);
    inicio_local - zona.desfase_ms(estimada)
}

/// Medianoche local de `ahora` (ms UTC) y su fecha `YYYY-MM-DD`. `None` fuera del rango de fechas de
/// JS.
pub fn medianoche_local(ahora: i64, zona: ZonaHoraria) -> Option<(i64, String)> {
    let dia = dia_local(ahora, zona)?;
    Some((medianoche_de_dia(dia, zona), fecha_de_dia(dia)))
}

/// Milisegundos desde la época de unos campos de calendario y hora.
fn ms_de_campos(anio: i64, mes: i64, dia: i64, h: i64, mi: i64, s: i64, milis: i64) -> i64 {
    dias_civiles(anio, mes, dia) * MS_POR_DIA + h * 3_600_000 + mi * 60_000 + s * 1000 + milis
}

/// Desfase de la zona de Windows en `utc_ms` (`SystemTimeToTzSpecificLocalTime`, que aplica las
/// reglas de horario de verano del año de la fecha). `None` fuera de 1601..=30827.
#[cfg(windows)]
fn desfase_del_sistema(utc_ms: i64) -> Option<i64> {
    use std::ffi::c_void;
    #[repr(C)]
    #[derive(Default)]
    struct HoraSistema {
        anio: u16,
        mes: u16,
        dia_semana: u16,
        dia: u16,
        hora: u16,
        minuto: u16,
        segundo: u16,
        milis: u16,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn SystemTimeToTzSpecificLocalTime(
            zona: *const c_void,
            utc: *const HoraSistema,
            local: *mut HoraSistema,
        ) -> i32;
    }
    let (anio, mes, dia) = fecha_civil(utc_ms.div_euclid(MS_POR_DIA));
    if !(1601..=30827).contains(&anio) {
        return None;
    }
    let del_dia = utc_ms.rem_euclid(MS_POR_DIA);
    let campo = |x: i64| u16::try_from(x).ok();
    let utc = HoraSistema {
        anio: campo(anio)?,
        mes: campo(mes)?,
        dia_semana: 0,
        dia: campo(dia)?,
        hora: campo(del_dia / 3_600_000)?,
        minuto: campo(del_dia / 60_000 % 60)?,
        segundo: campo(del_dia / 1000 % 60)?,
        milis: campo(del_dia % 1000)?,
    };
    let mut local = HoraSistema::default();
    // SAFETY: zona nula = la zona activa del sistema; `utc` y `local` son estructuras vivas con el
    // diseño exacto de `SYSTEMTIME` (ocho `u16`); la función solo las lee y escribe y no retiene
    // ningún puntero.
    let ok = unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) };
    if ok == 0 {
        return None;
    }
    let l = |x: u16| i64::from(x);
    let local_ms = ms_de_campos(
        l(local.anio),
        l(local.mes),
        l(local.dia),
        l(local.hora),
        l(local.minuto),
        l(local.segundo),
        l(local.milis),
    );
    Some(local_ms - utc_ms)
}

/// Desfase de la zona del sistema en `utc_ms` con `localtime_r` (respeta `TZ`).
#[cfg(not(windows))]
fn desfase_del_sistema(utc_ms: i64) -> Option<i64> {
    use std::ffi::{c_int, c_long};
    // Los nueve campos estándar de `struct tm` y holgura de sobra para los de cada plataforma
    // (`tm_gmtoff`, `tm_zone`): `localtime_r` escribe la estructura entera.
    #[repr(C)]
    struct Tm {
        segundo: c_int,
        minuto: c_int,
        hora: c_int,
        dia: c_int,
        mes: c_int,
        anio: c_int,
        dia_semana: c_int,
        dia_anio: c_int,
        verano: c_int,
        _resto: [u64; 8],
    }
    extern "C" {
        fn localtime_r(t: *const c_long, salida: *mut Tm) -> *mut Tm;
    }
    let segundos = c_long::try_from(utc_ms.div_euclid(1000)).ok()?;
    let mut tm = Tm {
        segundo: 0,
        minuto: 0,
        hora: 0,
        dia: 0,
        mes: 0,
        anio: 0,
        dia_semana: 0,
        dia_anio: 0,
        verano: 0,
        _resto: [0; 8],
    };
    // SAFETY: `segundos` y `tm` están vivos; `Tm` es al menos tan grande como `struct tm` en las
    // plataformas soportadas; `localtime_r` es reentrante y no retiene punteros. Nulo = fallo.
    let r = unsafe { localtime_r(&segundos, &mut tm) };
    if r.is_null() {
        return None;
    }
    let local_s = ms_de_campos(
        i64::from(tm.anio) + 1900,
        i64::from(tm.mes) + 1,
        i64::from(tm.dia),
        i64::from(tm.hora),
        i64::from(tm.minuto),
        i64::from(tm.segundo),
        0,
    );
    Some(local_s - utc_ms.div_euclid(1000) * 1000)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// Las doce salidas de `toLocaleString('es-ES', {dateStyle: 'medium', timeStyle: 'medium'})` de
    /// Node (5 de cada mes de 2026 a las 09:07:03 UTC, vistas en UTC): «sept» y no «sep», día y
    /// hora sin relleno.
    #[test]
    fn fecha_media_como_intl_es_es() {
        let utc = ZonaHoraria::Fija { minutos: 0 };
        let esperado = [
            "5 ene 2026, 9:07:03",
            "5 feb 2026, 9:07:03",
            "5 mar 2026, 9:07:03",
            "5 abr 2026, 9:07:03",
            "5 may 2026, 9:07:03",
            "5 jun 2026, 9:07:03",
            "5 jul 2026, 9:07:03",
            "5 ago 2026, 9:07:03",
            "5 sept 2026, 9:07:03",
            "5 oct 2026, 9:07:03",
            "5 nov 2026, 9:07:03",
            "5 dic 2026, 9:07:03",
        ];
        for (m, e) in esperado.iter().enumerate() {
            let ms = ms_de_campos(2026, m as i64 + 1, 5, 9, 7, 3, 0);
            assert_eq!(fecha_media_local(ms, utc).as_deref(), Some(*e));
        }
        // Una de la madrugada: hora de un dígito, sin relleno; y el rango de JS se respeta.
        assert_eq!(
            fecha_media_local(ms_de_campos(2026, 1, 1, 1, 0, 0, 0), utc).as_deref(),
            Some("1 ene 2026, 1:00:00")
        );
        assert_eq!(fecha_media_local(i64::MAX, utc), None);
    }

    #[test]
    fn zona_fija_y_limites_de_js() {
        let utc = ZonaHoraria::Fija { minutos: 0 };
        let mas2 = ZonaHoraria::Fija { minutos: 120 };
        assert_eq!(
            fecha_corta_local(1_700_000_000_000, utc).as_deref(),
            Some("2023-11-14 22:13")
        );
        // El desfase cambia de día.
        assert_eq!(
            fecha_corta_local(1_700_000_000_000, mas2).as_deref(),
            Some("2023-11-15 00:13")
        );
        assert_eq!(
            hora_local(1_700_000_000_000, mas2).as_deref(),
            Some("00:13")
        );
        assert_eq!(
            fecha_corta_local(LIMITE_TIEMPO_JS, utc).as_deref(),
            Some("275760-09-13 00:00")
        );
        assert_eq!(fecha_corta_local(LIMITE_TIEMPO_JS + 1, utc), None);
        assert_eq!(hora_local(i64::MIN, utc), None);
    }

    #[test]
    fn la_zona_del_sistema_da_un_desfase_razonable() {
        // Cualquier zona real está entre −12 h y +14 h y es múltiplo de 15 minutos.
        let d = ZonaHoraria::Sistema.desfase_ms(1_780_000_000_000);
        assert!(d.abs() <= 14 * 3_600_000 && d % 900_000 == 0, "{d}");
    }
}
