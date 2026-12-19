//! Entrada/salida segura del instalador: copias de seguridad con retención, escritura idempotente
//! y lectura de JSON sin destruir lo que no se entiende (núcleo «anti-desastre» de
//! `bin/init-engram.js`).
//!
//! Reglas que se conservan de Node, cada una con su porqué:
//! - Una copia `<fichero>.bak-<fecha>` antes de reescribir, y retención de las [`RETENCION`] más
//!   recientes por fichero: sin techo, cada instalación acumulaba `.bak-*` para siempre.
//! - La poda solo toca nombres con el patrón EXACTO que fabrica [`sufijo_respaldo`]; un
//!   `AGENTS.md.bak` o `AGENTS.md.bak-manual` del usuario jamás se borra.
//! - Escritura idempotente: si el contenido ya es el deseado no se toca (ni copia, ni fecha).
//! - La escritura va EN SITIO y no por renombrado: si el fichero es un enlace simbólico (gestores
//!   de dotfiles) la escritura sigue al enlace, un renombrado lo sustituiría por un fichero suelto.
//!
//! Diferencia deliberada con Node: un JSON que no se puede interpretar
//! NUNCA se regenera desde vacío. Node avisaba «se respaldará antes de regenerar» y partía de `{}`,
//! perdiendo todos los ajustes ajenos del fichero (solo sobrevivían en una copia que la retención
//! acaba borrando). Aquí la acción se detiene con un error y el fichero queda intacto.
//!
//! Puerta pública: [`RETENCION`], [`sufijo_respaldo`], [`respaldos_de`], [`original_del_usuario`], [`respaldos_sobrantes`], [`podar_respaldos`],
//! [`escribir_texto`], [`escribir_texto_con`], [`Privacidad`], [`respaldar_con`], [`escribir_json_con_formato`], [`leer_texto_laxo`], [`leer_texto`],
//! [`leer_objeto_json`], [`examinar_json`], [`Examen`], [`Formato`], [`calcular_retirada`], [`aplicar_retirada_json`],
//! [`Calculo`], [`sin_bom`].

use super::bloques::es_claude_md_de_engram;
use super::consola::Nivel;
use super::contexto::Contexto;
use super::entorno::Entorno;
use super::error::ErrorInstalador;
use super::estilo_ruta::{directorio_de, nombre_base, norm_path};
use super::ordenes_propias::menciona_la_instalacion;
use crate::compat_js::{iso_desde_ms, nombres_de_carpeta};
use crate::json::{leer, Objeto, Valor};
use crate::lectura_acotada::{leer_acotado, TOPE_FICHERO_DE_USUARIO};
use std::path::Path;

/// Cuántas copias `.bak-<fecha>` se conservan por fichero (las más recientes).
pub const RETENCION: usize = 2;

/// Sufijo de copia de seguridad: `.bak-` y la hora ISO con `:` y `.` cambiados por `-` (los dos
/// puntos no son válidos en un nombre de fichero de Windows).
pub fn sufijo_respaldo(ms: i64) -> String {
    format!("{}{}", ".bak-", iso_desde_ms(ms).replace([':', '.'], "-"))
}

/// ¿Es `resto` exactamente un sufijo de [`sufijo_respaldo`]?
/// (`^\.bak-\d{4}-\d{2}-\d{2}T\d{2}-\d{2}-\d{2}-\d{3}Z$`).
fn es_sufijo_de_respaldo(resto: &str) -> bool {
    const PLANTILLA: &[u8] = b".bak-dddd-dd-ddTdd-dd-dd-dddZ";
    let b = resto.as_bytes();
    b.len() == PLANTILLA.len()
        && b.iter().zip(PLANTILLA).all(|(c, p)| match p {
            b'd' => c.is_ascii_digit(),
            otro => c == otro,
        })
}

/// Todas las copias `.bak-<fecha>` de `ruta` (patrón exacto), de la más antigua a la más reciente.
/// La marca ISO ordena igual como texto que como fecha, así que basta ordenar el nombre.
pub fn respaldos_de(entorno: &Entorno, ruta: &str) -> Vec<String> {
    let plat = entorno.plataforma;
    let dir = directorio_de(plat, ruta);
    let base = nombre_base(plat, ruta);
    let Ok(nombres) = nombres_de_carpeta(Path::new(&dir)) else {
        return Vec::new();
    };
    let mut copias: Vec<String> = nombres
        .into_iter()
        .filter(|n| {
            n.len() > base.len()
                && n.starts_with(&base)
                && n.get(base.len()..).is_some_and(es_sufijo_de_respaldo)
        })
        .collect();
    copias.sort();
    copias
        .into_iter()
        .map(|n| entorno.unir(&[&dir, &n]))
        .collect()
}

