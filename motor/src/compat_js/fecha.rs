//! Fechas de JavaScript: `Date.now()`, `new Date(ms).toISOString()` y el `mtimeMs` de `fs.Stats`.

use std::time::{SystemTime, UNIX_EPOCH};

/// `Date.now()`: milisegundos desde la época Unix (negativos si el reloj está antes de 1970).
pub fn ahora_ms() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_millis() as i64,
        Err(e) => -(e.duration().as_millis() as i64),
    }
}

/// `fs.Stats.mtimeMs` de un instante del sistema: milisegundos CON fracción, con la misma fórmula
/// que libuv (segundos × 1000 + nanosegundos / 10⁶). Antes de la época, 0 (Node no los da).
pub fn ms_de_instante(t: SystemTime) -> f64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as f64 * 1000.0 + f64::from(d.subsec_nanos()) / 1e6,
        Err(_) => 0.0,
    }
}

/// `new Date(ms).toISOString()`: UTC, siempre con milisegundos y `Z`.
///
/// Por qué a mano: `std` no formatea fechas y una dependencia de terceros está
/// vetada. Los años fuera de 0000..9999 salen como `±YYYYYY`, igual que en JS.
/// El día civil se obtiene con el algoritmo de Howard Hinnant (días desde la época a
/// año/mes/día en el calendario gregoriano proléptico), válido para cualquier `i64`
/// razonable.
pub fn iso_desde_ms(ms: i64) -> String {
    let dias = ms.div_euclid(86_400_000);
    let del_dia = ms.rem_euclid(86_400_000);
    let (anio, mes, dia) = fecha_civil(dias);
    let (h, mi, s, milis) = (
        del_dia / 3_600_000,
        del_dia / 60_000 % 60,
        del_dia / 1000 % 60,
        del_dia % 1000,
    );
    let anio_txt = if (0..=9999).contains(&anio) {
        format!("{anio:04}")
    } else if anio < 0 {
        format!("-{:06}", -anio)
    } else {
        format!("+{anio:06}")
    };
    format!("{anio_txt}-{mes:02}-{dia:02}T{h:02}:{mi:02}:{s:02}.{milis:03}Z")
}

/// Límite de `TimeClip` de ECMAScript: ±8,64·10¹⁵ ms (±100 millones de días desde la época).
const LIMITE_TIEMPO_JS: f64 = 8.64e15;

/// Si `ms` es un instante que `Date` de JS representa (±8,64·10¹⁵ ms). Dueño de ese límite para
/// quien necesita validarlo ANTES de guardar un instante que luego se va a fechar.
pub fn instante_js_valido(ms: i64) -> bool {
    ms.checked_abs().is_some_and(|a| a <= 8_640_000_000_000_000)
}

/// `new Date(x).toISOString()` para un `Number` cualquiera: `TimeClip` trunca hacia cero y fuera
/// de ±8,64·10¹⁵ (o con `NaN`/infinitos) la fecha es inválida y `toISOString` lanza
/// `RangeError: Invalid time value`; aquí eso es `None` y el llamador pone el mensaje.
pub fn iso_desde_numero_js(x: f64) -> Option<String> {
    if !x.is_finite() || x.abs() > LIMITE_TIEMPO_JS {
        return None;
    }
    // Truncado exacto: el valor ya está dentro de ±8,64e15, que cabe de sobra en un `i64`.
    Some(iso_desde_ms(x.trunc() as i64))
}

