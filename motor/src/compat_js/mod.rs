//! Equivalencias con JavaScript que más de un módulo necesita reproducir al bit.
//!
//! Por qué una pieza común: la salida de los hooks, el ámbito de proyecto y la
//! tubería se comparan byte a byte con la de Node. Cada conversión (`trim`,
//! `Number()`, `String()`, `toISOString`, `toFixed`, `length`/`slice` en UTF-16) tiene
//! esquinas que `std` resuelve de otra forma; repartirlas por los módulos que las usan
//! acabaría en versiones que divergen entre sí. Aquí viven una sola vez y cada una lleva
//! su prueba diferencial contra Node (`motor/tests/compat_js_diferencial.rs`).
//!
//! Puerta pública: [`a_cadena_js`], [`es_verdadero_js`], [`nombres_de_carpeta`]; fechas
//! ([`ahora_ms`], [`instante_js_valido`], [`iso_desde_ms`], [`iso_desde_numero_js`],
//! [`ms_de_instante`], [`ms_desde_iso`]); hora local ([`ZonaHoraria`], [`hora_local()`],
//! [`fecha_corta_local`], [`fecha_hora_local`], [`fecha_larga_es_local`],
//! [`fecha_media_hora_corta_local`], [`fecha_media_local`]); [`comparar_locale`];
//! [`sin_marcas_nfd`]; números ([`numero_js`], [`a_numero_js`], [`analizar_flotante_js`],
//! [`analizar_entero_js`], [`a_fijo_js`], [`redondear_js`], [`numero_nulable_js`],
//! [`es_entero_js`], [`minimo_js`], [`ENTERO_SEGURO_JS`]); orden ([`orden_js`], [`ordenar_js`]);
//! texto ([`recortar_js`], [`es_espacio_js`], [`colapsar_espacios_js`], [`a_minusculas`],
//! [`rellenar_der_js`], [`rellenar_izq_js`]); UTF-16 ([`longitud_utf16`], [`utf16_hasta_byte`],
//! [`rango_utf16`], [`cortar_utf16`]).

pub mod cadena;
pub mod directorio;
pub mod fecha;
pub mod hora_local;
pub mod locale;
pub mod nfd;
mod nfd_datos;
pub mod numero;
pub mod orden;
pub mod texto;
pub mod utf16;

pub use cadena::{a_cadena_js, es_verdadero_js};
pub use directorio::nombres_de_carpeta;
pub use fecha::{
    ahora_ms, instante_js_valido, iso_desde_ms, iso_desde_numero_js, ms_de_instante, ms_desde_iso,
};
pub use hora_local::{
    dia_de_fecha, dia_local, fecha_corta_local, fecha_de_dia, fecha_hora_local,
    fecha_larga_es_local, fecha_media_hora_corta_local, fecha_media_local, hora_local,
    inicio_de_mes, medianoche_de_dia, medianoche_local, ZonaHoraria,
};
pub use locale::comparar_locale;
pub use nfd::sin_marcas_nfd;
pub use numero::{
    a_fijo_js, a_numero_js, analizar_entero_js, analizar_flotante_js, es_entero_js, minimo_js,
    numero_js, numero_nulable_js, redondear_js, ENTERO_SEGURO_JS,
};
pub use orden::{orden_js, ordenar_js};
pub use texto::{
    a_minusculas, colapsar_espacios_js, es_espacio_js, recortar_js, rellenar_der_js,
    rellenar_izq_js,
};
pub use utf16::{cortar_utf16, longitud_utf16, rango_utf16, utf16_hasta_byte};
