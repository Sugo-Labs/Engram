//! Lectura y ESCRITURA QUIRÚRGICA del fichero `.env` (porte de `src/env-file.js`).
//!
//! El `.env` de una instalación viva NO es un fichero generado: lleva los comentarios que explican
//! por qué cada cosa está como está (medidas, fechas, decisiones) y esos comentarios valen tanto
//! como los valores. Por eso aquí NUNCA se regenera el fichero: se cambia LA LÍNEA de la clave y
//! todo lo demás queda byte a byte como estaba.
//!
//! Decisiones de diseño y su porqué:
//!
//! - RETIRAR = COMENTAR, no borrar: volver a un valor por defecto deja rastro visible («esto
//!   estuvo puesto y se quitó tal día») en vez de que el valor se evapore sin explicación. El
//!   lector trata la línea comentada como ausente, así que el efecto es el mismo.
//! - Una clave nueva va al FINAL bajo un banner con la fecha, con el mismo estilo que el banner
//!   del instalador: el `.env` se lee como una bitácora y conviene saber quién escribió qué.
//! - DUPLICADOS: si la clave aparece más de una vez sin comentar se actualiza la primera (la que
//!   gana en el cargador) y las siguientes se COMENTAN. Un duplicado superviviente haría que el
//!   panel enseñara un valor y el motor leyera otro, la clase de mentira que esa pestaña viene a
//!   matar.
//! - El final de línea (CRLF de Windows o LF) se detecta y se conserva: reescribir un `.env` de
//!   Windows con LF ensucia el diff entero.
//! - Escritura ATÓMICA (delegada en [`crate::escritura_atomica`]): el demonio puede estar leyendo el fichero justo en
//!   ese momento y nunca debe ver medio fichero.
//!
//! Lo que NO hace, a propósito: tocar el entorno del proceso. El proceso que escribe suele ser el
//! demonio, que cargó su entorno al arrancar; pisárselo daría la ilusión de que el cambio ya está
//! aplicado y borraría la señal de «pendiente de reinicio» que el panel necesita mostrar.
//!
//! Este analizador (el de las asignaciones que el PANEL muestra) NO es el del cargador de
//! [`crate::config`]: replica los dos a propósito, porque cada uno reproduce a su gemelo de Node.
//!
//! Puerta pública: [`detectar_eol`], [`analizar_asignaciones`], [`valor_de_clave`],
//! [`fijar_clave`], [`retirar_clave`], [`aplicar_en_fichero`], [`Asignacion`], [`ResultadoEnv`].

use crate::compat_js::{iso_desde_ms, recortar_js};
use crate::error::ErrorEscrituraEnv;
use crate::regex::Regex;
use std::path::Path;
use std::sync::OnceLock;

/// Quién escribe en el `.env`: firma los comentarios de lo retirado o desactivado y el banner de lo
/// añadido, para que el fichero diga la verdad sobre quién tocó cada línea (el relevo dejaba
/// «desde el panel» en lo que retiraba él).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Autor {
    /// El panel (pestaña de ajustes) y las órdenes que escriben por él.
    Panel,
    /// El relevo desde una instalación 4.x.
    Relevo,
}

impl Autor {
    /// Cómo se nombra en el fichero («retirado desde el panel», «Ajustado por el relevo…»).
    fn de(self) -> &'static str {
        match self {
            Self::Panel => "desde el panel",
            Self::Relevo => "por el relevo desde la 4.x",
        }
    }
}

/// Reconoce un banner de ajustes («# ── Ajustado <quién> (<fecha>) ──») y captura quién y la
/// fecha ISO.
fn banner() -> Option<&'static Regex> {
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    Regex::constante(
        &R,
        r"^#\s*──\s*Ajustado ([^(]*?) \((\d{4}-\d{2}-\d{2})[^)]*\)\s*──",
        "",
    )
}

/// Una asignación `CLAVE=valor` sin comentar (la forma que reconoce el cargador).
fn asignacion() -> Option<&'static Regex> {
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    Regex::constante(&R, r"^(\s*)([A-Za-z_][A-Za-z0-9_]*)(\s*=\s*)(.*)$", "")
}

/// Un par de comillas envolventes: la del principio y la del final se quitan por separado.
fn comillas() -> Option<&'static Regex> {
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    Regex::constante(&R, r#"^["']|["']$"#, "g")
}

/// Partes de una línea de asignación: sangrado, clave, el `=` con su espaciado y el valor crudo.
struct Partes {
    sangrado: String,
    clave: String,
    igual: String,
    valor: String,
}

