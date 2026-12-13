//! Lectura de la COLA del transcript de una sesión de Claude Code (porte de
//! `src/claude-code-transcript.js`).
//!
//! Los hooks necesitan datos que Claude Code no entrega por la entrada estándar (su propia
//! versión, la hora en que se repone el límite de uso) y que viven en el transcript JSONL de
//! la sesión. Ese fichero pesa decenas de MB y estos hooks corren al cierre de cada turno:
//! se lee SOLO la cola, nunca entero. La pieza es común a `oido`, `stopfailure` y, en la
//! tanda siguiente, a `stop` y a la línea de estado.
//!
//! Ninguna función falla: un transcript ausente, ilegible o corrupto equivale a «sin dato»
//! (lista vacía o `None`), que los hooks tratan como «no actuar».
//!
//! Puerta pública: [`CLAUDE_CODE_MIN_TOQUE`], [`COLA_POR_DEFECTO`], [`COLA_VERSION`],
//! [`cola_jsonl`], [`version_claude_code`], [`compara_version`], [`reposicion_limite`].

use crate::compat_js::{ms_desde_iso, recortar_js};
use crate::json::{leer, Valor};
use std::cmp::Ordering;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Versión mínima de Claude Code con la que se VERIFICÓ que un hook `asyncRewake` despierta
/// la sesión y respeta timeouts de horas. Claude Code no expone su versión al hook por ninguna
/// vía documentada, por eso se lee del transcript de la propia sesión (cada entrada lleva un
/// campo `version` de primer nivel).
pub const CLAUDE_CODE_MIN_TOQUE: &str = "2.1.332";

/// Cola por defecto (1 MiB): holgada para que quepan varias entradas aunque alguna lleve un
/// `tool_result` grande.
pub const COLA_POR_DEFECTO: u64 = 1024 * 1024;

/// Cola pequeña (64 KiB) para la lectura habitual de la versión.
pub const COLA_VERSION: u64 = 64 * 1024;

/// Últimas entradas JSON válidas del fichero, en orden cronológico, leyendo solo la cola.
///
/// Si se empezó a leer a mitad del fichero la primera línea es parcial y se descarta SIEMPRE,
/// aunque el corte cayera justo en un salto de línea (como Node: daría igual una línea de
/// más, pero así el comportamiento es idéntico byte a byte). La última línea también puede
/// estar a medias si Claude Code escribe en ese instante: el JSON inválido se salta como
/// cualquier otra línea corrupta. El BOM inicial NO se retira: la primera línea del fichero
/// deja de ser JSON y se salta, igual que en Node.
pub fn cola_jsonl(ruta: &Path, max_bytes: u64) -> Vec<Valor> {
    leer_cola(ruta, max_bytes).unwrap_or_default()
}

fn leer_cola(ruta: &Path, max_bytes: u64) -> std::io::Result<Vec<Valor>> {
    let mut f = File::open(ruta)?;
    let tam = f.metadata()?.len();
    let inicio = tam.saturating_sub(max_bytes);
    f.seek(SeekFrom::Start(inicio))?;
    let mut buf = Vec::new();
    // Solo lo medido arriba: si el transcript crece mientras se lee (sesión viva), la cola no
    // se estira más allá de `max_bytes`.
    f.take(tam - inicio).read_to_end(&mut buf)?;
    // Decodificación UTF-8 con sustitución, como `Buffer.toString('utf8')`.
    let texto = String::from_utf8_lossy(&buf);
    let mut lineas = texto.split('\n');
    if inicio > 0 {
        lineas.next(); // primera línea parcial
    }
    Ok(lineas
        .filter(|l| !recortar_js(l).is_empty())
        .filter_map(|l| leer(l).ok())
        .collect())
}

