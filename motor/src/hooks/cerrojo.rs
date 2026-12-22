//! Cerrojos y buzones efímeros de los hooks (porte de `src/hook-lock.js`).
//!
//! Por qué ficheros y no una base de datos: cada invocación de
//! hook es un proceso nuevo, y el único estado que comparten entre sí y con el demonio
//! es el que dejan en disco, en `hooks/` junto a la base
//! ([`crate::tuberia::extremo::carpeta_de_los_hooks`]). El nombre es un hash
//! de una clave lógica, de modo que dos procesos que conocen la clave llegan al mismo
//! fichero sin coordinarse. Todo es «mejor esfuerzo»: si la carpeta no es escribible,
//! el hook habla de más (fallo benigno) en vez de romper el turno del agente.
//!
//! Puerta pública: [`ruta_cerrojo`], [`ruta_aviso_de_pendiente`], [`cerrojo_vigente`],
//! [`leer_sello`], [`sellar_cerrojo`], [`ruta_huella`], [`leer_huella`], [`sellar_huella`],
//! [`depositar_en_buzon`], [`vaciar_buzon`], [`barrer`].

use crate::cifra::{hex_codificar, sha256};
use crate::compat_js::{numero_js, recortar_js};
use crate::escritura_atomica::abrir_para_anadir;
use crate::lectura_acotada::{leer_texto_laxo, TOPE_CONFIGURACION};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Días que se conserva un fichero de esta carpeta: más de lo que dura cualquier ventana o sesión.
const DIAS_DE_VIDA: u64 = 30;

/// Escribe en un fichero de la carpeta de cerrojos, creándola cerrada si falta. Mejor esfuerzo.
fn dejar(ruta: &Path, escribir: impl FnOnce(&Path) -> std::io::Result<()>) {
    if let Some(carpeta) = ruta.parent() {
        if crate::carpeta_privada::crear(carpeta).is_err() {
            return;
        }
    }
    let _ = escribir(ruta);
}

/// Borra de `carpeta` lo que lleva [`DIAS_DE_VIDA`] sin tocarse: cada sesión deja sus ficheros y
/// nadie más los retira. Lo llama el demonio al arrancar. Mejor esfuerzo.
pub fn barrer(carpeta: &Path, ahora: std::time::SystemTime) {
    let Ok(entradas) = std::fs::read_dir(carpeta) else {
        return;
    };
    let vida = std::time::Duration::from_secs(DIAS_DE_VIDA * 24 * 60 * 60);
    for entrada in entradas.flatten() {
        let viejo = entrada
            .metadata()
            .ok()
            .filter(std::fs::Metadata::is_file)
            .and_then(|m| ahora.duration_since(m.modified().ok()?).ok())
            .is_some_and(|edad| edad > vida);
        if viejo {
            let _ = std::fs::remove_file(entrada.path());
        }
    }
}

/// Ruta del cerrojo de una clave lógica: `<dir>/<prefijo>-<16 hex de sha256(clave)>.lock`.
///
/// Determinista: la misma clave da siempre la misma ruta. El prefijo solo sirve para
/// distinguir de un vistazo qué mecanismo dejó cada fichero al depurar la carpeta.
pub fn ruta_cerrojo(clave: &str, prefijo: &str, dir: &Path) -> PathBuf {
    ruta_con_huella(clave, prefijo, dir, 16)
}

/// Candado «ya avisada en esta sesión» de una pendiente (`#dueLockPath` de `pending.js`):
/// `<dir>/engram-pending-<12 hex de sha256("<sesión>:pending:<id>")>.lock`. Lo comparten el latido
/// del prompt y el reloj de toques para no avisar dos veces de lo mismo; su contenido es el
/// instante del aviso ([`sellar_cerrojo`]) y basta con que exista. Node recorta a 12 cifras aquí
/// y a 16 en los cerrojos de los hooks: se respeta, o los dos binarios no compartirían candado.
pub fn ruta_aviso_de_pendiente(session_id: &str, id: i64, dir: &Path) -> PathBuf {
    ruta_con_huella(
        &format!("{session_id}:pending:{id}"),
        "engram-pending",
        dir,
        12,
    )
}

/// `<dir>/<prefijo>-<primeras `cifras` hex de sha256(clave)>.lock`: el único sitio que da forma a
/// estos nombres.
fn ruta_con_huella(clave: &str, prefijo: &str, dir: &Path, cifras: usize) -> PathBuf {
    let huella = hex_codificar(&sha256(clave.as_bytes()));
    dir.join(format!("{prefijo}-{}.lock", &huella[..cifras]))
}