/// Parte una línea como asignación activa; `None` si es un comentario o no es una asignación.
fn partir_linea(linea: &str) -> Option<Partes> {
    if recortar_js(linea).starts_with('#') {
        return None;
    }
    let c = asignacion()?.buscar(linea).ok().flatten()?;
    Some(Partes {
        sangrado: c.grupo(1)?.to_string(),
        clave: c.grupo(2)?.to_string(),
        igual: c.grupo(3)?.to_string(),
        valor: c.grupo(4)?.to_string(),
    })
}

/// Parte un texto en líneas como `split(/\r?\n/)`: el `\r` solo se quita si va pegado a un `\n`.
fn lineas_de(texto: &str) -> Vec<String> {
    let piezas: Vec<&str> = texto.split('\n').collect();
    let ultima = piezas.len() - 1;
    piezas
        .iter()
        .enumerate()
        .map(|(i, p)| {
            if i < ultima {
                p.strip_suffix('\r').unwrap_or(p).to_string()
            } else {
                (*p).to_string()
            }
        })
        .collect()
}

/// Quita el envoltorio de un valor como lo haría el cargador: recorta espacios y retira UN par de
/// comillas simples o dobles envolventes. Se replica para que el valor que el panel muestra sea
/// EXACTAMENTE el que el proceso leería.
fn desenvolver(crudo: &str) -> String {
    let recortado = recortar_js(crudo);
    comillas()
        .and_then(|re| re.reemplazar(recortado, "").ok())
        .unwrap_or_else(|| recortado.to_string())
}

/// Envuelve un valor si al escribirlo tal cual se leería distinto: los que llevan `#` (el cargador
/// podría tomarlo como comentario) o espacios en los extremos (se recortarían). El resto va a
/// pelo, que es como está escrito el `.env` de siempre (incluidas las rutas de Windows con barras
/// invertidas, que NO deben escaparse).
fn envolver_si_hace_falta(valor: &str) -> String {
    if valor.is_empty() {
        return "\"\"".to_string();
    }
    if valor.contains('#') || valor != recortar_js(valor) {
        return format!("\"{}\"", valor.replace('"', "\\\""));
    }
    valor.to_string()
}

/// Detecta el final de línea dominante: `\r\n` o `\n`. Sin ningún salto (fichero vacío o de una
/// sola línea) se asume LF, que es lo que genera el instalador.
pub fn detectar_eol(texto: &str) -> &'static str {
    let crlf = texto.matches("\r\n").count();
    let lf = texto.matches('\n').count() - crlf;
    if crlf > lf {
        "\r\n"
    } else {
        "\n"
    }
}

/// Una asignación activa con su valor ya desenvuelto.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asignacion {
    /// Nombre de la variable.
    pub clave: String,
    /// Valor desenvuelto.
    pub valor: String,
    /// Número de línea (desde 0) de su PRIMERA aparición, que es la que manda.
    pub linea: usize,
}

/// Asignaciones activas (no comentadas) de un `.env`, en orden de aparición y con la primera
/// aparición de cada clave.
pub fn analizar_asignaciones(texto: &str) -> Vec<Asignacion> {
    let mut salida: Vec<Asignacion> = Vec::new();
    for (i, linea) in lineas_de(texto).iter().enumerate() {
        let Some(p) = partir_linea(linea) else {
            continue;
        };
        // Primera aparición = la que lee el cargador.
        if salida.iter().any(|a| a.clave == p.clave) {
            continue;
        }
        salida.push(Asignacion {
            valor: desenvolver(&p.valor),
            clave: p.clave,
            linea: i,
        });
    }
    salida
}

/// Valor de una clave en el texto de un `.env`, o `None` si no está o está comentada.
pub fn valor_de_clave(texto: &str, clave: &str) -> Option<String> {
    analizar_asignaciones(texto)
        .into_iter()
        .find(|a| a.clave == clave)
        .map(|a| a.valor)
}