/// El respaldo MÁS RECIENTE de `ruta` cuyo contenido no es `es_nuestro`: lo que el usuario tenía
/// antes de que el instalador reescribiera el fichero entero. Dueño único de esa búsqueda: la
/// desinstalación lo restaura y la poda lo protege con la misma regla. Una copia ilegible (no
/// UTF-8) no es nuestra (nuestras plantillas son texto) y cuenta como original del usuario.
pub fn original_del_usuario(
    entorno: &Entorno,
    ruta: &str,
    es_nuestro: fn(&str) -> bool,
) -> Option<String> {
    respaldos_de(entorno, ruta)
        .into_iter()
        .rev()
        .find(|copia| leer_texto(copia).map_or(true, |t| !t.as_deref().is_some_and(es_nuestro)))
}

/// ¿Es `ruta` el `.claude/CLAUDE.md` de un workspace, que el instalador reescribe ENTERO? El
/// global (`~/.claude/CLAUDE.md`) NO: ahí solo se fusiona un bloque y no hay «original sustituido»
/// que proteger.
fn es_claude_md_de_workspace(entorno: &Entorno, ruta: &str) -> bool {
    let plat = entorno.plataforma;
    nombre_base(plat, ruta) == "CLAUDE.md"
        && nombre_base(plat, &directorio_de(plat, ruta)) == ".claude"
        && norm_path(ruta) != norm_path(&entorno.unir(&[&entorno.home, ".claude", "CLAUDE.md"]))
}

/// Copias de seguridad SOBRANTES de `ruta`: las que exceden las [`RETENCION`] más recientes (más
/// antiguas primero). No borra nada.
///
/// Excepción: en el `CLAUDE.md` de workspace se libra el ORIGINAL del usuario
/// ([`original_del_usuario`]). Causa raíz (D-702): cada reinstalación con cambios respalda la
/// plantilla anterior y, con retención 2, a la tercera caía la copia del fichero del usuario, que
/// es justo la que la desinstalación devuelve; quedan como mucho tres copias.
pub fn respaldos_sobrantes(entorno: &Entorno, ruta: &str) -> Vec<String> {
    let copias = respaldos_de(entorno, ruta);
    let sobran = copias.len().saturating_sub(RETENCION);
    let protegida = es_claude_md_de_workspace(entorno, ruta)
        .then(|| original_del_usuario(entorno, ruta, es_claude_md_de_engram))
        .flatten();
    copias
        .into_iter()
        .take(sobran)
        .filter(|c| protegida.as_ref() != Some(c))
        .collect()
}

/// Borra las copias sobrantes de `ruta` y devuelve las que se borraron. Un borrado que falla
/// (bloqueo, permisos) no rompe el instalador: se reintenta en la pasada siguiente.
pub fn podar_respaldos(entorno: &Entorno, ruta: &str) -> Vec<String> {
    let sobrantes = respaldos_sobrantes(entorno, ruta);
    for copia in &sobrantes {
        let _ = std::fs::remove_file(copia);
    }
    sobrantes
}

/// Con qué permisos escribe el instalador un fichero (y sus copias `.bak-*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Privacidad {
    /// Los normales del sistema (o los que ya tenía el destino).
    Normal,
    /// Solo el usuario actual (`escritura_atomica::escribir_privado`): para ficheros con secretos.
    ///
    /// Causa raíz (M8-04): el `.env` lleva claves de API y se creaba con los permisos por defecto
    /// (0644 en Unix), legible por cualquier otro usuario de la máquina; y su copia `.bak-*`
    /// heredaba esos permisos o los del original. El secreto y todas sus copias comparten la regla.
    Privada,
}

/// Copia `ruta` a `ruta.bak-<fecha>` si existe y poda el exceso. Devuelve la ruta de la copia
/// (`None` si no había nada que respaldar).
///
/// # Errors
///
/// [`ErrorInstalador`] de E/S si falla la copia o la poda.
pub fn respaldar(entorno: &Entorno, ruta: &str) -> Result<Option<String>, ErrorInstalador> {
    respaldar_con(entorno, ruta, Privacidad::Normal)
}