/// `X.Y.Z` con que empieza el texto (`/^\d+\.\d+\.\d+/` de JS: solo dígitos ASCII).
fn prefijo_version(texto: &str) -> Option<&str> {
    let b = texto.as_bytes();
    let mut i = 0;
    for tramo in 0..3 {
        let ini = i;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        if i == ini {
            return None;
        }
        if tramo < 2 {
            if b.get(i) != Some(&b'.') {
                return None;
            }
            i += 1;
        }
    }
    Some(&texto[..i])
}

/// Versión de la entrada MÁS RECIENTE que traiga un `version` de texto con forma `X.Y.Z`.
fn version_de_entradas(entradas: &[Valor]) -> Option<String> {
    entradas
        .iter()
        .rev()
        .filter_map(|e| e.campo("version").and_then(Valor::como_texto))
        .find_map(prefijo_version)
        .map(str::to_string)
}

/// Versión de Claude Code de la sesión: la `version` de la entrada más reciente que la traiga.
///
/// Corre en CADA cierre de turno, así que prueba primero con la cola pequeña ([`COLA_VERSION`]:
/// las entradas recientes casi siempre la llevan) y solo si no aparece reintenta con la
/// [`COLA_POR_DEFECTO`]. El reintento existe porque una entrada gigante (un `tool_result`
/// enorme) puede ocupar toda la cola pequeña y dejarla sin ninguna versión legible.
pub fn version_claude_code(ruta: &Path) -> Option<String> {
    version_de_entradas(&cola_jsonl(ruta, COLA_VERSION))
        .or_else(|| version_de_entradas(&cola_jsonl(ruta, COLA_POR_DEFECTO)))
}

/// `parseInt(p, 10) || 0` de JS sobre un componente de versión (ausente o sin dígitos = 0).
fn componente(texto: Option<&str>) -> f64 {
    let t = recortar_js(texto.unwrap_or(""));
    let (negativo, resto) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let digitos: String = resto.chars().take_while(char::is_ascii_digit).collect();
    // Más de 308 dígitos desbordaría a infinito, igual que en JS; ninguna versión real llega.
    let v = digitos.parse::<f64>().unwrap_or(0.0);
    if negativo {
        -v
    } else {
        v
    }
}