/// Fija el valor de una clave conservando el resto del fichero.
///
/// Si la clave YA existe (sin comentar) se reemplaza SOLO su línea, en su sitio, respetando su
/// sangrado y el espaciado alrededor del `=` (el `.env` sigue teniendo el mismo aspecto y el
/// comentario que la explica sigue justo encima). Si no existe, se añade al final bajo el banner
/// de `autor`, que también firma los duplicados desactivados. `ahora_ms` es el instante en
/// milisegundos desde la época (inyectable para fijar la
/// fecha en las pruebas).
pub fn fijar_clave(texto: &str, clave: &str, valor: &str, ahora_ms: i64, autor: Autor) -> String {
    let eol = detectar_eol(texto);
    let mut lineas = lineas_de(texto);
    let escrito = envolver_si_hace_falta(valor);
    let mut ya_puesta = false;
    for linea in lineas.iter_mut() {
        let Some(p) = partir_linea(linea).filter(|p| p.clave == clave) else {
            continue;
        };
        if !ya_puesta {
            // Reemplazo EN SITU conservando el sangrado y el espaciado del igual.
            *linea = format!("{}{}{}{}", p.sangrado, clave, p.igual, escrito);
            ya_puesta = true;
        } else {
            // Duplicado por debajo: se comenta para que no haya dos verdades en el fichero.
            *linea = format!(
                "# {}   # duplicado, desactivado {} ({})",
                recortar_js(linea),
                autor.de(),
                iso_desde_ms(ahora_ms)
            );
        }
    }
    if ya_puesta {
        return lineas.join(eol);
    }
    anexar(lineas, eol, &format!("{clave}={escrito}"), ahora_ms, autor)
}

/// Retira el ajuste de una clave COMENTANDO su línea (la historia queda visible). Si la clave no
/// estaba activa, el texto se devuelve intacto: la operación es idempotente. `autor` firma el
/// comentario.
pub fn retirar_clave(texto: &str, clave: &str, ahora_ms: i64, autor: Autor) -> String {
    let eol = detectar_eol(texto);
    let mut lineas = lineas_de(texto);
    let mut tocado = false;
    for linea in lineas.iter_mut() {
        if partir_linea(linea).is_none_or(|p| p.clave != clave) {
            continue;
        }
        *linea = format!(
            "# {}   # retirado {} ({})",
            recortar_js(linea),
            autor.de(),
            iso_desde_ms(ahora_ms)
        );
        tocado = true;
    }
    if tocado {
        lineas.join(eol)
    } else {
        texto.to_string()
    }
}

/// Anexa una línea al final, bajo el banner de `autor`. Reutiliza el banner si el último del
/// fichero ya es del mismo autor y de HOY: una tanda de ajustes seguidos queda agrupada en vez de
/// sembrar un banner por clave.
fn anexar(lineas: Vec<String>, eol: &str, asignacion: &str, ahora_ms: i64, autor: Autor) -> String {
    let mut salida = lineas;
    // Un `.env` que termina en salto deja un último elemento vacío al partir: se quita para
    // controlar el espaciado y al final se restituye el salto final.
    while salida.last().is_some_and(|l| recortar_js(l).is_empty()) {
        salida.pop();
    }
    let iso = iso_desde_ms(ahora_ms);
    let hoy: String = iso.chars().take(10).collect();
    let mut ultimo_banner: Option<(String, String)> = None;
    for l in &salida {
        if let Some(c) = banner().and_then(|re| re.buscar(l).ok().flatten()) {
            ultimo_banner = c
                .grupo(1)
                .zip(c.grupo(2))
                .map(|(q, d)| (q.to_string(), d.to_string()));
        }
    }
    if ultimo_banner
        .as_ref()
        .map(|(q, d)| (q.as_str(), d.as_str()))
        != Some((autor.de(), hoy.as_str()))
    {
        salida.push(String::new());
        salida.push(format!("# ── Ajustado {} ({iso}) ──", autor.de()));
    }
    salida.push(asignacion.to_string());
    // Salto final: todo fichero de texto del proyecto termina en uno.
    salida.push(String::new());
    salida.join(eol)
}

/// Resultado de [`aplicar_en_fichero`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultadoEnv {
    /// Valor que queda EN EL FICHERO tras el cambio (`None` si se retiró).
    pub valor_en_fichero: Option<String>,
    /// ¿Hubo que crear el fichero?
    pub creado: bool,
}