/// Valor numérico sellado en el fichero, o `None` si no hay uno legible.
///
/// `None` cubre: no existe, es ilegible, está vacío tras `trim` o no es un número
/// finito según `Number()`. Se trata como «caducado» (fail-open): un sello a medio
/// escribir o de una versión que no lo escribía no debe silenciar al hook para siempre.
pub fn leer_sello(ruta: &Path) -> Option<f64> {
    // Con tope: el sello es un número; un fichero ajeno enorme con ese nombre no se carga entero.
    let texto = leer_texto_laxo(ruta, TOPE_CONFIGURACION).ok()?;
    let crudo = recortar_js(&texto);
    if crudo.is_empty() {
        return None;
    }
    let valor = numero_js(crudo);
    valor.is_finite().then_some(valor)
}

/// ¿Sigue vigente el cerrojo (el hook debe callar)?
///
/// `ventana_ms == 0` lo desactiva (siempre habla: depuración); `INFINITY` lo
/// convierte en disparo único por clave. Un sello futuro (reloj atrasado) da una
/// diferencia negativa y cuenta como vigente: es el comportamiento de Node y callar
/// ante la duda es el lado seguro.
pub fn cerrojo_vigente(ruta: &Path, ventana_ms: f64, ahora_ms: f64) -> bool {
    if ventana_ms == 0.0 {
        return false;
    }
    matches!(leer_sello(ruta), Some(sello) if ahora_ms - sello < ventana_ms)
}

/// Sella el fichero con el instante actual (`String(Date.now())`, sin salto de línea).
///
/// Se reescribe también al re-armar: la ventana cuenta desde el ÚLTIMO toque, no desde
/// el primero de la sesión. Los fallos de escritura se ignoran a propósito (ver cabecera).
pub fn sellar_cerrojo(ruta: &Path, ahora_ms: i64) {
    dejar(ruta, |r| std::fs::write(r, ahora_ms.to_string()));
}

/// Fichero de la huella de lo último evaluado de una clave lógica:
/// `<dir>/<prefijo>-<16 hex de sha256(clave)>.huella`. Extensión propia para que no se confunda con
/// un cerrojo de tiempo (su contenido es un identificador, no un instante).
pub fn ruta_huella(clave: &str, prefijo: &str, dir: &Path) -> PathBuf {
    ruta_cerrojo(clave, prefijo, dir).with_extension("huella")
}

/// Huella sellada en el fichero, o `None` si no existe o no se puede leer (se evalúa de nuevo:
/// ante la duda se pierde la deduplicación, nunca una evaluación).
pub fn leer_huella(ruta: &Path) -> Option<String> {
    // Con tope: una huella es un hash corto; un fichero ajeno enorme con ese nombre no se carga.
    let texto = leer_texto_laxo(ruta, TOPE_CONFIGURACION).ok()?;
    let crudo = recortar_js(&texto);
    (!crudo.is_empty()).then(|| crudo.to_owned())
}

/// Sella el fichero con la huella dada. Mejor esfuerzo, como [`sellar_cerrojo`]: si falla, la
/// siguiente evaluación se repite en vez de romper el cierre.
pub fn sellar_huella(ruta: &Path, huella: &str) {
    dejar(ruta, |r| std::fs::write(r, huella));
}

/// Añade un mensaje al buzón: `<texto sin espacios de los bordes>\n\0\n`.
///
/// AÑADE y no sobrescribe: si el modelo lanza varias herramientas en paralelo, sus
/// hooks pueden depositar dos toques antes de que el siguiente evento recoja el
/// buzón, y sobrescribir perdería el primero. Un texto vacío tras `trim` no escribe
/// nada. El NUL separa mensajes porque un toque puede ocupar varias líneas.
pub fn depositar_en_buzon(ruta: &Path, texto: &str) {
    let limpio = recortar_js(texto);
    if limpio.is_empty() {
        return;
    }
    dejar(ruta, |r| {
        abrir_para_anadir(r)?.write_all(format!("{limpio}\n\0\n").as_bytes())
    });
}