/// Como [`respaldar`] con la [`Privacidad`] que se quiera para la copia: la privada se escribe
/// con permisos solo del usuario en vez de copiar el fichero con los permisos del original.
///
/// # Errors
///
/// Los de [`respaldar`].
pub fn respaldar_con(
    entorno: &Entorno,
    ruta: &str,
    privacidad: Privacidad,
) -> Result<Option<String>, ErrorInstalador> {
    if !Path::new(ruta).exists() {
        return Ok(None);
    }
    // Si ya existe una copia con esa misma marca (dos escrituras en el mismo milisegundo, algo que
    // un instalador rápido hace con la migración del `.env`) se avanza un milisegundo en vez de
    // pisarla: una copia nunca sustituye a otra.
    let mut ms = entorno.reloj.ahora();
    let mut destino = format!("{ruta}{}", sufijo_respaldo(ms));
    while Path::new(&destino).exists() {
        ms += 1;
        destino = format!("{ruta}{}", sufijo_respaldo(ms));
    }
    match privacidad {
        Privacidad::Normal => {
            std::fs::copy(ruta, &destino).map_err(|e| ErrorInstalador::io(ruta, e))?;
        }
        Privacidad::Privada => {
            let bytes = leer_acotado(ruta, TOPE_FICHERO_DE_USUARIO)
                .map_err(|e| ErrorInstalador::io(ruta, e))?;
            crate::escritura_atomica::escribir_privado(Path::new(&destino), &bytes)
                .map_err(|e| ErrorInstalador::io(&destino, e))?;
        }
    }
    podar_respaldos(entorno, ruta);
    Ok(Some(destino))
}

/// Lectura tolerante (UTF-8 con sustitución) de un texto; vacío si no existe o no se puede leer.
/// Solo para PLANIFICAR: la descripción del plan no debe fallar por un fichero raro, y la
/// aplicación vuelve a leer con [`leer_texto`], que sí es estricta.
pub fn leer_texto_laxo(ruta: &str) -> String {
    crate::lectura_acotada::leer_texto_laxo(ruta, TOPE_FICHERO_DE_USUARIO).unwrap_or_default()
}

/// Lectura ESTRICTA para fusionar: `None` si no existe; error si no es UTF-8 o no se puede leer.
///
/// Por qué estricta: Node decodificaba con sustitución y reescribía, convirtiendo para siempre
/// cada byte inválido en U+FFFD dentro del fichero del usuario. Si no es UTF-8 no se sabe qué
/// tiene dentro, así que no se reescribe.
///
/// # Errors
///
/// [`ErrorInstalador`] si el fichero no es UTF-8 o no se puede leer.
pub fn leer_texto(ruta: &str) -> Result<Option<String>, ErrorInstalador> {
    // Con tope: los ficheros que fusiona el instalador son del usuario y no se cargan enteros si
    // son patológicos (el error sube como cualquier otro fallo de lectura).
    match leer_acotado(ruta, TOPE_FICHERO_DE_USUARIO) {
        Ok(bytes) => String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| ErrorInstalador::Estructura {
                ruta: ruta.to_string(),
                detalle: "no está codificado en UTF-8".to_string(),
            }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(ErrorInstalador::io(ruta, e)),
    }
}

/// El texto sin la marca de orden de bytes UTF-8 inicial. Windows PowerShell 5.1 la antepone a lo
/// que guarda con `Set-Content -Encoding utf8`, y el JSON estricto la rechaza: sin quitarla un
/// `settings.json` por lo demás válido se daba por ilegible. Es el único dueño de esa tolerancia en
/// el instalador; al reescribir, el fichero queda sin la marca.
pub fn sin_bom(texto: &str) -> &str {
    texto.strip_prefix('\u{feff}').unwrap_or(texto)
}

/// Escribe `contenido` en `ruta`, con copia previa del contenido anterior y creando las carpetas.
///
/// Idempotente: si el fichero ya tiene EXACTAMENTE ese contenido no hace nada (ni copia ni
/// escritura: el instalador se puede repetir sin acumular `.bak-*`).
///
/// # Errors
///
/// [`ErrorInstalador`] de E/S si falla la lectura, la copia previa, la creación de carpetas o la
/// escritura.
pub fn escribir_texto(
    entorno: &Entorno,
    ruta: &str,
    contenido: &str,
) -> Result<(), ErrorInstalador> {
    escribir_texto_con(entorno, ruta, contenido, Privacidad::Normal)
}