/// Aplica un cambio de una clave SOBRE EL FICHERO, de forma atómica. `valor = None` retira el
/// ajuste; `Some(v)` lo fija (ya validado y normalizado por quien llama).
///
/// # Errors
///
/// [`ErrorEscrituraEnv::Lectura`] si el fichero existe y no se puede leer;
/// [`ErrorEscrituraEnv::Escritura`] si no se puede escribir el temporal o renombrarlo sobre el
/// destino.
pub fn aplicar_en_fichero(
    ruta: &Path,
    clave: &str,
    valor: Option<&str>,
    ahora_ms: i64,
) -> Result<ResultadoEnv, ErrorEscrituraEnv> {
    let existia = ruta.exists();
    let actual = if existia {
        // `readFileSync(.., 'utf-8')` sustituye los bytes inválidos por U+FFFD; con tope porque un
        // `.env` ajeno gigante no debe cargarse entero (un error aquí aborta la escritura sin
        // tocar el fichero).
        crate::lectura_acotada::leer_texto_laxo(ruta, crate::config::TOPE_ENV).map_err(|e| {
            ErrorEscrituraEnv::Lectura {
                ruta: ruta.to_path_buf(),
                detalle: e.to_string(),
            }
        })?
    } else {
        String::new()
    };
    let nuevo = match valor {
        None => retirar_clave(&actual, clave, ahora_ms, Autor::Panel),
        Some(v) => fijar_clave(&actual, clave, v, ahora_ms, Autor::Panel),
    };
    // Sin cambios reales (retirar algo que no estaba) no se toca el disco: ni fecha de
    // modificación nueva ni riesgo de escritura innecesaria mientras el demonio lee.
    if existia && nuevo == actual {
        return Ok(ResultadoEnv {
            valor_en_fichero: valor_de_clave(&actual, clave),
            creado: false,
        });
    }
    // Privada (M8-04): el `.env` lleva claves de API; con la escritura normal un `.env` creado aquí
    // (o heredado con permisos abiertos) seguía legible por otros usuarios de la máquina.
    crate::escritura_atomica::escribir_privado(ruta, nuevo.as_bytes()).map_err(|e| {
        ErrorEscrituraEnv::Escritura {
            ruta: ruta.to_path_buf(),
            detalle: e.to_string(),
        }
    })?;
    Ok(ResultadoEnv {
        valor_en_fichero: valor_de_clave(&nuevo, clave),
        creado: !existia,
    })
}

#[cfg(test)]
mod pruebas {
    use super::*;

    const AHORA: i64 = 1_790_000_000_000;

    #[test]
    fn reemplaza_en_su_sitio_y_conserva_el_resto() {
        let t = "# nota\n  A = 1\nB=2\nA=3\n";
        let r = fijar_clave(t, "A", "9", AHORA, Autor::Panel);
        assert!(r.starts_with(
            "# nota\n  A = 9\nB=2\n# A=3   # duplicado, desactivado desde el panel ("
        ));
        assert_eq!(valor_de_clave(&r, "A").as_deref(), Some("9"));
    }

    #[test]
    fn anade_bajo_banner_y_conserva_crlf() {
        let r = fijar_clave("X=1\r\n", "Y", "a b", AHORA, Autor::Panel);
        assert!(r.contains("\r\n# ── Ajustado desde el panel (2026-"));
        assert!(r.ends_with("Y=a b\r\n"));
        // Una segunda clave del mismo día reutiliza el banner.
        let r2 = fijar_clave(&r, "Z", "1", AHORA, Autor::Panel);
        assert_eq!(r2.matches("Ajustado desde el panel").count(), 1);
    }

    #[test]
    fn retirar_comenta_y_es_idempotente() {
        let r = retirar_clave("A=1\n", "A", AHORA, Autor::Panel);
        assert!(r.starts_with("# A=1   # retirado desde el panel ("));
        assert_eq!(
            retirar_clave("# A=1\n", "A", AHORA, Autor::Panel),
            "# A=1\n"
        );
    }

    /// El relevo firma lo suyo: lo que retira y el banner de lo que añade dicen quién fue, y su
    /// banner no se confunde con uno del panel del mismo día.
    #[test]
    fn el_autor_firma_lo_retirado_y_el_banner() {
        let r = retirar_clave("A=1\n", "A", AHORA, Autor::Relevo);
        assert!(
            r.starts_with("# A=1   # retirado por el relevo desde la 4.x ("),
            "{r}"
        );
        let p = fijar_clave("X=1\n", "Y", "1", AHORA, Autor::Panel);
        let r = fijar_clave(&p, "Z", "2", AHORA, Autor::Relevo);
        assert!(
            r.contains("# ── Ajustado por el relevo desde la 4.x (2026-"),
            "{r}"
        );
        assert_eq!(r.matches("Ajustado desde el panel").count(), 1, "{r}");
        let r2 = fijar_clave(&r, "W", "3", AHORA, Autor::Relevo);
        assert_eq!(r2.matches("Ajustado por el relevo").count(), 1, "{r2}");
    }

    #[test]
    fn envuelve_valores_con_almohadilla_o_espacios() {
        assert_eq!(envolver_si_hace_falta("a#b"), "\"a#b\"");
        assert_eq!(envolver_si_hace_falta(" a"), "\" a\"");
        assert_eq!(envolver_si_hace_falta(""), "\"\"");
        assert_eq!(envolver_si_hace_falta("C:\\ruta"), "C:\\ruta");
    }
}
