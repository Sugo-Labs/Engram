//! Cifras legibles para las salidas de consola: único dueño de cómo se enseña un tamaño.
//!
//! Por qué aquí y no en `servicio::informe` (M7-22): el relevo y el informe del almacén también
//! enseñan tamaños, y importar una utilidad general desde el informe de `status` acoplaba tres
//! dominios a un módulo que no es suyo.
//!
//! Puerta pública: [`formatear_bytes`].

use crate::compat_js::a_fijo_js;
use crate::json::numero_a_texto;

/// Tamaño legible (`812 B`, `17,4 KB`, `5,0 MB`). Decimal (KB = 1000 B) porque es lo que enseña el
/// explorador de archivos del sistema y el número tiene que casar con lo que el usuario ve ahí.
pub fn formatear_bytes(bytes: f64) -> String {
    if !bytes.is_finite() || bytes < 0.0 {
        return "?".to_string();
    }
    if bytes < 1000.0 {
        return format!("{} B", numero_a_texto(bytes));
    }
    let unidades = ["KB", "MB", "GB"];
    let mut valor = bytes / 1000.0;
    let mut i = 0;
    while valor >= 1000.0 && i < unidades.len() - 1 {
        valor /= 1000.0;
        i += 1;
    }
    format!("{} {}", a_fijo_js(valor, 1).replace('.', ","), unidades[i])
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn bytes_con_coma_decimal_y_unidades_decimales() {
        assert_eq!(formatear_bytes(0.0), "0 B");
        assert_eq!(formatear_bytes(812.0), "812 B");
        assert_eq!(formatear_bytes(1000.0), "1,0 KB");
        assert_eq!(formatear_bytes(17_400.0), "17,4 KB");
        assert_eq!(formatear_bytes(5_000_000.0), "5,0 MB");
        assert_eq!(formatear_bytes(3_000_000_000.0), "3,0 GB");
        assert_eq!(formatear_bytes(5_000_000_000_000.0), "5000,0 GB");
        assert_eq!(formatear_bytes(-1.0), "?");
        assert_eq!(formatear_bytes(f64::NAN), "?");
    }
}