/// Como [`escribir_texto`] con la [`Privacidad`] indicada para el fichero y su copia previa.
///
/// # Errors
///
/// Los de [`escribir_texto`].
pub fn escribir_texto_con(
    entorno: &Entorno,
    ruta: &str,
    contenido: &str,
    privacidad: Privacidad,
) -> Result<(), ErrorInstalador> {
    escribir_texto_con_copia(entorno, ruta, contenido, privacidad).map(drop)
}

/// Como [`escribir_texto_con`], pero devuelve la ruta de la copia previa que haya hecho (`None` si
/// el fichero no existía o ya tenía exactamente ese contenido). Es el único cuerpo de escritura:
/// quien necesita decirle al usuario dónde queda lo que se sustituye (M8-17) la recibe de aquí en
/// vez de recalcularla con otra llamada a [`respaldar_con`], que habría hecho una segunda copia.
///
/// # Errors
///
/// Los de [`escribir_texto`].
pub fn escribir_texto_con_copia(
    entorno: &Entorno,
    ruta: &str,
    contenido: &str,
    privacidad: Privacidad,
) -> Result<Option<String>, ErrorInstalador> {
    if Path::new(ruta).exists() {
        let actual = crate::lectura_acotada::leer_texto_laxo(ruta, TOPE_FICHERO_DE_USUARIO)
            .map_err(|e| ErrorInstalador::io(ruta, e))?;
        if actual == contenido {
            return Ok(None);
        }
    }
    let copia = respaldar_con(entorno, ruta, privacidad)?;
    let dir = directorio_de(entorno.plataforma, ruta);
    std::fs::create_dir_all(&dir).map_err(|e| ErrorInstalador::io(&dir, e))?;
    // Atómica: un corte a mitad dejaría truncados los ajustes o instrucciones del usuario.
    match privacidad {
        Privacidad::Normal => {
            crate::escritura_atomica::escribir(Path::new(ruta), contenido.as_bytes())
        }
        Privacidad::Privada => {
            crate::escritura_atomica::escribir_privado(Path::new(ruta), contenido.as_bytes())
        }
    }
    .map_err(|e| ErrorInstalador::io(ruta, e))?;
    Ok(copia)
}

/// `JSON.stringify(valor, null, 2)`, del dueño del JSON ([`crate::json::escribir_sangrado`]).
///
/// # Errors
///
/// [`ErrorInstalador`] si el valor no es serializable (número no finito o profundidad excedida).
pub fn escribir_sangrado(valor: &Valor) -> Result<String, ErrorInstalador> {
    crate::json::escribir_sangrado(valor).map_err(|e| ErrorInstalador::Estructura {
        ruta: "<json>".to_string(),
        detalle: e.to_string(),
    })
}

/// Cómo está escrito un fichero de texto del usuario que se va a reescribir: marca de orden de
/// bytes, finales de línea y salto final. El serializador JSON siempre da LF, sin marca y con una
/// sangría fija; al DESINSTALAR esas tres cosas se devuelven a como estaban, porque quitar lo
/// nuestro no debe cambiar nada más del fichero (un editor de Windows lo guarda con CRLF y marca).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Formato {
    bom: bool,
    crlf: bool,
    salto_final: bool,
}

impl Formato {
    /// El formato de `texto` tal como está en disco (la marca incluida).
    pub fn de(texto: &str) -> Self {
        Self {
            bom: texto.starts_with('\u{feff}'),
            crlf: texto.contains("\r\n"),
            salto_final: texto.ends_with('\n'),
        }
    }

    /// El de un fichero que aún no existe (o está vacío): LF, sin marca y con salto final, como
    /// escribía Node con `writeJsonSafe`.
    pub fn nuevo() -> Self {
        Self {
            bom: false,
            crlf: false,
            salto_final: true,
        }
    }

    /// El mismo formato pero con salto de línea final garantizado: para quien siempre ha escrito
    /// su fichero con él (`preparar-vscode`, como Node) y solo conserva la marca y los finales.
    pub fn con_salto_final(self) -> Self {
        Self {
            salto_final: true,
            ..self
        }
    }