/// Reclama y vacía el buzón: devuelve sus mensajes sin repetidos (en orden de llegada) unidos por
/// salto de línea; cadena vacía si no existe, no se pudo reclamar o no tiene nada.
///
/// Por qué se RENOMBRA antes de leer: dos hooks que vacíen a la vez (turnos paralelos) no deben
/// entregar el mismo toque dos veces; el `rename` es atómico y solo uno lo gana, el otro ve el
/// fichero ausente y sale vacío. El temporal reclamado se borra al terminar (mejor esfuerzo). El
/// NUL delimita mensajes porque un toque puede ocupar varias líneas (ver [`depositar_en_buzon`]).
pub fn vaciar_buzon(ruta: &Path) -> String {
    if !ruta.exists() {
        return String::new();
    }
    let mut nombre = ruta.as_os_str().to_os_string();
    nombre.push(format!(
        ".{}.{}",
        std::process::id(),
        crate::compat_js::ahora_ms()
    ));
    let reclamado = PathBuf::from(nombre);
    if std::fs::rename(ruta, &reclamado).is_err() {
        return String::new();
    }
    // Los recordatorios pendientes son unas pocas líneas; pasado el tope se descartan igual que un
    // fichero ilegible (y se borra más abajo, para que no se reintente en cada turno).
    let crudo = leer_texto_laxo(&reclamado, TOPE_CONFIGURACION).unwrap_or_default();
    let _ = std::fs::remove_file(&reclamado);
    let mut vistos: Vec<&str> = Vec::new();
    for mensaje in crudo.split('\0').map(recortar_js).filter(|m| !m.is_empty()) {
        if !vistos.contains(&mensaje) {
            vistos.push(mensaje);
        }
    }
    vistos.join("\n")
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn temporal(nombre: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("engram-cerrojo-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn nombres_de_la_especificacion() {
        // Vectores observados en Node: sesión S, agente A1 y sesión hig-sess.
        let d = Path::new("/x");
        assert_eq!(
            ruta_cerrojo("SubagentStop:S:A1", "engram-subagent-stop", d),
            d.join("engram-subagent-stop-8786841b677d1516.lock")
        );
        assert_eq!(
            ruta_cerrojo("hig-sess:warn", "engram-hygiene", d),
            d.join("engram-hygiene-71f7bbaf7c3d1112.lock")
        );
        assert_eq!(
            ruta_cerrojo("antigravity-toques:C1", "engram-agy-toque", d),
            d.join("engram-agy-toque-379a39526dda88ac.lock")
        );
        // `createHash('sha256').update('S1:pending:7').digest('hex').slice(0, 12)` en Node.
        assert_eq!(
            ruta_aviso_de_pendiente("S1", 7, d),
            d.join("engram-pending-35ffb771aa22.lock")
        );
    }

    #[test]
    fn vigencia_y_sellos() {
        let d = temporal("vigencia");
        let r = ruta_cerrojo("k", "p", &d);
        assert!(
            !cerrojo_vigente(&r, 1000.0, 5000.0),
            "sin fichero: caducado"
        );
        sellar_cerrojo(&r, 4500);
        assert_eq!(std::fs::read_to_string(&r).unwrap(), "4500");
        assert!(cerrojo_vigente(&r, 1000.0, 5000.0));
        assert!(!cerrojo_vigente(&r, 500.0, 5000.0));
        assert!(!cerrojo_vigente(&r, 0.0, 5000.0), "ventana 0 desactiva");
        assert!(
            cerrojo_vigente(&r, f64::INFINITY, 9e15),
            "infinito: una sola vez"
        );
        assert!(cerrojo_vigente(&r, 10.0, 1000.0), "sello futuro: vigente");
        std::fs::write(&r, "  abc ").unwrap();
        assert!(
            !cerrojo_vigente(&r, f64::INFINITY, 1.0),
            "ilegible: caducado"
        );
        std::fs::write(&r, "").unwrap();
        assert_eq!(leer_sello(&r), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn la_huella_se_sella_y_se_lee() {
        let d = temporal("huella");
        let r = ruta_huella("sesion-1", "p", &d);
        assert_eq!(r.extension().and_then(|e| e.to_str()), Some("huella"));
        assert_eq!(leer_huella(&r), None, "sin fichero");
        sellar_huella(&r, "abc123");
        assert_eq!(leer_huella(&r).as_deref(), Some("abc123"));
        sellar_huella(&r, "otra");
        assert_eq!(leer_huella(&r).as_deref(), Some("otra"), "se reescribe");
        std::fs::write(&r, "  \n").unwrap();
        assert_eq!(leer_huella(&r), None, "vacía: sin huella");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn la_carpeta_se_crea_cerrada_y_solo_se_barre_lo_viejo() {
        let d = temporal("barrido").join("hooks");
        let r = ruta_cerrojo("k", "p", &d);
        sellar_cerrojo(&r, 7);
        assert_eq!(leer_sello(&r), Some(7.0));
        assert!(crate::carpeta_privada::Ambito::de_la_carpeta(&d)
            .examinar(false)
            .de_fiar());
        let dia = std::time::Duration::from_secs(24 * 60 * 60);
        let hoy = std::time::SystemTime::now();
        barrer(&d, hoy + dia * 29);
        assert!(r.exists());
        barrer(&d, hoy + dia * 31);
        assert!(!r.exists());
        barrer(&d.join("no-existe"), hoy);
        let _ = std::fs::remove_dir_all(d.parent().unwrap());
    }

    #[test]
    fn buzon_acumula_y_omite_vacios() {
        let d = temporal("buzon");
        let r = ruta_cerrojo("b", "p", &d);
        depositar_en_buzon(&r, "  \n ");
        assert!(!r.exists());
        depositar_en_buzon(&r, " uno \n");
        depositar_en_buzon(&r, "dos");
        assert_eq!(std::fs::read_to_string(&r).unwrap(), "uno\n\0\ndos\n\0\n");
        let _ = std::fs::remove_dir_all(&d);
    }
}
