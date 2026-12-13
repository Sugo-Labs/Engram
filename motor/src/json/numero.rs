//! Formato de números idéntico a `Number.prototype.toString` de JavaScript.
//!
//! Por qué aquí y no `format!("{}")`: Rust imprime `1e21` como `1000000000000000000000`
//! y `1e-7` como `0.0000001`, mientras JS cambia a notación exponencial (`1e+21`,
//! `1e-7`) fuera de [1e-6, 1e21). Los dígitos significativos SÍ coinciden (ambos
//! emiten la representación más corta que reconvierte al mismo doble), así que se
//! toman de `{:e}` y solo se recoloca la coma según el algoritmo de la especificación.
//!
//! Puerta pública: [`numero_a_texto`].

/// Convierte un `f64` al texto que daría `String(numero)` en JavaScript.
///
/// `-0` da `"0"`, `NaN` da `"NaN"` y los infinitos `"Infinity"`/`"-Infinity"`.
/// (`JSON.stringify` imprime `null` para los no finitos: eso lo decide el escritor.)
pub fn numero_a_texto(x: f64) -> String {
    if x.is_nan() {
        return "NaN".to_string();
    }
    if x == 0.0 {
        return "0".to_string();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.to_string();
    }
    if x < 0.0 {
        return format!("-{}", numero_a_texto(-x));
    }
    // `{:e}` da "d.ddde<exp>" con los dígitos significativos más cortos que hacen
    // ida y vuelta. `k` = cuántos dígitos y `n` = posición de la coma (spec: Number::toString).
    let mut cientifico = format!("{x:e}");
    // CAUSA RAÍZ de un desempate: cuando el doble cae EXACTAMENTE a medio camino de dos
    // decimales de `k` dígitos (p. ej. 660292482029036.25), Rust elige el de arriba
    // (...3) y la especificación de JS (y V8) el PAR (...2). Recalculando con precisión
    // `k - 1` en modo exacto (que redondea al par) se obtiene el candidato que JS elige;
    // solo se adopta si sigue haciendo ida y vuelta al mismo doble, así que nunca alarga
    // ni cambia la longitud mínima. Detectado por la prueba diferencial contra Node.
    if let Some((mantisa, _)) = cientifico.split_once('e') {
        let k = mantisa.chars().filter(char::is_ascii_digit).count();
        let exacto = format!("{x:.*e}", k - 1);
        if exacto.parse::<f64>().is_ok_and(|v| v == x) {
            cientifico = exacto;
        }
    }
    let Some((mantisa, exponente)) = cientifico.split_once('e') else {
        // Imposible con `{:e}`; el formato plano es correcto en el rango normal.
        return format!("{x}");
    };
    let Ok(exp) = exponente.parse::<i32>() else {
        return format!("{x}");
    };
    let digitos: String = mantisa.chars().filter(|c| *c != '.').collect();
    let k = digitos.len() as i32;
    let n = exp + 1;

    if k <= n && n <= 21 {
        format!("{digitos}{}", "0".repeat((n - k) as usize))
    } else if 0 < n && n <= 21 {
        format!("{}.{}", &digitos[..n as usize], &digitos[n as usize..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{digitos}", "0".repeat((-n) as usize))
    } else {
        let e = n - 1;
        let signo = if e < 0 { '-' } else { '+' };
        if k == 1 {
            format!("{digitos}e{signo}{}", e.abs())
        } else {
            format!("{}.{}e{signo}{}", &digitos[..1], &digitos[1..], e.abs())
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::numero_a_texto as t;

    #[test]
    fn enteros_y_decimales() {
        assert_eq!(t(0.0), "0");
        assert_eq!(t(-0.0), "0");
        assert_eq!(t(1.0), "1");
        assert_eq!(t(-12.5), "-12.5");
        assert_eq!(t(0.1), "0.1");
        assert_eq!(t(123456789012345680000.0), "123456789012345680000");
        assert_eq!(t(0.000001), "0.000001");
        // Desempate al par de la especificación de JS (Rust sin corregir daría ...3).
        assert_eq!(t(660_292_482_029_036_f64 + 0.25), "660292482029036.2");
    }

    #[test]
    fn exponenciales() {
        assert_eq!(t(1e21), "1e+21");
        assert_eq!(t(1.5e300), "1.5e+300");
        assert_eq!(t(1e-7), "1e-7");
        assert_eq!(t(1.234e-10), "1.234e-10");
        assert_eq!(t(5e-324), "5e-324");
        assert_eq!(t(f64::MAX), "1.7976931348623157e+308");
    }

    #[test]
    fn no_finitos() {
        assert_eq!(t(f64::NAN), "NaN");
        assert_eq!(t(f64::INFINITY), "Infinity");
        assert_eq!(t(f64::NEG_INFINITY), "-Infinity");
    }
}