    /// El formato con que el INSTALADOR reescribe un fichero del usuario que fusiona: conserva sus
    /// finales de línea, pero no la marca de orden de bytes y siempre deja salto final.
    ///
    /// Por qué no la marca ni el salto tal cual: son las reglas de los vectores de paridad con
    /// Node (D-369) y de [`sin_bom`] (el instalador quita la marca al reescribir: el lector de
    /// ajustes de la verificación no la tolera). La desinstalación sí devuelve los tres rasgos
    /// ([`Formato::de`]) porque quitar lo nuestro no debe cambiar nada más.
    pub fn para_instalar(self) -> Self {
        Self {
            bom: false,
            crlf: self.crlf,
            salto_final: true,
        }
    }

    /// Viste un JSON recién serializado (LF, sin salto final) con este formato.
    pub fn vestir(self, json: &str) -> String {
        let mut t = String::with_capacity(json.len() + 8);
        if self.bom {
            t.push('\u{feff}');
        }
        if self.crlf {
            t.push_str(&json.replace('\n', "\r\n"));
        } else {
            t.push_str(json);
        }
        if self.salto_final {
            t.push_str(if self.crlf { "\r\n" } else { "\n" });
        }
        t
    }
}

/// Lo que hay en la ruta de un JSON que se va a fusionar o a depurar.
#[derive(Debug, Clone, PartialEq)]
pub enum Examen {
    /// No existe.
    Ausente,
    /// Existe pero está vacío o son solo espacios: nada que perder ni que quitar.
    Vacio,
    /// Un objeto legible y el formato con que estaba escrito.
    Objeto(Objeto, Formato),
}

/// Lee y valida un fichero JSON cuya raíz debe ser un objeto, SIN consola: es lo que comparten la
/// lectura para fusionar ([`leer_objeto_json`]) y el cálculo del plan de desinstalación, que debe
/// poder decir «este fichero no se puede leer» en la simulación y no solo al aplicar.
///
/// # Errors
/// Ilegible (o no UTF-8) o con raíz que no es un objeto: el llamante deja el fichero intacto.
pub fn examinar_json(ruta: &str) -> Result<Examen, ErrorInstalador> {
    let Some(texto) = leer_texto(ruta)? else {
        return Ok(Examen::Ausente);
    };
    let formato = Formato::de(&texto);
    let limpio = sin_bom(&texto);
    if limpio.trim_matches([' ', '\t', '\n', '\r']).is_empty() {
        return Ok(Examen::Vacio);
    }
    match leer(limpio) {
        Ok(Valor::Objeto(o)) => Ok(Examen::Objeto(o, formato)),
        Ok(_) => Err(ErrorInstalador::Estructura {
            ruta: ruta.to_string(),
            detalle: "la raíz no es un objeto JSON".to_string(),
        }),
        Err(e) => Err(ErrorInstalador::JsonIlegible {
            ruta: ruta.to_string(),
            motivo: e.to_string(),
        }),
    }
}

/// Lee un fichero JSON cuya raíz debe ser un objeto, para fusionarlo, y devuelve también el
/// [`Formato`] con que estaba escrito.
///
/// - No existe: objeto vacío con el formato de un fichero nuevo ([`Formato::nuevo`]).
/// - Vacío o solo espacios: se avisa de que está vacío y se parte de un objeto vacío; no hay nada que
///   perder.
/// - Ilegible o con raíz que no es un objeto: error y NADA se escribe (ver la cabecera del módulo).
///
/// Causa raíz (M8-10): las cuatro rutas de instalación reescribían siempre con LF y el fichero del
/// usuario perdía sus finales de línea CRLF en cada instalación. Quien fusiona escribe después con
/// [`escribir_json_con_formato`] y este formato ([`Formato::para_instalar`]), igual que la retirada
/// usa el suyo; la marca de orden de bytes se sigue quitando a propósito.
///
/// # Errors
///
/// [`ErrorInstalador`] si el fichero no es UTF-8, no se puede leer, no es JSON válido o su raíz no
/// es un objeto.
pub fn leer_objeto_json(
    cx: &mut Contexto,
    ruta: &str,
) -> Result<(Objeto, Formato), ErrorInstalador> {
    match examinar_json(ruta)? {
        Examen::Ausente => Ok((Objeto::default(), Formato::nuevo())),
        Examen::Vacio => {
            // Causa raíz (M8-16): el texto heredado de Node decía «ilegible ... se respaldará» ante
            // un fichero solo vacío, y alarmaba sin motivo (no se respalda nada: no hay nada que
            // perder). Aquí solo se dice lo que pasa: está vacío y se escribe desde cero.
            cx.consola.log(
                Nivel::Aviso,
                &format!("{ruta} está vacío: se escribirá desde cero."),
            );
            Ok((Objeto::default(), Formato::nuevo()))
        }
        Examen::Objeto(o, formato) => Ok((o, formato.para_instalar())),
    }
}