/// Compara dos versiones `X.Y.Z` numéricamente (no por texto: `2.1.40` < `2.1.332`). Un
/// componente ausente o no numérico cuenta como 0 y solo se miran los tres primeros.
pub fn compara_version(a: &str, b: &str) -> Ordering {
    let (mut pa, mut pb) = (a.split('.'), b.split('.'));
    for _ in 0..3 {
        let (x, y) = (componente(pa.next()), componente(pb.next()));
        if x != y {
            return if x < y {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
    }
    Ordering::Equal
}

/// Hora de reposición del límite de uso que Claude Code anotó al cortarse la sesión, en ms
/// epoch.
///
/// Toma la entrada más reciente con `apiErrorParams.rate_limit_info.resetsAt` numérico y
/// finito (epoch en SEGUNDOS) y exige que sea FRESCA: su `timestamp` ISO no puede ser más
/// antiguo que `frescura_ms` respecto de `ahora_ms`. Sin esa guarda, un límite de hace horas
/// ya repuesto programaría un despertar espurio. Si la más reciente ya es vieja o su fecha no
/// se entiende, devuelve `None` SIN seguir buscando: las anteriores lo son más.
pub fn reposicion_limite(ruta: &Path, ahora_ms: i64, frescura_ms: i64) -> Option<f64> {
    let entradas = cola_jsonl(ruta, COLA_POR_DEFECTO);
    for e in entradas.iter().rev() {
        let resets = e
            .campo("apiErrorParams")
            .and_then(|v| v.campo("rate_limit_info"))
            .and_then(|v| v.campo("resetsAt"))
            .and_then(Valor::como_numero);
        let Some(resets) = resets.filter(|n| n.is_finite()) else {
            continue;
        };
        // `Date.parse(undefined)` y compañía dan NaN: aquí, `None` en la fecha.
        let ts = e
            .campo("timestamp")
            .and_then(Valor::como_texto)
            .and_then(ms_desde_iso);
        return match ts {
            Some(ts) if ahora_ms.saturating_sub(ts) <= frescura_ms => Some(resets * 1000.0),
            _ => None,
        };
    }
    None
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use std::path::PathBuf;

    fn temporal(nombre: &str, contenido: &[u8]) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("engram-transcript-{nombre}-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&d);
        let f = d.join("t.jsonl");
        std::fs::write(&f, contenido).unwrap();
        f
    }

    fn limpiar(f: &Path) {
        let _ = std::fs::remove_file(f);
        if let Some(d) = f.parent() {
            let _ = std::fs::remove_dir(d);
        }
    }

    #[test]
    fn la_version_sale_de_la_entrada_mas_reciente() {
        let f = temporal(
            "version",
            b"{\"version\":\"1.0.0\"}\nbasura\n\n{\"a\":1}\n{\"version\":\"2.1.340-beta\"}\n{\"version\":5}\n",
        );
        assert_eq!(version_claude_code(&f).as_deref(), Some("2.1.340"));
        limpiar(&f);
        assert_eq!(version_claude_code(Path::new("no-existe.jsonl")), None);
    }

    #[test]
    fn la_primera_linea_parcial_se_descarta_siempre() {
        // 70 KiB de relleno: la cola de 64 KiB empieza en mitad del relleno y la entrada con
        // la versión queda fuera; el reintento con 1 MiB sí la ve.
        let mut c = b"{\"version\":\"2.2.2\"}\n".to_vec();
        c.extend_from_slice(b"{\"x\":\"");
        c.extend(std::iter::repeat_n(b'a', 70 * 1024));
        c.extend_from_slice(b"\"}\n");
        let f = temporal("parcial", &c);
        assert_eq!(cola_jsonl(&f, COLA_VERSION).len(), 0);
        assert_eq!(version_claude_code(&f).as_deref(), Some("2.2.2"));
        limpiar(&f);
    }

    #[test]
    fn versiones_se_comparan_como_numeros() {
        assert_eq!(compara_version("2.1.40", "2.1.332"), Ordering::Less);
        assert_eq!(
            compara_version("2.1.332", CLAUDE_CODE_MIN_TOQUE),
            Ordering::Equal
        );
        assert_eq!(compara_version("3.0.0", "2.9.999"), Ordering::Greater);
        assert_eq!(compara_version("2.1", "2.1.0"), Ordering::Equal);
        assert_eq!(compara_version("x.y.z", "0.0.0"), Ordering::Equal);
    }

    #[test]
    fn reposicion_exige_frescura_y_no_sigue_buscando() {
        let ahora = 1_795_893_862_395_i64;
        let reciente = crate::compat_js::iso_desde_ms(ahora - 5_000);
        let viejo = crate::compat_js::iso_desde_ms(ahora - 600_000);
        let linea = |ts: &str, r: &str| {
            format!(
                "{{\"timestamp\":\"{ts}\",\"apiErrorParams\":{{\"rate_limit_info\":{{\"resetsAt\":{r}}}}}}}\n"
            )
        };
        let f = temporal("limite", linea(&reciente, "1900000000").as_bytes());
        assert_eq!(
            reposicion_limite(&f, ahora, 120_000),
            Some(1_900_000_000_000.0)
        );
        limpiar(&f);
        // La más reciente es vieja: `None` aunque una anterior fuera fresca.
        let f = temporal(
            "limite-viejo",
            format!("{}{}", linea(&reciente, "1"), linea(&viejo, "2")).as_bytes(),
        );
        assert_eq!(reposicion_limite(&f, ahora, 120_000), None);
        limpiar(&f);
        // `resetsAt` no numérico se salta y se mira la anterior.
        let f = temporal(
            "limite-salta",
            format!("{}{}", linea(&reciente, "3"), linea(&reciente, "\"x\"")).as_bytes(),
        );
        assert_eq!(reposicion_limite(&f, ahora, 120_000), Some(3000.0));
        limpiar(&f);
    }
}
