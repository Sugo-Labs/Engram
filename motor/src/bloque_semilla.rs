//! Marcadores del bloque SLE en los ficheros de reglas del agente (porte de
//! `src/bloque-semilla.js`).
//!
//! Fuente ÚNICA de los delimitadores con los que el instalador envuelve el bloque generado de
//! Engram dentro de un markdown que puede tener contenido del usuario (`AGENTS.md`,
//! `GEMINI.md`...), y de la detección que usa el arranque de Antigravity para no empujar los
//! reflejos dos veces. Los literales viven en `recursos/bloque-semilla.json` (común a Node y a
//! Rust, incrustado al compilar: ver [`crate::recursos`]); dos copias divergirían a la primera
//! variante del marcador y el arranque dejaría de reconocer la semilla sin que nada avisara.
//!
//! Puerta pública: [`marcadores`], [`Marcadores`], [`tiene_bloque_semilla`],
//! [`fichero_tiene_bloque_semilla`].

use crate::error::ErrorRecursos;
use crate::json::Valor;
use crate::lectura_acotada::{leer_texto_laxo, TOPE_FICHERO_DE_USUARIO};
use crate::recursos::{datos, forma, Fichero};
use std::path::Path;
use std::sync::OnceLock;

/// Los tres literales del bloque.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marcadores {
    /// Prefijo INVARIANTE de la apertura. El comentario que sigue ha variado entre versiones
    /// (un `GEMINI.md` vivo llevaba otro texto), así que quien DETECTA el bloque casa solo este
    /// prefijo, nunca la apertura completa.
    pub prefijo_apertura: String,
    /// Apertura que ESCRIBE el instalador: el prefijo más la advertencia al humano.
    pub apertura: String,
    /// Cierre del bloque.
    pub cierre: String,
}

/// Marcadores del bloque, leídos una sola vez del fichero de datos.
///
/// # Errors
///
/// [`ErrorRecursos`] si el fichero de datos incrustado no tiene la forma esperada.
pub fn marcadores() -> Result<&'static Marcadores, ErrorRecursos> {
    static M: OnceLock<Result<Marcadores, ErrorRecursos>> = OnceLock::new();
    M.get_or_init(|| {
        let d = datos(Fichero::BloqueSemilla)?;
        let texto = |c: &str| {
            d.campo(c)
                .and_then(Valor::como_texto)
                .map(str::to_string)
                .ok_or_else(|| forma(Fichero::BloqueSemilla, format!("falta el texto `{c}`")))
        };
        let prefijo = texto("prefijo_apertura")?;
        let sufijo = texto("sufijo_apertura")?;
        Ok(Marcadores {
            apertura: format!("{prefijo}{sufijo}"),
            prefijo_apertura: prefijo,
            cierre: texto("cierre")?,
        })
    })
    .as_ref()
    .map_err(Clone::clone)
}

/// Rango `[inicio, fin)` del primer bloque COMPLETO delimitado por `ini` … `fin`.
///
/// Un bloque sin cierre no existe. El inicio es el último que precede al primer cierre, no el
/// primero del fichero: un inicio huérfano (sin su cierre) es texto del usuario y jamás se borra
/// ni se arrastra, porque solo lo que queda entre un inicio y SU cierre es nuestro. Dueño ÚNICO
/// de esta regla: quien detecta el bloque ([`tiene_bloque_semilla`]) y quien lo reescribe o
/// retira (el instalador) deben coincidir en qué es «un bloque», o uno daría la semilla por
/// presente donde el otro no la encuentra.
pub(crate) fn rango_bloque(texto: &str, ini: &str, fin: &str) -> Option<(usize, usize)> {
    let primer_inicio = texto.find(ini)?;
    let j = primer_inicio + ini.len() + texto[primer_inicio + ini.len()..].find(fin)?;
    let i = texto[..j].rfind(ini)?;
    Some((i, j + fin.len()))
}

/// ¿El texto contiene un bloque SLE COMPLETO (apertura seguida de su cierre)?
///
/// Se exige el cierre DESPUÉS de la apertura: un fichero truncado a mitad de escritura, o
/// editado a mano dejando solo la cabecera, no garantiza que los reflejos estén dentro, y dar
/// la semilla por presente en ese caso dejaría al agente sin ellos por ninguna de las dos vías.
/// Un inicio huérfano seguido de otro bloque completo cuenta como presente; uno solo, no.
/// Si los datos incrustados fueran ilegibles se responde `false` (mismo lado seguro que
/// [`fichero_tiene_bloque_semilla`]).
pub fn tiene_bloque_semilla(texto: &str) -> bool {
    let Ok(m) = marcadores() else {
        return false;
    };
    rango_bloque(texto, &m.prefijo_apertura, &m.cierre).is_some()
}

/// ¿El fichero existe y contiene un bloque SLE completo?
///
/// FAIL-SAFE hacia «no»: ante cualquier error de lectura se responde `false`. El llamante usa
/// la respuesta para OMITIR contenido del arranque; equivocarse hacia «sí» dejaría al agente
/// sin reflejos, equivocarse hacia «no» solo los duplica (coste de contexto, no de conducta).
/// Una ruta vacía (o ausente) es «no».
pub fn fichero_tiene_bloque_semilla(ruta: Option<&Path>) -> bool {
    let Some(ruta) = ruta.filter(|r| !r.as_os_str().is_empty()) else {
        return false;
    };
    // Con tope: se lee en cada `SessionStart` y el fichero es del usuario; uno patológico cuenta
    // como «sin bloque» (misma dirección fail-safe que un error de lectura).
    match leer_texto_laxo(ruta, TOPE_FICHERO_DE_USUARIO) {
        Ok(texto) => tiene_bloque_semilla(&texto),
        Err(_) => false,
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn marcadores_reales() {
        let m = marcadores().unwrap_or_else(|e| panic!("{e}"));
        assert!(m.apertura.starts_with(&m.prefijo_apertura));
        assert_eq!(m.cierre, "<!-- SUGO-ENGRAM:END -->");
    }

    #[test]
    fn el_cierre_debe_ir_despues_de_la_apertura() {
        let m = marcadores().unwrap_or_else(|e| panic!("{e}"));
        let completo = format!("a\n{}\nx\n{}\nb", m.apertura, m.cierre);
        assert!(tiene_bloque_semilla(&completo));
        assert!(!tiene_bloque_semilla(&format!(
            "{}\n{}",
            m.cierre, m.apertura
        )));
        assert!(!tiene_bloque_semilla(&m.apertura));
        assert!(!tiene_bloque_semilla(""));
    }

    #[test]
    fn un_inicio_huerfano_solo_no_es_bloque_y_con_otro_completo_detras_si() {
        let m = marcadores().unwrap_or_else(|e| panic!("{e}"));
        let huerfano = format!(
            "{}
texto del usuario
",
            m.apertura
        );
        assert!(!tiene_bloque_semilla(&huerfano));
        let con_bloque = format!(
            "{huerfano}{}
x
{}
",
            m.apertura, m.cierre
        );
        assert!(tiene_bloque_semilla(&con_bloque));
        // El rango arranca en el inicio que precede a SU cierre, no en el huérfano.
        let (i, f) = rango_bloque(&con_bloque, &m.prefijo_apertura, &m.cierre).unwrap();
        assert_eq!(i, huerfano.len());
        assert_eq!(f, con_bloque.trim_end().len());
    }
}