/// Escribe un valor JSON (sangría de 2) vestido con el [`Formato`] que tenía el fichero.
///
/// # Errors
///
/// [`ErrorInstalador`] si el valor no es serializable o falla la copia previa o la escritura.
pub fn escribir_json_con_formato(
    entorno: &Entorno,
    ruta: &str,
    valor: &Valor,
    formato: Formato,
) -> Result<(), ErrorInstalador> {
    escribir_json_con_formato_y_copia(entorno, ruta, valor, formato).map(drop)
}

/// Como [`escribir_json_con_formato`], devolviendo la ruta de la copia previa (ver
/// [`escribir_texto_con_copia`]).
///
/// # Errors
///
/// Los de [`escribir_json_con_formato`].
pub fn escribir_json_con_formato_y_copia(
    entorno: &Entorno,
    ruta: &str,
    valor: &Valor,
    formato: Formato,
) -> Result<Option<String>, ErrorInstalador> {
    let texto = escribir_sangrado(valor)?;
    escribir_texto_con_copia(entorno, ruta, &formato.vestir(&texto), Privacidad::Normal)
}

/// Qué encontró el cálculo de una retirada sobre un JSON del usuario.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Calculo {
    /// No hay nada nuestro que quitar (o el fichero no existe).
    Nada,
    /// Hay algo nuestro que quitar.
    Hay,
    /// No se puede leer y su texto menciona esta instalación: no se toca y la desinstalación se
    /// retiene antes de borrar el motor (ver [`super::accion::Accion::retenida`]).
    Ilegible {
        /// Por qué no se puede leer.
        causa: String,
        /// La carpeta `bin/` de esta instalación, que el texto menciona.
        bin: String,
    },
}

/// Calcula, sobre una copia en memoria, si `retirar` quitaría algo de `ruta`. No escribe nada: es
/// lo que deja a la simulación de la desinstalación enseñar exactamente lo que hará `--apply`.
/// `retirar` devuelve `true` si cambió el objeto; `bin` es la carpeta `bin/` de esta instalación.
///
/// Un fichero que no se puede leer (o cuya forma no se sabe tocar) sigue UNA sola regla, la misma
/// para todos los ficheros de la desinstalación: si su texto menciona esta instalación
/// ([`menciona_la_instalacion`]) es [`Calculo::Ilegible`]; si no, no es nuestro y es
/// [`Calculo::Nada`]. Causa raíz (4): un ilegible cualquiera (un `mcp.json` con comentarios, sin
/// nada nuestro) bloqueaba la desinstalación para siempre.
pub fn calcular_retirada(
    ruta: &str,
    bin: &str,
    retirar: impl FnOnce(&mut Objeto) -> Result<bool, ErrorInstalador>,
) -> Calculo {
    let resultado = match examinar_json(ruta) {
        Ok(Examen::Ausente | Examen::Vacio) => return Calculo::Nada,
        Ok(Examen::Objeto(mut o, _)) => retirar(&mut o),
        Err(e) => Err(e),
    };
    let causa = match resultado {
        Ok(true) => return Calculo::Hay,
        Ok(false) => return Calculo::Nada,
        Err(ErrorInstalador::JsonIlegible { motivo, .. }) => format!("JSON ilegible ({motivo})"),
        Err(ErrorInstalador::Estructura { detalle, .. }) => detalle,
        Err(e) => e.to_string(),
    };
    if menciona_la_instalacion(&leer_texto_laxo(ruta), bin) {
        Calculo::Ilegible {
            causa,
            bin: bin.to_string(),
        }
    } else {
        Calculo::Nada
    }
}