/// `Date.parse(texto)` restringido al formato ISO-8601 de ECMAScript (`YYYY`, `YYYY-MM`,
/// `YYYY-MM-DD`, y con hora `THH:mm[:ss[.s+]]` seguida de `Z` o `±HH:mm`). Devuelve los
/// milisegundos UTC, o `None` (el `NaN` de JS) si no es de ese formato.
///
/// DIVERGENCIA ASUMIDA con V8: (1) una fecha CON hora y SIN zona se interpreta en hora local en
/// JS y aquí da `None`, porque `std` no conoce la zona horaria y adivinarla en UTC movería la
/// marca por horas; (2) los formatos heredados de V8 («Mon, 02 Jan 2026…», «2026/01/02») dan
/// `None`. Claude Code escribe siempre `YYYY-MM-DDTHH:mm:ss.sssZ`, y el único llamador
/// (la frescura de un límite de uso) trata `None` como «no actuar», el valor seguro.
pub fn ms_desde_iso(texto: &str) -> Option<i64> {
    let b = texto.as_bytes();
    let mut i = 0usize;
    let numero = |i: &mut usize, digitos: usize| -> Option<i64> {
        let fin = *i + digitos;
        let trozo = b.get(*i..fin)?;
        if !trozo.iter().all(u8::is_ascii_digit) {
            return None;
        }
        *i = fin;
        Some(trozo.iter().fold(0i64, |a, c| a * 10 + i64::from(c - b'0')))
    };
    let anio = match b.first()? {
        b'+' | b'-' => {
            let negativo = b[0] == b'-';
            i = 1;
            let a = numero(&mut i, 6)?;
            if negativo && a == 0 {
                return None; // «-000000» está prohibido por la especificación.
            }
            if negativo {
                -a
            } else {
                a
            }
        }
        _ => numero(&mut i, 4)?,
    };
    let (mut mes, mut dia) = (1, 1);
    if b.get(i) == Some(&b'-') {
        i += 1;
        mes = numero(&mut i, 2)?;
        if b.get(i) == Some(&b'-') {
            i += 1;
            dia = numero(&mut i, 2)?;
        }
    }
    // V8 admite hasta 31 en cualquier mes y desborda al siguiente (`2026-02-31` es el 3 de marzo).
    if !(1..=12).contains(&mes) || !(1..=31).contains(&dia) {
        return None;
    }
    let dias = dias_civiles(anio, mes, dia);
    if i == b.len() {
        let ms = dias * 86_400_000; // Solo fecha: UTC.
        return (ms.abs() <= 8_640_000_000_000_000).then_some(ms);
    }
    if b[i] != b'T' {
        return None;
    }
    i += 1;
    let hora = numero(&mut i, 2)?;
    if b.get(i) != Some(&b':') {
        return None;
    }
    i += 1;
    let minuto = numero(&mut i, 2)?;
    let (mut segundo, mut milis) = (0, 0);
    if b.get(i) == Some(&b':') {
        i += 1;
        segundo = numero(&mut i, 2)?;
        if b.get(i) == Some(&b'.') {
            i += 1;
            let inicio = i;
            while b.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
            if i == inicio {
                return None;
            }
            // V8 conserva solo los tres primeros decimales (trunca, no redondea).
            let mut j = inicio;
            for _ in 0..3 {
                milis *= 10;
                if j < i {
                    milis += i64::from(b[j] - b'0');
                    j += 1;
                }
            }
        }
    }
    let valido = minuto <= 59
        && segundo <= 59
        && (hora <= 23 || (hora == 24 && minuto == 0 && segundo == 0 && milis == 0));
    if !valido {
        return None;
    }
    let desfase = match b.get(i)? {
        b'Z' => {
            i += 1;
            0
        }
        signo @ (b'+' | b'-') => {
            i += 1;
            let h = numero(&mut i, 2)?;
            if b.get(i) != Some(&b':') {
                return None;
            }
            i += 1;
            let m = numero(&mut i, 2)?;
            if h > 23 || m > 59 {
                return None;
            }
            let total = (h * 60 + m) * 60_000;
            if *signo == b'-' {
                -total
            } else {
                total
            }
        }
        _ => return None,
    };
    if i != b.len() {
        return None;
    }
    let ms =
        dias * 86_400_000 + hora * 3_600_000 + minuto * 60_000 + segundo * 1000 + milis - desfase;
    // Rango de `Date` (±8,64e15 ms): fuera de él, `Date.parse` da NaN.
    (ms.abs() <= 8_640_000_000_000_000).then_some(ms)
}

/// Días desde 1970-01-01 a (año, mes, día): inverso de [`fecha_civil`] (Hinnant).
pub(super) fn dias_civiles(anio: i64, mes: i64, dia: i64) -> i64 {
    let y = if mes <= 2 { anio - 1 } else { anio };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = if mes > 2 { mes - 3 } else { mes + 9 };
    let doy = (153 * mp + 2) / 5 + dia - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Días desde 1970-01-01 a (año, mes, día).
pub(super) fn fecha_civil(dias: i64) -> (i64, i64, i64) {
    let z = dias + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let dia = doy - (153 * mp + 2) / 5 + 1;
    let mes = if mp < 10 { mp + 3 } else { mp - 9 };
    (if mes <= 2 { y + 1 } else { y }, mes, dia)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn fechas_conocidas() {
        assert_eq!(iso_desde_ms(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso_desde_ms(1_795_893_862_395), "2026-11-28T19:24:22.395Z");
        assert_eq!(iso_desde_ms(-1), "1969-12-31T23:59:59.999Z");
        assert_eq!(iso_desde_ms(951_782_400_000), "2000-02-29T00:00:00.000Z");
    }

    #[test]
    fn iso_de_un_number_cualquiera_como_new_date() {
        assert_eq!(
            iso_desde_numero_js(1.9).as_deref(),
            Some("1970-01-01T00:00:00.001Z")
        );
        assert_eq!(
            iso_desde_numero_js(-1.9).as_deref(),
            Some("1969-12-31T23:59:59.999Z")
        );
        assert_eq!(
            iso_desde_numero_js(8.64e15).as_deref(),
            Some("+275760-09-13T00:00:00.000Z")
        );
        for invalido in [8.64e15 + 1.0, 1e300, f64::NAN, f64::INFINITY] {
            assert_eq!(iso_desde_numero_js(invalido), None, "{invalido}");
        }
    }

    #[test]
    fn iso_de_ida_y_vuelta() {
        for ms in [
            0,
            1,
            -1,
            951_782_400_000,
            1_795_893_862_395,
            -62_167_219_200_000,
        ] {
            assert_eq!(ms_desde_iso(&iso_desde_ms(ms)), Some(ms), "{ms}");
        }
        assert_eq!(ms_desde_iso("2026-11-28"), Some(1_795_824_000_000));
        assert_eq!(
            ms_desde_iso("2026-11-28T01:00:00+01:00"),
            Some(1_795_824_000_000)
        );
        assert_eq!(
            ms_desde_iso("2026-11-28T00:00:00.1239Z"),
            Some(1_795_824_000_123)
        );
        // Con hora y sin zona es hora local en JS: aquí, NaN por diseño.
        assert_eq!(ms_desde_iso("2026-11-28T00:00:00"), None);
        for malo in [
            "",
            "ayer",
            "2026-13-01",
            "2026-32-01",
            "2026-11-28T24:00:01Z",
            "2026-11-28T00:00:00.Z",
            "2026-11-28T00:00Zx",
        ] {
            assert_eq!(ms_desde_iso(malo), None, "{malo}");
        }
    }
}