/// Aplica una retirada sobre un JSON del usuario: lo lee, quita lo nuestro con `retirar` y lo
/// reescribe conservando su [`Formato`] (con copia previa y escritura atómica). Si lo único que
/// había era lo nuestro y el objeto queda vacío, se borra el fichero: una instalación limpia
/// seguida de su desinstalación no debe dejar un `{}` suelto. Ilegible: error y el fichero intacto.
///
/// # Errors
/// El de [`examinar_json`] o de la escritura.
pub fn aplicar_retirada_json(
    cx: &mut Contexto,
    ruta: &str,
    retirar: impl FnOnce(&mut Objeto) -> Result<bool, ErrorInstalador>,
) -> Result<(), ErrorInstalador> {
    let Examen::Objeto(mut objeto, formato) = examinar_json(ruta)? else {
        return Ok(());
    };
    if !retirar(&mut objeto)? {
        return Ok(());
    }
    if objeto.is_empty() {
        // Sin copia a propósito (M8-16): el objeto solo queda vacío cuando TODO lo que tenía era
        // nuestro y se acaba de quitar; no hay nada del usuario que guardar, y un `.bak` quedaría
        // para siempre junto a un fichero que ya no existe (la retención no lo retira).
        return std::fs::remove_file(ruta).map_err(|e| ErrorInstalador::io(ruta, e));
    }
    escribir_json_con_formato(cx.entorno, ruta, &Valor::Objeto(objeto), formato)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::instalador::entorno::Reloj;
    use crate::tuberia::Plataforma;

    fn entorno(dir: &Path) -> Entorno {
        Entorno {
            plataforma: Plataforma::actual(),
            home: dir.to_string_lossy().into_owned(),
            cwd: dir.to_string_lossy().into_owned(),
            cwd_origen: dir.to_string_lossy().into_owned(),
            raiz: dir.to_string_lossy().into_owned(),
            variables: Default::default(),
            reloj: Reloj::escalonado(1_700_000_000_000, 1000),
            ejecutor_claude: Box::new(|_| None),
            sonda_gpu: Box::new(crate::inferencia::dispositivo::Sondeo::default),
            nombre_corto: Box::new(|_| None),
            editores: crate::instalador::extension_editor::MundoEditores::de_prueba(),
            path_usuario: crate::instalador::orden_en_path::MundoPath::de_prueba(),
            exe_actual: String::new(),
            version: "0.0.0".into(),
        }
    }

    fn carpeta(nombre: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("engram-resp-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap_or_default();
        d
    }

    #[test]
    fn sufijo_y_patron() {
        let s = sufijo_respaldo(1_700_000_000_123);
        assert_eq!(s, ".bak-2023-11-14T22-13-20-123Z");
        assert!(es_sufijo_de_respaldo(&s));
        assert!(!es_sufijo_de_respaldo(".bak"));
        assert!(!es_sufijo_de_respaldo(".bak-manual"));
        assert!(!es_sufijo_de_respaldo(".bak-2023-11-14T22-13-20-123Zx"));
        assert!(!es_sufijo_de_respaldo(".bak-2023-11-14T22:13:20-123Z"));
    }

    #[test]
    fn retencion_y_nombres_ajenos() {
        // Vectores 12.1 (2) y (3) de la especificación.
        let d = carpeta("ret");
        let e = entorno(&d);
        let f = d.join("AGENTS.md");
        std::fs::write(&f, "x").unwrap();
        for n in [
            "AGENTS.md.bak",
            "AGENTS.md.bak-manual",
            "otro.txt",
            "AGENTS.md.bak-2020-01-01T00-00-00-000Z",
            "AGENTS.md.bak-2021-01-01T00-00-00-000Z",
            "AGENTS.md.bak-2022-01-01T00-00-00-000Z",
        ] {
            std::fs::write(d.join(n), "b").unwrap();
        }
        let ruta = f.to_string_lossy().into_owned();
        let sobrantes = podar_respaldos(&e, &ruta);
        assert_eq!(sobrantes.len(), 1);
        assert!(sobrantes[0].ends_with("2020-01-01T00-00-00-000Z"));
        assert!(d.join("AGENTS.md.bak").exists() && d.join("AGENTS.md.bak-manual").exists());
        assert!(podar_respaldos(&e, &ruta).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn escritura_idempotente_y_con_copia() {
        let d = carpeta("esc");
        let e = entorno(&d);
        let f = d.join("sub").join("a.txt");
        let ruta = f.to_string_lossy().into_owned();
        escribir_texto(&e, &ruta, "uno").unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "uno");
        assert_eq!(std::fs::read_dir(d.join("sub")).unwrap().count(), 1);
        escribir_texto(&e, &ruta, "uno").unwrap();
        assert_eq!(std::fs::read_dir(d.join("sub")).unwrap().count(), 1);
        escribir_texto(&e, &ruta, "dos").unwrap();
        assert_eq!(std::fs::read_dir(d.join("sub")).unwrap().count(), 2);
        assert_eq!(
            respaldar(&e, &d.join("no").to_string_lossy()).unwrap(),
            None
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn sangrado_igual_que_json_stringify() {
        let v = leer(r#"{"a":[1,{"b":[]},{}],"c":"é\n","d":{"e":null}}"#).unwrap();
        assert_eq!(
            escribir_sangrado(&v).unwrap(),
            "{\n  \"a\": [\n    1,\n    {\n      \"b\": []\n    },\n    {}\n  ],\n  \"c\": \"é\\n\",\n  \"d\": {\n    \"e\": null\n  }\n}"
        );
        assert_eq!(escribir_sangrado(&leer("[]").unwrap()).unwrap(), "[]");
    }

    #[test]
    fn lectura_estricta() {
        let d = carpeta("lec");
        let f = d.join("x.md");
        std::fs::write(&f, [0xff, 0xfe, 0x41]).unwrap();
        let ruta = f.to_string_lossy().into_owned();
        assert!(leer_texto(&ruta).is_err());
        assert_eq!(leer_texto(&d.join("no").to_string_lossy()).unwrap(), None);
        assert!(leer_texto_laxo(&ruta).contains('A'));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn sin_bom_quita_solo_la_marca_inicial() {
        assert_eq!(sin_bom("\u{feff}{}"), "{}");
        assert_eq!(sin_bom("{}"), "{}");
        assert_eq!(sin_bom("{\u{feff}}"), "{\u{feff}}");
    }
}

#[cfg(test)]
mod pruebas_formato {
    use super::*;

    #[test]
    fn el_formato_se_detecta_y_se_devuelve_al_fichero() {
        for texto in [
            "{\n  \"a\": 1\n}\n",
            "\u{feff}{\r\n  \"a\": 1\r\n}\r\n",
            "{\n  \"a\": 1\n}",
            "\u{feff}{\n  \"a\": 1\n}",
        ] {
            let json = sin_bom(texto).replace("\r\n", "\n");
            let json = json.trim_end_matches('\n');
            assert_eq!(Formato::de(texto).vestir(json), texto, "{texto:?}");
        }
    }

    #[test]
    fn examinar_distingue_ausente_vacio_objeto_e_ilegible() {
        let d = std::env::temp_dir().join(format!("engram-examen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let ruta = |n: &str| d.join(n).to_string_lossy().into_owned();
        assert_eq!(examinar_json(&ruta("no")).unwrap(), Examen::Ausente);
        std::fs::write(d.join("v.json"), " \r\n").unwrap();
        assert_eq!(examinar_json(&ruta("v.json")).unwrap(), Examen::Vacio);
        std::fs::write(d.join("o.json"), "\u{feff}{\"a\":1}\r\n").unwrap();
        assert!(
            matches!(examinar_json(&ruta("o.json")).unwrap(), Examen::Objeto(_, f)
            if f == Formato::de("\u{feff}x\r\n"))
        );
        std::fs::write(d.join("i.json"), "{ // no\n}").unwrap();
        assert!(matches!(
            examinar_json(&ruta("i.json")),
            Err(ErrorInstalador::JsonIlegible { .. })
        ));
        std::fs::write(d.join("l.json"), "[1]").unwrap();
        assert!(matches!(
            examinar_json(&ruta("l.json")),
            Err(ErrorInstalador::Estructura { .. })
        ));
        // 4: un ilegible que no menciona esta instalación no es nuestro; si la menciona, sí.
        assert_eq!(
            calcular_retirada(&ruta("i.json"), "/e/bin", |_| Ok(true)),
            Calculo::Nada
        );
        std::fs::write(d.join("m.json"), "{ // ok\n \"c\": \"/e/bin/engram\" }").unwrap();
        assert!(matches!(
            calcular_retirada(&ruta("m.json"), "/e/bin", |_| Ok(true)),
            Calculo::Ilegible { bin, .. } if bin == "/e/bin"
        ));
        assert_eq!(
            calcular_retirada(&ruta("no"), "/e/bin", |_| Ok(true)),
            Calculo::Nada
        );
        assert_eq!(
            calcular_retirada(&ruta("o.json"), "/e/bin", |_| Ok(true)),
            Calculo::Hay
        );
        let _ = std::fs::remove_dir_all(&d);
    }
}
